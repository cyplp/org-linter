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

    #[test]
    fn empty_file_no_violation() {
        let document = Document::from_content("");
        assert_eq!(HasHeading.check(&document), vec![]);
    }

    #[test]
    fn only_title_directive_flagged() {
        let document = Document::from_content("#+TITLE: My doc\n\nsome text\n");
        assert_eq!(
            HasHeading.check(&document),
            vec![Violation::file_level("ORG010", "File contains no headings")]
        );
    }

    #[test]
    fn top_level_heading_ok() {
        let document = Document::from_content("* Mon titre\n\ntexte\n");
        assert_eq!(HasHeading.check(&document), vec![]);
    }

    #[test]
    fn sub_heading_only_ok() {
        let document = Document::from_content("** Sous-titre\n\ntexte\n");
        assert_eq!(HasHeading.check(&document), vec![]);
    }

    #[test]
    fn malformed_heading_not_counted() {
        // "*sans espace" is not a valid org heading
        let document = Document::from_content("*sansespace\n\ntexte\n");
        assert_eq!(
            HasHeading.check(&document),
            vec![Violation::file_level("ORG010", "File contains no headings")]
        );
    }

    #[test]
    fn plain_text_only_flagged() {
        let document = Document::from_content("just some text\nno heading here\n");
        assert_eq!(
            HasHeading.check(&document),
            vec![Violation::file_level("ORG010", "File contains no headings")]
        );
    }

    #[test]
    fn heading_in_src_block_does_not_count() {
        let document = Document::from_content("#+BEGIN_SRC org\n* H\n#+END_SRC\n");
        let expected = vec![Violation::file_level("ORG010", "File contains no headings")];
        assert_eq!(HasHeading.check(&document), expected);
    }
}
