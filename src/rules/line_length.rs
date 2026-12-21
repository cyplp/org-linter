use super::Rule;
use crate::{document::Document, violation::Violation};

/// ORG005 – Lines should not exceed `max_len` characters.
pub struct LineLength {
    pub max_len: usize,
}

impl Default for LineLength {
    fn default() -> Self {
        Self { max_len: 120 }
    }
}

impl Rule for LineLength {
    fn id(&self) -> &str {
        "ORG005"
    }
    fn description(&self) -> &str {
        "Line length should not exceed the maximum"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        doc.lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.chars().count() > self.max_len)
            .map(|(line_idx, line)| {
                Violation::new(
                    self.id(),
                    line_idx + 1,
                    format!(
                        "Line is {} characters (max {})",
                        line.chars().count(),
                        self.max_len
                    ),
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
    fn short_line_ok() {
        let document = doc("short\n");
        assert_eq!(LineLength::default().check(&document), vec![]);
    }

    #[test]
    fn long_line_detected() {
        let long = "x".repeat(121);
        let document = doc(&format!("{long}\n"));
        let expected = vec![Violation::new(
            "ORG005",
            1,
            "Line is 121 characters (max 120)",
        )];
        assert_eq!(LineLength::default().check(&document), expected);
    }

    #[test]
    fn custom_max() {
        let document = doc("hello world\n");
        let rule = LineLength { max_len: 5 };
        let expected = vec![Violation::new("ORG005", 1, "Line is 11 characters (max 5)")];
        assert_eq!(rule.check(&document), expected);
    }
}
