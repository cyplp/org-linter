use super::{FixStage, Fixable, Rule};
use crate::{document::Document, line_kind::trim_line_end, noqa::NoqaMap, violation::Violation};

/// ORG002 – No trailing whitespace, except the space of an empty heading.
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
            .filter(|(_, line)| trim_line_end(line) != *line)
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
            let trimmed = trim_line_end(line).to_string();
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

    #[test]
    fn detects_trailing_space() {
        let document = Document::from_content("line one   \nline two\n");
        let expected = vec![Violation::new("ORG002", 1, "Trailing whitespace")];
        assert_eq!(TrailingSpaces.check(&document), expected);
    }

    #[test]
    fn no_false_positive() {
        let document = Document::from_content("* Heading\n\ntext\n");
        assert_eq!(TrailingSpaces.check(&document), vec![]);
    }

    #[test]
    fn fix_removes_trailing_spaces() {
        let mut document = Document::from_content("hello   \nworld  \n");
        let count = TrailingSpaces.fix(&mut document, &NoqaMap::default());
        assert_eq!(
            (count, document.lines),
            (2, vec!["hello".to_string(), "world".to_string()])
        );
    }

    #[test]
    fn empty_headings_keep_the_space_that_makes_them() {
        let mut document = Document::from_content("* A\n** \n:PROPERTIES:\n:ID: 1\n:END:\n*  \t\n");

        let expected = vec![Violation::new("ORG002", 6, "Trailing whitespace")];
        assert_eq!(TrailingSpaces.check(&document), expected);

        let count = TrailingSpaces.fix(&mut document, &NoqaMap::default());
        assert_eq!(
            (count, document.content()),
            (1, "* A\n** \n:PROPERTIES:\n:ID: 1\n:END:\n* \n".to_string())
        );
    }

    #[test]
    fn no_break_spaces_are_text() {
        // Without its last character, Org would read `TODO` as a keyword.
        let content = "* TODO\u{a0}\n";
        let mut document = Document::from_content(content);

        assert_eq!(TrailingSpaces.check(&document), vec![]);
        assert_eq!(TrailingSpaces.fix(&mut document, &NoqaMap::default()), 0);
        assert_eq!(document.content(), content);
    }

    #[test]
    fn ignores_trailing_spaces_in_src_block() {
        let content = "* H\n\n#+BEGIN_SRC markdown\nline break  \n#+END_SRC\n";
        let mut document = Document::from_content(content);

        assert_eq!(TrailingSpaces.check(&document), vec![]);
        assert_eq!(TrailingSpaces.fix(&mut document, &NoqaMap::default()), 0);
        assert_eq!(document.content(), content);
    }
}
