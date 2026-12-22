use std::sync::Arc;

use crate::{document::Document, line_kind::LineKind, noqa::NoqaMap, violation::Violation};

/// Every lint rule implements this trait (SRP + OCP).
pub trait Rule: Send + Sync {
    fn id(&self) -> &str;
    fn description(&self) -> &str;
    fn check(&self, doc: &Document) -> Vec<Violation>;

    /// Whether the rule runs without being asked for.
    ///
    /// Matters of taste are opt-in: an update must not break the CI of a
    /// project over a style it did not choose.
    fn is_enabled_by_default(&self) -> bool {
        true
    }

    /// Whether the violations depend on which other files are read.
    ///
    /// Finding none then proves nothing: a `# noqa` may be there for a run on
    /// more files.
    fn depends_on_other_files(&self) -> bool {
        false
    }

    /// The fixing capability of the rule, if it has one.
    ///
    /// Lets a single registry hold every rule: callers ask each rule whether
    /// it can fix instead of maintaining a second list of fixable rules.
    fn as_fixable(&self) -> Option<&dyn Fixable> {
        None
    }
}

/// Stage of the fix pipeline where a fix runs, in the order of the
/// variants.
///
/// A fix may undo what an earlier one did: a link replacing a URL widens
/// the table cell that holds it. Fixes that change the text therefore run
/// first, and those that lay it out see the final text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FixStage {
    /// Converts the syntax of another format. What becomes code is then safe
    /// from the fixes of text.
    Syntax,
    /// Replaces text, such as a URL by a link or a tab by spaces.
    Content,
    /// Removes blanks, such as trailing spaces or extra blank lines.
    Whitespace,
    /// Lays out what is left, such as table columns or the final newline.
    Layout,
    /// Removes the `# noqa` comments that the other fixes made useless.
    Directives,
}

/// Rules that can automatically repair violations.
///
/// The noqa map is applied by the rule itself rather than by the caller:
/// some fixes remove lines, so only the rule knows which original line a
/// change belongs to.
pub trait Fixable: Rule {
    fn stage(&self) -> FixStage;
    fn fix(&self, doc: &mut Document, noqa: &NoqaMap) -> usize;
}

/// Most passes of the fix pipeline. In stage order, one pass fixes
/// everything and the next one finds nothing left: the limit only stops
/// fixes that would keep undoing each other. ESLint stops at 10 as well.
const MAX_FIX_PASSES: usize = 10;

/// Fixes of `rules`, in the order the pipeline applies them.
fn fixables_in_stage_order(rules: &[Box<dyn Rule>]) -> Vec<&dyn Fixable> {
    let mut fixables: Vec<&dyn Fixable> =
        rules.iter().filter_map(|rule| rule.as_fixable()).collect();
    // Stable: the fixes of a stage keep the order of the registry.
    fixables.sort_by_key(|fixable| fixable.stage());
    fixables
}

/// Apply the fixes of `rules` stage by stage, and again while a pass still
/// changes something. Returns the number of fixes applied.
///
/// ```
/// use org_linter::document::Document;
/// use org_linter::rules::{all_rules, fix_all, RulePorts, RuleSettings};
///
/// let rules = all_rules(&RuleSettings::default(), RulePorts::default());
/// let content = "* H\n\n|a|b|  \n";
/// let mut document = Document::from_content(content);
///
/// // The trailing spaces first, then the table.
/// let fix_count = fix_all(&rules, &mut document);
/// assert_eq!((fix_count, document.content()), (2, "* H\n\n| a | b |\n".to_string()));
/// ```
pub fn fix_all(rules: &[Box<dyn Rule>], doc: &mut Document) -> usize {
    let fixables = fixables_in_stage_order(rules);
    let mut total = 0;

    for _ in 0..MAX_FIX_PASSES {
        let pass_count = fix_once(&fixables, doc);
        if pass_count == 0 {
            break;
        }
        total += pass_count;
    }

    total
}

fn fix_once(fixables: &[&dyn Fixable], doc: &mut Document) -> usize {
    let mut count = 0;

    for fixable in fixables {
        // A previous fix may have removed lines: the noqa line numbers
        // must be computed again on the current state of the document.
        let noqa = NoqaMap::from_lines(&doc.lines);
        count += fixable.fix(doc, &noqa);
    }

    count
}

