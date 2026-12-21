use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
use std::path::Path;

use crate::{
    document::Document,
    line_kind::{element_starts, LineKind},
    noqa::{is_next_line_directive, NoqaMap, FILE_DIRECTIVE, NEXT_LINE_DIRECTIVE},
    rules::{all_rules, Rule, RuleSettings},
    violation::Violation,
};

/// Which rules run on a file, and how they behave.
#[derive(Debug, Default, Clone)]
pub struct LintOptions {
    /// Rule IDs to run; empty means every rule.
    pub selected: Vec<String>,
    /// Rule IDs never run, even when selected.
    pub ignored: Vec<String>,
    pub settings: RuleSettings,
}

impl LintOptions {
    fn is_rule_enabled(&self, rule_id: &str) -> bool {
        let is_selected = self.selected.is_empty()
            || self
                .selected
                .iter()
                .any(|selected_id| selected_id == rule_id);
        let is_ignored = self.ignored.iter().any(|ignored_id| ignored_id == rule_id);
        is_selected && !is_ignored
    }

    /// Selected or ignored IDs that match no rule, most likely typos: running
    /// anyway would silently skip the rule the user meant.
    pub fn unknown_rule_ids(&self) -> Vec<String> {
        let known_ids: Vec<String> = all_rules(&self.settings)
            .iter()
            .map(|rule| rule.id().to_string())
            .collect();
        let mut unknown_ids: Vec<String> = self
            .selected
            .iter()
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
        all_rules(&self.settings)
            .iter()
            .filter(|rule| rule.as_fixable().is_none())
            .map(|rule| rule.id().to_string())
            .filter(|rule_id| self.selected.contains(rule_id))
            .collect()
    }

    fn enabled_rules(&self) -> Vec<Box<dyn Rule>> {
        all_rules(&self.settings)
            .into_iter()
            .filter(|rule| self.is_rule_enabled(rule.id()))
            .collect()
    }
}

pub struct LintResult {
    pub path: String,
    pub violations: Vec<Violation>,
}

impl LintResult {
    pub fn is_clean(&self) -> bool {
        self.violations.is_empty()
    }

    /// Write one line per violation to `out`.
    pub fn print(&self, out: &mut impl Write) -> io::Result<()> {
        for violation in &self.violations {
            match violation.line {
                Some(line_no) => writeln!(
                    out,
                    "{}:{} [{}] {}",
                    self.path, line_no, violation.rule, violation.message
                )?,
                None => writeln!(
                    out,
                    "{} [{}] {}",
                    self.path, violation.rule, violation.message
                )?,
            }
        }
        Ok(())
    }
}

/// Run selected rules on a single file and return violations (noqa-filtered).
/// Pass an empty slice to run all rules.
pub fn check_file(path: &Path, options: &LintOptions) -> std::io::Result<LintResult> {
    let doc = Document::from_path(path)?;
    let noqa = NoqaMap::from_lines(&doc.lines);
    let mut violations: Vec<Violation> = options
        .enabled_rules()
        .iter()
        .flat_map(|rule| {
            rule.check(&doc)
                .into_iter()
                .filter(|violation| !noqa.is_disabled(rule.id(), violation.line))
        })
        .collect();
    // Read the file from top to bottom: file-level violations first, then by
    // line. The sort is stable, so rules keep their order on a same line.
    violations.sort_by_key(|violation| violation.line);
    Ok(LintResult {
        path: path.display().to_string(),
        violations,
    })
}

/// Apply selected fixable rules to a file and write it back if changed.
/// Returns the number of fixes applied.
pub fn fix_file(path: &Path, options: &LintOptions) -> std::io::Result<usize> {
    let mut doc = Document::from_path(path)?;
    let mut total = 0;

    let rules = options.enabled_rules();
    for fixable in rules.iter().filter_map(|rule| rule.as_fixable()) {
        // A previous rule may have removed lines: the noqa line numbers
        // must be computed again on the current state of the document.
        let noqa = NoqaMap::from_lines(&doc.lines);
        total += fixable.fix(&mut doc, &noqa);
    }

    if total > 0 {
        std::fs::write(path, doc.content())?;
    }
    Ok(total)
}

