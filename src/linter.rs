use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::{
    document::Document,
    file_locator::DiskFileLocator,
    file_writer::replace_content,
    line_kind::element_starts,
    noqa::{is_next_line_directive, NoqaMap, FILE_DIRECTIVE, NEXT_LINE_DIRECTIVE},
    note_index::NoteIndex,
    plain_list::{indent_width, item_content_indent, previous_items},
    rules::{
        all_rules, fix_all, fixable_bare_urls, OfflineTitleResolver, Rule, RulePorts, RuleSettings,
        TitleResolver, BARE_URL_ID, NOQA_USAGE_ID,
    },
    unified_diff::unified_diff,
    violation::Violation,
};

/// Which rules run on a file, and how they behave.
#[derive(Clone)]
pub struct LintOptions {
    /// Rule IDs to run, and no other; empty means the rules enabled by default
    /// and those of `enabled`.
    pub selected: Vec<String>,
    /// Rule IDs to run besides those enabled by default.
    pub enabled: Vec<String>,
    /// Rule IDs never run, even when selected or enabled.
    pub ignored: Vec<String>,
    pub settings: RuleSettings,
    /// Where ORG013 gets the page titles, shared by every file of the run.
    pub title_resolver: Arc<dyn TitleResolver>,
    /// IDs of the files of the run, for the rules that compare files. Empty,
    /// each file is checked alone.
    pub note_index: Arc<NoteIndex>,
}

impl Default for LintOptions {
    /// The rules enabled by default, with their defaults, without network access.
    fn default() -> Self {
        Self {
            selected: vec![],
            enabled: vec![],
            ignored: vec![],
            settings: RuleSettings::default(),
            title_resolver: Arc::new(OfflineTitleResolver),
            note_index: Arc::new(NoteIndex::default()),
        }
    }
}

impl LintOptions {
    /// Every rule, whatever the file: enough to know their IDs.
    fn all_rules(&self) -> Vec<Box<dyn Rule>> {
        all_rules(&self.settings, RulePorts::default())
    }

    /// Whether the rule of this ID runs.
    pub fn has_enabled_rule(&self, rule_id: &str) -> bool {
        self.all_rules()
            .iter()
            .any(|rule| rule.id() == rule_id && self.is_rule_enabled(rule.as_ref()))
    }

    fn is_rule_enabled(&self, rule: &dyn Rule) -> bool {
        let has_rule = |rule_ids: &[String]| rule_ids.iter().any(|rule_id| rule_id == rule.id());
        let is_wanted = if self.selected.is_empty() {
            rule.is_enabled_by_default() || has_rule(&self.enabled)
        } else {
            has_rule(&self.selected)
        };
        is_wanted && !has_rule(&self.ignored)
    }

    /// Selected, enabled or ignored IDs that match no rule, most likely typos: running
    /// anyway would silently skip the rule the user meant.
    pub fn unknown_rule_ids(&self) -> Vec<String> {
        let known_ids: Vec<String> = self
            .all_rules()
            .iter()
            .map(|rule| rule.id().to_string())
            .collect();
        let mut unknown_ids: Vec<String> = self
            .selected
            .iter()
            .chain(&self.enabled)
            .chain(&self.ignored)
            .filter(|rule_id| !known_ids.contains(rule_id))
            .cloned()
            .collect();
        unknown_ids.sort();
        unknown_ids.dedup();
        unknown_ids
    }

    /// Explicitly selected rules that `--fix` cannot repair.
    pub fn selected_unfixable_rule_ids(&self) -> Vec<String> {
        self.all_rules()
            .iter()
            .filter(|rule| rule.as_fixable().is_none())
            .map(|rule| rule.id().to_string())
            .filter(|rule_id| self.selected.contains(rule_id))
            .collect()
    }

