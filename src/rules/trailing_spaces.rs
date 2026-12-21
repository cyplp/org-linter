use super::{FixStage, Fixable, Rule};
use crate::{document::Document, noqa::NoqaMap, violation::Violation};

/// ORG002 – No trailing whitespace.
pub struct TrailingSpaces;

impl Rule for TrailingSpaces {
    fn id(&self) -> &str {
        "ORG002"
    }
    fn description(&self) -> &str {
        "No trailing spaces"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let line_kinds = doc.line_kinds();
        doc.lines
            .iter()
            .enumerate()
            .filter(|(line_idx, _)| !line_kinds[*line_idx].is_verbatim())
            .filter(|(_, line)| line.ends_with([' ', '\t']))
            .map(|(line_idx, _)| Violation::new(self.id(), line_idx + 1, "Trailing whitespace"))
            .collect()
    }

    fn as_fixable(&self) -> Option<&dyn Fixable> {
        Some(self)
    }
}

impl Fixable for TrailingSpaces {
    fn stage(&self) -> FixStage {
        FixStage::Whitespace
    }

    fn fix(&self, doc: &mut Document, noqa: &NoqaMap) -> usize {
        let line_kinds = doc.line_kinds();
        let mut count = 0;
        for (line_idx, line) in doc.lines.iter_mut().enumerate() {
            if line_kinds[line_idx].is_verbatim() || noqa.is_disabled(self.id(), Some(line_idx + 1))
            {
                continue;
            }
            let trimmed = line.trim_end().to_string();
            if trimmed != *line {
                *line = trimmed;
                count += 1;
            }
        }
        count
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
    fn detects_trailing_space() {
        let document = doc("line one   \nline two\n");
        let expected = vec![Violation::new("ORG002", 1, "Trailing whitespace")];
        assert_eq!(TrailingSpaces.check(&document), expected);
    }

    #[test]
    fn no_false_positive() {
        let document = doc("* Heading\n\ntext\n");
        assert_eq!(TrailingSpaces.check(&document), vec![]);
    }

    #[test]
    fn fix_removes_trailing_spaces() {
        let mut document = doc("hello   \nworld  \n");
        let count = TrailingSpaces.fix(&mut document, &NoqaMap::default());
        assert_eq!(
            (count, document.lines),
            (2, vec!["hello".to_string(), "world".to_string()])
        );
    }

    #[test]
    fn ignores_trailing_spaces_in_src_block() {
        let content = "* H\n\n#+BEGIN_SRC markdown\nline break  \n#+END_SRC\n";
        let mut document = doc(content);

        assert_eq!(TrailingSpaces.check(&document), vec![]);
        assert_eq!(TrailingSpaces.fix(&mut document, &NoqaMap::default()), 0);
        assert_eq!(document.content(), content);
    }
}
