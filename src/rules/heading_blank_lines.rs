use crate::{document::Document, violation::Violation};
use super::{Rule, heading_level, heading_levels};

/// ORG006 – Headings must be preceded and followed by a blank line
/// (except at the very start/end of the file).
///
/// Org requires the planning line and the drawers of a heading to follow it
/// immediately, so the blank line is expected after this metadata instead.
pub struct HeadingBlankLines;

const PLANNING_KEYWORDS: [&str; 3] = ["SCHEDULED:", "DEADLINE:", "CLOSED:"];

fn is_planning_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    PLANNING_KEYWORDS.iter().any(|keyword| trimmed.starts_with(keyword))
}

fn is_drawer_start(line: &str) -> bool {
    let trimmed = line.trim();
    let Some(name) = trimmed.strip_prefix(':').and_then(|rest| rest.strip_suffix(':')) else {
        return false;
    };
    !name.is_empty()
        && !name.eq_ignore_ascii_case("END")
        && name.chars().all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '-')
}

fn is_drawer_end(line: &str) -> bool {
    line.trim().eq_ignore_ascii_case(":END:")
}

/// Index of the first line after the heading's planning line and drawers.
///
/// A drawer without `:END:` is not a drawer for Org, so it is not skipped.
fn first_line_after_metadata(lines: &[String], heading_idx: usize) -> usize {
    let mut line_idx = heading_idx + 1;

    if lines.get(line_idx).is_some_and(|line| is_planning_line(line)) {
        line_idx += 1;
    }

    while lines.get(line_idx).is_some_and(|line| is_drawer_start(line)) {
        let drawer_end = lines[line_idx + 1..]
            .iter()
            .position(|line| is_drawer_end(line));
        let Some(end_offset) = drawer_end else { break };
        line_idx += end_offset + 2;
    }

    line_idx
}

impl Rule for HeadingBlankLines {
    fn id(&self) -> &str { "ORG006" }
    fn description(&self) -> &str { "Headings should be surrounded by blank lines" }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let mut violations = Vec::new();
        let lines = &doc.lines;

        for (line_idx, heading) in heading_levels(doc).into_iter().enumerate() {
            if heading.is_none() {
                continue;
            }

            // Check blank line before (skip first line)
            if line_idx > 0 {
                let prev = &lines[line_idx - 1];
                if !prev.trim().is_empty() && heading_level(prev).is_none() {
                    violations.push(Violation::new(
                        self.id(),
                        line_idx + 1,
                        "Heading should be preceded by a blank line",
                    ));
                }
            }

            let next_idx = first_line_after_metadata(lines, line_idx);
            if let Some(next) = lines.get(next_idx) {
                if !next.trim().is_empty() && heading_level(next).is_none() {
                    violations.push(Violation::new(
                        self.id(),
                        line_idx + 1,
                        "Heading should be followed by a blank line",
                    ));
                }
            }
        }
        violations
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use crate::document::Document;

    fn doc(src: &str) -> Document {
        Document::from_content(PathBuf::from("test.org"), src.to_string())
    }

    #[test]
    fn well_surrounded_heading() {
        let document = doc("* Title\n\nsome text\n\n** Sub\n\nmore\n");
        assert!(HeadingBlankLines.check(&document).is_empty());
    }

    #[test]
    fn heading_at_start_no_blank_needed_before() {
        let document = doc("* Title\n\ntext\n");
        assert!(HeadingBlankLines.check(&document).is_empty());
    }

    #[test]
    fn missing_blank_after_heading() {
        let document = doc("* Title\ntext here\n");
        let violations = HeadingBlankLines.check(&document);
        assert!(!violations.is_empty());
    }

    #[test]
    fn missing_blank_before_heading() {
        let document = doc("text\n** Sub\n");
        let violations = HeadingBlankLines.check(&document);
        assert!(!violations.is_empty());
    }

    #[test]
    fn planning_line_right_after_heading_ok() {
        let document = doc("* TODO x\nSCHEDULED: <2026-12-20 Sun>\n\ntext\n");
        assert_eq!(HeadingBlankLines.check(&document), vec![]);
    }

    #[test]
    fn planning_and_drawers_right_after_heading_ok() {
        let document = doc(
            "* TODO x\nDEADLINE: <2026-12-20 Sun>\n:PROPERTIES:\n:ID: 1\n:END:\n\
             :LOGBOOK:\n- Note\n:END:\n\ntext\n",
        );
        assert_eq!(HeadingBlankLines.check(&document), vec![]);
    }

    #[test]
    fn metadata_at_end_of_file_ok() {
        let document = doc("* x\n:PROPERTIES:\n:ID: 1\n:END:\n");
        assert_eq!(HeadingBlankLines.check(&document), vec![]);
    }

    #[test]
    fn missing_blank_after_metadata() {
        let document = doc("* x\n:PROPERTIES:\n:ID: 1\n:END:\ntext\n");
        let expected = vec![Violation::new(
            "ORG006",
            1,
            "Heading should be followed by a blank line",
        )];
        assert_eq!(HeadingBlankLines.check(&document), expected);
    }

    #[test]
    fn unterminated_drawer_is_not_metadata() {
        let document = doc("* x\n:PROPERTIES:\n:ID: 1\n");
        let expected = vec![Violation::new(
            "ORG006",
            1,
            "Heading should be followed by a blank line",
        )];
        assert_eq!(HeadingBlankLines.check(&document), expected);
    }

    #[test]
    fn consecutive_headings_ok() {
        let document = doc("* A\n** B\n*** C\n");
        assert!(HeadingBlankLines.check(&document).is_empty());
    }

    #[test]
    fn ignores_headings_in_src_block() {
        let document = doc("* H\n\n#+begin_src org\n* not a heading\n#+end_src\n");
        assert_eq!(HeadingBlankLines.check(&document), vec![]);
    }
}
