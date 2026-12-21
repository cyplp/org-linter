use std::path::{Path, PathBuf};

/// An Org file as a list of lines.
///
/// The text is not stored: it is derived from the lines, so rules only edit
/// `lines` and the written file can never be out of date.
#[derive(Debug, Clone)]
pub struct Document {
    pub path: PathBuf,
    pub lines: Vec<String>,
    pub ends_with_newline: bool,
}

impl Document {
    pub fn from_path(path: &Path) -> std::io::Result<Self> {
        let content = std::fs::read_to_string(path)?;
        Ok(Self::from_content(path.to_path_buf(), content))
    }

    pub fn from_content(path: PathBuf, content: String) -> Self {
        let lines: Vec<String> = content.lines().map(|line| line.to_string()).collect();
        let ends_with_newline = content.ends_with('\n');
        Self { path, lines, ends_with_newline }
    }

    /// Flag, for each line, whether it belongs to a verbatim block.
    ///
    /// The content of these blocks is not Org markup (source code, export
    /// snippets) or has significant whitespace (verse), so rules must neither
    /// interpret it nor rewrite it. The `#+BEGIN_`/`#+END_` lines are flagged
    /// too: their header arguments are not Org text either.
    pub fn verbatim_line_flags(&self) -> Vec<bool> {
        let mut flags = vec![false; self.lines.len()];
        let mut line_idx = 0;

        while line_idx < self.lines.len() {
            let block_end = verbatim_block_name(&self.lines[line_idx])
                .and_then(|name| find_block_end(&self.lines, line_idx + 1, &name));

            match block_end {
                Some(end_idx) => {
                    flags[line_idx..=end_idx].fill(true);
                    line_idx = end_idx + 1;
                }
                None => line_idx += 1,
            }
        }

        flags
    }

    pub fn content(&self) -> String {
        if self.lines.is_empty() {
            return String::new();
        }
        let joined = self.lines.join("\n");
        if self.ends_with_newline {
            format!("{joined}\n")
        } else {
            joined
        }
    }
}

const VERBATIM_BLOCKS: [&str; 5] = ["SRC", "EXAMPLE", "EXPORT", "COMMENT", "VERSE"];

const BLOCK_BEGIN_PREFIX: &str = "#+BEGIN_";

fn verbatim_block_name(line: &str) -> Option<String> {
    let upper = line.trim().to_ascii_uppercase();
    let name = upper
        .strip_prefix(BLOCK_BEGIN_PREFIX)?
        .split_whitespace()
        .next()?
        .to_string();
    VERBATIM_BLOCKS.contains(&name.as_str()).then_some(name)
}

/// Org only treats `#+BEGIN_X` as a block when a matching `#+END_X` exists:
/// an unterminated one is plain text.
fn find_block_end(lines: &[String], from_idx: usize, name: &str) -> Option<usize> {
    let end_marker = format!("#+END_{name}");
    lines
        .iter()
        .skip(from_idx)
        .position(|line| line.trim().to_ascii_uppercase() == end_marker)
        .map(|offset| from_idx + offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_preserves_trailing_newline() {
        let content = "* Heading\n\nsome text\n".to_string();
        let doc = Document::from_content(PathBuf::from("test.org"), content.clone());
        assert_eq!(doc.content(), content);
    }

    #[test]
    fn roundtrip_no_trailing_newline() {
        let content = "* Heading\n\nsome text".to_string();
        let doc = Document::from_content(PathBuf::from("test.org"), content.clone());
        assert_eq!(doc.content(), content);
    }

    #[test]
    fn verbatim_flags_cover_block_and_markers() {
        let content = "text\n#+begin_src rust\ncode\n#+end_src\nafter\n".to_string();
        let doc = Document::from_content(PathBuf::from("test.org"), content);
        assert_eq!(doc.verbatim_line_flags(), vec![false, true, true, true, false]);
    }

    #[test]
    fn verbatim_flags_ignore_unterminated_block() {
        let content = "#+BEGIN_EXAMPLE\ntext\n".to_string();
        let doc = Document::from_content(PathBuf::from("test.org"), content);
        assert_eq!(doc.verbatim_line_flags(), vec![false, false]);
    }

    #[test]
    fn verbatim_flags_ignore_org_markup_blocks() {
        let content = "#+BEGIN_QUOTE\ntext\n#+END_QUOTE\n".to_string();
        let doc = Document::from_content(PathBuf::from("test.org"), content);
        assert_eq!(doc.verbatim_line_flags(), vec![false, false, false]);
    }

    #[test]
    fn verbatim_flags_need_matching_end() {
        let content = "#+BEGIN_SRC\n#+END_EXAMPLE\n#+END_SRC\n".to_string();
        let doc = Document::from_content(PathBuf::from("test.org"), content);
        assert_eq!(doc.verbatim_line_flags(), vec![true, true, true]);
    }

    #[test]
    fn lines_split_correctly() {
        let content = "line1\nline2\nline3\n".to_string();
        let doc = Document::from_content(PathBuf::from("test.org"), content);
        assert_eq!(doc.lines, vec!["line1", "line2", "line3"]);
    }
}
