use std::collections::HashSet;

use super::{FixStage, Fixable, Rule};
use crate::{
    document::Document,
    noqa::{find_directives, Directive, NoqaMap},
    violation::Violation,
};

pub const NOQA_USAGE_ID: &str = "ORG014";

/// ORG014 – Every rule a `# noqa` names must exist, and have a violation
/// there to silence.
///
/// Every other rule is audited, even those that are not run: whether a
/// directive is useful does not depend on `--select` or `--ignore`.
pub struct NoqaUsage {
    audited_rules: Vec<Box<dyn Rule>>,
}

/// What is wrong with a rule ID in a directive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IdProblem {
    Unknown,
    Unused,
}

/// Violations of the audited rules, silenced or not.
struct Audit {
    known_ids: HashSet<String>,
    /// Rules that may find more when they know more files.
    undecided_ids: HashSet<String>,
    violations: Vec<Violation>,
}

impl Audit {
    fn id_problem(&self, directive: &Directive, rule_id: &str) -> Option<IdProblem> {
        // Whether ORG014 silences itself cannot be told from the others.
        if rule_id == NOQA_USAGE_ID {
            return None;
        }

        if !self.known_ids.contains(rule_id) {
            return Some(IdProblem::Unknown);
        }

        let is_used = self.undecided_ids.contains(rule_id)
            || self
                .violations
                .iter()
                .any(|violation| violation.rule == rule_id && directive.covers(violation.line));
        (!is_used).then_some(IdProblem::Unused)
    }
}

impl NoqaUsage {
    pub fn new(audited_rules: Vec<Box<dyn Rule>>) -> Self {
        Self { audited_rules }
    }

    fn audit(&self, doc: &Document) -> Audit {
        Audit {
            known_ids: self
                .audited_rules
                .iter()
                .map(|rule| rule.id().to_string())
                .collect(),
            undecided_ids: self
                .audited_rules
                .iter()
                .filter(|rule| rule.depends_on_other_files())
                .map(|rule| rule.id().to_string())
                .collect(),
            violations: self
                .audited_rules
                .iter()
                .flat_map(|rule| rule.check(doc))
                .collect(),
        }
    }
}

/// Directives of the text. Those of a block may belong to its code, where
/// `# noqa: E501` is meant for a Python linter.
fn auditable_directives(doc: &Document) -> Vec<Directive> {
    let line_kinds = doc.line_kinds();
    find_directives(&doc.lines, &line_kinds)
        .into_iter()
        .filter(|directive| !line_kinds[directive.line_idx].is_verbatim())
        .collect()
}

