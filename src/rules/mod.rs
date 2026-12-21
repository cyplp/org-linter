use crate::{
    document::Document,
    noqa::NoqaMap,
    title_resolver::{HttpTitleResolver, OfflineTitleResolver},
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

mod heading_increment;
mod trailing_spaces;
mod hard_tabs;
mod multiple_blank_lines;
mod line_length;
mod heading_blank_lines;
mod single_top_heading;
mod first_line_heading;
mod file_ends_newline;
mod has_heading;
mod subtree_parent;
mod table_format;
mod bare_url;

pub use heading_increment::HeadingIncrement;
pub use trailing_spaces::TrailingSpaces;
pub use hard_tabs::HardTabs;
pub use multiple_blank_lines::MultipleBlankLines;
pub use line_length::LineLength;
pub use heading_blank_lines::HeadingBlankLines;
pub use single_top_heading::SingleTopHeading;
pub use first_line_heading::FirstLineHeading;
pub use file_ends_newline::FileEndsNewline;
pub use has_heading::HasHeading;
pub use subtree_parent::SubtreeParent;
pub use table_format::TableFormat;
pub use bare_url::{BareUrl, TitleResolver};

/// Choices that change how rules behave, set from the command line.
#[derive(Debug, Default, Clone, Copy)]
pub struct RuleSettings {
    /// Fix bare URLs without fetching page titles (ORG013).
    pub is_offline: bool,
}

fn title_resolver(settings: &RuleSettings) -> Box<dyn TitleResolver> {
    if settings.is_offline {
        Box::new(OfflineTitleResolver)
    } else {
        Box::new(HttpTitleResolver::default())
    }
}

/// Build the ordered list of all rules, the single rule registry.
pub fn all_rules(settings: &RuleSettings) -> Vec<Box<dyn Rule>> {
    vec![
        Box::new(HeadingIncrement),
        Box::new(TrailingSpaces),
        Box::new(HardTabs),
        Box::new(MultipleBlankLines::default()),
        Box::new(LineLength::default()),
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
    doc.lines
        .iter()
        .zip(doc.verbatim_line_flags())
        .map(|(line, is_verbatim)| if is_verbatim { None } else { heading_level(line) })
        .collect()
}

pub fn heading_level(line: &str) -> Option<usize> {
    if line.starts_with('*') {
        let level = line.chars().take_while(|&ch| ch == '*').count();
        let rest = &line[level..];
        if rest.is_empty() || rest.starts_with(' ') {
            return Some(level);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixable_rules_expose_their_fix() {
        let fixable_ids: Vec<String> = all_rules(&RuleSettings::default())
            .iter()
            .filter(|rule| rule.as_fixable().is_some())
            .map(|rule| rule.id().to_string())
            .collect();
        assert_eq!(fixable_ids, vec!["ORG002", "ORG003", "ORG004", "ORG009", "ORG012", "ORG013"]);
    }
}
