use super::{Fixable, Rule};
use crate::{document::Document, line_kind::LineKind, noqa::NoqaMap, violation::Violation};
use std::collections::HashMap;
use std::ops::Range;

use crate::title_resolver::HttpTitleResolver;

const URL_SCHEMES: [&str; 2] = ["http://", "https://"];

/// Punctuation that ends a sentence rather than the URL: `see https://a.org.`
const TRAILING_PUNCTUATION: [char; 6] = ['.', ',', ';', ':', '!', '?'];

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

/// Keywords whose value Org parses as text (`org-element-parsed-keywords`).
///
/// Other keywords hold raw values, such as a file name (`#+SETUPFILE`) or
/// HTML (`#+HTML_HEAD`). The exporter parses `#+TITLE`, `#+SUBTITLE`,
/// `#+AUTHOR` and `#+DATE` as well, but also copies them as written into
/// metadata: the HTML `<title>` would show the brackets of the link.
const PARSED_KEYWORDS: [&str; 1] = ["CAPTION"];

/// Name of the keyword of a `#+NAME: value` or `#+NAME[short]: value` line.
fn keyword_name(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix("#+")?;
    let name_end = rest.find([':', '['])?;
    Some(&rest[..name_end])
}

/// Lines where Org reads URLs as links of the text. Code, keyword values
/// and property values are left alone: they are raw data, read as written
/// by Org itself (`#+SETUPFILE`) or by other tools (org-roam's `ROAM_REFS`).
fn is_org_text(kind: LineKind, line: &str) -> bool {
    match kind {
        LineKind::Directive => keyword_name(line).is_some_and(|name| {
            PARSED_KEYWORDS
                .iter()
                .any(|parsed| name.eq_ignore_ascii_case(parsed))
        }),
        LineKind::Property => false,
        _ => !kind.is_verbatim(),
    }
}

fn starts_with_url(text: &str) -> bool {
    URL_SCHEMES.iter().any(|scheme| text.starts_with(scheme))
}

fn url_length(text: &str) -> usize {
    let raw_end = text
        .find(|ch: char| {
            ch.is_whitespace() || matches!(ch, '"' | '\'' | '>' | '<' | ')' | ',' | ']')
        })
        .unwrap_or(text.len());
    text[..raw_end].trim_end_matches(TRAILING_PUNCTUATION).len()
}

fn bracket_link_end(line: &str, pos: usize) -> Option<usize> {
    if !line[pos..].starts_with("[[") {
        return None;
    }
    line[pos + 2..]
        .find("]]")
        .map(|offset| pos + 2 + offset + 2)
}

/// `<https://...>` is Org's angle link syntax: already a link.
fn angle_link_end(line: &str, pos: usize) -> Option<usize> {
    let rest = line[pos..].strip_prefix('<')?;
    if !starts_with_url(rest) {
        return None;
    }
    rest.find('>').map(|offset| pos + 1 + offset + 1)
}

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

/// End of a span starting at `pos` whose URLs are not bare: an existing
/// link, or inline verbatim/code that must stay untouched.
fn ignored_span_end(line: &str, pos: usize) -> Option<usize> {
    bracket_link_end(line, pos)
        .or_else(|| angle_link_end(line, pos))
        .or_else(|| verbatim_markup_end(line, pos))
}

fn bare_url_ranges(line: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut pos = 0;
    while pos < line.len() {
        if let Some(span_end) = ignored_span_end(line, pos) {
            pos = span_end;
            continue;
        }
        if starts_with_url(&line[pos..]) {
            let url_end = pos + url_length(&line[pos..]);
            ranges.push(pos..url_end);
            pos = url_end;
            continue;
        }
        pos += line[pos..].chars().next().map_or(1, char::len_utf8);
    }
    ranges
}

fn domain_from_url(url: &str) -> String {
    let without_scheme = url
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(without_scheme)
        .to_string()
}