    /// The rules to run on the file at `path`.
    fn enabled_rules(&self, path: &Path) -> Vec<Box<dyn Rule>> {
        let ports = RulePorts {
            title_resolver: Arc::clone(&self.title_resolver),
            file_locator: Arc::new(DiskFileLocator::for_document(path)),
            identifier_index: Arc::new(self.note_index.for_document(path)),
        };
        all_rules(&self.settings, ports)
            .into_iter()
            .filter(|rule| self.is_rule_enabled(rule.as_ref()))
            .collect()
    }
}

/// Why a file could not be linted, fixed or annotated.
#[derive(Debug)]
pub enum FileError {
    /// The file could not be read, or is not UTF-8 text.
    Read(io::Error),
    /// The file was read, but its changes could not be written back.
    Write(io::Error),
}

impl fmt::Display for FileError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(err) => write!(formatter, "error reading file: {err}"),
            Self::Write(err) => write!(formatter, "error writing file: {err}"),
        }
    }
}

impl std::error::Error for FileError {}

pub struct LintResult {
    pub path: String,
    pub violations: Vec<Violation>,
}

impl LintResult {
    pub fn is_clean(&self) -> bool {
        self.violations.is_empty()
    }
}

/// Violations of the enabled rules that no `# noqa` silences: those that
/// `--check` reports, and that `--add-noqa` silences.
fn active_violations(path: &Path, doc: &Document, options: &LintOptions) -> Vec<Violation> {
    let noqa = NoqaMap::from_lines(&doc.lines);
    options
        .enabled_rules(path)
        .iter()
        .flat_map(|rule| {
            rule.check(doc)
                .into_iter()
                .filter(|violation| !noqa.is_disabled(rule.id(), violation.line))
        })
        .collect()
}

/// Run the rules that `options` asks for on a single file, and return the
/// violations that no `# noqa` silences.
pub fn check_file(path: &Path, options: &LintOptions) -> Result<LintResult, FileError> {
    let doc = Document::from_path(path).map_err(FileError::Read)?;
    let mut violations = active_violations(path, &doc, options);
    // Read the file from top to bottom: file-level violations first, then by
    // line. The sort is stable, so rules keep their order on a same line.
    violations.sort_by_key(|violation| violation.line);
    Ok(LintResult {
        path: path.display().to_string(),
        violations,
    })
}

/// Get together the page titles that fixing `paths` needs. Notes are often many
/// small files: fetching file by file would still wait for one page at a time.
///
/// A file that cannot be read is skipped: fixing it reports the error.
pub fn prefetch_titles(paths: &[PathBuf], options: &LintOptions) {
    if !options.has_enabled_rule(BARE_URL_ID) {
        return;
    }

    let urls: Vec<String> = paths
        .iter()
        .filter_map(|path| Document::from_path(path).ok())
        .flat_map(|doc| fixable_bare_urls(&doc))
        .collect();
    options.title_resolver.prefetch(&urls);
}

/// What the fixes make of the text of a file.
struct FixedText {
    original: String,
    fixed: String,
    fix_count: usize,
}

/// Apply the enabled fixable rules to the text of a file, left as it is.
fn fixed_text(path: &Path, options: &LintOptions) -> Result<FixedText, FileError> {
    let original = fs::read_to_string(path).map_err(FileError::Read)?;
    let mut doc = Document::from_content(&original);
    let fix_count = fix_all(&options.enabled_rules(path), &mut doc);

    Ok(FixedText {
        original,
        fixed: doc.content(),
        fix_count,
    })
}

/// Apply selected fixable rules to a file and write it back if changed.
/// Returns the number of fixes applied.
pub fn fix_file(path: &Path, options: &LintOptions) -> Result<usize, FileError> {
    let text = fixed_text(path, options)?;

    if text.fix_count > 0 {
        replace_content(path, &text.fixed).map_err(FileError::Write)?;
    }
    Ok(text.fix_count)
}

