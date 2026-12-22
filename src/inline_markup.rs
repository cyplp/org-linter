//! Inline markup of a line of Org text: links, and what Org does not parse as
//! text (verbatim, code, export snippets, LaTeX...).

use std::ops::Range;

/// Inline markers whose content Org does not parse: `=verbatim=`, `~code~`.
const VERBATIM_MARKERS: [char; 2] = ['=', '~'];

/// Characters allowed right before an opening emphasis marker, per Org's
/// `org-emphasis-regexp-components` (start of line and whitespace aside).
const MARKUP_PRE_CHARS: [char; 5] = ['-', '(', '\'', '"', '{'];

/// Characters allowed right after a closing emphasis marker (end of line and
/// whitespace aside).
const MARKUP_POST_CHARS: [char; 13] = [
    '-', '.', ',', ':', '!', '?', ';', '\'', '"', ')', '}', '\\', '[',
];

/// Characters that are neither letters nor digits, but that Org counts as
/// part of a word: `src_` and `call_` start nothing right after them.
const WORD_SYMBOLS: [char; 3] = ['\'', '$', '%'];

/// Characters that cannot follow the `$` opening a LaTeX fragment.
const MATH_START_EXCLUDED_CHARS: [char; 6] = [' ', '\t', ',', '.', ';', '$'];

/// Characters that cannot come before the `$` closing a LaTeX fragment.
const MATH_END_EXCLUDED_CHARS: [char; 4] = [' ', '\t', ',', '.'];

/// Symbols that, like letters and digits, cannot follow the `$` closing a
/// LaTeX fragment.
const MATH_POST_EXCLUDED_CHARS: [char; 13] = [
    '%', '&', '*', '+', '-', '/', '=', '\\', '_', '|', '~', '$', '€',
];

fn is_markup_opening(line: &str, pos: usize) -> bool {
    let previous = line[..pos].chars().next_back();
    let next = line[pos..].chars().nth(1);
    let is_valid_previous =
        previous.is_none_or(|ch| ch.is_whitespace() || MARKUP_PRE_CHARS.contains(&ch));
    let is_valid_next = next.is_some_and(|ch| !ch.is_whitespace());
    is_valid_previous && is_valid_next
}

fn is_markup_closing(line: &str, pos: usize) -> bool {
    let previous = line[..pos].chars().next_back();
    let next = line[pos..].chars().nth(1);
    let is_valid_previous = previous.is_some_and(|ch| !ch.is_whitespace());
    let is_valid_next = next.is_none_or(|ch| ch.is_whitespace() || MARKUP_POST_CHARS.contains(&ch));
    is_valid_previous && is_valid_next
}

/// End of the `=verbatim=` or `~code~` starting at `pos`, if any starts there.
fn verbatim_markup_end(line: &str, pos: usize) -> Option<usize> {
    let marker = line[pos..].chars().next()?;
    if !VERBATIM_MARKERS.contains(&marker) || !is_markup_opening(line, pos) {
        return None;
    }
    let content_start = pos + marker.len_utf8();
    line[content_start..]
        .match_indices(marker)
        .map(|(offset, _)| content_start + offset)
        .find(|&marker_pos| marker_pos > content_start && is_markup_closing(line, marker_pos))
        .map(|marker_pos| marker_pos + marker.len_utf8())
}

/// End of the markup starting at `pos` whose content Org does not parse as
/// text, if any starts there. Delimited as `org-element` does, on one line.
///
/// ```
/// use org_linter::inline_markup::raw_markup_end;
///
/// let line = "a =b= c";
/// assert_eq!([0, 2].map(|pos| raw_markup_end(line, pos)), [None, Some(5)]);
/// ```
pub fn raw_markup_end(line: &str, pos: usize) -> Option<usize> {
    let text = &line[pos..];
    let raw_length = || {
        export_snippet_length(text)
            .or_else(|| macro_length(text))
            .or_else(|| latex_command_length(text))
            .or_else(|| delimited_length(text, "\\(", "\\)"))
            .or_else(|| delimited_length(text, "\\[", "\\]"))
            .or_else(|| delimited_length(text, "$$", "$$"))
            .or_else(|| dollar_math_length(line, pos))
            .or_else(|| {
                is_word_start(line, pos)
                    .then(|| inline_src_block_length(text).or_else(|| babel_call_length(text)))
                    .flatten()
            })
            .map(|length| pos + length)
    };
    verbatim_markup_end(line, pos).or_else(raw_length)
}

