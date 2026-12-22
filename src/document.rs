use std::path::Path;

use crate::line_kind::{classify_lines, LineKind};

/// UTF-8 byte order mark, which some Windows editors put at the start of a
/// file. Emacs hides it from Org: it must not hide the first heading here.
const BYTE_ORDER_MARK: &str = "\u{FEFF}";

/// Line ending of a file, kept when it is written back: otherwise a single
/// fix would rewrite every line of a Windows file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineEnding {
    Lf,
    CrLf,
}

impl LineEnding {
    /// Ending of the first line. As with rustfmt or ruff, a file mixing
    /// both gets the first one when it is written back.
    fn detect(text: &str) -> Self {
        match text.find('\n') {
            Some(newline_idx) if text[..newline_idx].ends_with('\r') => Self::CrLf,
            _ => Self::Lf,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
        }
    }
}

/// An Org file as a list of lines.
///
/// The text is not stored: it is derived from the lines, so rules only edit
/// `lines` and the written file can never be out of date. Lines hold neither
/// the line ending nor the byte order mark, which rules must not see, but
/// which are written back as they were read.
#[derive(Debug, Clone)]
pub struct Document {
    pub lines: Vec<String>,
    pub ends_with_newline: bool,
    line_ending: LineEnding,
    has_byte_order_mark: bool,
}

impl Document {
    pub fn from_path(path: &Path) -> std::io::Result<Self> {
        let content = std::fs::read_to_string(path)?;
        Ok(Self::from_content(&content))
    }

    /// Read a document from its text.
    ///
    /// ```
    /// use org_linter::document::Document;
    ///
    /// let document = Document::from_content("* H\r\nText");
    ///
    /// assert_eq!(
    ///     (document.lines, document.ends_with_newline),
    ///     (vec!["* H".to_string(), "Text".to_string()], false)
    /// );
    /// ```
    pub fn from_content(content: &str) -> Self {
        let (has_byte_order_mark, text) = match content.strip_prefix(BYTE_ORDER_MARK) {
            Some(text) => (true, text),
            None => (false, content),
        };

        Self {
            lines: text.lines().map(str::to_string).collect(),
            ends_with_newline: text.ends_with('\n'),
            line_ending: LineEnding::detect(text),
            has_byte_order_mark,
        }
    }

    /// Kind of each line, computed from the current lines.
    pub fn line_kinds(&self) -> Vec<LineKind> {
        classify_lines(&self.lines)
    }

    /// The text to write back, with the line endings of the original.
    ///
    /// ```
    /// use org_linter::document::Document;
    ///
    /// let mut document = Document::from_content("* H\r\nText\r\n");
    /// document.lines[1] = "Fixed".to_string();
    ///
    /// assert_eq!(document.content(), "* H\r\nFixed\r\n");
    /// ```
    pub fn content(&self) -> String {
        let line_ending = self.line_ending.as_str();
        let mut content = String::new();

        if self.has_byte_order_mark {
            content.push_str(BYTE_ORDER_MARK);
        }

        content.push_str(&self.lines.join(line_ending));
        if self.ends_with_newline && !self.lines.is_empty() {
            content.push_str(line_ending);
        }

        content
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_preserves_trailing_newline() {
        let content = "* Heading\n\nsome text\n";
        let doc = Document::from_content(content);
        assert_eq!(doc.content(), content);
    }

    #[test]
    fn roundtrip_no_trailing_newline() {
        let content = "* Heading\n\nsome text";
        let doc = Document::from_content(content);
        assert_eq!(doc.content(), content);
    }

    fn owned(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|line| line.to_string()).collect()
    }

    #[test]
    fn crlf_is_kept_out_of_lines_and_written_back() {
        let content = "* H\r\n\r\ntext\r\n";
        let doc = Document::from_content(content);
        assert_eq!(
            (doc.lines.clone(), doc.content()),
            (owned(&["* H", "", "text"]), content.to_string())
        );
    }

    #[test]
    fn inserted_lines_follow_the_file_line_ending() {
        let mut doc = Document::from_content("* H\r\ntext\r\n");
        doc.lines.insert(1, String::new());
        assert_eq!(doc.content(), "* H\r\n\r\ntext\r\n");
    }

    #[test]
    fn mixed_line_endings_follow_the_first_one() {
        // As rustfmt and ruff do: a fixed file gets one line ending.
        assert_eq!(
            Document::from_content("a\r\nb\nc\r\n").content(),
            "a\r\nb\r\nc\r\n"
        );
    }

    #[test]
    fn byte_order_mark_is_kept_out_of_lines_and_written_back() {
        let content = "\u{FEFF}* Title\n";
        let doc = Document::from_content(content);
        assert_eq!(
            (doc.lines.clone(), doc.line_kinds(), doc.content()),
            (
                owned(&["* Title"]),
                vec![LineKind::Heading { level: 1 }],
                content.to_string()
            )
        );
    }

    #[test]
    fn byte_order_mark_alone_is_written_back() {
        assert_eq!(Document::from_content("\u{FEFF}").content(), "\u{FEFF}");
    }

    #[test]
    fn lines_split_correctly() {
        let content = "line1\nline2\nline3\n";
        let doc = Document::from_content(content);
        assert_eq!(doc.lines, vec!["line1", "line2", "line3"]);
    }
}
