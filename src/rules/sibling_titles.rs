use std::collections::HashMap;

use super::Rule;
use crate::{
    document::Document,
    heading::{has_title, heading_title, TodoKeywords},
    violation::Violation,
};

/// ORG027 – Headings under the same parent must have different titles.
///
/// Two such headings are easily confused in a menu or a table of contents, and
/// a `[[*Title]]` link only leads to the first one. The same title under
/// another parent is fine: `Notes` is common below each project.
pub struct SiblingTitles;

/// Headings read so far under one parent.
struct Siblings {
    /// Zero for the headings without parent.
    parent_level: usize,
    /// By title in lowercase: Org ignores case when it follows a link.
    first_line_nos: HashMap<String, usize>,
}

impl Siblings {
    fn below(parent_level: usize) -> Self {
        Self {
            parent_level,
            first_line_nos: HashMap::new(),
        }
    }
}

impl Rule for SiblingTitles {
    fn id(&self) -> &str {
        "ORG027"
    }
    fn description(&self) -> &str {
        "Headings under the same parent must have different titles"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let kinds = doc.line_kinds();
        let keywords = TodoKeywords::of_lines(&doc.lines, &kinds);
        let mut violations = Vec::new();
        // For each heading around the current line, outermost first.
        let mut open_siblings = vec![Siblings::below(0)];

        for (line_idx, line) in doc.lines.iter().enumerate() {
            let Some(level) = kinds[line_idx].heading_level() else {
                continue;
            };

            open_siblings.retain(|siblings| siblings.parent_level < level);

            let siblings = open_siblings.last_mut();
            // ORG026 reports the headings without title.
            if let Some(siblings) = siblings.filter(|_| has_title(line, &keywords)) {
                let title = heading_title(line, &keywords);
                let line_no = line_idx + 1;
                let first_line_no = *siblings
                    .first_line_nos
                    .entry(title.to_lowercase())
                    .or_insert(line_no);
                if first_line_no != line_no {
                    let message = format!(
                        "Same title as the sibling heading on line {first_line_no}: {title}"
                    );
                    violations.push(Violation::new(self.id(), line_no, message));
                }
            }

            open_siblings.push(Siblings::below(level));
        }

        violations
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn violations(content: &str) -> Vec<Violation> {
        SiblingTitles.check(&Document::from_content(content))
    }

    #[test]
    fn siblings_with_the_same_title_are_reported() {
        let content = concat!(
            "* Project\n",
            "** Notes\n",
            "*** Details\n",
            "** TODO [#A] notes [1/2] :work:\n",
            "** Other\n",
            "** Notes\n",
            "* Project\n",
        );

        let expected = vec![
            Violation::new(
                "ORG027",
                4,
                "Same title as the sibling heading on line 2: notes",
            ),
            Violation::new(
                "ORG027",
                6,
                "Same title as the sibling heading on line 2: Notes",
            ),
            Violation::new(
                "ORG027",
                7,
                "Same title as the sibling heading on line 1: Project",
            ),
        ];
        assert_eq!(violations(content), expected);
    }

    #[test]
    fn siblings_may_have_different_levels() {
        let expected = Violation::new(
            "ORG027",
            3,
            "Same title as the sibling heading on line 2: Deep",
        );
        assert_eq!(violations("* A\n*** Deep\n** Deep\n"), vec![expected]);
    }

    #[test]
    fn todo_keywords_of_the_file_are_used() {
        let expected = Violation::new(
            "ORG027",
            3,
            "Same title as the sibling heading on line 2: Report",
        );
        assert_eq!(
            violations("#+TODO: NEXT | FAIT\n* NEXT Report\n* FAIT Report\n"),
            vec![expected]
        );
    }

    #[test]
    fn same_title_elsewhere_is_accepted() {
        let contents = [
            // Two parents.
            "* A\n** Notes\n* B\n** Notes\n",
            // A parent and its child.
            "* Notes\n** Notes\n*** Notes\n",
            // The level skipped does not make them siblings.
            "* A\n*** Notes\n** B\n*** Notes\n",
            // In a block.
            "* A\n#+BEGIN_SRC org\n* A\n#+END_SRC\n",
        ];
        assert_eq!(contents.map(violations), [(); 4].map(|_| vec![]));
    }

    #[test]
    fn headings_without_title_are_ignored() {
        assert_eq!(
            violations("* TODO\n* DONE\n* COMMENT\n* COMMENT\n* [1/3]\n* [2/3]\n"),
            vec![]
        );
    }
}
