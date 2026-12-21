use super::Rule;
use crate::{document::Document, line_kind::LineKind, violation::Violation};

/// ORG006 – Headings must be preceded and followed by a blank line
/// (except at the very start/end of the file).
///
/// Org requires the planning line and the drawers of a heading to follow it
/// immediately, so the blank line is expected after this metadata instead.
pub struct HeadingBlankLines;

/// Index of the first line after the heading's planning line and drawers.
fn first_line_after_metadata(line_kinds: &[LineKind], heading_idx: usize) -> usize {
    let mut line_idx = heading_idx + 1;

    if line_kinds.get(line_idx) == Some(&LineKind::Planning) {
        line_idx += 1;
    }

    while line_kinds.get(line_idx) == Some(&LineKind::DrawerStart) {
        // Drawers do not nest: the start is closed by the next `:END:`,
        // which the classification guarantees to exist.
        let end_offset = line_kinds[line_idx..]
            .iter()
            .position(|kind| *kind == LineKind::DrawerEnd)
            .unwrap_or(line_kinds.len() - line_idx);
        line_idx += end_offset + 1;
    }

    line_idx
}

/// Index of the closest line before `line_idx` that is not a
/// `# noqa-next-line:` directive: the directive belongs to the heading below
/// it, so the blank line is expected above the directive.
fn previous_line_ignoring_directives(line_kinds: &[LineKind], line_idx: usize) -> Option<usize> {
    (0..line_idx)
        .rev()
        .find(|&idx| line_kinds[idx] != LineKind::NoqaDirective)
}

/// Index of the first line from `line_idx` that is not a
/// `# noqa-next-line:` directive: the line the directive is about.
fn next_line_ignoring_directives(line_kinds: &[LineKind], line_idx: usize) -> usize {
    (line_idx..line_kinds.len())
        .find(|&idx| line_kinds[idx] != LineKind::NoqaDirective)
        .unwrap_or(line_kinds.len())
}

/// A heading does not need a blank line next to a blank line or another
/// heading.
fn is_separator(kind: LineKind) -> bool {
    matches!(kind, LineKind::Blank | LineKind::Heading { .. })
}

impl Rule for HeadingBlankLines {
    fn id(&self) -> &str {
        "ORG006"
    }
    fn description(&self) -> &str {
        "Headings should be surrounded by blank lines"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let mut violations = Vec::new();
        let line_kinds = doc.line_kinds();

        for (line_idx, kind) in line_kinds.iter().enumerate() {
            if kind.heading_level().is_none() {
                continue;
            }

            let previous_kind = previous_line_ignoring_directives(&line_kinds, line_idx)
                .map(|previous_idx| line_kinds[previous_idx]);
            if previous_kind.is_some_and(|previous| !is_separator(previous)) {
                violations.push(Violation::new(
                    self.id(),
                    line_idx + 1,
                    "Heading should be preceded by a blank line",
                ));
            }

            let next_idx = next_line_ignoring_directives(
                &line_kinds,
                first_line_after_metadata(&line_kinds, line_idx),
            );
            let next_kind = line_kinds.get(next_idx);
            if next_kind.is_some_and(|next| !is_separator(*next)) {
                violations.push(Violation::new(
                    self.id(),
                    line_idx + 1,
                    "Heading should be followed by a blank line",
                ));
            }
        }
        violations
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;
    use std::path::PathBuf;

    fn doc(src: &str) -> Document {
        Document::from_content(PathBuf::from("test.org"), src.to_string())
    }

    #[test]
    fn well_surrounded_heading() {
        let document = doc("* Title\n\nsome text\n\n** Sub\n\nmore\n");
        assert_eq!(HeadingBlankLines.check(&document), vec![]);
    }

    #[test]
    fn heading_at_start_no_blank_needed_before() {
        let document = doc("* Title\n\ntext\n");
        assert_eq!(HeadingBlankLines.check(&document), vec![]);
    }

    #[test]
    fn missing_blank_after_heading() {
        let document = doc("* Title\ntext here\n");
        let expected = vec![Violation::new(
            "ORG006",
            1,
            "Heading should be followed by a blank line",
        )];
        assert_eq!(HeadingBlankLines.check(&document), expected);
    }

    #[test]
    fn missing_blank_before_heading() {
        let document = doc("text\n** Sub\n");
        let expected = vec![Violation::new(
            "ORG006",
            2,
            "Heading should be preceded by a blank line",
        )];
        assert_eq!(HeadingBlankLines.check(&document), expected);
    }

    #[test]
    fn planning_line_right_after_heading_ok() {
        let document = doc("* TODO x\nSCHEDULED: <2026-12-20 Sun>\n\ntext\n");
        assert_eq!(HeadingBlankLines.check(&document), vec![]);
    }

    #[test]
    fn planning_and_drawers_right_after_heading_ok() {
        let document = doc(
            "* TODO x\nDEADLINE: <2026-12-20 Sun>\n:PROPERTIES:\n:ID: 1\n:END:\n\
             :LOGBOOK:\n- Note\n:END:\n\ntext\n",
        );
        assert_eq!(HeadingBlankLines.check(&document), vec![]);
    }

    #[test]
    fn metadata_at_end_of_file_ok() {
        let document = doc("* x\n:PROPERTIES:\n:ID: 1\n:END:\n");
        assert_eq!(HeadingBlankLines.check(&document), vec![]);
    }

    #[test]
    fn missing_blank_after_metadata() {
        let document = doc("* x\n:PROPERTIES:\n:ID: 1\n:END:\ntext\n");
        let expected = vec![Violation::new(
            "ORG006",
            1,
            "Heading should be followed by a blank line",
        )];
        assert_eq!(HeadingBlankLines.check(&document), expected);
    }

    #[test]
    fn unterminated_drawer_is_not_metadata() {
        let document = doc("* x\n:PROPERTIES:\n:ID: 1\n");
        let expected = vec![Violation::new(
            "ORG006",
            1,
            "Heading should be followed by a blank line",
        )];
        assert_eq!(HeadingBlankLines.check(&document), expected);
    }

    #[test]
    fn consecutive_headings_ok() {
        let document = doc("* A\n** B\n*** C\n");
        assert_eq!(HeadingBlankLines.check(&document), vec![]);
    }

    #[test]
    fn ignores_headings_in_src_block() {
        let document = doc("* H\n\n#+begin_src org\n* not a heading\n#+end_src\n");
        assert_eq!(HeadingBlankLines.check(&document), vec![]);
    }

    #[test]
    fn noqa_directive_above_heading_is_transparent() {
        let document = doc("* A\n\ntext\n\n# noqa-next-line: ORG001\n*** B\n\nmore\n");
        assert_eq!(HeadingBlankLines.check(&document), vec![]);
    }

    #[test]
    fn noqa_directive_between_headings_is_transparent() {
        let document = doc("* A\n# noqa-next-line: ORG001\n*** B\n");
        assert_eq!(HeadingBlankLines.check(&document), vec![]);
    }

    #[test]
    fn noqa_directive_does_not_hide_missing_blank_line() {
        let document = doc("* A\n# noqa-next-line: ORG005\ntext\n");
        let expected = vec![Violation::new(
            "ORG006",
            1,
            "Heading should be followed by a blank line",
        )];
        assert_eq!(HeadingBlankLines.check(&document), expected);
    }
}
