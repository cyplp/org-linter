use std::collections::HashMap;

use super::Rule;
use crate::{
    document::Document,
    line_kind::{is_drawer_end, is_drawer_start, is_property_drawer_start, VERBATIM_BLOCKS},
    violation::Violation,
};

const DRAWER_END: &str = ":END:";
const DYNAMIC_BLOCK_END: &str = "#+END:";

/// ORG015 – Blocks and drawers must be closed.
///
/// Org reads an unclosed one as plain text, without a warning: code is
/// exported as prose, properties are lost. A heading closes nothing but ends
/// the section, so a line of code starting with `* ` cuts its block in two.
///
/// The structure is read here as Org does, not from the `LineKind` of the
/// lines. Those keep a block cut by a heading verbatim up to its end line, so
/// that `--fix` does not rewrite what is meant to be code.
pub struct UnclosedStructure;

/// Line opening a block or a drawer.
struct Opening {
    /// Line closing it, in uppercase.
    end_marker: String,
    /// Whether Org looks for no other block or drawer inside.
    is_opaque: bool,
}

/// Block or drawer that Org does not find the end of.
struct Unclosed {
    line_idx: usize,
    end_marker: String,
    /// End line found too late, after a heading.
    has_late_end: bool,
}

/// Lines that bound blocks and drawers, in order. Looked up instead of read
/// again from each opening: that would be quadratic when nothing is closed.
struct Bounds {
    end_lines: HashMap<String, Vec<usize>>,
    heading_lines: Vec<usize>,
}

impl Bounds {
    fn new(lines: &[String]) -> Self {
        let mut end_lines: HashMap<String, Vec<usize>> = HashMap::new();
        let mut heading_lines = Vec::new();

        for (line_idx, line) in lines.iter().enumerate() {
            if is_section_start(line) {
                heading_lines.push(line_idx);
            } else if let Some(end_marker) = end_marker(line) {
                end_lines.entry(end_marker).or_default().push(line_idx);
            }
        }

        Self {
            end_lines,
            heading_lines,
        }
    }

    fn next_heading(&self, line_idx: usize) -> Option<usize> {
        first_after(&self.heading_lines, line_idx)
    }

    /// End of the structure opened at `line_idx`, before `limit_idx` and the
    /// next heading.
    fn end_of(&self, opening: &Opening, line_idx: usize, limit_idx: usize) -> Option<usize> {
        let section_end = self.next_heading(line_idx).unwrap_or(usize::MAX);
        first_after(self.end_lines.get(&opening.end_marker)?, line_idx)
            .filter(|&end_idx| end_idx < limit_idx.min(section_end))
    }
}

fn first_after(sorted_lines: &[usize], line_idx: usize) -> Option<usize> {
    let position = sorted_lines.partition_point(|&candidate| candidate <= line_idx);
    sorted_lines.get(position).copied()
}

/// Stars followed by a space. Without it, as in a line of code made of a
/// single `*`, Org sees no heading.
fn is_section_start(line: &str) -> bool {
    line.starts_with('*') && line.trim_start_matches('*').starts_with(' ')
}

fn opening(line: &str) -> Option<Opening> {
    if is_drawer_start(line) {
        return Some(Opening {
            end_marker: DRAWER_END.to_string(),
            // `:KEY:` is there a property without value, not a drawer.
            is_opaque: is_property_drawer_start(line),
        });
    }

    let upper = line.trim().to_ascii_uppercase();
    if let Some(dynamic_block) = upper.strip_prefix("#+BEGIN:") {
        let has_name = !dynamic_block.trim().is_empty();
        return has_name.then(|| Opening {
            end_marker: DYNAMIC_BLOCK_END.to_string(),
            is_opaque: false,
        });
    }

    let after_prefix = upper.strip_prefix("#+BEGIN_")?;
    let name = after_prefix.split(char::is_whitespace).next()?;
    (!name.is_empty()).then(|| Opening {
        end_marker: format!("#+END_{name}"),
        is_opaque: VERBATIM_BLOCKS.contains(&name),
    })
}