/// The changes that [`fix_file`] would make to a file, as a unified diff:
/// empty if there is nothing to fix. The file is not modified.
pub fn diff_file(path: &Path, options: &LintOptions) -> Result<String, FileError> {
    let text = fixed_text(path, options)?;

    // Without any fix, the file would not be written: its line endings, when
    // it mixes them, would stay as they are.
    if text.fix_count == 0 {
        return Ok(String::new());
    }

    let path_name = path.display().to_string();
    Ok(unified_diff(&path_name, &text.original, &text.fixed))
}

/// Add `# noqa` comments silencing the violations of the selected rules
/// that no `# noqa` silences yet. File-level violations produce a
/// directive at the top of the file. Returns the number of lines modified.
pub fn add_noqa_to_file(path: &Path, options: &LintOptions) -> Result<usize, FileError> {
    let mut doc = Document::from_path(path).map_err(FileError::Read)?;
    let mut violations = active_violations(path, &doc, options);
    // A useless `# noqa` is to be removed, not silenced by another one.
    violations.retain(|violation| violation.rule != NOQA_USAGE_ID);
    if violations.is_empty() {
        return Ok(0);
    }
    let count = apply_noqa_comments(&mut doc, &violations);
    if count > 0 {
        replace_content(path, &doc.content()).map_err(FileError::Write)?;
    }
    Ok(count)
}

/// Where a `# noqa` must go to silence the violations of a file.
#[derive(Default)]
struct NoqaPlacement {
    /// Directive at the top of the file, for violations tied to no line.
    file_level: BTreeSet<String>,
    /// `# noqa-next-line:` directive above the element starting at the key.
    next_line: BTreeMap<usize, BTreeSet<String>>,
}

impl NoqaPlacement {
    /// A violation inside an element (a table, a block, a drawer, a heading
    /// with its metadata) is silenced above the element: a comment line
    /// inside it would break it, and a comment at the end of a line would
    /// become part of its text, or of the value of a property.
    fn from_violations(doc: &Document, violations: &[Violation]) -> Self {
        let starts = element_starts(&doc.lines, &doc.line_kinds());
        let mut placement = Self::default();

        for violation in violations {
            let rule_id = violation.rule.clone();
            let Some(line_no) = violation.line else {
                placement.file_level.insert(rule_id);
                continue;
            };

            let Some(&element_idx) = starts.get(line_no - 1) else {
                continue;
            };

            placement
                .next_line
                .entry(element_idx)
                .or_default()
                .insert(rule_id);
        }

        placement
    }
}

fn apply_noqa_comments(doc: &mut Document, violations: &[Violation]) -> usize {
    let placement = NoqaPlacement::from_violations(doc, violations);
    let previous_items = previous_items(&doc.lines, &doc.line_kinds());
    let mut count = 0;

    // Insert from the bottom so the indices still to process stay valid.
    for (element_idx, rule_ids) in placement.next_line.iter().rev() {
        count +=
            insert_next_line_directive(doc, *element_idx, previous_items[*element_idx], rule_ids);
    }

    if !placement.file_level.is_empty() {
        // On the first line that is not blank: Org no longer reads the
        // property drawer of the file as such once a blank line separates
        // it from the comments above it.
        let directive_idx = doc
            .lines
            .iter()
            .position(|line| !line.trim().is_empty())
            .unwrap_or(0);
        let has_file_directive = doc
            .lines
            .get(directive_idx)
            .is_some_and(|line| line.trim_start().starts_with(FILE_DIRECTIVE));
        if has_file_directive {
            let directive = &doc.lines[directive_idx];
            let merged = merge_into_directive(directive, FILE_DIRECTIVE, &placement.file_level);
            if merged != *directive {
                doc.lines[directive_idx] = merged;
                count += 1;
            }
        } else {
            doc.lines.insert(
                directive_idx,
                format!("{FILE_DIRECTIVE} {}", join_rule_ids(&placement.file_level)),
            );
            count += 1;
        }
    }

    count
}

