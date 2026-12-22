use std::collections::{HashMap, HashSet};

use crate::{
    inline_markup::raw_markup_end,
    line_kind::{classify_lines, element_starts, LineKind},
};

/// Directive on its own line disabling rules from that line to the end.
pub const FILE_DIRECTIVE: &str = "# noqa:";

/// Directive on its own line disabling rules for the next element.
pub const NEXT_LINE_DIRECTIVE: &str = "# noqa-next-line:";

/// Lines a directive disables its rules for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Scope {
    /// `# noqa:` on its own line: from there to the end, and the violations
    /// tied to no line.
    RestOfFile,
    /// `# noqa-next-line:`, or `# noqa:` at the end of a line: these indices.
    Lines(Vec<usize>),
}

/// A `# noqa:` or `# noqa-next-line:` comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Directive {
    pub line_idx: usize,
    /// As written, known or not.
    pub rule_ids: Vec<String>,
    scope: Scope,
    /// Where the list of rules starts in the line, and where the comment does.
    list_start: usize,
    comment_start: usize,
}

impl Directive {
    pub fn covers(&self, line_no: Option<usize>) -> bool {
        match (&self.scope, line_no) {
            (Scope::RestOfFile, Some(line_no)) => line_no > self.line_idx,
            (Scope::RestOfFile, None) => true,
            (Scope::Lines(line_indices), Some(line_no)) => line_indices.contains(&(line_no - 1)),
            (Scope::Lines(_), None) => false,
        }
    }

    /// The line of the directive with other rules, or without the directive
    /// when there are none. `None` when nothing is left of the line.
    pub fn line_with_ids(&self, line: &str, rule_ids: &[&str]) -> Option<String> {
        if !rule_ids.is_empty() {
            return Some(format!(
                "{} {}",
                &line[..self.list_start],
                rule_ids.join(", ")
            ));
        }

        let text = line[..self.comment_start].trim_end();
        (!text.is_empty()).then(|| text.to_string())
    }
}

/// The directives of a document, from top to bottom.
pub fn find_directives(lines: &[String], kinds: &[LineKind]) -> Vec<Directive> {
    let starts = element_starts(kinds);
    lines
        .iter()
        .enumerate()
        .filter_map(|(line_idx, line)| {
            let indent_len = line.len() - line.trim_start().len();
            let (comment_start, marker, scope) = if is_next_line_directive(line) {
                let targets = next_element_lines(lines, &starts, line_idx);
                (indent_len, NEXT_LINE_DIRECTIVE, Scope::Lines(targets))
            } else if line[indent_len..].starts_with(FILE_DIRECTIVE) {
                (indent_len, FILE_DIRECTIVE, Scope::RestOfFile)
            } else {
                let comment_start = inline_directive_start(line, kinds[line_idx])?;
                (comment_start, FILE_DIRECTIVE, Scope::Lines(vec![line_idx]))
            };

            let list_start = comment_start + marker.len();
            Some(Directive {
                line_idx,
                rule_ids: parse_rule_list(&line[list_start..]),
                scope,
                list_start,
                comment_start,
            })
        })
        .collect()
}

/// Start of the `# noqa:` ending a line of text. One quoted as code, as in
/// `=# noqa: ORG005=`, is an example and not a directive.
fn inline_directive_start(line: &str, kind: LineKind) -> Option<usize> {
    // Most lines have none: do not look for markup in them.
    let first_start = line.find(FILE_DIRECTIVE)?;
    if kind.is_verbatim() {
        return Some(first_start);
    }

    let mut pos = 0;
    while pos < line.len() {
        if line[pos..].starts_with(FILE_DIRECTIVE) {
            return Some(pos);
        }

        pos = raw_markup_end(line, pos)
            .unwrap_or_else(|| pos + line[pos..].chars().next().map_or(1, char::len_utf8));
    }
    None
}

#[derive(Default)]
pub struct NoqaMap {
    inline: HashMap<usize, HashSet<String>>,
    file_level: Vec<(usize, HashSet<String>)>,
}