fn is_word_start(line: &str, pos: usize) -> bool {
    line[..pos]
        .chars()
        .next_back()
        .is_none_or(|ch| !ch.is_alphanumeric() && !WORD_SYMBOLS.contains(&ch))
}

/// Length of the group between `opening` and `closing` that `text` starts
/// with, nested groups included.
fn paired_length(text: &str, opening: char, closing: char) -> Option<usize> {
    if !text.starts_with(opening) {
        return None;
    }

    let mut depth = 0;
    for (idx, ch) in text.char_indices() {
        if ch == opening {
            depth += 1;
        } else if ch == closing {
            depth -= 1;
            if depth == 0 {
                return Some(idx + closing.len_utf8());
            }
        }
    }
    None
}

/// Length of the text that `opening` starts and the next `closing` ends.
fn delimited_length(text: &str, opening: &str, closing: &str) -> Option<usize> {
    let content = text.strip_prefix(opening)?;
    let content_length = content.find(closing)?;
    Some(opening.len() + content_length + closing.len())
}

/// Length of the name `text` starts with, up to one of `delimiters`.
fn name_length(text: &str, delimiters: [char; 2]) -> Option<usize> {
    text.find(|ch: char| ch.is_whitespace() || delimiters.contains(&ch))
        .filter(|&length| length > 0)
}

/// `src_lang{code}` or `src_lang[headers]{code}`.
fn inline_src_block_length(text: &str) -> Option<usize> {
    let after_prefix = text.strip_prefix("src_")?;
    let after_name = &after_prefix[name_length(after_prefix, ['[', '{'])?..];
    let after_headers = &after_name[paired_length(after_name, '[', ']').unwrap_or(0)..];
    let code_length = paired_length(after_headers, '{', '}')?;
    Some(text.len() - after_headers.len() + code_length)
}

/// `call_name(arguments)`, with optional `[headers]` before and after the
/// arguments.
fn babel_call_length(text: &str) -> Option<usize> {
    let after_prefix = text.strip_prefix("call_")?;
    let after_name = &after_prefix[name_length(after_prefix, ['[', '('])?..];
    let after_headers = &after_name[paired_length(after_name, '[', ']').unwrap_or(0)..];
    let after_arguments = &after_headers[paired_length(after_headers, '(', ')')?..];
    let end_headers_length = paired_length(after_arguments, '[', ']').unwrap_or(0);
    Some(text.len() - after_arguments.len() + end_headers_length)
}

/// `@@backend:raw text@@`.
fn export_snippet_length(text: &str) -> Option<usize> {
    let after_opening = text.strip_prefix("@@")?;
    let (backend, content) = after_opening.split_once(':')?;
    let is_backend_name = !backend.is_empty()
        && backend
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-');
    if !is_backend_name {
        return None;
    }

    let content_length = content.find("@@")?;
    Some(text.len() - content.len() + content_length + "@@".len())
}

