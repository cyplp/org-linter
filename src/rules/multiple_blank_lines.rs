use crate::{document::Document, noqa::NoqaMap, violation::Violation};
use super::{Rule, Fixable};

/// ORG004 – No more than `max` consecutive blank lines.
pub struct MultipleBlankLines {
    pub max: usize,
}

impl Default for MultipleBlankLines {
    fn default() -> Self { Self { max: 1 } }
}

impl Rule for MultipleBlankLines {
    fn id(&self) -> &str { "ORG004" }
    fn description(&self) -> &str { "No multiple consecutive blank lines" }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let verbatim_flags = doc.verbatim_line_flags();
        let mut violations = Vec::new();
        let mut run = 0usize;

        for (line_idx, line) in doc.lines.iter().enumerate() {
            if !verbatim_flags[line_idx] && line.trim().is_empty() {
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
    fn fix(&self, doc: &mut Document, noqa: &NoqaMap) -> usize {
        let verbatim_flags = doc.verbatim_line_flags();
        let mut fixed = Vec::with_capacity(doc.lines.len());
        let mut run = 0usize;
        let mut count = 0;

        for (line_idx, line) in doc.lines.iter().enumerate() {
            if !verbatim_flags[line_idx] && line.trim().is_empty() {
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
    use std::path::PathBuf;
    use crate::document::Document;

    fn doc(src: &str) -> Document {
        Document::from_content(PathBuf::from("test.org"), src.to_string())
    }

    #[test]
    fn single_blank_ok() {
        let document = doc("a\n\nb\n");
        assert!(MultipleBlankLines::default().check(&document).is_empty());
    }

    #[test]
    fn double_blank_detected() {
        let document = doc("a\n\n\nb\n");
        let violations = MultipleBlankLines::default().check(&document);
        assert_eq!(violations.len(), 1);
    }

    #[test]
    fn fix_collapses_blanks() {
        let mut document = doc("a\n\n\n\nb\n");
        let fix_count = MultipleBlankLines::default().fix(&mut document, &NoqaMap::default());
        assert_eq!(fix_count, 2);
        assert!(MultipleBlankLines::default().check(&document).is_empty());
    }

    #[test]
    fn ignores_blank_lines_in_src_block() {
        let content = "#+BEGIN_SRC python\ndef a():\n    pass\n\n\ndef b():\n    pass\n#+END_SRC\n";
        let mut document = doc(content);

        assert_eq!(MultipleBlankLines::default().check(&document), vec![]);
        assert_eq!(MultipleBlankLines::default().fix(&mut document, &NoqaMap::default()), 0);
        assert_eq!(document.content(), content);
    }

    #[test]
    fn blank_lines_around_block_are_not_consecutive() {
        let document = doc("text\n\n#+BEGIN_SRC sh\n\n#+END_SRC\n\ntext\n");
        assert_eq!(MultipleBlankLines::default().check(&document), vec![]);
    }
}
