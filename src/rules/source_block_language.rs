use super::Rule;
use crate::{document::Document, line_kind::LineKind, violation::Violation};

const SOURCE_BLOCK_START: &str = "#+BEGIN_SRC";

/// ORG025 – Source blocks must name their language.
///
/// Without it, Org neither highlights the code nor runs it. It also takes the
/// first word for the language whatever it is, so that an option written there
/// is lost.
pub struct SourceBlockLanguage;

/// What follows `#+BEGIN_SRC` on the line opening a source block.
fn source_block_arguments(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    let (keyword, arguments) = trimmed
        .split_once(char::is_whitespace)
        .unwrap_or((trimmed, ""));
    keyword
        .eq_ignore_ascii_case(SOURCE_BLOCK_START)
        .then_some(arguments)
}

/// Whether the word is a switch (`-n`, `+n`) or a header argument
/// (`:results`), which come after the language.
fn is_option(word: &str) -> bool {
    word.starts_with(['-', '+', ':'])
}

/// What is wrong with the language given in the arguments of a source block.
fn language_problem(arguments: &str) -> Option<String> {
    match arguments.split_whitespace().next() {
        None => Some(
            "Source block without language: add one, or use #+BEGIN_EXAMPLE for plain text"
                .to_string(),
        ),
        Some(word) if is_option(word) => Some(format!(
            "Source block without language: Org reads {word} as its language"
        )),
        Some(_) => None,
    }
}

impl Rule for SourceBlockLanguage {
    fn id(&self) -> &str {
        "ORG025"
    }
    fn description(&self) -> &str {
        "Source blocks must name their language"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let kinds = doc.line_kinds();
        doc.lines
            .iter()
            .enumerate()
            // The other kinds are the text of a block, or a block that is not
            // closed: ORG015 reports it.
            .filter(|&(line_idx, _)| kinds[line_idx] == LineKind::BlockBoundary)
            .filter_map(|(line_idx, line)| {
                let message = language_problem(source_block_arguments(line)?)?;
                Some(Violation::new(self.id(), line_idx + 1, message))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn violations(src: &str) -> Vec<Violation> {
        SourceBlockLanguage.check(&Document::from_content(src))
    }

    #[test]
    fn blocks_without_language_are_reported() {
        let content = concat!(
            "#+BEGIN_SRC\nls\n#+END_SRC\n",
            "- item\n  #+begin_src  \n  ls\n  #+end_src\n",
            "#+begin_src -n sh\nls\n#+end_src\n",
            "#+begin_src\t:results output\nls\n#+end_src\n",
        );

        let missing =
            "Source block without language: add one, or use #+BEGIN_EXAMPLE for plain text";
        let expected = vec![
            Violation::new("ORG025", 1, missing),
            Violation::new("ORG025", 5, missing),
            Violation::new(
                "ORG025",
                8,
                "Source block without language: Org reads -n as its language",
            ),
            Violation::new(
                "ORG025",
                11,
                "Source block without language: Org reads :results as its language",
            ),
        ];
        assert_eq!(violations(content), expected);
    }

    #[test]
    fn other_blocks_are_accepted() {
        let content = concat!(
            "#+BEGIN_SRC c++ -n :results output\nint a;\n#+END_SRC\n",
            "#+BEGIN_EXAMPLE\n#+BEGIN_SRC\n#+END_EXAMPLE\n",
            "#+BEGIN_QUOTE\ntext\n#+END_QUOTE\n",
            "#+BEGIN_SRC\nnot closed\n",
        );
        assert_eq!(violations(content), vec![]);
    }
}