/// Make a page title usable as an Org link description.
///
/// Brackets would close the `[[url][description]]` link early, and a title
/// spanning several lines would split the link: Org links fit on one line.
fn sanitize_description(title: &str) -> String {
    title
        .replace('[', "(")
        .replace(']', ")")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Port through which ORG013 gets a description for the links it creates.
///
/// Fetching a page is infrastructure: keeping it behind this trait lets the
/// rule run offline and be tested without network.
pub trait TitleResolver: Send + Sync {
    /// Title of the page at `url`, or `None` when it cannot be obtained.
    fn resolve(&self, url: &str) -> Option<String>;
}

pub struct BareUrl {
    resolver: Box<dyn TitleResolver>,
}

impl BareUrl {
    pub fn new(resolver: Box<dyn TitleResolver>) -> Self {
        Self { resolver }
    }

    /// Link description for `url`: the page title, or the domain when the
    /// title is unavailable or empty once sanitized.
    fn describe(&self, url: &str) -> String {
        self.resolver
            .resolve(url)
            .map(|title| sanitize_description(&title))
            .filter(|description| !description.is_empty())
            .unwrap_or_else(|| domain_from_url(url))
    }

    fn link_bare_urls(&self, line: &str, cache: &mut HashMap<String, String>) -> String {
        let mut result = String::new();
        let mut copied_until = 0;

        for range in bare_url_ranges(line) {
            let url = &line[range.clone()];
            let description = cache
                .entry(url.to_string())
                .or_insert_with(|| self.describe(url));

            result.push_str(&line[copied_until..range.start]);
            result.push_str(&format!("[[{url}][{description}]]"));
            copied_until = range.end;
        }

        result.push_str(&line[copied_until..]);
        result
    }
}

impl Default for BareUrl {
    fn default() -> Self {
        Self::new(Box::new(HttpTitleResolver::default()))
    }
}

impl Rule for BareUrl {
    fn id(&self) -> &str {
        "ORG013"
    }
    fn description(&self) -> &str {
        "HTTP/HTTPS URLs must be wrapped in org-mode markup links"
    }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let line_kinds = doc.line_kinds();
        doc.lines
            .iter()
            .enumerate()
            .flat_map(|(line_idx, line)| {
                if !is_org_text(line_kinds[line_idx], line) {
                    return vec![];
                }
                bare_url_ranges(line)
                    .into_iter()
                    .map(move |range| {
                        Violation::new(
                            self.id(),
                            line_idx + 1,
                            format!("Bare URL: {}", &line[range]),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    fn as_fixable(&self) -> Option<&dyn Fixable> {
        Some(self)
    }
}

impl Fixable for BareUrl {
    fn fix(&self, doc: &mut Document, noqa: &NoqaMap) -> usize {
        let mut cache = HashMap::new();
        let mut count = 0;

        let line_kinds = doc.line_kinds();

        for (line_idx, line) in doc.lines.iter_mut().enumerate() {
            if !is_org_text(line_kinds[line_idx], line) {
                continue;
            }
            if noqa.is_disabled(self.id(), Some(line_idx + 1)) {
                continue;
            }
            if bare_url_ranges(line).is_empty() {
                continue;
            }
            let fixed = self.link_bare_urls(line, &mut cache);
            if fixed != *line {
                *line = fixed;
                count += 1;
            }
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

    /// Resolver answering the same title for every URL, without network.
    struct FixedTitle(Option<&'static str>);

    impl TitleResolver for FixedTitle {
        fn resolve(&self, _url: &str) -> Option<String> {
            self.0.map(str::to_string)
        }
    }

    fn fixed_with_title(src: &str, title: Option<&'static str>) -> Vec<String> {
        let mut document = doc(src);
        BareUrl::new(Box::new(FixedTitle(title))).fix(&mut document, &NoqaMap::default());
        document.lines
    }

    #[test]
    fn no_violations_when_all_linked() {
        let document = doc("See [[https://example.com][Example]] for details.\n");
        assert_eq!(BareUrl::default().check(&document), vec![]);
    }

    #[test]
    fn bare_http_detected() {
        let document = doc("Visit http://example.com today.\n");
        assert_eq!(
            BareUrl::default().check(&document),
            vec![Violation::new("ORG013", 1, "Bare URL: http://example.com")]
        );
    }

    #[test]
    fn bare_https_detected() {
        let document = doc("See https://example.com for more.\n");
        assert_eq!(
            BareUrl::default().check(&document),
            vec![Violation::new("ORG013", 1, "Bare URL: https://example.com")]
        );
    }

    #[test]
    fn multiple_bare_urls_same_line() {
        let document = doc("Go to https://a.com and https://b.com.\n");
        let expected = vec![
            Violation::new("ORG013", 1, "Bare URL: https://a.com"),
            Violation::new("ORG013", 1, "Bare URL: https://b.com"),
        ];
        assert_eq!(BareUrl::default().check(&document), expected);
    }

    #[test]
    fn linked_url_not_detected() {
        let document = doc("[[https://example.com][Example site]]\n");
        assert_eq!(BareUrl::default().check(&document), vec![]);
    }

    #[test]
    fn url_only_link_not_detected() {
        let document = doc("[[https://example.com]]\n");
        assert_eq!(BareUrl::default().check(&document), vec![]);
    }

    #[test]
    fn domain_from_url_strips_scheme_and_path() {
        assert_eq!(
            domain_from_url("https://www.example.com/path/to/page"),
            "www.example.com"
        );
        assert_eq!(domain_from_url("http://example.com"), "example.com");
    }

    #[test]
    fn domain_from_url_with_query_and_fragment() {
        assert_eq!(
            domain_from_url("https://example.com?foo=bar"),
            "example.com"
        );
        assert_eq!(
            domain_from_url("https://example.com#section"),
            "example.com"
        );
    }

    #[test]
    fn keyword_and_property_values_are_left_untouched() {
        let src = "#+SETUPFILE: https://example.com/theme.setup\n\
                   #+HTML_HEAD: <link rel=\"stylesheet\" href=\"https://example.com/s.css\" />\n\
                   #+TITLE: Notes on https://example.com\n\
                   * H\n:PROPERTIES:\n:ROAM_REFS: https://example.com/paper\n:END:\n";

        let violations = BareUrl::default().check(&doc(src));
        let fixed_lines = fixed_with_title(src, Some("Title"));

        assert_eq!((violations, fixed_lines), (vec![], doc(src).lines));
    }

    #[test]
    fn caption_is_org_text() {
        let src = "#+caption[Short]: Source: https://example.com/fig\n| a |\n";

        let violations = BareUrl::default().check(&doc(src));
        let fixed_lines = fixed_with_title(src, Some("Figure"));

        let expected_lines = vec![
            "#+caption[Short]: Source: [[https://example.com/fig][Figure]]".to_string(),
            "| a |".to_string(),
        ];
        assert_eq!(
            (violations, fixed_lines),
            (
                vec![Violation::new(
                    "ORG013",
                    1,
                    "Bare URL: https://example.com/fig"
                )],
                expected_lines
            )
        );
    }

    #[test]
    fn url_in_code_block_not_detected() {
        let document = doc("#+BEGIN_SRC rust\nhttps://example.com\n#+END_SRC\n");
        assert_eq!(BareUrl::default().check(&document), vec![]);
    }

    #[test]
    fn url_in_example_block_not_detected() {
        let document = doc("#+BEGIN_EXAMPLE\nhttps://example.com\n#+END_EXAMPLE\n");
        assert_eq!(BareUrl::default().check(&document), vec![]);
    }

    #[test]
    fn url_outside_code_block_detected() {
        let document = doc("https://example.com\n#+BEGIN_SRC rust\n#+END_SRC\n");
        assert_eq!(
            BareUrl::default().check(&document),
            vec![Violation::new("ORG013", 1, "Bare URL: https://example.com")]
        );
    }

    fn bare_urls(src: &str) -> Vec<Violation> {
        BareUrl::default().check(&doc(src))
    }

    fn bare_url_violation(url: &str) -> Violation {
        Violation::new("ORG013", 1, format!("Bare URL: {url}"))
    }

    #[test]
    fn trailing_punctuation_is_not_part_of_url() {
        let expected = vec![
            bare_url_violation("https://a.org"),
            bare_url_violation("https://b.org/page"),
            bare_url_violation("https://c.org"),
            bare_url_violation("https://d.org"),
        ];
        assert_eq!(
            bare_urls("See https://a.org. Or https://b.org/page, https://c.org! https://d.org?\n"),
            expected
        );
    }

    #[test]
    fn query_ending_with_equal_sign_is_kept() {
        assert_eq!(
            bare_urls("https://x.org/?q=\n"),
            vec![bare_url_violation("https://x.org/?q=")]
        );
    }

    #[test]
    fn urls_in_verbatim_and_code_are_ignored() {
        assert_eq!(
            bare_urls("Use =https://c.com= or ~https://d.com~.\n"),
            vec![]
        );
    }

    #[test]
    fn equal_sign_inside_word_is_not_verbatim() {
        assert_eq!(
            bare_urls("url=https://e.com\n"),
            vec![bare_url_violation("https://e.com")]
        );
    }

    #[test]
    fn unclosed_verbatim_marker_does_not_hide_url() {
        assert_eq!(
            bare_urls("=https://f.com and more\n"),
            vec![bare_url_violation("https://f.com")]
        );
    }

    #[test]
    fn angle_links_are_ignored() {
        assert_eq!(bare_urls("See <https://d.com> here.\n"), vec![]);
    }

    #[test]
    fn fix_leaves_angle_links_and_verbatim_untouched() {
        let content = "See <https://d.com> and =https://c.com=.\n";
        let mut document = doc(content);

        assert_eq!(
            BareUrl::default().fix(&mut document, &NoqaMap::default()),
            0
        );
        assert_eq!(document.content(), content);
    }

    #[test]
    fn fix_uses_resolved_title() {
        let lines = fixed_with_title("See https://example.com/a for info.\n", Some("Example"));
        assert_eq!(
            lines,
            vec!["See [[https://example.com/a][Example]] for info."]
        );
    }

    #[test]
    fn fix_falls_back_to_domain_without_title() {
        let lines = fixed_with_title("See https://example.com/a for info.\n", None);
        assert_eq!(
            lines,
            vec!["See [[https://example.com/a][example.com]] for info."]
        );
    }

    #[test]
    fn fix_keeps_trailing_punctuation_outside_link() {
        let lines = fixed_with_title("See https://example.com/.\n", None);
        assert_eq!(lines, vec!["See [[https://example.com/][example.com]]."]);
    }

    #[test]
    fn fix_replaces_brackets_in_title() {
        let lines = fixed_with_title("https://a.org\n", Some("[RFC] Foo [draft]"));
        assert_eq!(lines, vec!["[[https://a.org][(RFC) Foo (draft)]]"]);
    }

    #[test]
    fn fix_joins_multiline_title() {
        let lines = fixed_with_title("https://a.org\n", Some("\n  Multi\n  line   title\n"));
        assert_eq!(lines, vec!["[[https://a.org][Multi line title]]"]);
    }

    #[test]
    fn fix_falls_back_to_domain_for_blank_title() {
        let lines = fixed_with_title("https://a.org/x\n", Some("  \n "));
        assert_eq!(lines, vec!["[[https://a.org/x][a.org]]"]);
    }
}
