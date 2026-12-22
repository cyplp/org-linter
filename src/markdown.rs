//! Markdown syntax left in Org text, usually pasted: links, bold and fenced
//! code blocks.

use std::ops::Range;

use crate::inline_markup::{bracket_link_end, escape_link_path, raw_markup_end};
use crate::line_kind::LineKind;

const MIN_FENCE_LENGTH: usize = 3;
const BOLD_MARKER: &str = "**";

/// Links that Org opens as they are.
const URL_PREFIXES: [&str; 5] = ["http://", "https://", "ftp://", "mailto:", "file:"];

/// Paths, which Org recognizes without a prefix.
const PATH_PREFIXES: [&str; 3] = ["./", "../", "/"];

/// Files whose name alone tells a link from `array[index](argument)`.
const DOCUMENT_EXTENSIONS: [&str; 2] = [".md", ".org"];

/// Org constructs that a parenthesis may follow: `[fn:1](see below)`.
const ORG_BRACKET_PREFIXES: [&str; 2] = ["fn:", "cite"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkdownKind {
    Link,
    Image,
    Bold,
}

/// Markdown markup inside a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownSpan {
    pub kind: MarkdownKind,
    pub range: Range<usize>,
    /// The same in Org, when nothing is lost or guessed.
    pub org_form: Option<String>,
}

/// Fenced code block, its lines being indices in the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fence {
    pub start_idx: usize,
    /// `None` when no fence closes it before the next heading.
    pub end_idx: Option<usize>,
}

struct MarkdownLink<'line> {
    text: &'line str,
    target: &'line str,
    has_title: bool,
    end: usize,
}

/// The Markdown markup of a line of Org text, from left to right.
///
/// ```
/// use org_linter::markdown::{markdown_spans, MarkdownKind, MarkdownSpan};
///
/// let expected = MarkdownSpan {
///     kind: MarkdownKind::Link,
///     range: 4..28,
///     org_form: Some("[[https://a.org][the doc]]".to_string()),
/// };
/// assert_eq!(markdown_spans("See [the doc](https://a.org)."), [expected]);
/// ```
pub fn markdown_spans(line: &str) -> Vec<MarkdownSpan> {
    let mut spans = Vec::new();
    let mut open_bold_end = None;
    let mut pos = 0;

    while let Some(ch) = line[pos..].chars().next() {
        let skipped_end = bracket_link_end(line, pos)
            .or_else(|| raw_markup_end(line, pos))
            .or_else(|| backquoted_end(line, pos));
        if let Some(end) = skipped_end {
            pos = end;
            continue;
        }

        if let Some(link) = markdown_link(line, pos) {
            let before = line[..pos].chars().next_back();
            spans.push(link_span(&link, pos, before));
            pos = link.end;
            continue;
        }

        // The content of bold text is read too: it may hold links.
        if open_bold_end == Some(pos) {
            open_bold_end = None;
            pos += BOLD_MARKER.len();
            continue;
        }

        if open_bold_end.is_none() {
            if let Some(content_end) = bold_content_end(line, pos) {
                spans.push(MarkdownSpan {
                    kind: MarkdownKind::Bold,
                    range: pos..content_end + BOLD_MARKER.len(),
                    org_form: None,
                });
                open_bold_end = Some(content_end);
                pos += BOLD_MARKER.len();
                continue;
            }
        }

        pos += ch.len_utf8();
    }

    spans
}

/// End of the Markdown link starting at `pos`, if one does.
pub(crate) fn markdown_link_end(line: &str, pos: usize) -> Option<usize> {
    markdown_link(line, pos).map(|link| link.end)
}

/// `` `code` `` is code for Markdown: what it holds is not markup.
fn backquoted_end(line: &str, pos: usize) -> Option<usize> {
    let content = line[pos..].strip_prefix('`')?;
    content.find('`').map(|length| pos + 1 + length + 1)
}