/// Add `# noqa: RULE` comments to every line that violates a selected rule.
/// File-level violations produce a directive at the top of the file.
/// Returns the number of lines modified.
pub fn add_noqa_to_file(path: &Path, options: &LintOptions) -> std::io::Result<usize> {
    let mut doc = Document::from_path(path)?;
    let violations: Vec<Violation> = options
        .enabled_rules()
        .iter()
        .flat_map(|rule| rule.check(&doc).into_iter())
        .collect();
    if violations.is_empty() {
        return Ok(0);
    }
    let count = apply_noqa_comments(&mut doc, &violations);
    if count > 0 {
        std::fs::write(path, doc.content())?;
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
    /// Comment at the end of the line, where no comment line may be inserted.
    end_of_line: BTreeMap<usize, BTreeSet<String>>,
}

impl NoqaPlacement {
    fn from_violations(doc: &Document, violations: &[Violation]) -> Self {
        let line_kinds = doc.line_kinds();
        let starts = element_starts(&line_kinds);
        let metadata_flags = heading_metadata_flags(&line_kinds);
        let mut placement = Self::default();

        for violation in violations {
            let rule_id = violation.rule.clone();
            let Some(line_no) = violation.line else {
                placement.file_level.insert(rule_id);
                continue;
            };
            let line_idx = line_no - 1;
            if line_idx >= doc.lines.len() {
                continue;
            }
            let target = if metadata_flags[line_idx] {
                placement.end_of_line.entry(line_idx)
            } else {
                placement.next_line.entry(starts[line_idx])
            };
            target.or_default().insert(rule_id);
        }
        placement
    }
}

/// Planning lines and drawers: Org requires them to be contiguous (the
/// planning line right after its heading, drawer lines between their
/// markers), so a comment line cannot be inserted there.
fn heading_metadata_flags(line_kinds: &[LineKind]) -> Vec<bool> {
    let mut is_in_drawer = false;
    line_kinds
        .iter()
        .map(|kind| match kind {
            LineKind::Planning => true,
            LineKind::DrawerStart => {
                is_in_drawer = true;
                true
            }
            LineKind::DrawerEnd => {
                is_in_drawer = false;
                true
            }
            _ => is_in_drawer,
        })
        .collect()
}

fn apply_noqa_comments(doc: &mut Document, violations: &[Violation]) -> usize {
    let placement = NoqaPlacement::from_violations(doc, violations);
    let mut count = 0;

    // End-of-line comments do not shift lines: apply them first.
    for (line_idx, rule_ids) in &placement.end_of_line {
        let merged = merge_noqa_comment(&doc.lines[*line_idx], FILE_DIRECTIVE, rule_ids);
        if merged != doc.lines[*line_idx] {
            doc.lines[*line_idx] = merged;
            count += 1;
        }
    }

    // Insert from the bottom so the indices still to process stay valid.
    for (element_idx, rule_ids) in placement.next_line.iter().rev() {
        count += insert_next_line_directive(doc, *element_idx, rule_ids);
    }

    if !placement.file_level.is_empty() {
        let has_file_directive = doc
            .lines
            .first()
            .is_some_and(|line| line.trim_start().starts_with(FILE_DIRECTIVE));
        if has_file_directive {
            let merged = merge_noqa_comment(&doc.lines[0], FILE_DIRECTIVE, &placement.file_level);
            if merged != doc.lines[0] {
                doc.lines[0] = merged;
                count += 1;
            }
        } else {
            doc.lines.insert(
                0,
                format!("{FILE_DIRECTIVE} {}", join_rule_ids(&placement.file_level)),
            );
            count += 1;
        }
    }

    count
}

/// Put a `# noqa-next-line:` directive above the element, merging into the
/// directive already there if any. Returns the number of lines changed.
fn insert_next_line_directive(
    doc: &mut Document,
    element_idx: usize,
    rule_ids: &BTreeSet<String>,
) -> usize {
    let directive_idx = element_idx
        .checked_sub(1)
        .filter(|&idx| is_next_line_directive(&doc.lines[idx]));
    if let Some(directive_idx) = directive_idx {
        let merged = merge_noqa_comment(&doc.lines[directive_idx], NEXT_LINE_DIRECTIVE, rule_ids);
        if merged == doc.lines[directive_idx] {
            return 0;
        }
        doc.lines[directive_idx] = merged;
        return 1;
    }

    // Same indentation as the element: an unindented comment would end the
    // list item the element belongs to.
    let element_line = &doc.lines[element_idx];
    let indent = &element_line[..element_line.len() - element_line.trim_start().len()];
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

/// Merge rule IDs into the `marker` comment of a line, or append an
/// end-of-line `marker` comment when the line has none.
fn merge_noqa_comment(line: &str, marker: &str, rule_ids: &BTreeSet<String>) -> String {
    let Some(pos) = line.find(marker) else {
        return format!("{line}  {marker} {}", join_rule_ids(rule_ids));
    };
    let prefix = &line[..pos + marker.len()];
    let mut merged_ids: BTreeSet<String> = line[pos + marker.len()..]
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
    use std::fs;
    use tempfile::TempDir;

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
            .enabled_rules()
            .iter()
            .map(|rule| rule.id().to_string())
            .collect();
        assert_eq!(enabled_ids, vec!["ORG003"]);
    }

    #[test]
    fn unknown_rule_ids_lists_typos_once() {
        let options = LintOptions {
            selected: vec!["ORG005".to_string(), "ORG05".to_string()],
            ignored: vec!["org007".to_string(), "ORG05".to_string()],
            ..LintOptions::default()
        };
        assert_eq!(options.unknown_rule_ids(), vec!["ORG05", "org007"]);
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
        fs::write(&file_path, "* H\n\n12345678901\n").unwrap();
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
                "Line is 11 characters (max 10)"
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
        let long_text = "x".repeat(130);
        let content = format!("* H\n\n- item\n  {long_text}\n");

        let result = add_noqa_then_check(&content, &["ORG005"]);

        let expected_content =
            format!("* H\n\n- item\n  # noqa-next-line: ORG005\n  {long_text}\n");
        assert_eq!(result, (1, expected_content, vec![]));
    }

    #[test]
    fn add_noqa_puts_directive_above_whole_table() {
        let result = add_noqa_then_check("* H\n\n|a|b|\n| cc | d |\n", &["ORG012"]);

        let expected_content = "* H\n\n# noqa-next-line: ORG012\n|a|b|\n| cc | d |\n";
        assert_eq!(result, (1, expected_content.to_string(), vec![]));
    }

    #[test]
    fn add_noqa_puts_directive_above_source_block() {
        let long_code = "y".repeat(130);
        let content = format!("* H\n\n#+BEGIN_SRC sh\n{long_code}\n#+END_SRC\n");

        let result = add_noqa_then_check(&content, &["ORG005"]);

        let expected_content =
            format!("* H\n\n# noqa-next-line: ORG005\n#+BEGIN_SRC sh\n{long_code}\n#+END_SRC\n");
        assert_eq!(result, (1, expected_content, vec![]));
    }

    #[test]
    fn add_noqa_uses_end_of_line_comment_in_heading_metadata() {
        let content = "* H\nSCHEDULED: <2026-12-20 Sun>\t\n\ntext\n";

        let result = add_noqa_then_check(content, &["ORG003"]);

        let expected_content = "* H\nSCHEDULED: <2026-12-20 Sun>\t  # noqa: ORG003\n\ntext\n";
        assert_eq!(result, (1, expected_content.to_string(), vec![]));
    }

    #[test]
    fn add_noqa_merges_into_existing_directive() {
        let content = "* H\n\n# noqa-next-line: ORG005\ntext\twith tab\n";

        let result = add_noqa_then_check(content, &["ORG003"]);

        let expected_content = "* H\n\n# noqa-next-line: ORG003, ORG005\ntext\twith tab\n";
        assert_eq!(result, (1, expected_content.to_string(), vec![]));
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
}
