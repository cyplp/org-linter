use crate::{document::Document, noqa::NoqaMap, violation::Violation};
use super::{Rule, Fixable};
use std::collections::HashMap;
use std::ops::Range;
use std::time::Duration;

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
const MARKUP_POST_CHARS: [char; 13] = ['-', '.', ',', ':', '!', '?', ';', '\'', '"', ')', '}', '\\', '['];

fn starts_with_url(text: &str) -> bool {
    URL_SCHEMES.iter().any(|scheme| text.starts_with(scheme))
}

fn url_length(text: &str) -> usize {
    let raw_end = text
        .find(|ch: char| ch.is_whitespace() || matches!(ch, '"' | '\'' | '>' | '<' | ')' | ',' | ']'))
        .unwrap_or(text.len());
    text[..raw_end].trim_end_matches(TRAILING_PUNCTUATION).len()
}

fn bracket_link_end(line: &str, pos: usize) -> Option<usize> {
    if !line[pos..].starts_with("[[") {
        return None;
    }
    line[pos + 2..].find("]]").map(|offset| pos + 2 + offset + 2)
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
    let is_valid_previous = previous.is_none_or(|ch| ch.is_whitespace() || MARKUP_PRE_CHARS.contains(&ch));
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
    let without_scheme = url.trim_start_matches("https://").trim_start_matches("http://");
    without_scheme.split(|ch| matches!(ch, '/' | '?' | '#')).next().unwrap_or(without_scheme).to_string()
}

fn decode_entities(text: &str) -> String {
    text.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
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

fn extract_title(html: &str) -> Option<String> {
    // ASCII lowercasing keeps byte offsets identical to `html`, so the
    // indices found below can slice the original text. `to_lowercase` would
    // not: some characters change byte length (e.g. `İ`).
    let lower = html.to_ascii_lowercase();
    let tag_start = lower.find("<title")?;
    let content_start = lower[tag_start..].find('>')? + tag_start + 1;
    let content_end = lower[content_start..].find("</title>")? + content_start;
    let title = sanitize_description(&decode_entities(&html[content_start..content_end]));
    if title.is_empty() { None } else { Some(title) }
}

fn fetch_description(url: &str, client: &reqwest::blocking::Client, timeout: Duration) -> String {
    client.get(url)
        .timeout(timeout)
        .send()
        .ok()
        .filter(|resp| resp.status().is_success())
        .and_then(|resp| resp.text().ok())
        .and_then(|html| extract_title(&html))
        .unwrap_or_else(|| domain_from_url(url))
}

fn fix_line(
    line: &str,
    client: &reqwest::blocking::Client,
    timeout: Duration,
    cache: &mut HashMap<String, String>,
) -> String {
    let mut result = String::new();
    let mut copied_until = 0;

    for range in bare_url_ranges(line) {
        let url = &line[range.clone()];
        let description = cache
            .entry(url.to_string())
            .or_insert_with(|| fetch_description(url, client, timeout));

        result.push_str(&line[copied_until..range.start]);
        result.push_str(&format!("[[{url}][{description}]]"));
        copied_until = range.end;
    }

    result.push_str(&line[copied_until..]);
    result
}

pub struct BareUrl {
    pub timeout_secs: u64,
}

impl Default for BareUrl {
    fn default() -> Self { Self { timeout_secs: 3 } }
}

impl Rule for BareUrl {
    fn id(&self) -> &str { "ORG013" }
    fn description(&self) -> &str { "HTTP/HTTPS URLs must be wrapped in org-mode markup links" }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let verbatim_flags = doc.verbatim_line_flags();
        doc.lines.iter().enumerate().flat_map(|(line_idx, line)| {
            if verbatim_flags[line_idx] {
                return vec![];
            }
            bare_url_ranges(line).into_iter().map(move |range| {
                Violation::new(self.id(), line_idx + 1, format!("Bare URL: {}", &line[range]))
            }).collect::<Vec<_>>()
        }).collect()
    }

    fn as_fixable(&self) -> Option<&dyn Fixable> {
        Some(self)
    }
}

