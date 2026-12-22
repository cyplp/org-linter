//! Inline markup of a line of Org text: verbatim, code and bracket links.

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
pub fn verbatim_markup_end(line: &str, pos: usize) -> Option<usize> {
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

/// Parts of a line that Emacs hides, links showing their description only
/// (`org-link-descriptive`).
pub fn hidden_link_ranges(line: &str) -> Vec<Range<usize>> {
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
        visible: description_start..description_end,
        end: description_end + "]]".len(),
    })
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

    /// The line as Emacs displays it.
    fn displayed(line: &str) -> String {
        let hidden = hidden_link_ranges(line);
        line.char_indices()
            .filter(|(idx, _)| !hidden.iter().any(|range| range.contains(idx)))
            .map(|(_, ch)| ch)
            .collect()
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
        ];

        let results = cases.map(|(line, _)| displayed(line));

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

        assert_eq!(lines.map(displayed), lines.map(str::to_string));
    }
}
