use super::{heading_levels, Rule};
use crate::{document::Document, violation::Violation};

/// ORG010 – Every org file must contain at least one heading.
pub struct HasHeading;

impl Rule for HasHeading {
    fn id(&self) -> &str {
        "ORG010"
    }
    fn description(&self) -> &str {
        "File must contain at least one heading"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        if doc.lines.is_empty() {
            return vec![];
        }
        if heading_levels(doc).iter().any(Option::is_some) {
            return vec![];
        }
        vec![Violation::file_level(
            self.id(),
            "File contains no headings",
        )]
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
    fn empty_file_no_violation() {
        let document = doc("");
        assert_eq!(HasHeading.check(&document), vec![]);
    }

    #[test]
    fn only_title_directive_flagged() {
        let document = doc("#+TITLE: My doc\n\nsome text\n");
        assert_eq!(
            HasHeading.check(&document),
            vec![Violation::file_level("ORG010", "File contains no headings")]
        );
    }

    #[test]
    fn top_level_heading_ok() {
        let document = doc("* Mon titre\n\ntexte\n");
        assert_eq!(HasHeading.check(&document), vec![]);
    }

    #[test]
    fn sub_heading_only_ok() {
        let document = doc("** Sous-titre\n\ntexte\n");
        assert_eq!(HasHeading.check(&document), vec![]);
    }

    #[test]
    fn malformed_heading_not_counted() {
        // "*sans espace" is not a valid org heading
        let document = doc("*sansespace\n\ntexte\n");
        assert_eq!(
            HasHeading.check(&document),
            vec![Violation::file_level("ORG010", "File contains no headings")]
        );
    }

    #[test]
    fn plain_text_only_flagged() {
        let document = doc("just some text\nno heading here\n");
        assert_eq!(
            HasHeading.check(&document),
            vec![Violation::file_level("ORG010", "File contains no headings")]
        );
    }

    #[test]
    fn heading_in_src_block_does_not_count() {
        let document = doc("#+BEGIN_SRC org\n* H\n#+END_SRC\n");
        let expected = vec![Violation::file_level("ORG010", "File contains no headings")];
        assert_eq!(HasHeading.check(&document), expected);
    }
}