/// The line in uppercase, if it closes a block or a drawer.
fn end_marker(line: &str) -> Option<String> {
    if is_drawer_end(line) {
        return Some(DRAWER_END.to_string());
    }

    let upper = line.trim().to_ascii_uppercase();
    let is_block_end = upper == DYNAMIC_BLOCK_END
        || upper
            .strip_prefix("#+END_")
            .is_some_and(|name| !name.is_empty() && !name.contains(char::is_whitespace));
    is_block_end.then_some(upper)
}

/// The openings without end, and the end lines without opening.
fn unmatched_lines(lines: &[String], bounds: &Bounds) -> (Vec<Unclosed>, Vec<usize>) {
    let mut unclosed: Vec<Unclosed> = Vec::new();
    // Last opening of `unclosed` that waits for each end marker.
    let mut waiting: HashMap<String, usize> = HashMap::new();
    let mut stray_ends = Vec::new();
    // Ends of the structures around the current line, innermost last.
    let mut open_ends: Vec<usize> = Vec::new();
    let mut line_idx = 0;

    while line_idx < lines.len() {
        let line = &lines[line_idx];

        if open_ends.last() == Some(&line_idx) {
            open_ends.pop();
        } else if let Some(opening) = opening(line) {
            let limit_idx = open_ends.last().copied().unwrap_or(lines.len());
            match bounds.end_of(&opening, line_idx, limit_idx) {
                Some(end_idx) if opening.is_opaque => line_idx = end_idx,
                Some(end_idx) => open_ends.push(end_idx),
                None => {
                    waiting.insert(opening.end_marker.clone(), unclosed.len());
                    unclosed.push(Unclosed {
                        line_idx,
                        end_marker: opening.end_marker,
                        has_late_end: false,
                    });
                }
            }
        } else if let Some(end_marker) = end_marker(line) {
            // The end of a structure cut by a heading is the same mistake as
            // its opening: one violation is enough.
            match waiting.remove(&end_marker) {
                Some(unclosed_idx) => unclosed[unclosed_idx].has_late_end = true,
                None => stray_ends.push(line_idx),
            }
        }

        line_idx += 1;
    }

    (unclosed, stray_ends)
}

impl UnclosedStructure {
    fn unclosed_violation(
        &self,
        lines: &[String],
        bounds: &Bounds,
        unclosed: &Unclosed,
    ) -> Violation {
        let opening = lines[unclosed.line_idx]
            .split_whitespace()
            .next()
            .unwrap_or_default();
        let end_marker = &unclosed.end_marker;

        let cutting_heading = bounds
            .next_heading(unclosed.line_idx)
            .filter(|_| unclosed.has_late_end);
        let message = match cutting_heading {
            Some(heading_idx) => format!(
                "{opening} is cut by the heading of line {}, before {end_marker} (in a block, escape it: `,*`)",
                heading_idx + 1
            ),
            None => format!("{opening} is not closed by {end_marker}"),
        };
        Violation::new(self.id(), unclosed.line_idx + 1, message)
    }
}