/// The `[text](target)` starting at `pos`. The target must look like one:
/// brackets followed by a parenthesis are common in plain text.
fn markdown_link(line: &str, pos: usize) -> Option<MarkdownLink<'_>> {
    let after_bracket = line[pos..].strip_prefix('[')?;
    let text_length = after_bracket.find(['[', ']'])?;
    let (text, after_text) = after_bracket.split_at(text_length);
    let is_org_construct = ORG_BRACKET_PREFIXES
        .iter()
        .any(|prefix| text.starts_with(prefix));
    if text.trim().is_empty() || is_org_construct {
        return None;
    }

    let destination = after_text.strip_prefix("](")?;
    let destination_length = parenthesized_length(destination)?;
    let (target, title) = match destination[..destination_length].split_once(' ') {
        Some((target, title)) => (target, title.trim()),
        None => (&destination[..destination_length], ""),
    };
    let is_title = title.is_empty() || title.starts_with(['"', '\'']);
    if !is_title || !is_link_target(target) {
        return None;
    }

    Some(MarkdownLink {
        text: text.trim(),
        target,
        has_title: !title.is_empty(),
        end: pos + "[".len() + text_length + "](".len() + destination_length + ")".len(),
    })
}

/// Length of what precedes the parenthesis closing `text`, those of a URL
/// such as `wiki/Rust_(langage)` being paired.
fn parenthesized_length(text: &str) -> Option<usize> {
    let mut depth = 0;
    for (idx, ch) in text.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' if depth == 0 => return Some(idx),
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

fn has_prefix(target: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| target.starts_with(prefix))
}

fn is_document_name(target: &str) -> bool {
    DOCUMENT_EXTENSIONS
        .iter()
        .any(|extension| target.ends_with(extension))
}

fn is_link_target(target: &str) -> bool {
    has_prefix(target, &URL_PREFIXES)
        || has_prefix(target, &PATH_PREFIXES)
        || (target.starts_with('#') && target.len() > 1)
        || is_document_name(target)
}

fn link_span(link: &MarkdownLink, start: usize, before: Option<char>) -> MarkdownSpan {
    let is_image = before == Some('!');
    // After a bracket, the Org link would not be read as one.
    let is_convertible = !is_image && before != Some('[') && !link.has_title;

    MarkdownSpan {
        kind: if is_image {
            MarkdownKind::Image
        } else {
            MarkdownKind::Link
        },
        range: start..link.end,
        org_form: is_convertible
            .then(|| org_target(link.target))
            .flatten()
            .map(|target| format!("[[{}][{}]]", escape_link_path(&target), link.text)),
    }
}

/// The target of the same link in Org. `None` when it would not lead to the
/// same place: an anchor is made from a heading by the Markdown renderer, and
/// Org does not decode the `%20` of file names.
fn org_target(target: &str) -> Option<String> {
    let is_web_url = has_prefix(target, &URL_PREFIXES) && !target.starts_with("file:");
    if is_web_url {
        return Some(target.to_string());
    }

    if target.contains(['#', '%']) {
        None
    } else if has_prefix(target, &PATH_PREFIXES) || target.starts_with("file:") {
        Some(target.to_string())
    } else {
        Some(format!("file:{target}"))
    }
}

/// End of the content of the `**bold**` starting at `pos`, closing marker
/// excluded. Neither a power (`2**3**4`) nor a glob (`src/**/a/**`) is one.
fn bold_content_end(line: &str, pos: usize) -> Option<usize> {
    let content_start = pos + BOLD_MARKER.len();
    let content = line[pos..].strip_prefix(BOLD_MARKER)?;
    let can_open = line[..pos]
        .chars()
        .next_back()
        .is_none_or(|before| before.is_whitespace() || "([{\"'«|-–—:".contains(before))
        && content
            .chars()
            .next()
            .is_some_and(|first| !first.is_whitespace() && !matches!(first, '*' | '/'));
    if !can_open {
        return None;
    }

    content
        .match_indices(BOLD_MARKER)
        .map(|(length, _)| content_start + length)
        .find(|&content_end| {
            let last = line[..content_end].chars().next_back();
            let after = line[content_end + BOLD_MARKER.len()..].chars().next();
            last.is_some_and(|last| !last.is_whitespace())
                && after.is_none_or(|after| !after.is_alphanumeric() && !matches!(after, '*' | '/'))
        })
}

