use crate::{document::Document, noqa::NoqaMap, violation::Violation};
use super::{Rule, Fixable};

/// ORG002 – No trailing whitespace.
pub struct TrailingSpaces;

impl Rule for TrailingSpaces {
    fn id(&self) -> &str { "ORG002" }
    fn description(&self) -> &str { "No trailing spaces" }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let verbatim_flags = doc.verbatim_line_flags();
        doc.lines
            .iter()
            .enumerate()
            .filter(|(line_idx, _)| !verbatim_flags[*line_idx])
            .filter(|(_, line)| line.ends_with(|ch: char| ch == ' ' || ch == '\t'))
            .map(|(line_idx, _)| Violation::new(self.id(), line_idx + 1, "Trailing whitespace"))
            .collect()
    }
}

impl Fixable for TrailingSpaces {
    fn fix(&self, doc: &mut Document, noqa: &NoqaMap) -> usize {
        let verbatim_flags = doc.verbatim_line_flags();
        let mut count = 0;
        for (line_idx, line) in doc.lines.iter_mut().enumerate() {
            if verbatim_flags[line_idx] || noqa.is_disabled(self.id(), Some(line_idx + 1)) {
                continue;
            }
            let trimmed = line.trim_end().to_string();
            if trimmed != *line {
                *line = trimmed;
                count += 1;
            }
        }
        if count > 0 {
            doc.content = doc.to_content();
        }
        count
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
    fn detects_trailing_space() {
        let document = doc("line one   \nline two\n");
        let violations = TrailingSpaces.check(&document);
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, Some(1));
    }

    #[test]
    fn no_false_positive() {
        let document = doc("* Heading\n\ntext\n");
        assert!(TrailingSpaces.check(&document).is_empty());
    }

    #[test]
    fn fix_removes_trailing_spaces() {
        let mut document = doc("hello   \nworld  \n");
        let count = TrailingSpaces.fix(&mut document, &NoqaMap::default());
        assert_eq!(count, 2);
        assert!(TrailingSpaces.check(&document).is_empty());
    }

    #[test]
    fn ignores_trailing_spaces_in_src_block() {
        let content = "* H\n\n#+BEGIN_SRC markdown\nline break  \n#+END_SRC\n";
        let mut document = doc(content);

        assert_eq!(TrailingSpaces.check(&document), vec![]);
        assert_eq!(TrailingSpaces.fix(&mut document, &NoqaMap::default()), 0);
        assert_eq!(document.to_content(), content);
    }
}
