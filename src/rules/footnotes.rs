use std::collections::{HashMap, HashSet};

use super::Rule;
use crate::{
    document::Document,
    inline_markup::{bracket_link_end, raw_markup_end},
    line_kind::LineKind,
    violation::Violation,
};

const FOOTNOTE_OPENING: &str = "[fn:";

/// ORG023 – Each footnote must have one definition, and a reference to it.
///
/// Org exports nothing of a definition without reference, and stops at a
/// reference without definition.
pub struct Footnotes;

/// `[fn:label]` or `[fn:label: definition]` in the text. An anonymous note,
/// `[fn:: definition]`, is always whole.
struct FootnoteMark<'line> {
    label: &'line str,
    has_inline_definition: bool,
}

/// The named footnote mark starting `text`, if one does.
fn footnote_mark(text: &str) -> Option<FootnoteMark<'_>> {
    let after_opening = text.strip_prefix(FOOTNOTE_OPENING)?;
    let label_length = after_opening
        .find(|ch: char| !ch.is_alphanumeric() && !matches!(ch, '-' | '_'))
        .filter(|&length| length > 0)?;
    let (label, after_label) = after_opening.split_at(label_length);

    let has_inline_definition = after_label.starts_with(':');
    (has_inline_definition || after_label.starts_with(']')).then_some(FootnoteMark {
        label,
        has_inline_definition,
    })
}

/// Label that the line defines. A definition starts its line: indented, the
/// same text is a reference.
fn defined_label(line: &str) -> Option<&str> {
    footnote_mark(line)
        .filter(|mark| !mark.has_inline_definition)
        .map(|mark| mark.label)
}

/// The footnote marks in the text of a line, its definition excluded.
fn footnote_marks(line: &str) -> Vec<FootnoteMark<'_>> {
    let mut marks = Vec::new();
    let mut pos = defined_label(line).map_or(0, |label| FOOTNOTE_OPENING.len() + label.len());

    while let Some(ch) = line[pos..].chars().next() {
        let skipped_end = bracket_link_end(line, pos).or_else(|| raw_markup_end(line, pos));
        if let Some(end) = skipped_end {
            pos = end;
            continue;
        }

        // The definition of an inline note is read too: it may hold others.
        marks.extend(footnote_mark(&line[pos..]));
        pos += ch.len_utf8();
    }

    marks
}

/// Lines whose footnote marks may count for Org without being in its text:
/// `#+CAPTION`, `#+TITLE` or a verse block. They only prove that a definition
/// is useful.
fn may_hold_references(kind: LineKind) -> bool {
    matches!(kind, LineKind::Directive | LineKind::InsideBlock)
}

impl Rule for Footnotes {
    fn id(&self) -> &str {
        "ORG023"
    }
    fn description(&self) -> &str {
        "Each footnote must have a definition and a reference"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let kinds = doc.line_kinds();
        let mut definition_line_nos: HashMap<&str, usize> = HashMap::new();
        let mut inline_labels: HashSet<&str> = HashSet::new();
        let mut referenced_labels: HashSet<&str> = HashSet::new();
        // In the order of the text.
        let mut references: Vec<(usize, &str)> = Vec::new();
        let mut violations = Vec::new();

        for (line_idx, line) in doc.lines.iter().enumerate() {
            let line_no = line_idx + 1;
            let is_org_text = kinds[line_idx].is_org_text();
            if !is_org_text && !may_hold_references(kinds[line_idx]) {
                continue;
            }

            if let Some(label) = defined_label(line).filter(|_| is_org_text) {
                let first_line_no = *definition_line_nos.entry(label).or_insert(line_no);
                if first_line_no != line_no {
                    let message =
                        format!("Footnote already defined on line {first_line_no}: [fn:{label}]");
                    violations.push(Violation::new(self.id(), line_no, message));
                }
            }

            for mark in footnote_marks(line) {
                referenced_labels.insert(mark.label);
                if mark.has_inline_definition {
                    inline_labels.insert(mark.label);
                } else if is_org_text {
                    references.push((line_no, mark.label));
                }
            }
        }

        let undefined = references.into_iter().filter(|(_, label)| {
            !definition_line_nos.contains_key(label) && !inline_labels.contains(label)
        });
        violations.extend(undefined.map(|(line_no, label)| {
            let message = format!("Footnote without definition: [fn:{label}]");
            Violation::new(self.id(), line_no, message)
        }));

        let unused = definition_line_nos
            .iter()
            .filter(|(label, _)| !referenced_labels.contains(*label));
        violations.extend(unused.map(|(label, line_no)| {
            let message = format!("Footnote without reference: [fn:{label}]");
            Violation::new(self.id(), *line_no, message)
        }));

        violations.sort_by_key(|violation| violation.line);
        violations
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn violations(src: &str) -> Vec<Violation> {
        Footnotes.check(&Document::from_content(src))
    }

    #[test]
    fn complete_footnotes_are_accepted() {
        let content = concat!(
            "* Title[fn:1]\n",
            "Text[fn:note-a], [fn:: anonymous], [fn:b: inline [fn:c]] and [fn:b].\n",
            "#+CAPTION: Figure[fn:d]\n",
            "[[file:a.png]]\n",
            "\n",
            "[fn:1] One.\n",
            "[fn:note-a] Two.\n",
            "[fn:c] Three.\n",
            "[fn:d] Four.\n",
        );
        assert_eq!(violations(content), vec![]);
    }

    #[test]
    fn incomplete_footnotes_are_reported() {
        let content = concat!(
            "One[fn:1], two[fn:2].\n",
            "  [fn:4]\n",
            "\n",
            "[fn:2] Two, see[fn:5].\n",
            "[fn:3] Three.\n",
            "[fn:2] Two again.\n",
        );

        let expected = vec![
            Violation::new("ORG023", 1, "Footnote without definition: [fn:1]"),
            Violation::new("ORG023", 2, "Footnote without definition: [fn:4]"),
            Violation::new("ORG023", 4, "Footnote without definition: [fn:5]"),
            Violation::new("ORG023", 5, "Footnote without reference: [fn:3]"),
            Violation::new("ORG023", 6, "Footnote already defined on line 4: [fn:2]"),
        ];
        assert_eq!(violations(content), expected);
    }

    #[test]
    fn code_and_comments_are_ignored() {
        let content = concat!(
            "=[fn:1]= ~a[fn:2]~ [fn:] [fn:a b] [1]\n",
            "# [fn:3]\n",
            "#+BEGIN_SRC org\n[fn:4] a\nb[fn:5]\n#+END_SRC\n",
        );
        assert_eq!(violations(content), vec![]);
    }
}