/// Backquotes and info string of a line that opens or closes a fenced block.
fn fence_marker(line: &str) -> Option<(usize, &str)> {
    let trimmed = line.trim();
    let info = trimmed.trim_start_matches('`');
    let length = trimmed.len() - info.len();
    // ```` ```x``` ```` on one line is inline code.
    (length >= MIN_FENCE_LENGTH && !info.contains('`')).then_some((length, info.trim()))
}

/// The Markdown fenced blocks of a document, outside the blocks of Org. As a
/// block of Org, they do not go past a heading.
pub fn find_fences(lines: &[String], kinds: &[LineKind]) -> Vec<Fence> {
    let mut fences = Vec::new();
    // Where a search gave up, and the length of the fence it looked for: from
    // there on, a longer one would not be found either. Looking for it again
    // from each opening would be quadratic.
    let mut failed_search: Option<(usize, usize)> = None;
    let mut line_idx = 0;

    while line_idx < lines.len() {
        let marker = fence_marker(&lines[line_idx]).filter(|_| !kinds[line_idx].is_verbatim());
        let Some((length, _)) = marker else {
            line_idx += 1;
            continue;
        };

        let is_known_unclosed = failed_search
            .is_some_and(|(end_idx, min_length)| line_idx < end_idx && length >= min_length);
        let end_idx = if is_known_unclosed {
            None
        } else {
            let section_end = (line_idx + 1..lines.len())
                .find(|&idx| kinds[idx].heading_level().is_some() || closes(&lines[idx], length))
                .unwrap_or(lines.len());
            let is_closed =
                section_end < lines.len() && kinds[section_end].heading_level().is_none();
            if !is_closed {
                failed_search = Some((section_end, length));
            }
            is_closed.then_some(section_end)
        };

        fences.push(Fence {
            start_idx: line_idx,
            end_idx,
        });
        line_idx = end_idx.unwrap_or(line_idx) + 1;
    }

    fences
}

fn closes(line: &str, opening_length: usize) -> bool {
    fence_marker(line).is_some_and(|(length, info)| length >= opening_length && info.is_empty())
}

impl Fence {
    pub fn contains(&self, line_idx: usize) -> bool {
        self.end_idx
            .is_some_and(|end_idx| (self.start_idx..=end_idx).contains(&line_idx))
    }

    /// The lines of the same block in Org. `None` when the fence is not
    /// closed, holds a block of Org, or has more than a language as info
    /// string.
    pub fn org_lines(&self, lines: &[String], kinds: &[LineKind]) -> Option<Vec<String>> {
        let end_idx = self.end_idx?;
        let code_range = self.start_idx + 1..end_idx;
        if kinds[code_range.clone()]
            .iter()
            .any(|kind| kind.is_verbatim())
        {
            return None;
        }

        let opening = &lines[self.start_idx];
        let (_, language) = fence_marker(opening)?;
        let is_language = language
            .chars()
            .all(|ch| ch.is_alphanumeric() || "+-_.#".contains(ch));
        if !is_language {
            return None;
        }

        // Without a language, there is nothing to color nor to run.
        let (begin, end) = if language.is_empty() {
            ("#+BEGIN_EXAMPLE".to_string(), "#+END_EXAMPLE")
        } else {
            (format!("#+BEGIN_SRC {language}"), "#+END_SRC")
        };

        let mut org_lines = vec![indentation(opening).to_string() + &begin];
        org_lines.extend(lines[code_range].iter().map(|line| escape_code_line(line)));
        org_lines.push(indentation(&lines[end_idx]).to_string() + end);
        Some(org_lines)
    }
}