impl NoqaMap {
    pub fn from_lines(lines: &[String]) -> Self {
        let mut noqa_map = Self::default();

        for directive in find_directives(lines, &classify_lines(lines)) {
            let rule_ids: HashSet<String> = directive.rule_ids.into_iter().collect();
            match directive.scope {
                Scope::RestOfFile => noqa_map.file_level.push((directive.line_idx + 1, rule_ids)),
                Scope::Lines(line_indices) => {
                    for line_idx in line_indices {
                        noqa_map.disable_line(line_idx + 1, &rule_ids);
                    }
                }
            }
        }

        noqa_map
    }

    fn disable_line(&mut self, line_no: usize, rule_ids: &HashSet<String>) {
        self.inline
            .entry(line_no)
            .or_default()
            .extend(rule_ids.iter().cloned());
    }

    pub fn is_disabled(&self, rule_id: &str, line: Option<usize>) -> bool {
        match line {
            Some(line_no) => {
                self.inline
                    .get(&line_no)
                    .is_some_and(|rule_set| rule_set.contains(rule_id))
                    || self
                        .file_level
                        .iter()
                        .any(|(from, rule_set)| line_no >= *from && rule_set.contains(rule_id))
            }
            None => self
                .file_level
                .iter()
                .any(|(_, rule_set)| rule_set.contains(rule_id)),
        }
    }
}

pub fn is_next_line_directive(line: &str) -> bool {
    line.trim_start().starts_with(NEXT_LINE_DIRECTIVE)
}

/// Line indices covered by a `# noqa-next-line:` directive at `directive_idx`.
///
/// Stacked directives all target the first line after them. When that line
/// starts an element (a table, a block, a drawer, a heading with its
/// metadata), the whole element is covered: a comment cannot be put inside
/// it. A directive written inside one, in a drawer for instance, covers the
/// next line only.
fn next_element_lines(lines: &[String], starts: &[usize], directive_idx: usize) -> Vec<usize> {
    let target = (directive_idx + 1..lines.len()).find(|&idx| !is_next_line_directive(&lines[idx]));
    let Some(target_idx) = target else {
        return vec![];
    };

    if starts[target_idx] != target_idx {
        return vec![target_idx];
    }

    (target_idx..lines.len())
        .take_while(|&idx| starts[idx] == target_idx)
        .collect()
}

