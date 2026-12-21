use super::{FixStage, Fixable, Rule};
use crate::{document::Document, noqa::NoqaMap, violation::Violation};

/// ORG009 – Files should end with exactly one newline.
pub struct FileEndsNewline;

/// Number of empty lines at the end of the file beyond the final newline.
///
/// `"a\n\n"` is the lines `["a", ""]`: each trailing `""` is one extra
/// newline. A file made only of newlines keeps one line, i.e. `"\n"`.
fn trailing_empty_line_count(doc: &Document) -> usize {
    let empty_count = doc
        .lines
        .iter()
        .rev()
        .take_while(|line| line.is_empty())
        .count();
    empty_count.min(doc.lines.len() - 1)
}

impl Rule for FileEndsNewline {
    fn id(&self) -> &str {
        "ORG009"
    }
    fn description(&self) -> &str {
        "Files should end with a single newline"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        if doc.lines.is_empty() {
            return vec![];
        }
        if !doc.ends_with_newline {
            return vec![Violation::file_level(
                self.id(),
                "File does not end with a newline",
            )];
        }
        if trailing_empty_line_count(doc) > 0 {
            return vec![Violation::file_level(
                self.id(),
                "File ends with multiple newlines",
            )];
        }
        vec![]
    }

    fn as_fixable(&self) -> Option<&dyn Fixable> {
        Some(self)
    }
}

impl Fixable for FileEndsNewline {
    fn stage(&self) -> FixStage {
        FixStage::Layout
    }

    fn fix(&self, doc: &mut Document, noqa: &NoqaMap) -> usize {
        if doc.lines.is_empty() || noqa.is_disabled(self.id(), None) {
            return 0;
        }
        let extra_line_count = trailing_empty_line_count(doc);
        if doc.ends_with_newline && extra_line_count == 0 {
            return 0;
        }
        doc.lines.truncate(doc.lines.len() - extra_line_count);
        doc.ends_with_newline = true;
        1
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

    fn violations(src: &str) -> Vec<Violation> {
        FileEndsNewline.check(&doc(src))
    }

    fn fixed(src: &str) -> (usize, String) {
        let mut document = doc(src);
        let fix_count = FileEndsNewline.fix(&mut document, &NoqaMap::default());
        (fix_count, document.content())
    }

    #[test]
    fn proper_newline_ok() {
        assert_eq!(violations("* Heading\n"), vec![]);
    }

    #[test]
    fn empty_file_ok() {
        assert_eq!(violations(""), vec![]);
    }

    #[test]
    fn single_newline_file_ok() {
        assert_eq!(violations("\n"), vec![]);
    }

    #[test]
    fn missing_newline_flagged() {
        let expected = vec![Violation::file_level(
            "ORG009",
            "File does not end with a newline",
        )];
        assert_eq!(violations("* Heading"), expected);
    }

    #[test]
    fn double_newline_flagged() {
        let expected = vec![Violation::file_level(
            "ORG009",
            "File ends with multiple newlines",
        )];
        assert_eq!(violations("* Heading\n\n"), expected);
    }

    #[test]
    fn fix_adds_newline() {
        assert_eq!(fixed("* Heading"), (1, "* Heading\n".to_string()));
    }

    #[test]
    fn fix_removes_extra_newlines() {
        assert_eq!(fixed("* Heading\n\n\n"), (1, "* Heading\n".to_string()));
    }

    #[test]
    fn fix_keeps_whitespace_only_last_line() {
        assert_eq!(fixed("* Heading\n  \n"), (0, "* Heading\n  \n".to_string()));
    }

    #[test]
    fn fix_reduces_newline_only_file_to_one_newline() {
        assert_eq!(fixed("\n\n\n"), (1, "\n".to_string()));
    }

    #[test]
    fn fix_leaves_correct_file_untouched() {
        assert_eq!(fixed("* Heading\n"), (0, "* Heading\n".to_string()));
    }
}
