use super::{FixStage, Fixable, Rule};
use crate::{document::Document, line_kind::LineKind, noqa::NoqaMap, violation::Violation};

/// ORG004 – No more than `max` consecutive blank lines.
pub struct MultipleBlankLines {
    pub max: usize,
}

impl Default for MultipleBlankLines {
    fn default() -> Self {
        Self { max: 1 }
    }
}

impl Rule for MultipleBlankLines {
    fn id(&self) -> &str {
        "ORG004"
    }
    fn description(&self) -> &str {
        "No multiple consecutive blank lines"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let line_kinds = doc.line_kinds();
        let mut violations = Vec::new();
        let mut run = 0usize;

        for (line_idx, kind) in line_kinds.iter().enumerate() {
            if *kind == LineKind::Blank {
                run += 1;
                if run > self.max {
                    violations.push(Violation::new(
                        self.id(),
                        line_idx + 1,
                        format!("More than {} consecutive blank line(s)", self.max),
                    ));
                }
            } else {
                run = 0;
            }
        }
        violations
    }

    fn as_fixable(&self) -> Option<&dyn Fixable> {
        Some(self)
    }
}

impl Fixable for MultipleBlankLines {
    fn stage(&self) -> FixStage {
        FixStage::Whitespace
    }

    fn fix(&self, doc: &mut Document, noqa: &NoqaMap) -> usize {
        let line_kinds = doc.line_kinds();
        let mut fixed = Vec::with_capacity(doc.lines.len());
        let mut run = 0usize;
        let mut count = 0;

        for (line_idx, line) in doc.lines.iter().enumerate() {
            if line_kinds[line_idx] == LineKind::Blank {
                run += 1;
                if run > self.max && !noqa.is_disabled(self.id(), Some(line_idx + 1)) {
                    count += 1;
                    continue;
                }
            } else {
                run = 0;
            }
            fixed.push(line.clone());
        }

        if count > 0 {
            doc.lines = fixed;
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
    fn single_blank_ok() {
        let document = doc("a\n\nb\n");
        assert_eq!(MultipleBlankLines::default().check(&document), vec![]);
    }

    #[test]
    fn double_blank_detected() {
        let document = doc("a\n\n\nb\n");
        let expected = vec![Violation::new(
            "ORG004",
            3,
            "More than 1 consecutive blank line(s)",
        )];
        assert_eq!(MultipleBlankLines::default().check(&document), expected);
    }

    #[test]
    fn fix_collapses_blanks() {
        let mut document = doc("a\n\n\n\nb\n");
        let fix_count = MultipleBlankLines::default().fix(&mut document, &NoqaMap::default());
        assert_eq!((fix_count, document.content()), (2, "a\n\nb\n".to_string()));
    }

    #[test]
    fn ignores_blank_lines_in_src_block() {
        let content = "#+BEGIN_SRC python\ndef a():\n    pass\n\n\ndef b():\n    pass\n#+END_SRC\n";
        let mut document = doc(content);

        assert_eq!(MultipleBlankLines::default().check(&document), vec![]);
        assert_eq!(
            MultipleBlankLines::default().fix(&mut document, &NoqaMap::default()),
            0
        );
        assert_eq!(document.content(), content);
    }

    #[test]
    fn blank_lines_around_block_are_not_consecutive() {
        let document = doc("text\n\n#+BEGIN_SRC sh\n\n#+END_SRC\n\ntext\n");
        assert_eq!(MultipleBlankLines::default().check(&document), vec![]);
    }
}
