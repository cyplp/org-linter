//! Linter for Org files, behind the `org-linter` command.
//!
//! To check a document, run the rules on it:
//!
//! ```
//! use org_linter::document::Document;
//! use org_linter::rules::{all_rules, RulePorts, RuleSettings};
//! use org_linter::violation::Violation;
//!
//! let content = "* Heading\n\nTrailing space \n";
//! let document = Document::from_content(content);
//!
//! let rules = all_rules(&RuleSettings::default(), RulePorts::default());
//! let violations: Vec<Violation> = rules.iter().flat_map(|rule| rule.check(&document)).collect();
//!
//! assert_eq!(violations, [Violation::new("ORG002", 3, "Trailing whitespace")]);
//! ```
//!
//! Rules report every violation, even those that a `# noqa` comment silences.
//! [`linter::check_file`] takes these comments into account, and only runs the
//! rules that are enabled.

pub mod config;
pub mod document;
pub mod exclusion;
pub mod file_locator;
pub mod file_writer;
pub mod heading;
pub mod identifiers;
pub mod inline_markup;
pub mod line_kind;
pub mod linter;
pub mod markdown;
pub mod noqa;
pub mod note_index;
pub mod output;
pub mod plain_list;
pub mod rules;
pub mod statistics;
pub mod timestamp;
pub mod title_resolver;
pub mod unified_diff;
pub mod violation;
pub mod walker;
