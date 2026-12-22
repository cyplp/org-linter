use super::Rule;
use std::borrow::Cow;

use crate::{
    document::Document, inline_markup::displayed_text, line_kind::LineKind, violation::Violation,
};

/// ORG005 – Lines should not exceed `max_len` characters, unless they could
/// not be broken after that.
pub struct LineLength {
    pub max_len: usize,
}

impl Default for LineLength {
    fn default() -> Self {
        Self { max_len: 120 }
    }
}

/// The line as it is read: Emacs shows the description of a link, not its
/// path, except in a block, whose content is not Org text.
fn read_text(line: &str, kind: LineKind) -> Cow<'_, str> {
    if kind.is_verbatim() {
        Cow::Borrowed(line)
    } else {
        Cow::Owned(displayed_text(line))
    }
}

/// Whether a single word, typically a URL, goes past the limit: there is no
/// space after it where the line could be broken.
fn is_unbreakable(text: &str, max_len: usize) -> bool {
    !text
        .trim_end()
        .chars()
        .skip(max_len)
        .any(char::is_whitespace)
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
            .zip(doc.line_kinds())
            .map(|(line, kind)| read_text(line, kind))
            .enumerate()
            .filter(|(_, text)| {
                text.chars().count() > self.max_len && !is_unbreakable(text, self.max_len)
            })
            .map(|(line_idx, text)| {
                Violation::new(
                    self.id(),
                    line_idx + 1,
                    format!(
                        "Line is {} characters (max {})",
                        text.chars().count(),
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
        let long = "x".repeat(119);
        let document = doc(&format!("{long} y z\n"));
        let expected = vec![Violation::new(
            "ORG005",
            1,
            "Line is 123 characters (max 120)",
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

    #[test]
    fn single_word_past_the_limit_is_allowed() {
        let rule = LineLength { max_len: 10 };
        let document =
            doc("https://a.org/page\nsee https://a.org/page  \nsee https://a.org/page b\n");

        let expected = vec![Violation::new(
            "ORG005",
            3,
            "Line is 24 characters (max 10)",
        )];
        assert_eq!(rule.check(&document), expected);
    }

    #[test]
    fn links_count_for_what_is_displayed() {
        let rule = LineLength { max_len: 10 };
        let document = doc(concat!(
            "See [[https://a.org/page][a doc]].\n",
            "See [[https://a.org/page][the doc]] there.\n",
            "=[[https://a.org/page][a b]]= c\n",
            "#+BEGIN_SRC sh\n",
            "[[ -f file && a == b ]]\n",
            "#+END_SRC\n",
        ));

        let expected = vec![
            Violation::new("ORG005", 2, "Line is 18 characters (max 10)"),
            Violation::new("ORG005", 3, "Line is 31 characters (max 10)"),
            Violation::new("ORG005", 4, "Line is 14 characters (max 10)"),
            Violation::new("ORG005", 5, "Line is 23 characters (max 10)"),
        ];
        assert_eq!(rule.check(&document), expected);
    }
}
