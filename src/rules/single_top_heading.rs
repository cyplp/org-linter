use super::{heading_levels, Rule};
use crate::{document::Document, violation::Violation};

/// ORG007 – There should be only one top-level heading per file.
pub struct SingleTopHeading;

impl Rule for SingleTopHeading {
    fn id(&self) -> &str {
        "ORG007"
    }
    fn description(&self) -> &str {
        "Only one top-level heading allowed per file"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let top_headings: Vec<usize> = heading_levels(doc)
            .into_iter()
            .enumerate()
            .filter(|(_, heading)| *heading == Some(1))
            .map(|(line_idx, _)| line_idx + 1)
            .collect();

        if top_headings.len() <= 1 {
            return vec![];
        }

        top_headings[1..]
            .iter()
            .map(|&line_no| {
                Violation::new(
                    self.id(),
                    line_no,
                    "Multiple top-level headings in the same document",
                )
            })
            .collect()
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
    fn single_top_ok() {
        let document = doc("* Title\n\n** Sub\n");
        assert_eq!(SingleTopHeading.check(&document), vec![]);
    }

    #[test]
    fn two_top_headings_flagged() {
        let document = doc("* First\n\n* Second\n");
        let expected = vec![Violation::new(
            "ORG007",
            3,
            "Multiple top-level headings in the same document",
        )];
        assert_eq!(SingleTopHeading.check(&document), expected);
    }

    #[test]
    fn ignores_headings_in_example_block() {
        let document = doc("* H\n\n#+BEGIN_EXAMPLE\n* other\n#+END_EXAMPLE\n");
        assert_eq!(SingleTopHeading.check(&document), vec![]);
    }
}