fn indentation(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

/// Escape a line of code as Org does (`org-escape-code-in-string`): a comma
/// before what would be a heading or a keyword.
fn escape_code_line(line: &str) -> String {
    let code = line.trim_start_matches([' ', '\t']);
    let unescaped = code.trim_start_matches(',');
    if unescaped.starts_with('*') || unescaped.starts_with("#+") {
        format!("{},{code}", &line[..line.len() - code.len()])
    } else {
        line.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;

    /// Markup of a line, with its Org form.
    fn found(line: &str) -> Vec<(MarkdownKind, &str, Option<String>)> {
        markdown_spans(line)
            .into_iter()
            .map(|span| (span.kind, &line[span.range], span.org_form))
            .collect()
    }

    #[test]
    fn links_are_converted() {
        let cases = [
            ("[a b](https://a.org)", "[[https://a.org][a b]]"),
            (
                "[Rust](https://a.org/Rust_(langage))",
                "[[https://a.org/Rust_(langage)][Rust]]",
            ),
            ("[é](https://a.org/[x])", "[[https://a.org/\\[x\\]][é]]"),
            ("[me](mailto:a@b.org)", "[[mailto:a@b.org][me]]"),
            ("[x](../img/a.png)", "[[../img/a.png][x]]"),
            ("[notes](notes.md)", "[[file:notes.md][notes]]"),
        ];

        let forms = cases.map(|(line, _)| found(line));

        let expected =
            cases.map(|(line, form)| vec![(MarkdownKind::Link, line, Some(form.to_string()))]);
        assert_eq!(forms, expected);
    }

    #[test]
    fn links_that_org_would_read_otherwise_are_only_reported() {
        let cases = [
            (MarkdownKind::Link, "[a](#anchor)"),
            (MarkdownKind::Link, "[a](./b.md#anchor)"),
            (MarkdownKind::Link, "[a](my%20notes.md)"),
            (MarkdownKind::Link, "[a](https://a.org \"title\")"),
        ];

        let forms = cases.map(|(_, line)| found(line));

        assert_eq!(forms, cases.map(|(kind, line)| vec![(kind, line, None)]));
        assert_eq!(
            found("![a](https://a.org/a.png)"),
            vec![(MarkdownKind::Image, "[a](https://a.org/a.png)", None)]
        );
    }

    #[test]
    fn bold_is_reported_with_the_links_it_holds() {
        assert_eq!(
            found("(**a [b](https://b.org) c**), **d**."),
            vec![
                (MarkdownKind::Bold, "**a [b](https://b.org) c**", None),
                (
                    MarkdownKind::Link,
                    "[b](https://b.org)",
                    Some("[[https://b.org][b]]".to_string())
                ),
                (MarkdownKind::Bold, "**d**", None),
            ]
        );
    }

    #[test]
    fn plain_text_and_code_are_not_markdown() {
        let lines = [
            "array[index](argument) [1](see below) [ ](https://a.org)",
            "[fn:1](https://a.org) [cite:@a](/x) [a] (https://a.org)",
            "2**3**4 a ** b ** c src/**/a/**/b **/a/** *** **",
            "*bold* =**a**= ~[a](https://a.org)~ `**a**` `[a](https://a.org)`",
            "[[https://a.org][**a**]] [[https://a.org]](https://b.org)",
        ];

        assert_eq!(lines.map(found), [(); 5].map(|_| vec![]));
    }

    fn fences(content: &str) -> Vec<(usize, Option<usize>)> {
        let document = Document::from_content(content);
        find_fences(&document.lines, &document.line_kinds())
            .into_iter()
            .map(|fence| (fence.start_idx, fence.end_idx))
            .collect()
    }

    #[test]
    fn fences_are_delimited_like_markdown_does() {
        let content = concat!(
            "```sh\nls\n```\n",
            "````\n```\n````\n",
            "``` inline ```\n",
            "#+BEGIN_EXAMPLE\n```\n#+END_EXAMPLE\n",
            "```\nunclosed\n* H\n",
            "```\n```\n",
        );

        assert_eq!(
            fences(content),
            vec![(0, Some(2)), (3, Some(5)), (10, None), (13, Some(14))]
        );
    }

    #[test]
    fn many_unclosed_fences_are_found_quickly() {
        let line_count = 100_000;
        assert_eq!(fences(&"```sh\n".repeat(line_count)).len(), line_count);
    }

    #[test]
    fn code_is_escaped_like_org_does() {
        // Expected values given by Emacs: `org-escape-code-in-string`.
        let lines = ["* a", "  * b", "#+x", " ,#+y", "**c", "# z", "a * b"];

        let expected = [",* a", "  ,* b", ",#+x", " ,,#+y", ",**c", "# z", "a * b"];
        assert_eq!(lines.map(escape_code_line), expected.map(String::from));
    }
}
