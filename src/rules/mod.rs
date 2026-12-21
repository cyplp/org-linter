use std::time::Duration;

use crate::{
    document::Document,
    line_kind::LineKind,
    noqa::NoqaMap,
    title_resolver::{HttpTitleResolver, OfflineTitleResolver, DEFAULT_TITLE_TIMEOUT},
    violation::Violation,
};

/// Every lint rule implements this trait (SRP + OCP).
pub trait Rule: Send + Sync {
    fn id(&self) -> &str;
    fn description(&self) -> &str;
    fn check(&self, doc: &Document) -> Vec<Violation>;

    /// The fixing capability of the rule, if it has one.
    ///
    /// Lets a single registry hold every rule: callers ask each rule whether
    /// it can fix instead of maintaining a second list of fixable rules.
    fn as_fixable(&self) -> Option<&dyn Fixable> {
        None
    }
}

/// Rules that can automatically repair violations.
///
/// The noqa map is applied by the rule itself rather than by the caller:
/// some fixes remove lines, so only the rule knows which original line a
/// change belongs to.
pub trait Fixable: Rule {
    fn fix(&self, doc: &mut Document, noqa: &NoqaMap) -> usize;
}

mod bare_url;
mod file_ends_newline;
mod first_line_heading;
mod hard_tabs;
mod has_heading;
mod heading_blank_lines;
mod heading_increment;
mod line_length;
mod multiple_blank_lines;
mod single_top_heading;
mod subtree_parent;
mod table_format;
mod trailing_spaces;

pub use bare_url::{BareUrl, TitleResolver};
pub use file_ends_newline::FileEndsNewline;
pub use first_line_heading::FirstLineHeading;
pub use hard_tabs::HardTabs;
pub use has_heading::HasHeading;
pub use heading_blank_lines::HeadingBlankLines;
pub use heading_increment::HeadingIncrement;
pub use line_length::LineLength;
pub use multiple_blank_lines::MultipleBlankLines;
pub use single_top_heading::SingleTopHeading;
pub use subtree_parent::SubtreeParent;
pub use table_format::TableFormat;
pub use trailing_spaces::TrailingSpaces;

/// Choices that change how rules behave, set from the command line and the
/// configuration file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RuleSettings {
    /// Fix bare URLs without fetching page titles (ORG013).
    pub is_offline: bool,
    /// Columns between tab stops, to replace tabs (ORG003).
    pub tab_width: usize,
    /// Consecutive blank lines allowed (ORG004).
    pub max_blank_lines: usize,
    /// Longest line allowed, in characters (ORG005).
    pub max_line_length: usize,
    /// How long to wait for a page title (ORG013).
    pub title_timeout: Duration,
}

impl Default for RuleSettings {
    /// The defaults stay those of the rules themselves.
    fn default() -> Self {
        Self {
            is_offline: false,
            tab_width: HardTabs::default().tab_width,
            max_blank_lines: MultipleBlankLines::default().max,
            max_line_length: LineLength::default().max_len,
            title_timeout: DEFAULT_TITLE_TIMEOUT,
        }
    }
}

fn title_resolver(settings: &RuleSettings) -> Box<dyn TitleResolver> {
    if settings.is_offline {
        Box::new(OfflineTitleResolver)
    } else {
        Box::new(HttpTitleResolver::new(settings.title_timeout))
    }
}

/// Build the ordered list of all rules, the single rule registry.
pub fn all_rules(settings: &RuleSettings) -> Vec<Box<dyn Rule>> {
    vec![
        Box::new(HeadingIncrement),
        Box::new(TrailingSpaces),
        Box::new(HardTabs {
            tab_width: settings.tab_width,
        }),
        Box::new(MultipleBlankLines {
            max: settings.max_blank_lines,
        }),
        Box::new(LineLength {
            max_len: settings.max_line_length,
        }),
        Box::new(HeadingBlankLines),
        Box::new(SingleTopHeading),
        Box::new(FirstLineHeading),
        Box::new(FileEndsNewline),
        Box::new(HasHeading),
        Box::new(SubtreeParent),
        Box::new(TableFormat),
        Box::new(BareUrl::new(title_resolver(settings))),
    ]
}

