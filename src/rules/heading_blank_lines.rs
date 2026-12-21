use crate::{document::Document, line_kind::LineKind, violation::Violation};
use super::Rule;

/// ORG006 – Headings must be preceded and followed by a blank line
/// (except at the very start/end of the file).
///
/// Org requires the planning line and the drawers of a heading to follow it
/// immediately, so the blank line is expected after this metadata instead.
pub struct HeadingBlankLines;

/// Index of the first line after the heading's planning line and drawers.
fn first_line_after_metadata(line_kinds: &[LineKind], heading_idx: usize) -> usize {
    let mut line_idx = heading_idx + 1;

    if line_kinds.get(line_idx) == Some(&LineKind::Planning) {
        line_idx += 1;
    }

    while line_kinds.get(line_idx) == Some(&LineKind::DrawerStart) {
        // Drawers do not nest: the start is closed by the next `:END:`,
        // which the classification guarantees to exist.
        let end_offset = line_kinds[line_idx..]
            .iter()
            .position(|kind| *kind == LineKind::DrawerEnd)
            .unwrap_or(line_kinds.len() - line_idx);
        line_idx += end_offset + 1;
    }

    line_idx
}

/// A heading does not need a blank line next to a blank line or another
/// heading.
fn is_separator(kind: LineKind) -> bool {
    kind == LineKind::Blank || kind.heading_level().is_some()
}

impl Rule for HeadingBlankLines {
    fn id(&self) -> &str { "ORG006" }
    fn description(&self) -> &str { "Headings should be surrounded by blank lines" }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let mut violations = Vec::new();
        let line_kinds = doc.line_kinds();

        for (line_idx, kind) in line_kinds.iter().enumerate() {
            if kind.heading_level().is_none() {
                continue;
            }

            let previous_kind = line_idx.checked_sub(1).map(|previous_idx| line_kinds[previous_idx]);
            if previous_kind.is_some_and(|previous| !is_separator(previous)) {
                violations.push(Violation::new(
                    self.id(),
                    line_idx + 1,
                    "Heading should be preceded by a blank line",
                ));
            }

            let next_kind = line_kinds.get(first_line_after_metadata(&line_kinds, line_idx));
            if next_kind.is_some_and(|next| !is_separator(*next)) {
                violations.push(Violation::new(
                    self.id(),
                    line_idx + 1,
                    "Heading should be followed by a blank line",
                ));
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