/// Put a `# noqa-next-line:` directive above the element, merging into the
/// directive already there if any. `previous_item_idx` is the line of the
/// previous item when the element is an item continuing a list. Returns the
/// number of lines changed.
fn insert_next_line_directive(
    doc: &mut Document,
    element_idx: usize,
    previous_item_idx: Option<usize>,
    rule_ids: &BTreeSet<String>,
) -> usize {
    let directive_idx = element_idx
        .checked_sub(1)
        .filter(|&idx| is_next_line_directive(&doc.lines[idx]));
    if let Some(directive_idx) = directive_idx {
        let merged = merge_into_directive(&doc.lines[directive_idx], NEXT_LINE_DIRECTIVE, rule_ids);
        if merged == doc.lines[directive_idx] {
            return 0;
        }
        doc.lines[directive_idx] = merged;
        return 1;
    }

    // A comment ends the list items whose bullet is not left of it. Indented
    // like the element, it stays in the item the element belongs to; between
    // two items of a list, it must belong to the first to keep the list whole.
    // Always in spaces: a tab would be a violation of its own (ORG003).
    let indent = " ".repeat(previous_item_idx.map_or_else(
        || indent_width(&doc.lines[element_idx]),
        |item_idx| item_content_indent(&doc.lines[item_idx]),
    ));
    let directive = format!("{indent}{NEXT_LINE_DIRECTIVE} {}", join_rule_ids(rule_ids));
    doc.lines.insert(element_idx, directive);
    1
}