impl Rule for UnclosedStructure {
    fn id(&self) -> &str {
        "ORG015"
    }
    fn description(&self) -> &str {
        "Blocks and drawers must be closed"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let bounds = Bounds::new(&doc.lines);
        let (unclosed, stray_ends) = unmatched_lines(&doc.lines, &bounds);

        let stray_violations = stray_ends.into_iter().map(|line_idx| {
            let message = format!("{} closes nothing", doc.lines[line_idx].trim());
            Violation::new(self.id(), line_idx + 1, message)
        });
        let mut violations: Vec<Violation> = unclosed
            .iter()
            .map(|structure| self.unclosed_violation(&doc.lines, &bounds, structure))
            .chain(stray_violations)
            .collect();
        violations.sort_by_key(|violation| violation.line);
        violations
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{all_rules, fix_all, OfflineTitleResolver, RuleSettings};
    use std::sync::Arc;

    /// Violations as `(line, message)`.
    fn violations(src: &str) -> Vec<(usize, String)> {
        UnclosedStructure
            .check(&Document::from_content(src))
            .into_iter()
            .map(|violation| (violation.line.unwrap(), violation.message))
            .collect()
    }

    fn expected(violations: &[(usize, &str)]) -> Vec<(usize, String)> {
        violations
            .iter()
            .map(|(line_no, message)| (*line_no, message.to_string()))
            .collect()
    }

    #[test]
    fn closed_structures_are_accepted() {
        // Each one is a block or a drawer for Emacs (`org-element`).
        let contents = [
            "#+BEGIN_SRC sh\nls\n#+end_src\n",
            "#+BEGIN_QUOTE\n#+BEGIN_SRC sh\nls\n#+END_SRC\n:NOTE:\nx\n:END:\n#+END_QUOTE\n",
            "#+BEGIN: clocktable :scope file\n| a |\n#+END:\n",
            "* H\n:PROPERTIES:\n:ROAM_ALIASES:\n:END:\n:LOGBOOK:\n- note\n:END:\n",
            "- a\n  #+BEGIN_SRC sh\n  ls\n  #+END_SRC\n",
            // Other markers are part of the code.
            "#+BEGIN_EXAMPLE\n#+BEGIN_SRC sh\n:foo:\n:END:\n#+END_EXAMPLE\n",
            // No line is a heading.
            "#+BEGIN_SRC sh\n*\n**bold**\n * item\n,* escaped\n#+END_SRC\n",
        ];

        let found = contents.map(violations);

        assert_eq!(found, [(); 7].map(|_| vec![]));
    }

    #[test]
    fn unclosed_structures_are_reported() {
        let content = concat!(
            "#+BEGIN_SRC sh\n",
            "ls\n",
            "#+begin_quote\n",
            ":LOGBOOK:\n",
            "#+BEGIN: clocktable\n",
            "* H\n",
            "#+BEGIN_SRC sh\n",
            "#+END_SRC\n",
        );

        assert_eq!(
            violations(content),
            expected(&[
                (1, "#+BEGIN_SRC is not closed by #+END_SRC"),
                (3, "#+begin_quote is not closed by #+END_QUOTE"),
                (4, ":LOGBOOK: is not closed by :END:"),
                (5, "#+BEGIN: is not closed by #+END:"),
            ])
        );
    }

    #[test]
    fn block_cut_by_a_heading_is_reported_once() {
        let content = "* Notes\n#+BEGIN_SRC markdown\ntext\n* item\n* item\n#+END_SRC\n";

        assert_eq!(
            violations(content),
            expected(&[(
                2,
                "#+BEGIN_SRC is cut by the heading of line 4, before #+END_SRC \
                 (in a block, escape it: `,*`)"
            )])
        );
    }

    #[test]
    fn fixes_leave_the_code_of_a_cut_block_untouched() {
        let content = "* H\n\n#+BEGIN_SRC make\n* a\n\tb  \n\n\n\n#+END_SRC\n";
        let mut document = Document::from_content(content);
        let rules = all_rules(&RuleSettings::default(), Arc::new(OfflineTitleResolver));

        let fix_count = fix_all(&rules, &mut document);

        assert_eq!((fix_count, document.content()), (0, content.to_string()));
    }

    #[test]
    fn end_lines_closing_nothing_are_reported() {
        let content = "#+BEGIN_SRC org\n#+BEGIN_SRC sh\n#+END_SRC\n#+END_SRC\n:end:\n#+END:\n";

        assert_eq!(
            violations(content),
            expected(&[
                (4, "#+END_SRC closes nothing"),
                (5, ":end: closes nothing"),
                (6, "#+END: closes nothing"),
            ])
        );
    }

    #[test]
    fn structure_cannot_end_outside_the_one_around_it() {
        let content = "#+BEGIN_QUOTE\n#+BEGIN_CENTER\nx\n#+END_QUOTE\n";

        assert_eq!(
            violations(content),
            expected(&[(2, "#+BEGIN_CENTER is not closed by #+END_CENTER")])
        );
    }

    /// Looking for the end of each one to the end of the file would take
    /// minutes.
    #[test]
    fn many_unclosed_structures_are_checked_quickly() {
        let line_count = 100_000;
        let counts = [":drawer:\n", "#+BEGIN_SRC sh\n", "#+END_SRC\n"]
            .map(|line| violations(&line.repeat(line_count)).len());

        assert_eq!(counts, [line_count; 3]);
    }
}