mod bare_url;
mod duplicate_identifiers;
mod empty_headings;
mod file_ends_newline;
mod file_links;
mod first_line_heading;
mod footnotes;
mod hard_tabs;
mod has_heading;
mod heading_blank_lines;
mod heading_increment;
mod heading_punctuation;
mod identifier_links;
mod internal_links;
mod keyword_case;
mod line_length;
mod list_bullets;
mod markdown_syntax;
mod multiple_blank_lines;
mod noqa_usage;
mod planning_position;
mod property_drawer_position;
mod sibling_titles;
mod single_top_heading;
mod source_block_language;
mod statistics_cookies;
mod subtree_parent;
mod table_format;
mod timestamp_validity;
mod trailing_spaces;
mod unclosed_structure;

pub use bare_url::{fixable_bare_urls, BareUrl, OfflineTitleResolver, TitleResolver, BARE_URL_ID};
pub use duplicate_identifiers::{DuplicateIdentifiers, DUPLICATE_IDENTIFIERS_ID};
pub use empty_headings::EmptyHeadings;
pub use file_ends_newline::FileEndsNewline;
pub use file_links::{FileLinks, FileLocator, UnknownFiles};
pub use first_line_heading::FirstLineHeading;
pub use footnotes::Footnotes;
pub use hard_tabs::HardTabs;
pub use has_heading::HasHeading;
pub use heading_blank_lines::HeadingBlankLines;
pub use heading_increment::HeadingIncrement;
pub use heading_punctuation::HeadingPunctuation;
pub use identifier_links::{
    IdentifierIndex, IdentifierLinks, IdentifierLocation, UnknownIdentifiers, IDENTIFIER_LINKS_ID,
};
pub use internal_links::InternalLinks;
pub use keyword_case::{KeywordCase, KeywordCaseRule};
pub use line_length::LineLength;
pub use list_bullets::ListBullets;
pub use markdown_syntax::MarkdownSyntax;
pub use multiple_blank_lines::MultipleBlankLines;
pub use noqa_usage::{NoqaUsage, NOQA_USAGE_ID};
pub use planning_position::PlanningPosition;
pub use property_drawer_position::PropertyDrawerPosition;
pub use sibling_titles::SiblingTitles;
pub use single_top_heading::SingleTopHeading;
pub use source_block_language::SourceBlockLanguage;
pub use statistics_cookies::StatisticsCookies;
pub use subtree_parent::SubtreeParent;
pub use table_format::TableFormat;
pub use timestamp_validity::TimestampValidity;
pub use trailing_spaces::TrailingSpaces;
pub use unclosed_structure::UnclosedStructure;

/// Choices that change how rules behave, set from the command line and the
/// configuration file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RuleSettings {
    /// Columns between tab stops, to replace tabs (ORG003).
    pub tab_width: usize,
    /// Consecutive blank lines allowed (ORG004).
    pub max_blank_lines: usize,
    /// Longest line allowed, in characters (ORG005).
    pub max_line_length: usize,
    /// Measure links by their description in tables (ORG012).
    pub has_descriptive_links: bool,
    /// Case of the keywords (ORG028).
    pub keyword_case: KeywordCase,
}

impl Default for RuleSettings {
    /// The defaults stay those of the rules themselves.
    fn default() -> Self {
        Self {
            tab_width: HardTabs::default().tab_width,
            max_blank_lines: MultipleBlankLines::default().max,
            max_line_length: LineLength::default().max_len,
            has_descriptive_links: TableFormat::default().has_descriptive_links,
            keyword_case: KeywordCaseRule::default().case,
        }
    }
}

/// What rules need from outside the document: whether it comes from the network
/// or the disk is the choice of the caller. By default, from neither.
#[derive(Clone)]
pub struct RulePorts {
    /// Titles of the pages that ORG013 links.
    pub title_resolver: Arc<dyn TitleResolver>,
    /// Files that the links checked by ORG022 lead to.
    pub file_locator: Arc<dyn FileLocator>,
    /// IDs of the other files (ORG020 and ORG031).
    pub identifier_index: Arc<dyn IdentifierIndex>,
}

impl Default for RulePorts {
    fn default() -> Self {
        Self {
            title_resolver: Arc::new(OfflineTitleResolver),
            file_locator: Arc::new(UnknownFiles),
            identifier_index: Arc::new(UnknownIdentifiers),
        }
    }
}