/// Heading level of each line, `None` for non-heading lines.
///
/// A `*` line inside a verbatim block (e.g. an Org snippet in a source
/// block) is not a heading of the document.
pub fn heading_levels(doc: &Document) -> Vec<Option<usize>> {
    doc.line_kinds()
        .into_iter()
        .map(LineKind::heading_level)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Documents mixing every fixable problem, including the cases that
    /// broke fixes before: accents, wide characters, indentation, blocks.
    const MESSY_DOCUMENTS: [&str; 5] = [
        "* H  \n\n\n\ntext\twith tab \nSee https://a.org. and =https://b.org=\n\n\n",
        "* Café\n\n- item\n  | é | ab |\n  |-+-|\n  | x | 日本 |\n\n|a|b|\n| ccc |\n",
        "* H\n\n#+BEGIN_SRC makefile\nall:\n\techo  \n\n\n#+END_SRC\n\t\nend",
        "\n\n\n",
        "* H\nSCHEDULED: <2026-12-20 Sun>  \n:LOGBOOK:\n- note\t\n:END:\n\n<https://c.org> https://d.org/x?q=1,\n",
    ];

    fn offline_fixable_rules() -> Vec<Box<dyn Rule>> {
        let settings = RuleSettings {
            is_offline: true,
            ..RuleSettings::default()
        };
        all_rules(&settings)
            .into_iter()
            .filter(|rule| rule.as_fixable().is_some())
            .collect()
    }

    fn messy_document(index: usize) -> Document {
        Document::from_content(
            PathBuf::from("test.org"),
            MESSY_DOCUMENTS[index].to_string(),
        )
    }

    /// Outcome of fixing twice with one rule: what the check still reports
    /// after the first fix, and how many fixes the second run makes.
    fn fix_twice(rule: &dyn Rule, document: &mut Document) -> (Vec<Violation>, usize) {
        let fixable = rule.as_fixable().unwrap();
        fixable.fix(document, &NoqaMap::default());
        let remaining = rule.check(document);
        let second_fix_count = fixable.fix(document, &NoqaMap::default());
        (remaining, second_fix_count)
    }

    #[test]
    fn messy_documents_exercise_every_fixable_rule() {
        let untested_ids: Vec<String> = offline_fixable_rules()
            .iter()
            .filter(|rule| {
                (0..MESSY_DOCUMENTS.len())
                    .all(|index| rule.check(&messy_document(index)).is_empty())
            })
            .map(|rule| rule.id().to_string())
            .collect();
        assert_eq!(untested_ids, Vec::<String>::new());
    }

    #[test]
    fn each_fix_is_complete_and_idempotent() {
        for rule in offline_fixable_rules() {
            for document_index in 0..MESSY_DOCUMENTS.len() {
                let mut document = messy_document(document_index);

                let outcome = fix_twice(rule.as_ref(), &mut document);

                assert_eq!(
                    outcome,
                    (vec![], 0),
                    "{} on document {document_index}",
                    rule.id()
                );
            }
        }
    }

    #[test]
    fn fixing_all_rules_in_order_leaves_no_fixable_violation() {
        let rules = offline_fixable_rules();
        for document_index in 0..MESSY_DOCUMENTS.len() {
            let mut document = messy_document(document_index);

            for rule in &rules {
                rule.as_fixable()
                    .unwrap()
                    .fix(&mut document, &NoqaMap::default());
            }
            let remaining: Vec<Violation> = rules
                .iter()
                .flat_map(|rule| rule.check(&document))
                .collect();

            assert_eq!(remaining, vec![], "document {document_index}");
        }
    }

    #[test]
    fn fixable_rules_expose_their_fix() {
        let fixable_ids: Vec<String> = all_rules(&RuleSettings::default())
            .iter()
            .filter(|rule| rule.as_fixable().is_some())
            .map(|rule| rule.id().to_string())
            .collect();
        assert_eq!(
            fixable_ids,
            vec!["ORG002", "ORG003", "ORG004", "ORG009", "ORG012", "ORG013"]
        );
    }
}