impl Rule for NoqaUsage {
    fn id(&self) -> &str {
        NOQA_USAGE_ID
    }
    fn description(&self) -> &str {
        "`# noqa` comments must name known rules, and silence a violation of each"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let directives = auditable_directives(doc);
        // Most files have none: running every rule again would be a waste.
        if directives.is_empty() {
            return vec![];
        }

        let audit = self.audit(doc);
        directives
            .iter()
            .flat_map(|directive| {
                directive
                    .rule_ids
                    .iter()
                    .filter_map(|rule_id| {
                        let message = match audit.id_problem(directive, rule_id)? {
                            IdProblem::Unknown => format!("Unknown rule in noqa: {rule_id}"),
                            IdProblem::Unused => format!("Unused noqa: no {rule_id} to silence"),
                        };
                        Some(Violation::new(self.id(), directive.line_idx + 1, message))
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    fn as_fixable(&self) -> Option<&dyn Fixable> {
        Some(self)
    }
}

impl Fixable for NoqaUsage {
    fn stage(&self) -> FixStage {
        FixStage::Directives
    }

    /// Remove the unused IDs. An unknown one is left to the user: it is most
    /// likely a typo, or a comment, and only they know what they meant.
    fn fix(&self, doc: &mut Document, noqa: &NoqaMap) -> usize {
        let directives = auditable_directives(doc);
        if directives.is_empty() {
            return 0;
        }

        let audit = self.audit(doc);
        let mut count = 0;

        // From the bottom, so that the indices still to process stay valid.
        for directive in directives.iter().rev() {
            if noqa.is_disabled(self.id(), Some(directive.line_idx + 1)) {
                continue;
            }

            let kept_ids: Vec<&str> = directive
                .rule_ids
                .iter()
                .filter(|rule_id| audit.id_problem(directive, rule_id) != Some(IdProblem::Unused))
                .map(String::as_str)
                .collect();
            if kept_ids.len() == directive.rule_ids.len() {
                continue;
            }

            count += 1;
            match directive.line_with_ids(&doc.lines[directive.line_idx], &kept_ids) {
                Some(line) => doc.lines[directive.line_idx] = line,
                None => {
                    doc.lines.remove(directive.line_idx);
                }
            }
        }

        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{
        DuplicateIdentifiers, HardTabs, HasHeading, TrailingSpaces, UnknownIdentifiers,
    };
    use std::sync::Arc;

    fn rule() -> NoqaUsage {
        NoqaUsage::new(vec![
            Box::new(TrailingSpaces),
            Box::new(HardTabs::default()),
            Box::new(HasHeading),
        ])
    }

    fn fixed(content: &str) -> (usize, String) {
        let mut document = Document::from_content(content);
        let noqa = NoqaMap::from_lines(&document.lines);
        let count = rule().fix(&mut document, &noqa);
        (count, document.content())
    }

    #[test]
    fn useful_directives_are_accepted() {
        let contents = [
            "# noqa: ORG010\ntext\n",
            "* H\n# noqa-next-line: ORG002, ORG003\na\tb \n",
            "* H\na\tb # noqa: ORG003\n",
            "* H\n# noqa-next-line: ORG003\n| a |\n|\tb |\n",
        ];

        let violations = contents.map(|content| rule().check(&Document::from_content(content)));

        assert_eq!(violations, [(); 4].map(|_| vec![]));
    }

    #[test]
    fn unknown_and_unused_ids_are_reported() {
        let content = concat!(
            "* H\n",
            "# noqa-next-line: ORG03, ORG002\n",
            "a\tb\n",
            "text # noqa: ORG003\n",
            "# noqa: ORG010\n",
        );

        let expected = vec![
            Violation::new("ORG014", 2, "Unknown rule in noqa: ORG03"),
            Violation::new("ORG014", 2, "Unused noqa: no ORG002 to silence"),
            Violation::new("ORG014", 4, "Unused noqa: no ORG003 to silence"),
            Violation::new("ORG014", 5, "Unused noqa: no ORG010 to silence"),
        ];
        assert_eq!(rule().check(&Document::from_content(content)), expected);
    }

    #[test]
    fn code_is_not_audited() {
        let content = concat!(
            "* H\n",
            "Write =# noqa: ORG05= or ~# noqa-next-line: ORG002~.\n",
            "#+BEGIN_SRC python\n",
            "import os  # noqa: F401\n",
            "#+END_SRC\n",
        );

        assert_eq!(rule().check(&Document::from_content(content)), vec![]);
        assert_eq!(fixed(content), (0, content.to_string()));
    }

    #[test]
    fn fix_removes_unused_ids_only() {
        let content = concat!(
            "* H\n",
            "# noqa-next-line: ORG002, ORG003, ORG03\n",
            "a\tb\n",
            "# noqa-next-line: ORG002\n",
            "text # noqa: ORG003\n",
        );

        let expected = "* H\n# noqa-next-line: ORG003, ORG03\na\tb\ntext\n";
        assert_eq!(fixed(content), (3, expected.to_string()));
    }

    #[test]
    fn directives_that_other_files_may_explain_are_kept() {
        let content = "* H\n# noqa-next-line: ORG020\n* I\n:PROPERTIES:\n:ID: 1\n:END:\n";
        let rule = NoqaUsage::new(vec![Box::new(DuplicateIdentifiers::new(Arc::new(
            UnknownIdentifiers,
        )))]);

        assert_eq!(rule.check(&Document::from_content(content)), vec![]);
    }

    #[test]
    fn fix_leaves_a_heading_without_title() {
        assert_eq!(
            fixed("* H\n** # noqa: ORG003\n"),
            (1, "* H\n** \n".to_string())
        );
    }

    #[test]
    fn fix_keeps_directives_that_silence_the_rule_itself() {
        let content = "* H\n# noqa: ORG002, ORG014\ntext\n";

        assert_eq!(fixed(content), (0, content.to_string()));
    }
}