fn parse_rule_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|entry| entry.trim().to_string())
        .filter(|rule_id| !rule_id.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(src: &str) -> Vec<String> {
        src.lines().map(String::from).collect()
    }

    #[test]
    fn no_noqa_no_suppression() {
        let noqa_map = NoqaMap::from_lines(&lines("some text\nother text\n"));
        assert!(!noqa_map.is_disabled("ORG001", Some(1)));
        assert!(!noqa_map.is_disabled("ORG001", None));
    }

    #[test]
    fn inline_disables_rule_for_line() {
        let noqa_map = NoqaMap::from_lines(&lines("text  # noqa: ORG001\nother text\n"));
        assert!(noqa_map.is_disabled("ORG001", Some(1)));
        assert!(!noqa_map.is_disabled("ORG001", Some(2)));
    }

    #[test]
    fn quoted_directive_is_not_a_directive() {
        let content = "Write =# noqa: ORG001, ORG002= here.\n=a= # noqa: ORG001\n";
        let noqa_map = NoqaMap::from_lines(&lines(content));
        let disabled = [1, 2].map(|line_no| noqa_map.is_disabled("ORG001", Some(line_no)));
        assert_eq!(disabled, [false, true]);
    }

    #[test]
    fn inline_does_not_affect_other_rules() {
        let noqa_map = NoqaMap::from_lines(&lines("text  # noqa: ORG001\n"));
        assert!(!noqa_map.is_disabled("ORG002", Some(1)));
    }

    #[test]
    fn multiple_rules_in_one_directive() {
        let noqa_map = NoqaMap::from_lines(&lines("text  # noqa: ORG001, ORG002\n"));
        assert!(noqa_map.is_disabled("ORG001", Some(1)));
        assert!(noqa_map.is_disabled("ORG002", Some(1)));
        assert!(!noqa_map.is_disabled("ORG003", Some(1)));
    }

    #[test]
    fn file_level_disables_from_line() {
        let noqa_map = NoqaMap::from_lines(&lines("line1\nline2\n# noqa: ORG001\nline4\n"));
        assert!(!noqa_map.is_disabled("ORG001", Some(1)));
        assert!(!noqa_map.is_disabled("ORG001", Some(2)));
        assert!(noqa_map.is_disabled("ORG001", Some(3)));
        assert!(noqa_map.is_disabled("ORG001", Some(4)));
    }

    #[test]
    fn file_level_does_not_affect_other_rules() {
        let noqa_map = NoqaMap::from_lines(&lines("# noqa: ORG001\n"));
        assert!(!noqa_map.is_disabled("ORG002", Some(1)));
    }

    #[test]
    fn file_level_violation_suppressed() {
        let noqa_map = NoqaMap::from_lines(&lines("# noqa: ORG010\n"));
        assert!(noqa_map.is_disabled("ORG010", None));
    }

    #[test]
    fn file_level_violation_not_suppressed_by_inline() {
        let noqa_map = NoqaMap::from_lines(&lines("text  # noqa: ORG010\n"));
        assert!(!noqa_map.is_disabled("ORG010", None));
    }

    #[test]
    fn next_line_directive_disables_following_line_only() {
        let noqa_map = NoqaMap::from_lines(&lines("# noqa-next-line: ORG005\nlong\nother\n"));
        let disabled = [1, 2, 3].map(|line_no| noqa_map.is_disabled("ORG005", Some(line_no)));
        assert_eq!(disabled, [false, true, false]);
    }

    #[test]
    fn stacked_next_line_directives_target_same_line() {
        let noqa_map = NoqaMap::from_lines(&lines(
            "# noqa-next-line: ORG005\n# noqa-next-line: ORG002\ntext\n",
        ));
        let disabled = [("ORG005", 3), ("ORG002", 3), ("ORG005", 2)]
            .map(|(rule_id, line_no)| noqa_map.is_disabled(rule_id, Some(line_no)));
        assert_eq!(disabled, [true, true, false]);
    }

    #[test]
    fn next_line_directive_covers_whole_table() {
        let noqa_map = NoqaMap::from_lines(&lines("# noqa-next-line: ORG012\n|a|\n|b|\ntext\n"));
        let disabled = [2, 3, 4].map(|line_no| noqa_map.is_disabled("ORG012", Some(line_no)));
        assert_eq!(disabled, [true, true, false]);
    }

    #[test]
    fn next_line_directive_covers_whole_block() {
        let content = "# noqa-next-line: ORG005\n#+BEGIN_SRC\ncode\n#+END_SRC\ntext\n";
        let noqa_map = NoqaMap::from_lines(&lines(content));
        let disabled = [2, 3, 4, 5].map(|line_no| noqa_map.is_disabled("ORG005", Some(line_no)));
        assert_eq!(disabled, [true, true, true, false]);
    }

    #[test]
    fn next_line_directive_covers_heading_metadata() {
        let content =
            "# noqa-next-line: ORG002\n* H\nSCHEDULED: x\n:PROPERTIES:\n:ID: 1\n:END:\ntext\n";
        let noqa_map = NoqaMap::from_lines(&lines(content));
        let disabled =
            [2, 3, 4, 5, 6, 7].map(|line_no| noqa_map.is_disabled("ORG002", Some(line_no)));
        assert_eq!(disabled, [true, true, true, true, true, false]);
    }

    #[test]
    fn next_line_directive_inside_drawer_covers_next_line_only() {
        let content = ":LOGBOOK:\n# noqa-next-line: ORG005\n- long\n- other\n:END:\n";
        let noqa_map = NoqaMap::from_lines(&lines(content));
        let disabled = [3, 4].map(|line_no| noqa_map.is_disabled("ORG005", Some(line_no)));
        assert_eq!(disabled, [true, false]);
    }

    #[test]
    fn next_line_directive_is_not_file_level() {
        let noqa_map = NoqaMap::from_lines(&lines("# noqa-next-line: ORG010\ntext\n"));
        assert!(!noqa_map.is_disabled("ORG010", None));
    }
}
