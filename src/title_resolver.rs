//! Adapters giving ORG013 the title of a web page.

use std::sync::OnceLock;
use std::time::Duration;

use html_escape::decode_html_entities;

use crate::rules::TitleResolver;

pub const DEFAULT_TITLE_TIMEOUT: Duration = Duration::from_secs(3);

/// Fetches the page over HTTP and reads its `<title>`.
pub struct HttpTitleResolver {
    timeout: Duration,
    // Built on first use: rules are instantiated for every checked file, and
    // a blocking client starts its own runtime, which a check never needs.
    client: OnceLock<reqwest::blocking::Client>,
}

impl HttpTitleResolver {
    pub fn new(timeout: Duration) -> Self {
        Self {
            timeout,
            client: OnceLock::new(),
        }
    }
}

impl Default for HttpTitleResolver {
    fn default() -> Self {
        Self::new(DEFAULT_TITLE_TIMEOUT)
    }
}

impl TitleResolver for HttpTitleResolver {
    fn resolve(&self, url: &str) -> Option<String> {
        self.client
            .get_or_init(reqwest::blocking::Client::new)
            .get(url)
            .timeout(self.timeout)
            .send()
            .ok()
            .filter(|response| response.status().is_success())
            .and_then(|response| response.text().ok())
            .and_then(|html| extract_title(&html))
    }
}

/// Never touches the network: links get the domain as description.
pub struct OfflineTitleResolver;

impl TitleResolver for OfflineTitleResolver {
    fn resolve(&self, _url: &str) -> Option<String> {
        None
    }
}

fn extract_title(html: &str) -> Option<String> {
    // ASCII lowercasing keeps byte offsets identical to `html`, so the
    // indices found below can slice the original text. `to_lowercase` would
    // not: some characters change byte length (e.g. `İ`).
    let lower = html.to_ascii_lowercase();
    let tag_start = lower.find("<title")?;
    let content_start = lower[tag_start..].find('>')? + tag_start + 1;
    let content_end = lower[content_start..].find("</title>")? + content_start;
    let title = decode_html_entities(html[content_start..content_end].trim());
    if title.is_empty() {
        None
    } else {
        Some(title.into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn extract_title_decodes_numeric_and_named_entities() {
        let html = "<title>Foo &#8211; Bar&#x2019;s &eacute;t&eacute;</title>";
        assert_eq!(extract_title(html), Some("Foo – Bar’s été".to_string()));
    }

    #[test]
    fn extract_title_decodes_entities_once() {
        let html = "<title>The &amp;lt;title&amp;gt; tag</title>";
        assert_eq!(
            extract_title(html),
            Some("The &lt;title&gt; tag".to_string())
        );
    }

    #[test]
    fn extract_title_keeps_what_is_not_an_entity() {
        let html = "<title>R&D; AT&T &unknown; &#xD800;</title>";
        assert_eq!(
            extract_title(html),
            Some("R&D; AT&T &unknown; &#xD800;".to_string())
        );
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

    #[test]
    fn offline_resolver_never_resolves() {
        assert_eq!(OfflineTitleResolver.resolve("https://example.com"), None);
    }
}
