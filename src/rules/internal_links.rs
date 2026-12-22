use std::collections::HashSet;

use super::Rule;
use crate::{
    document::Document,
    heading::{heading_title, TodoKeywords},
    inline_markup::link_paths,
    line_kind::{property_drawers, property_key, property_value_start, LineKind},
    violation::Violation,
};

/// ORG021 – Links to a heading of the file must lead to one.
///
/// Renaming a heading breaks the links to it, without a warning. Only
/// `[[#custom-id]]` and `[[*Title]]` are checked: a `[[text]]` link may also
/// lead to a target, a named element or any text.
pub struct InternalLinks;

/// What the links of a file may lead to, in lowercase: Org ignores case.
struct LinkTargets {
    custom_ids: HashSet<String>,
    titles: HashSet<String>,
}

impl LinkTargets {
    fn new(doc: &Document, kinds: &[LineKind]) -> Self {
        let keywords = TodoKeywords::of_lines(&doc.lines, kinds);

        let custom_ids = property_drawers(kinds)
            .into_iter()
            .flatten()
            .filter_map(|line_idx| {
                let line = &doc.lines[line_idx];
                let value_start = property_value_start(line, kinds[line_idx])?;
                property_key(line)?
                    .eq_ignore_ascii_case("CUSTOM_ID")
                    .then(|| line[value_start..].trim().to_lowercase())
            })
            .collect();
        let titles = doc
            .lines
            .iter()
            .zip(kinds)
            .filter(|(_, kind)| kind.heading_level().is_some())
            .flat_map(|(line, _)| possible_titles(&heading_title(line, &keywords)))
            .collect();

        Self { custom_ids, titles }
    }

    /// Whether the link leads somewhere, or is not one that can be checked.
    fn has_target_of(&self, path: &str) -> bool {
        if let Some(custom_id) = path.strip_prefix('#') {
            self.custom_ids.contains(&custom_id.to_lowercase())
        } else if let Some(title) = path.strip_prefix('*') {
            self.titles.contains(&normalized_title(title))
        } else {
            true
        }
    }
}

fn normalized_title(title: &str) -> String {
    title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The title, and what it is if its first word is a TODO keyword set in the
/// configuration of Emacs, as `NEXT` often is.
fn possible_titles(title: &str) -> Vec<String> {
    let mut titles = vec![normalized_title(title)];
    if let Some((first_word, rest)) = title.split_once(' ') {
        let can_be_keyword = first_word.chars().count() > 1
            && first_word
                .chars()
                .all(|ch| ch.is_uppercase() || matches!(ch, '-' | '_'));
        if can_be_keyword {
            titles.push(normalized_title(rest));
        }
    }
    titles
}

/// Whether the file includes others, which may hold the targets once exported.
fn has_inclusion(doc: &Document, kinds: &[LineKind]) -> bool {
    const INCLUDE_KEYWORD: &str = "#+INCLUDE:";
    doc.lines.iter().zip(kinds).any(|(line, kind)| {
        *kind == LineKind::Directive
            && line
                .trim_start()
                .get(..INCLUDE_KEYWORD.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(INCLUDE_KEYWORD))
    })
}

/// Lines where Org reads links.
fn has_org_links(kind: LineKind) -> bool {
    matches!(
        kind,
        LineKind::Text | LineKind::TableRow | LineKind::Heading { .. }
    )
}

impl Rule for InternalLinks {
    fn id(&self) -> &str {
        "ORG021"
    }
    fn description(&self) -> &str {
        "Links to a heading or a CUSTOM_ID of the file must lead to one"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let kinds = doc.line_kinds();
        if has_inclusion(doc, &kinds) {
            return vec![];
        }

        let targets = LinkTargets::new(doc, &kinds);
        doc.lines
            .iter()
            .enumerate()
            .filter(|&(line_idx, _)| has_org_links(kinds[line_idx]))
            .flat_map(|(line_idx, line)| {
                link_paths(line)
                    .into_iter()
                    .filter(|path| !targets.has_target_of(path))
                    .map(|path| {
                        let target = if path.starts_with('#') {
                            "CUSTOM_ID"
                        } else {
                            "heading"
                        };
                        let message = format!("Link to a missing {target}: {path}");
                        Violation::new(self.id(), line_idx + 1, message)
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn violations(src: &str) -> Vec<Violation> {
        InternalLinks.check(&Document::from_content(src))
    }

    #[test]
    fn links_with_a_target_are_accepted() {
        let content = concat!(
            "* TODO [#A] My  title [1/2] :tag:\n",
            ":PROPERTIES:\n",
            ":CUSTOM_ID: Setup\n",
            ":END:\n",
            "[[#setup]] [[*my title][x]] [[* My title]]\n",
            "* NEXT Other [a]\n",
            "[[*Other \\[a\\]]] [[*NEXT Other \\[a\\]]]\n",
        );
        assert_eq!(violations(content), vec![]);
    }

    #[test]
    fn links_without_target_are_reported() {
        let content = concat!(
            "* My title\n",
            "text\n",
            ":PROPERTIES:\n",
            ":CUSTOM_ID: ignored\n",
            ":END:\n",
            "See [[#ignored]] and [[*Title][it]].\n",
            "| [[*My title long]] |\n",
        );

        let expected = vec![
            Violation::new("ORG021", 6, "Link to a missing CUSTOM_ID: #ignored"),
            Violation::new("ORG021", 6, "Link to a missing heading: *Title"),
            Violation::new("ORG021", 7, "Link to a missing heading: *My title long"),
        ];
        assert_eq!(violations(content), expected);
    }

    #[test]
    fn other_links_and_code_are_not_checked() {
        let content = concat!(
            "[[text]] [[https://a.org/#b]] [[file:a.org::*B]] =[[#a]]= ~[[*A]]~\n",
            "# [[#a]]\n",
            "#+BEGIN_SRC org\n[[#a]]\n#+END_SRC\n",
        );
        assert_eq!(violations(content), vec![]);
    }

    #[test]
    fn targets_may_be_in_an_included_file() {
        assert_eq!(violations("#+include: \"a.org\"\n[[#a]]\n"), vec![]);
    }
}