/// `{{{name}}}` or `{{{name(arguments)}}}`.
fn macro_length(text: &str) -> Option<usize> {
    let after_opening = text.strip_prefix("{{{")?;
    let after_name = after_opening
        .trim_start_matches(|ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'));
    if !after_opening.starts_with(|ch: char| ch.is_ascii_alphabetic()) {
        return None;
    }

    let closing = if after_name.starts_with('(') {
        ")}}}"
    } else {
        "}}}"
    };
    let closing_idx = after_name.find(closing)?;
    let has_only_arguments = closing_idx == 0 || after_name.starts_with('(');
    has_only_arguments.then(|| text.len() - after_name.len() + closing_idx + closing.len())
}

/// `\name`, followed by any number of `[options]` and `{arguments}`, neither
/// of which nests.
fn latex_command_length(text: &str) -> Option<usize> {
    let after_backslash = text.strip_prefix('\\')?;
    let after_name = after_backslash.trim_start_matches(|ch: char| ch.is_ascii_alphabetic());
    if after_name.len() == after_backslash.len() {
        return None;
    }

    let mut rest = after_name.strip_prefix('*').unwrap_or(after_name);
    while let Some(length) = latex_argument_length(rest) {
        rest = &rest[length..];
    }
    Some(text.len() - rest.len())
}

fn latex_argument_length(text: &str) -> Option<usize> {
    let (closing, excluded_chars): (char, &[char]) = match text.chars().next()? {
        '[' => (']', &['[', '{', '}']),
        '{' => ('}', &['{']),
        _ => return None,
    };
    let end_idx = 1 + text[1..].find(|ch| ch == closing || excluded_chars.contains(&ch))?;
    text[end_idx..].starts_with(closing).then_some(end_idx + 1)
}

/// `$math$`. Org is strict about what surrounds the dollars, so that amounts
/// of money are not read as math.
fn dollar_math_length(line: &str, pos: usize) -> Option<usize> {
    let content = line[pos..].strip_prefix('$')?;
    if line[..pos].ends_with('$') || content.starts_with(MATH_START_EXCLUDED_CHARS) {
        return None;
    }

    let content_length = content.find('$')?;
    let can_close = !content[..content_length].ends_with(MATH_END_EXCLUDED_CHARS)
        && content[content_length + 1..]
            .chars()
            .next()
            .is_none_or(|ch| !ch.is_alphanumeric() && !MATH_POST_EXCLUDED_CHARS.contains(&ch));
    can_close.then_some(content_length + 2)
}

/// What Emacs hides in a line when links show their description only
/// (`org-link-descriptive`, on by default).
pub struct HiddenMarkup {
    link_ranges: Vec<Range<usize>>,
    /// `=verbatim=` and `~code~`, where the markup of a link stays visible.
    verbatim_ranges: Vec<Range<usize>>,
}

impl HiddenMarkup {
    pub fn of_line(line: &str) -> Self {
        let link_ranges = hidden_link_ranges(line);
        // Most lines have no link, hence nothing hidden to reveal.
        let verbatim_ranges = if link_ranges.is_empty() {
            vec![]
        } else {
            let is_table_row = line.trim_start().starts_with('|');
            line.char_indices()
                .filter_map(|(start, _)| Some(start..verbatim_markup_end(line, start)?))
                // Unlike a link, verbatim text cannot span cells.
                .filter(|range| !is_table_row || !line[range.clone()].contains('|'))
                .collect()
        };

        Self {
            link_ranges,
            verbatim_ranges,
        }
    }

    pub fn is_hidden(&self, idx: usize) -> bool {
        self.link_ranges.iter().any(|range| range.contains(&idx))
            && !self
                .verbatim_ranges
                .iter()
                .any(|range| range.contains(&idx))
    }
}

/// The line as Emacs displays it, links showing their description only.
///
/// ```
/// use org_linter::inline_markup::displayed_text;
///
/// let line = "See [[https://example.org][the site]].";
/// assert_eq!(displayed_text(line), "See the site.");
/// ```
pub fn displayed_text(line: &str) -> String {
    let hidden = HiddenMarkup::of_line(line);
    line.char_indices()
        .filter(|(idx, _)| !hidden.is_hidden(*idx))
        .map(|(_, ch)| ch)
        .collect()
}

/// Parts of a line that Emacs hides, links showing their description only
/// (`org-link-descriptive`).
fn hidden_link_ranges(line: &str) -> Vec<Range<usize>> {
    let mut hidden = Vec::new();
    let mut pos = 0;

    while let Some(offset) = line[pos..].find("[[") {
        let link_start = pos + offset;
        match bracket_link(line, link_start) {
            Some(link) => {
                hidden.push(link_start..link.visible.start);
                hidden.push(link.visible.end..link.end);
                pos = link.end;
            }
            None => pos = link_start + 1,
        }
    }

    hidden
}

struct BracketLink {
    path: Range<usize>,
    /// The description, or the path of a link without one.
    visible: Range<usize>,
    end: usize,
}

/// The `[[path]]` or `[[path][description]]` starting at `start`, as
/// `org-link-bracket-re` reads it.
fn bracket_link(line: &str, start: usize) -> Option<BracketLink> {
    let path_start = start + "[[".len();
    let path_end = path_start + link_path_length(&line[path_start..])?;
    let after_path = &line[path_end..];
    if after_path.starts_with("]]") {
        return Some(BracketLink {
            path: path_start..path_end,
            visible: path_start..path_end,
            end: path_end + "]]".len(),
        });
    }

    let description = after_path.strip_prefix("][")?;
    let description_start = path_end + "][".len();
    // A description is never empty: brackets right at its start belong to it.
    let first_char_len = description.chars().next()?.len_utf8();
    let description_len = first_char_len + description[first_char_len..].find("]]")?;
    let description_end = description_start + description_len;
    Some(BracketLink {
        path: path_start..path_end,
        visible: description_start..description_end,
        end: description_end + "]]".len(),
    })
}

/// Paths of the `[[path]]` and `[[path][description]]` links of a line of Org
/// text, without the backslashes that escape their brackets.
///
/// ```
/// use org_linter::inline_markup::link_paths;
///
/// let line = "[[#setup][Setup]], [[*Title \\[a\\]]], =[[#code]]=";
/// assert_eq!(link_paths(line), ["#setup", "*Title [a]"]);
/// ```
pub fn link_paths(line: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut pos = 0;

    while let Some(ch) = line[pos..].chars().next() {
        let link = line[pos..]
            .starts_with("[[")
            .then(|| bracket_link(line, pos))
            .flatten();
        if let Some(link) = link {
            paths.push(unescape_link_path(&line[link.path]));
            pos = link.end;
        } else {
            pos = raw_markup_end(line, pos).unwrap_or(pos + ch.len_utf8());
        }
    }

    paths
}

/// Undo `escape_link_path`, as Org does (`org-link-unescape`): backslashes
/// only escape before a bracket or at the end of the path.
fn unescape_link_path(path: &str) -> String {
    let mut unescaped = String::with_capacity(path.len());
    let mut backslash_count = 0;

    for ch in path.chars() {
        if ch == '\\' {
            backslash_count += 1;
            continue;
        }

        let kept_backslash_count = if matches!(ch, '[' | ']') {
            backslash_count / 2
        } else {
            backslash_count
        };
        unescaped.push_str(&"\\".repeat(kept_backslash_count));
        unescaped.push(ch);
        backslash_count = 0;
    }

    unescaped.push_str(&"\\".repeat(backslash_count / 2));
    unescaped
}

/// End of the `[[...]]` link starting at `pos`, if one does.
pub(crate) fn bracket_link_end(line: &str, pos: usize) -> Option<usize> {
    line[pos..]
        .starts_with("[[")
        .then(|| bracket_link(line, pos))?
        .map(|link| link.end)
}

/// Escape a link path as Org does (`org-link-escape`): a backslash before
/// each bracket, after doubling the backslashes already there, so that the
/// path cannot close the `[[...]]` link early.
pub(crate) fn escape_link_path(path: &str) -> String {
    let mut escaped = String::with_capacity(path.len());
    let mut backslash_count = 0;

    for ch in path.chars() {
        if ch == '\\' {
            backslash_count += 1;
            continue;
        }

        let kept_backslash_count = if matches!(ch, '[' | ']') {
            2 * backslash_count + 1
        } else {
            backslash_count
        };
        escaped.push_str(&"\\".repeat(kept_backslash_count));
        escaped.push(ch);
        backslash_count = 0;
    }

    // Backslashes ending the path would escape the closing bracket.
    escaped.push_str(&"\\".repeat(2 * backslash_count));
    escaped
}

/// Length of the link path `text` starts with, up to the bracket closing it.
/// A path holds brackets only when escaped by a backslash.
fn link_path_length(text: &str) -> Option<usize> {
    let mut is_escaped = false;
    for (idx, ch) in text.char_indices() {
        match ch {
            _ if is_escaped => is_escaped = false,
            '\\' => is_escaped = true,
            '[' => return None,
            ']' => return (idx > 0).then_some(idx),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_markup_is_delimited_like_org_does() {
        // Checked against Emacs: `org-element-context`.
        let raw_markups = [
            "=verbatim=",
            "~code~",
            "src_sh{curl a | awk '{print $1}'}",
            "src_sh[:results raw]{curl a}",
            "call_fetch(url=\"a\")",
            "call_fetch[:var a=1](b)[:results raw]",
            "@@html:<a href=\"b\">@@",
            "{{{name}}}",
            "{{{link(a, b)}}}",
            "\\url{a}",
            "\\href[b]{c}{d}",
            "\\(a\\)",
            "\\[a\\]",
            "$$a$$",
            "$a$",
        ];

        let ends = raw_markups.map(|markup| raw_markup_end(&format!("({markup}) x"), 1));

        assert_eq!(ends, raw_markups.map(|markup| Some(1 + markup.len())));
    }

    #[test]
    fn text_close_to_raw_markup_is_text() {
        let texts = [
            "src_sh a {b}",
            "src_{a}",
            "src_sh{a",
            "call_fetch[a]",
            "@@html a@@",
            "@@html:a",
            "{{{1(a)}}}",
            "{{{name a}}}",
            "\\(a",
            "$5 and $6",
            "$ a$",
            "$a $",
        ];

        let ends = texts.map(|text| raw_markup_end(text, 0));

        assert_eq!(ends, [None; 12]);
        assert_eq!(raw_markup_end("xsrc_sh{a}", 1), None);
    }

    #[test]
    fn links_are_displayed_like_in_emacs() {
        // Expected widths given by Emacs: `org-table-align`.
        let cases = [
            (
                "a [[https://x.org][b]] c [[file:z.org][é日]] d",
                "a b c é日 d",
            ),
            ("[[https://x.org]]", "https://x.org"),
            ("[[a]]]", "a]"),
            ("[[a][b]c]]", "b]c"),
            ("[[a][[b]]]", "[b]"),
            ("[[[a][b]]]", "[b]"),
            ("[[a\\]b][c]]", "c"),
            ("[[a\\\\][b]]", "b"),
            ("=[[a][b]]= [[c][d]]", "=[[a][b]]= d"),
            ("=a | [[b][c]]=", "=a | [[b][c]]="),
            ("| =a | [[b][c]]= |", "| =a | c= |"),
        ];

        let results = cases.map(|(line, _)| displayed_text(line));

        assert_eq!(results, cases.map(|(_, expected)| expected.to_string()));
    }

    #[test]
    fn text_that_is_not_a_link_is_displayed_whole() {
        let lines = [
            "[[https://x.org][]]",
            "[[]]",
            "[[][x]]",
            "[a][b]",
            "[[a] [b]]",
            "[[a][b",
            "[[a\\\\]b][c]]",
            "<https://x.org>",
        ];

        assert_eq!(lines.map(displayed_text), lines.map(str::to_string));
    }
}