impl Fixable for BareUrl {
    fn fix(&self, doc: &mut Document, noqa: &NoqaMap) -> usize {
        let timeout = Duration::from_secs(self.timeout_secs);
        let client = reqwest::blocking::Client::new();
        let mut cache = HashMap::new();
        let mut count = 0;

        let verbatim_flags = doc.verbatim_line_flags();

        for (line_idx, line) in doc.lines.iter_mut().enumerate() {
            if verbatim_flags[line_idx] { continue; }
            if noqa.is_disabled(self.id(), Some(line_idx + 1)) { continue; }
            if bare_url_ranges(line).is_empty() { continue; }
            let fixed = fix_line(line, &client, timeout, &mut cache);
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
    use std::path::PathBuf;
    use crate::document::Document;

    fn doc(src: &str) -> Document {
        Document::from_content(PathBuf::from("test.org"), src.to_string())
    }

    #[test]
    fn no_violations_when_all_linked() {
        let document = doc("See [[https://example.com][Example]] for details.\n");
        assert!(BareUrl::default().check(&document).is_empty());
    }

    #[test]
    fn bare_http_detected() {
        let document = doc("Visit http://example.com today.\n");
        let violations = BareUrl::default().check(&document);
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, Some(1));
        assert!(violations[0].message.contains("http://example.com"));
    }

    #[test]
    fn bare_https_detected() {
        let document = doc("See https://example.com for more.\n");
        let violations = BareUrl::default().check(&document);
        assert_eq!(violations.len(), 1);
        assert!(violations[0].message.contains("https://example.com"));
    }

    #[test]
    fn multiple_bare_urls_same_line() {
        let document = doc("Go to https://a.com and https://b.com.\n");
        assert_eq!(BareUrl::default().check(&document).len(), 2);
    }

    #[test]
    fn linked_url_not_detected() {
        let document = doc("[[https://example.com][Example site]]\n");
        assert!(BareUrl::default().check(&document).is_empty());
    }

    #[test]
    fn url_only_link_not_detected() {
        let document = doc("[[https://example.com]]\n");
        assert!(BareUrl::default().check(&document).is_empty());
    }

    #[test]
    fn domain_from_url_strips_scheme_and_path() {
        assert_eq!(domain_from_url("https://www.example.com/path/to/page"), "www.example.com");
        assert_eq!(domain_from_url("http://example.com"), "example.com");
    }

    #[test]
    fn domain_from_url_with_query_and_fragment() {
        assert_eq!(domain_from_url("https://example.com?foo=bar"), "example.com");
        assert_eq!(domain_from_url("https://example.com#section"), "example.com");
    }

    #[test]
    fn extract_title_basic() {
        let html = "<html><head><title>Hello World</title></head></html>";
        assert_eq!(extract_title(html), Some("Hello World".to_string()));
    }

    #[test]
    fn extract_title_with_tag_attrs() {
        let html = "<html><head><title lang=\"en\">My Page</title></head></html>";
        assert_eq!(extract_title(html), Some("My Page".to_string()));
    }

    #[test]
    fn extract_title_empty_returns_none() {
        let html = "<html><head><title></title></head></html>";
        assert_eq!(extract_title(html), None);
    }

    #[test]
    fn extract_title_missing_returns_none() {
        let html = "<html><head></head><body>No title here</body></html>";
        assert_eq!(extract_title(html), None);
    }

    #[test]
    fn extract_title_decodes_entities() {
        let html = "<html><head><title>Tom &amp; Jerry</title></head></html>";
        assert_eq!(extract_title(html), Some("Tom & Jerry".to_string()));
    }

    #[test]
    fn fix_falls_back_to_domain_on_failure() {
        // .invalid TLD is guaranteed non-resolvable (RFC 2606)
        let mut document = doc("See https://this.does.not.exist.invalid/ for info.\n");
        BareUrl { timeout_secs: 3 }.fix(&mut document, &NoqaMap::default());
        assert_eq!(
            document.lines[0],
            "See [[https://this.does.not.exist.invalid/][this.does.not.exist.invalid]] for info."
        );
    }

    #[test]
    fn url_in_code_block_not_detected() {
        let document = doc("#+BEGIN_SRC rust\nhttps://example.com\n#+END_SRC\n");
        assert!(BareUrl::default().check(&document).is_empty());
    }

    #[test]
    fn url_in_example_block_not_detected() {
        let document = doc("#+BEGIN_EXAMPLE\nhttps://example.com\n#+END_EXAMPLE\n");
        assert!(BareUrl::default().check(&document).is_empty());
    }

    #[test]
    fn url_outside_code_block_detected() {
        let document = doc("https://example.com\n#+BEGIN_SRC rust\n#+END_SRC\n");
        assert_eq!(BareUrl::default().check(&document).len(), 1);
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
        assert_eq!(bare_urls("See https://a.org. Or https://b.org/page, https://c.org! https://d.org?\n"), expected);
    }

    #[test]
    fn query_ending_with_equal_sign_is_kept() {
        assert_eq!(bare_urls("https://x.org/?q=\n"), vec![bare_url_violation("https://x.org/?q=")]);
    }

    #[test]
    fn urls_in_verbatim_and_code_are_ignored() {
        assert_eq!(bare_urls("Use =https://c.com= or ~https://d.com~.\n"), vec![]);
    }

    #[test]
    fn equal_sign_inside_word_is_not_verbatim() {
        assert_eq!(bare_urls("url=https://e.com\n"), vec![bare_url_violation("https://e.com")]);
    }

    #[test]
    fn unclosed_verbatim_marker_does_not_hide_url() {
        assert_eq!(bare_urls("=https://f.com and more\n"), vec![bare_url_violation("https://f.com")]);
    }

    #[test]
    fn angle_links_are_ignored() {
        assert_eq!(bare_urls("See <https://d.com> here.\n"), vec![]);
    }

    #[test]
    fn fix_leaves_angle_links_and_verbatim_untouched() {
        let content = "See <https://d.com> and =https://c.com=.\n";
        let mut document = doc(content);

        assert_eq!(BareUrl::default().fix(&mut document, &NoqaMap::default()), 0);
        assert_eq!(document.content(), content);
    }

    #[test]
    fn fix_keeps_trailing_punctuation_outside_link() {
        // .invalid TLD is guaranteed non-resolvable (RFC 2606)
        let mut document = doc("See https://x.invalid/.\n");

        BareUrl { timeout_secs: 3 }.fix(&mut document, &NoqaMap::default());

        assert_eq!(document.lines, vec!["See [[https://x.invalid/][x.invalid]]."]);
    }

    #[test]
    fn extract_title_replaces_brackets() {
        let html = "<title>[RFC] Foo [draft]</title>";
        assert_eq!(extract_title(html), Some("(RFC) Foo (draft)".to_string()));
    }

    #[test]
    fn extract_title_joins_lines() {
        let html = "<title>\n  Multi\n  line   title\n</title>";
        assert_eq!(extract_title(html), Some("Multi line title".to_string()));
    }

    #[test]
    fn extract_title_after_case_changing_characters() {
        let html = "<html lang=\"İİİ\"><title>Ünïcode</title></html>";
        assert_eq!(extract_title(html), Some("Ünïcode".to_string()));
    }

    #[test]
    fn extract_title_with_uppercase_tag() {
        let html = "<TITLE>Upper</TITLE>";
        assert_eq!(extract_title(html), Some("Upper".to_string()));
    }
}
