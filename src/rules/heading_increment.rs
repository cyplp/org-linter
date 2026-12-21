use super::{heading_levels, Rule};
use crate::{document::Document, violation::Violation};

/// ORG001 – Heading levels must increment by at most one at a time.
pub struct HeadingIncrement;

impl Rule for HeadingIncrement {
    fn id(&self) -> &str {
        "ORG001"
    }
    fn description(&self) -> &str {
        "Heading levels should only increment by one level at a time"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let mut violations = Vec::new();
        let mut prev_level: Option<usize> = None;

        for (line_idx, heading) in heading_levels(doc).into_iter().enumerate() {
            if let Some(level) = heading {
                if let Some(prev) = prev_level {
                    if level > prev + 1 {
                        violations.push(Violation::new(
                            self.id(),
                            line_idx + 1,
                            format!("Heading jumped from level {prev} to level {level}"),
                        ));
                    }
                }
                prev_level = Some(level);
            }
        }
        violations
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;
    use std::path::PathBuf;

    fn doc(src: &str) -> Document {
        Document::from_content(PathBuf::from("test.org"), src.to_string())
    }

    #[test]
    fn valid_increments() {
        let document = doc("* H1\n** H2\n*** H3\n** back\n* top\n");
        assert_eq!(HeadingIncrement.check(&document), vec![]);
    }

    #[test]
    fn skip_level_detected() {
        let document = doc("* H1\n*** H3 skipped\n");
        let expected = vec![Violation::new(
            "ORG001",
            2,
            "Heading jumped from level 1 to level 3",
        )];
        assert_eq!(HeadingIncrement.check(&document), expected);
    }

    #[test]
    fn going_back_is_ok() {
        let document = doc("* A\n** B\n*** C\n* D\n");
        assert_eq!(HeadingIncrement.check(&document), vec![]);
    }

    #[test]
    fn ignores_headings_in_src_block() {
        let document = doc("* A\n#+BEGIN_SRC org\n*** deep\n#+END_SRC\n");
        assert_eq!(HeadingIncrement.check(&document), vec![]);
    }
}