fn join_rule_ids(rule_ids: &BTreeSet<String>) -> String {
    rule_ids
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Merge rule IDs into a directive line, which starts with `marker` after
/// its indentation.
fn merge_into_directive(line: &str, marker: &str, rule_ids: &BTreeSet<String>) -> String {
    debug_assert!(line.trim_start().starts_with(marker));
    let indent_len = line.len() - line.trim_start().len();
    let (prefix, existing_ids) = line.split_at(indent_len + marker.len());

    let mut merged_ids: BTreeSet<String> = existing_ids
        .split(',')
        .map(|entry| entry.trim().to_string())
        .filter(|entry| !entry.is_empty())
        .collect();
    merged_ids.extend(rule_ids.iter().cloned());
    format!("{prefix} {}", join_rule_ids(&merged_ids))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use tempfile::TempDir;

    /// Text over the default limit of ORG005.
    fn long_text() -> String {
        "word ".repeat(26) + "end"
    }

    fn options_selecting(selected: &[&str]) -> LintOptions {
        LintOptions {
            selected: selected.iter().map(|rule_id| rule_id.to_string()).collect(),
            ..LintOptions::default()
        }
    }

    #[test]
    fn ignored_rule_does_not_run_even_when_selected() {
        let options = LintOptions {
            selected: vec!["ORG002".to_string(), "ORG003".to_string()],
            ignored: vec!["ORG002".to_string()],
            ..LintOptions::default()
        };
        let enabled_ids: Vec<String> = options
            .enabled_rules(Path::new("notes.org"))
            .iter()
            .map(|rule| rule.id().to_string())
            .collect();
        assert_eq!(enabled_ids, vec!["ORG003"]);
    }

    /// Rule about a matter of taste.
    struct OptInRule;

    impl Rule for OptInRule {
        fn id(&self) -> &str {
            "TASTE"
        }
        fn description(&self) -> &str {
            "Opt-in rule"
        }
        fn check(&self, _doc: &Document) -> Vec<Violation> {
            vec![]
        }
        fn is_enabled_by_default(&self) -> bool {
            false
        }
    }

    #[test]
    fn opt_in_rule_runs_only_when_asked_for() {
        let is_run = |selected: &[&str], enabled: &[&str], ignored: &[&str]| {
            let [selected, enabled, ignored] = [selected, enabled, ignored]
                .map(|rule_ids| rule_ids.iter().map(ToString::to_string).collect());
            let options = LintOptions {
                selected,
                enabled,
                ignored,
                ..LintOptions::default()
            };
            options.is_rule_enabled(&OptInRule)
        };

        let when_asked_for = [is_run(&[], &["TASTE"], &[]), is_run(&["TASTE"], &[], &[])];
        let otherwise = [
            is_run(&[], &[], &[]),
            is_run(&[], &["ORG002"], &[]),
            is_run(&["ORG002"], &["TASTE"], &[]),
            is_run(&[], &["TASTE"], &["TASTE"]),
            is_run(&["TASTE"], &[], &["TASTE"]),
        ];

        assert_eq!((when_asked_for, otherwise), ([true; 2], [false; 5]));
    }

    #[test]
    fn enabling_a_rule_keeps_the_default_ones() {
        let options = LintOptions {
            enabled: vec!["ORG002".to_string()],
            ..LintOptions::default()
        };
        let enabled_ids = |options: &LintOptions| -> Vec<String> {
            options
                .enabled_rules(Path::new("notes.org"))
                .iter()
                .map(|rule| rule.id().to_string())
                .collect()
        };
        assert_eq!(enabled_ids(&options), enabled_ids(&LintOptions::default()));
    }

    #[test]
    fn unknown_rule_ids_lists_typos_once() {
        let options = LintOptions {
            selected: vec!["ORG005".to_string(), "ORG05".to_string()],
            enabled: vec!["ORG5".to_string()],
            ignored: vec!["org007".to_string(), "ORG05".to_string()],
            ..LintOptions::default()
        };
        assert_eq!(options.unknown_rule_ids(), vec!["ORG05", "ORG5", "org007"]);
    }

    #[test]
    fn selected_unfixable_rule_ids_ignores_fixable_rules() {
        let options = options_selecting(&["ORG002", "ORG005", "ORG001"]);
        assert_eq!(
            options.selected_unfixable_rule_ids(),
            vec!["ORG001", "ORG005"]
        );
    }

    #[test]
    fn violations_are_sorted_by_line() {
        let dir = TempDir::new().unwrap();
        let file_path = dir.path().join("notes.org");
        fs::write(&file_path, "** A\n\ntext  \n\n**** B\n").unwrap();
        let options = options_selecting(&["ORG001", "ORG002", "ORG011"]);

        let violations = check_file(&file_path, &options).unwrap().violations;

        let expected = vec![
            Violation::new(
                "ORG011",
                1,
                "Level-2 heading has no parent (expected a level-1 heading above)",
            ),
            Violation::new("ORG002", 3, "Trailing whitespace"),
            Violation::new("ORG001", 5, "Heading jumped from level 2 to level 4"),
        ];
        assert_eq!(violations, expected);
    }

    #[test]
    fn settings_reach_the_rules() {
        let dir = TempDir::new().unwrap();
        let file_path = dir.path().join("notes.org");
        fs::write(&file_path, "* H\n\n1234567890 2\n").unwrap();
        let options = LintOptions {
            settings: RuleSettings {
                max_line_length: 10,
                ..RuleSettings::default()
            },
            ..options_selecting(&["ORG005"])
        };

        let violations = check_file(&file_path, &options).unwrap().violations;

        assert_eq!(
            violations,
            vec![Violation::new(
                "ORG005",
                3,
                "Line is 12 characters (max 10)"
            )]
        );
    }

    fn fix_content(content: &str, selected: &[&str]) -> (usize, String) {
        let dir = TempDir::new().unwrap();
        let file_path = dir.path().join("notes.org");
        fs::write(&file_path, content).unwrap();

        let fix_count = fix_file(&file_path, &options_selecting(selected)).unwrap();

        (fix_count, fs::read_to_string(&file_path).unwrap())
    }

    /// Run `--add-noqa`, then `--check`, on a file holding `content`.
    ///
    /// Returns the number of added comments, the new content, and the
    /// violations left by the check.
    fn add_noqa_then_check(content: &str, selected: &[&str]) -> (usize, String, Vec<Violation>) {
        let dir = TempDir::new().unwrap();
        let file_path = dir.path().join("notes.org");
        fs::write(&file_path, content).unwrap();

        let noqa_count = add_noqa_to_file(&file_path, &options_selecting(selected)).unwrap();
        let remaining = check_file(&file_path, &LintOptions::default())
            .unwrap()
            .violations;

        (
            noqa_count,
            fs::read_to_string(&file_path).unwrap(),
            remaining,
        )
    }

    #[test]
    fn add_noqa_puts_directive_above_heading() {
        let result = add_noqa_then_check("* A\n\n*** B\n", &["ORG001", "ORG011"]);

        let expected_content = "* A\n\n# noqa-next-line: ORG001\n*** B\n";
        assert_eq!(result, (1, expected_content.to_string(), vec![]));
    }

    #[test]
    fn add_noqa_keeps_list_item_indentation() {
        let long_text = long_text();
        let content = format!("* H\n\n- item\n  {long_text}\n");

        let result = add_noqa_then_check(&content, &["ORG005"]);

        let expected_content =
            format!("* H\n\n- item\n  # noqa-next-line: ORG005\n  {long_text}\n");
        assert_eq!(result, (1, expected_content, vec![]));
    }

    #[test]
    fn add_noqa_keeps_lists_whole() {
        let long_text = long_text();
        let content =
            format!("* H\n\n1. {long_text}\n   - a\n\n   - {long_text}\n2. {long_text}\n");

        let result = add_noqa_then_check(&content, &["ORG005"]);

        // Each directive belongs to the item above it. At the column of the
        // bullet below, it would end the list.
        let expected_content = format!(
            "* H\n\n# noqa-next-line: ORG005\n1. {long_text}\n   - a\n\n     # noqa-next-line: ORG005\n   - {long_text}\n   # noqa-next-line: ORG005\n2. {long_text}\n"
        );
        assert_eq!(result, (3, expected_content, vec![]));
    }

    #[test]
    fn add_noqa_indents_directives_with_spaces() {
        let content = "* H\n\n- a\n\ttext\n";

        let result = add_noqa_then_check(content, &["ORG003"]);

        let expected_content = "* H\n\n- a\n        # noqa-next-line: ORG003\n\ttext\n";
        assert_eq!(result, (1, expected_content.to_string(), vec![]));
    }

    #[test]
    fn add_noqa_puts_directive_above_whole_table() {
        let result = add_noqa_then_check("* H\n\n|a|b|\n| cc | d |\n", &["ORG012"]);

        let expected_content = "* H\n\n# noqa-next-line: ORG012\n|a|b|\n| cc | d |\n";
        assert_eq!(result, (1, expected_content.to_string(), vec![]));
    }

    #[test]
    fn add_noqa_puts_directive_above_source_block() {
        let long_code = long_text();
        let content = format!("* H\n\n#+BEGIN_SRC sh\n{long_code}\n#+END_SRC\n");

        let result = add_noqa_then_check(&content, &["ORG005"]);

        let expected_content =
            format!("* H\n\n# noqa-next-line: ORG005\n#+BEGIN_SRC sh\n{long_code}\n#+END_SRC\n");
        assert_eq!(result, (1, expected_content, vec![]));
    }

    #[test]
    fn add_noqa_keeps_names_and_results() {
        let content = "* H\n\n#+name: a\n#+CAPTION: b\n| a |\n\n#+begin_src sh\nls\n#+end_src\n\n#+RESULTS:\n: 3\n";

        let result = add_noqa_then_check(content, &["ORG028"]);

        let expected_content = concat!(
            "* H\n\n# noqa-next-line: ORG028\n#+name: a\n#+CAPTION: b\n| a |\n\n",
            "# noqa-next-line: ORG028\n#+begin_src sh\nls\n#+end_src\n\n#+RESULTS:\n: 3\n"
        );
        assert_eq!(result, (2, expected_content.to_string(), vec![]));
    }

    #[test]
    fn add_noqa_puts_directive_above_heading_metadata() {
        let content = "* H\nSCHEDULED:\t<2026-12-20 Sun>\n\ntext\n";

        let result = add_noqa_then_check(content, &["ORG003"]);

        let expected_content =
            "# noqa-next-line: ORG003\n* H\nSCHEDULED:\t<2026-12-20 Sun>\n\ntext\n";
        assert_eq!(result, (1, expected_content.to_string(), vec![]));
    }

    #[test]
    fn add_noqa_keeps_property_drawer_intact() {
        let long_value = long_text();
        let content = format!("* H\n:PROPERTIES:\n:NOTE: {long_value}\n:END:  \n\ntext\n");

        let result = add_noqa_then_check(&content, &["ORG002", "ORG005"]);

        let expected_content = format!(
            "# noqa-next-line: ORG002, ORG005\n* H\n:PROPERTIES:\n:NOTE: {long_value}\n:END:  \n\ntext\n"
        );
        assert_eq!(result, (1, expected_content, vec![]));
    }

    #[test]
    fn add_noqa_keeps_file_property_drawer_intact() {
        let long_value = long_text();
        let content =
            format!(":PROPERTIES:\n:ID:       abc\n:NOTE: {long_value}\n:END:\n#+title: Zettel\n");

        let result = add_noqa_then_check(&content, &[]);

        // Comments right above it: Org still reads the drawer as the
        // properties of the file.
        let expected_content = format!(
            "# noqa: ORG010\n# noqa-next-line: ORG005\n:PROPERTIES:\n:ID:       abc\n:NOTE: {long_value}\n:END:\n#+title: Zettel\n"
        );
        assert_eq!(result, (2, expected_content, vec![]));
    }

    #[test]
    fn add_noqa_keeps_file_property_drawer_after_blank_lines() {
        let content = "\n:PROPERTIES:\n:ID:       abc\n:END:\n#+title: Zettel\n";

        let result = add_noqa_then_check(content, &[]);

        // A blank line between the directive and the drawer would make Org
        // read it as a plain drawer.
        let expected_content =
            "\n# noqa: ORG010\n:PROPERTIES:\n:ID:       abc\n:END:\n#+title: Zettel\n";
        assert_eq!(result, (1, expected_content.to_string(), vec![]));
    }

    #[test]
    fn add_noqa_puts_directive_above_drawer() {
        let content = "* H\n\ntext\n:LOGBOOK:\n- note\twith tab\n:END:\n";

        let result = add_noqa_then_check(content, &["ORG003"]);

        let expected_content =
            "* H\n\ntext\n# noqa-next-line: ORG003\n:LOGBOOK:\n- note\twith tab\n:END:\n";
        assert_eq!(result, (1, expected_content.to_string(), vec![]));
    }

    #[test]
    fn add_noqa_skips_violations_already_silenced() {
        let long_text = long_text();
        let contents = [
            "# noqa: ORG006\n* H\ntext\n".to_string(),
            format!("* H\n\n{long_text} # noqa: ORG005\n"),
        ];

        let results: Vec<(usize, String, Vec<Violation>)> = contents
            .iter()
            .map(|content| add_noqa_then_check(content, &["ORG005", "ORG006"]))
            .collect();

        let expected: Vec<(usize, String, Vec<Violation>)> = contents
            .iter()
            .map(|content| (0, content.clone(), vec![]))
            .collect();
        assert_eq!(results, expected);
    }

    #[test]
    fn add_noqa_merges_into_existing_directive() {
        let long_line = format!("a\t{}", long_text());
        let content = format!("* H\n\n# noqa-next-line: ORG005\n{long_line}\n");

        let result = add_noqa_then_check(&content, &["ORG003"]);

        let expected_content = format!("* H\n\n# noqa-next-line: ORG003, ORG005\n{long_line}\n");
        assert_eq!(result, (1, expected_content, vec![]));
    }

    #[test]
    fn add_noqa_does_not_silence_useless_directives() {
        let content = "* H\n\n# noqa-next-line: ORG05\ntext\n";

        let (noqa_count, new_content, _) = add_noqa_then_check(content, &[]);

        assert_eq!((noqa_count, new_content), (0, content.to_string()));
    }

    #[test]
    fn add_noqa_is_idempotent() {
        let content = "text\n* A\n*** B\n|a|b|\n";
        let (_, first_content, first_remaining) = add_noqa_then_check(content, &[]);

        let second_result = add_noqa_then_check(&first_content, &[]);

        assert_eq!(first_remaining, vec![]);
        assert_eq!(second_result, (0, first_content, vec![]));
    }

    #[test]
    fn fix_keeps_lines_after_removed_blank_lines() {
        let content = "* H\n\n\n\n# noqa: ORG004\ntext\n\n\n\nfoo\n";

        let result = fix_content(content, &["ORG004"]);

        assert_eq!(
            result,
            (2, "* H\n\n# noqa: ORG004\ntext\n\n\n\nfoo\n".to_string())
        );
    }

    #[test]
    fn fix_does_not_overflow_when_many_lines_shift() {
        let content = "* H\n\n\n# noqa: ORG004\na\nb\nc\n";

        let result = fix_content(content, &["ORG004"]);

        assert_eq!(result, (1, "* H\n\n# noqa: ORG004\na\nb\nc\n".to_string()));
    }

    #[test]
    fn fix_skips_inline_noqa_line() {
        let content = "* H\n\nkeep\t # noqa: ORG003\nfix\tme\n";

        let result = fix_content(content, &["ORG003"]);

        assert_eq!(
            result,
            (1, "* H\n\nkeep\t # noqa: ORG003\nfix     me\n".to_string())
        );
    }

    #[test]
    fn fix_respects_file_level_noqa_for_file_rules() {
        let content = "# noqa: ORG009\n* H\n\n\n";

        let result = fix_content(content, &["ORG009"]);

        assert_eq!(result, (0, content.to_string()));
    }

    /// Remembers the URLs it was asked to prefetch.
    #[derive(Default)]
    struct RecordingResolver(Mutex<Vec<String>>);

    impl TitleResolver for RecordingResolver {
        fn resolve(&self, _url: &str) -> Option<String> {
            None
        }

        fn prefetch(&self, urls: &[String]) {
            self.0.lock().unwrap().extend_from_slice(urls);
        }
    }

    #[test]
    fn prefetched_titles_are_those_the_fix_needs() {
        let dir = TempDir::new().unwrap();
        let paths = ["one.org", "missing.org", "two.org"].map(|name| dir.path().join(name));
        let content = "https://a.org\n[[https://b.org]]\nhttps://c.org # noqa: ORG013\n";
        fs::write(&paths[0], content).unwrap();
        fs::write(&paths[2], "https://d.org https://e.org\n").unwrap();

        let prefetched_urls = [vec![], vec![BARE_URL_ID.to_string()]].map(|ignored| {
            let resolver = Arc::new(RecordingResolver::default());
            let options = LintOptions {
                ignored,
                title_resolver: resolver.clone(),
                ..LintOptions::default()
            };
            prefetch_titles(&paths, &options);
            let urls = resolver.0.lock().unwrap().clone();
            urls
        });

        let expected_urls = ["https://a.org", "https://d.org", "https://e.org"].map(String::from);
        assert_eq!(prefetched_urls, [expected_urls.to_vec(), vec![]]);
    }
}
