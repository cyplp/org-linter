use super::Rule;
use crate::{
    document::Document,
    line_kind::{file_property_drawer, LineKind},
    violation::Violation,
};

/// ORG008 – The first content line should be a heading or #+TITLE.
///
/// Blank lines and Org comments are not content: a file may start with a
/// licence header or the `# noqa:` directive added by `--add-noqa`. Nor is
/// the drawer holding the properties of the file, which org-roam puts at
/// the top of each note.
pub struct FirstLineHeading;

fn is_content(kind: LineKind) -> bool {
    kind != LineKind::Blank && !kind.is_comment()
}

/// A `#+` line is accepted too: a file commonly starts with `#+TITLE` and
/// other settings, or with a block.
fn is_valid_first_content(kind: LineKind) -> bool {
    matches!(
        kind,
        LineKind::Heading { .. } | LineKind::Directive | LineKind::BlockBoundary
    )
}

impl Rule for FirstLineHeading {
    fn id(&self) -> &str {
        "ORG008"
    }
    fn description(&self) -> &str {
        "First content line should be a heading or #+TITLE directive"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let line_kinds = doc.line_kinds();
        let content_search_start = file_property_drawer(&line_kinds).map_or(0, |drawer| drawer.end);
        let first_content = line_kinds[content_search_start..]
            .iter()
            .position(|kind| is_content(*kind))
            .map(|offset| content_search_start + offset);
        let Some(line_idx) = first_content else {
            return vec![];
        };

        if is_valid_first_content(line_kinds[line_idx]) {
            return vec![];
        }

        vec![Violation::new(
            self.id(),
            line_idx + 1,
            "First content line should be a heading or #+TITLE",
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
    fn heading_first_ok() {
        let document = doc("* Title\n");
        assert_eq!(FirstLineHeading.check(&document), vec![]);
    }

    #[test]
    fn title_directive_ok() {
        let document = doc("#+TITLE: My doc\n* Heading\n");
        assert_eq!(FirstLineHeading.check(&document), vec![]);
    }

    #[test]
    fn plain_text_first_flagged() {
        let document = doc("Some intro text\n* Heading\n");
        let expected = vec![Violation::new(
            "ORG008",
            1,
            "First content line should be a heading or #+TITLE",
        )];
        assert_eq!(FirstLineHeading.check(&document), expected);
    }

    #[test]
    fn empty_file_ok() {
        let document = doc("");
        assert_eq!(FirstLineHeading.check(&document), vec![]);
    }

    #[test]
    fn comments_before_heading_are_not_content() {
        let document = doc("# noqa: ORG010\n#\n  # licence header\n* Heading\n");
        assert_eq!(FirstLineHeading.check(&document), vec![]);
    }

    #[test]
    fn hash_without_space_is_content() {
        let document = doc("#tag\n* Heading\n");
        let expected = vec![Violation::new(
            "ORG008",
            1,
            "First content line should be a heading or #+TITLE",
        )];
        assert_eq!(FirstLineHeading.check(&document), expected);
    }

    #[test]
    fn file_property_drawer_is_not_content() {
        let document = doc(":PROPERTIES:\n:ID:       abc\n:END:\n#+title: Zettel\n\nSome note.\n");
        assert_eq!(FirstLineHeading.check(&document), vec![]);
    }

    #[test]
    fn content_after_file_property_drawer_is_checked() {
        let document = doc("# noqa: ORG010\n:PROPERTIES:\n:ID: abc\n:END:\nSome note.\n");
        let expected = vec![Violation::new(
            "ORG008",
            5,
            "First content line should be a heading or #+TITLE",
        )];
        assert_eq!(FirstLineHeading.check(&document), expected);
    }

    #[test]
    fn drawer_org_does_not_read_as_file_properties_is_content() {
        let document = doc("# comment\n\n:PROPERTIES:\n:ID: abc\n:END:\n#+title: Zettel\n");
        let expected = vec![Violation::new(
            "ORG008",
            3,
            "First content line should be a heading or #+TITLE",
        )];
        assert_eq!(FirstLineHeading.check(&document), expected);
    }

    #[test]
    fn text_after_comment_is_reported() {
        let document = doc("# comment\ntext\n");
        let expected = vec![Violation::new(
            "ORG008",
            2,
            "First content line should be a heading or #+TITLE",
        )];
        assert_eq!(FirstLineHeading.check(&document), expected);
    }
}