/// Build the ordered list of all rules, the single rule registry. Those that
/// are not enabled by default are in it: whether to run them is the choice of the
/// caller.
pub fn all_rules(settings: &RuleSettings, ports: RulePorts) -> Vec<Box<dyn Rule>> {
    let mut rules = text_rules(settings, ports.clone());
    rules.push(Box::new(NoqaUsage::new(text_rules(settings, ports))));
    rules
}

/// The rules about the text itself, whose violations `# noqa` may silence.
fn text_rules(settings: &RuleSettings, ports: RulePorts) -> Vec<Box<dyn Rule>> {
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
        Box::new(TableFormat {
            has_descriptive_links: settings.has_descriptive_links,
        }),
        Box::new(BareUrl::new(ports.title_resolver)),
        Box::new(UnclosedStructure),
        Box::new(PlanningPosition),
        Box::new(PropertyDrawerPosition),
        Box::new(TimestampValidity),
        Box::new(MarkdownSyntax),
        Box::new(DuplicateIdentifiers::new(Arc::clone(
            &ports.identifier_index,
        ))),
        Box::new(InternalLinks),
        Box::new(FileLinks::new(ports.file_locator)),
        Box::new(Footnotes),
        Box::new(StatisticsCookies),
        Box::new(SourceBlockLanguage),
        Box::new(EmptyHeadings),
        Box::new(SiblingTitles),
        Box::new(KeywordCaseRule {
            case: settings.keyword_case,
        }),
        Box::new(ListBullets),
        Box::new(HeadingPunctuation),
        Box::new(IdentifierLinks::new(ports.identifier_index)),
    ]
}

/// Heading level of each line, `None` for non-heading lines.
///
/// A `*` line inside a verbatim block (e.g. an Org snippet in a source
/// block) is not a heading of the document.
///
/// ```
/// # use org_linter::document::Document;
/// use org_linter::rules::heading_levels;
///
/// let content = "* One\nText\n** Two\n";
/// let document = Document::from_content(content);
///
/// assert_eq!(heading_levels(&document), [Some(1), None, Some(2)]);
/// ```
pub fn heading_levels(doc: &Document) -> Vec<Option<usize>> {
    doc.line_kinds()
        .into_iter()
        .map(LineKind::heading_level)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Documents mixing every fixable problem, including the cases that
    /// broke fixes before: accents, wide characters, indentation, blocks.
    const MESSY_DOCUMENTS: [&str; 11] = [
        "* H  \n\n\n\ntext\twith tab \nSee https://a.org. and =https://b.org=\n\n\n",
        "* Café\n\n- item\n  | é | ab |\n  |-+-|\n  | x | 日本 |\n\n|a|b|\n| ccc |\n",
        "* H\n\n#+BEGIN_SRC makefile\nall:\n\techo  \n\n\n#+END_SRC\n\t\nend",
        "\n\n\n",
        "* H\nSCHEDULED: <2026-12-20 Mon>  \n:LOGBOOK:\n- note\t\n:END:\n\n<https://c.org> https://d.org/x?q=1,\n",
        // An aligned table that the link replacing its URL widens.
        "* H\n\n| a | https://x.org |\n| b | c             |\n",
        // Useless directives, one of them between two blank lines.
        "* H\n\n# noqa-next-line: ORG005\n\ntext # noqa: ORG002, ORG003\n",
        "* Shopping [0/2]\n\n- [X] bread\n- [ ] milk\n",
        "* H\n\n- a\n+ b\n  1. c\n  2) d\n",
        // Headings without title.
        "* H\n** \t\n:PROPERTIES:\n:ID: 1\n:END:\n** # noqa: ORG003\n",
        // Pasted from Markdown.
        "* H\n\nSee [a](https://a.org).\n\n```make\nall:\n\techo  \n```\n",
    ];

    /// Documents that every rule accepts, as Emacs leaves them: aligned
    /// tables, code with tabs and trailing spaces. Fixes must not touch them.
    const CLEAN_DOCUMENTS: [&str; 3] = [
        concat!(
            "#+title: Clean\n",
            "\n",
            "* Heading\n",
            "\n",
            "Text with a [[https://example.com][link]] and <https://angle.org>.\n",
            "\n",
            "- item\n",
            "  | Name | Qty |\n",
            "  |------+-----|\n",
            "  | a    |   1 |\n",
            "\n",
            "#+begin_src makefile\n",
            "all:\n",
            "\techo done  \n",
            "#+end_src\n",
        ),
        concat!(
            "* Tables\n",
            "\n",
            "|  a |\n",
            "|----|\n",
            "| 12 |\n",
            "|  3 |\n",
            "\n",
            "|  <c>   | <r> | <l> |\n",
            "| abcdef |   x | 12  |\n",
            "|   y    |  yy | 3   |\n",
            "\n",
            "| a |   |\n",
            "| b |   |\n",
        ),
        concat!(
            ":PROPERTIES:\n",
            ":ID:       6f1c2a4e-0000-4000-8000-000000000000\n",
            ":END:\n",
            "#+title: Zettel\n",
            "\n",
            "* Note\n",
            "\n",
            "Some note.\n",
        ),
    ];

    fn offline_rules() -> Vec<Box<dyn Rule>> {
        all_rules(&RuleSettings::default(), RulePorts::default())
    }

    #[test]
    fn clean_documents_have_no_violation() {
        let violations: Vec<Violation> = offline_rules()
            .iter()
            .flat_map(|rule| {
                CLEAN_DOCUMENTS
                    .iter()
                    .flat_map(|content| rule.check(&Document::from_content(content)))
            })
            .collect();
        assert_eq!(violations, vec![]);
    }

    #[test]
    fn fixes_leave_clean_documents_untouched() {
        for rule in offline_fixable_rules() {
            for (document_index, content) in CLEAN_DOCUMENTS.iter().enumerate() {
                let mut document = Document::from_content(content);

                let fix_count = rule
                    .as_fixable()
                    .unwrap()
                    .fix(&mut document, &NoqaMap::default());

                assert_eq!(
                    (fix_count, document.content()),
                    (0, content.to_string()),
                    "{} on clean document {document_index}",
                    rule.id()
                );
            }
        }
    }

    fn offline_fixable_rules() -> Vec<Box<dyn Rule>> {
        offline_rules()
            .into_iter()
            .filter(|rule| rule.as_fixable().is_some())
            .collect()
    }

    fn messy_document(index: usize) -> Document {
        Document::from_content(MESSY_DOCUMENTS[index])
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
    fn fix_order_puts_content_before_layout() {
        let rules = offline_rules();
        let fix_order: Vec<&str> = fixables_in_stage_order(&rules)
            .iter()
            .map(|fixable| fixable.id())
            .collect();
        assert_eq!(
            fix_order,
            vec![
                "ORG019", "ORG003", "ORG013", "ORG018", "ORG024", "ORG028", "ORG029", "ORG002",
                "ORG004", "ORG009", "ORG012", "ORG014"
            ]
        );
    }

    #[test]
    fn fixing_all_rules_once_leaves_nothing_to_fix() {
        let rules = offline_fixable_rules();
        for document_index in 0..MESSY_DOCUMENTS.len() {
            let mut document = messy_document(document_index);

            fix_all(&rules, &mut document);
            let remaining: Vec<Violation> = rules
                .iter()
                .flat_map(|rule| rule.check(&document))
                .collect();
            let second_fix_count = fix_all(&rules, &mut document);

            assert_eq!(
                (remaining, second_fix_count),
                (vec![], 0),
                "document {document_index}"
            );
        }
    }

    #[test]
    fn rules_that_compare_files_say_so() {
        let rule_ids: Vec<String> = offline_rules()
            .iter()
            .filter(|rule| rule.depends_on_other_files())
            .map(|rule| rule.id().to_string())
            .collect();
        assert_eq!(rule_ids, ["ORG020", "ORG031"]);
    }

    #[test]
    fn fixable_rules_expose_their_fix() {
        let fixable_ids: Vec<String> = offline_rules()
            .iter()
            .filter(|rule| rule.as_fixable().is_some())
            .map(|rule| rule.id().to_string())
            .collect();
        assert_eq!(
            fixable_ids,
            vec![
                "ORG002", "ORG003", "ORG004", "ORG009", "ORG012", "ORG013", "ORG018", "ORG019",
                "ORG024", "ORG028", "ORG029", "ORG014"
            ]
        );
    }
}
