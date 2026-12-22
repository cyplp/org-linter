//! Adapter giving ORG013 the title of a web page.

use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::Duration;

use html_escape::decode_html_entities;
use reqwest::{blocking::Response, header::CONTENT_TYPE};

use crate::rules::TitleResolver;

pub const DEFAULT_TITLE_TIMEOUT: Duration = Duration::from_secs(3);

/// Pages fetched at the same time. The time goes into waiting for servers, so
/// this does not depend on the number of processors.
const MAX_CONCURRENT_FETCHES: usize = 16;

/// Most bytes read from a page. Titles come early as a rule, but YouTube puts
/// about 800 kB of scripts before its own.
const MAX_PAGE_BYTES: u64 = 2 * 1024 * 1024;

const READ_CHUNK_BYTES: usize = 16 * 1024;

const TITLE_END: &[u8] = b"</title>";

const HTML_MEDIA_TYPES: [&str; 2] = ["text/html", "application/xhtml+xml"];

/// Fetches the page over HTTP and reads its `<title>`.
///
/// Each page is fetched once, even when it has no title or cannot be reached:
/// waiting again for a dead link would not make it answer.
pub struct HttpTitleResolver {
    timeout: Duration,
    // Built on first use: a blocking client starts its own runtime, which a
    // check never needs.
    client: OnceLock<reqwest::blocking::Client>,
    titles: Mutex<HashMap<String, Option<String>>>,
}

impl HttpTitleResolver {
    pub fn new(timeout: Duration) -> Self {
        Self {
            timeout,
            client: OnceLock::new(),
            titles: Mutex::default(),
        }
    }

    fn fetch_title(&self, url: &str) -> Option<String> {
        let response = self
            .client
            .get_or_init(reqwest::blocking::Client::new)
            .get(url)
            .timeout(self.timeout)
            .send()
            .ok()?;
        if !response.status().is_success() || !can_be_html(&response) {
            return None;
        }

        read_title(response.take(MAX_PAGE_BYTES))
    }
}

impl TitleResolver for HttpTitleResolver {
    fn resolve(&self, url: &str) -> Option<String> {
        // A poisoned lock still holds valid titles: each one is inserted whole.
        let known_title = self
            .titles
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(url)
            .cloned();
        if let Some(title) = known_title {
            return title;
        }

        // Fetched without the lock, which would make the other threads wait.
        let title = self.fetch_title(url);
        self.titles
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(url.to_string(), title.clone());
        title
    }

    fn prefetch(&self, urls: &[String]) {
        let unique_urls: BTreeSet<&String> = urls.iter().collect();
        let thread_count = unique_urls.len().min(MAX_CONCURRENT_FETCHES);
        let pending_urls = Mutex::new(unique_urls.into_iter());
        let next_url = || {
            pending_urls
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .next()
        };

        thread::scope(|scope| {
            for _ in 0..thread_count {
                scope.spawn(|| {
                    while let Some(url) = next_url() {
                        self.resolve(url);
                    }
                });
            }
        });
    }
}

/// Whether the response may be a page with a title. A server that does not
/// tell the type gets the benefit of the doubt.
fn can_be_html(response: &Response) -> bool {
    let Some(content_type) = response.headers().get(CONTENT_TYPE) else {
        return true;
    };

    // `text/html; charset=utf-8`
    let media_type = content_type
        .to_str()
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim();
    HTML_MEDIA_TYPES
        .iter()
        .any(|html_type| media_type.eq_ignore_ascii_case(html_type))
}

/// Title of the page, read no further than needed.
fn read_title(mut page: impl Read) -> Option<String> {
    let mut content = Vec::new();
    let mut chunk = [0; READ_CHUNK_BYTES];

    loop {
        let chunk_length = page.read(&mut chunk).ok()?;
        if chunk_length == 0 {
            return None;
        }

        // The closing tag may be split between two chunks.
        let search_start = content.len().saturating_sub(TITLE_END.len() - 1);
        content.extend_from_slice(&chunk[..chunk_length]);

        let has_title_end = content[search_start..]
            .windows(TITLE_END.len())
            .any(|window| window.eq_ignore_ascii_case(TITLE_END));
        if has_title_end {
            if let Some(title) = extract_title(&String::from_utf8_lossy(&content)) {
                return Some(title);
            }
        }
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
    use std::io::{self, BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::{mpsc, Arc, Barrier};

    const TEST_TIMEOUT: Duration = Duration::from_secs(10);

    /// Serve each connection in its own thread, and return the address of the
    /// server with the paths it is asked for.
    fn serve(
        respond: impl Fn(&mut TcpStream) -> io::Result<()> + Send + Sync + 'static,
    ) -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (path_sender, requested_paths) = mpsc::channel();
        let respond = Arc::new(respond);

        thread::spawn(move || {
            for mut stream in listener.incoming().map_while(Result::ok) {
                let respond = Arc::clone(&respond);
                let path_sender = path_sender.clone();
                thread::spawn(move || {
                    let request_lines: Vec<String> = BufReader::new(&stream)
                        .lines()
                        .map_while(Result::ok)
                        .take_while(|line| !line.is_empty())
                        .collect();
                    let path = request_lines[0].split(' ').nth(1).unwrap();
                    // The client may be gone, or the test over.
                    let _ = path_sender.send(path.to_string());
                    let _ = respond(&mut stream);
                });
            }
        });

        (address, requested_paths)
    }

    fn write_response(stream: &mut TcpStream, headers: &str, body: &str) -> io::Result<()> {
        write!(
            stream,
            "HTTP/1.1 {headers}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    /// Local servers must be reached directly, whatever proxy the system has.
    fn direct_resolver(timeout: Duration) -> HttpTitleResolver {
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .build()
            .unwrap();
        HttpTitleResolver {
            client: OnceLock::from(client),
            ..HttpTitleResolver::new(timeout)
        }
    }

    #[test]
    fn page_is_fetched_once() {
        let (address, requested_paths) =
            serve(|stream| write_response(stream, "200 OK", "<title>Page</title>"));
        let resolver = direct_resolver(TEST_TIMEOUT);
        let url = format!("{address}/page");

        resolver.prefetch(&[url.clone(), url.clone()]);
        let titles = [resolver.resolve(&url), resolver.resolve(&url)];

        assert_eq!(
            (titles, requested_paths.try_iter().collect::<Vec<_>>()),
            (
                [Some("Page".to_string()), Some("Page".to_string())],
                vec!["/page".to_string()]
            )
        );
    }

    #[test]
    fn page_without_title_is_fetched_once() {
        let (address, requested_paths) =
            serve(|stream| write_response(stream, "404 Not Found", "<title>Lost</title>"));
        let resolver = direct_resolver(TEST_TIMEOUT);
        let url = format!("{address}/page");

        let titles = [resolver.resolve(&url), resolver.resolve(&url)];

        assert_eq!(
            (titles, requested_paths.try_iter().collect::<Vec<_>>()),
            ([None, None], vec!["/page".to_string()])
        );
    }

    #[test]
    fn pages_are_fetched_concurrently() {
        // No answer comes before every request has: fetched one by one, the
        // pages would time out.
        let barrier = Barrier::new(MAX_CONCURRENT_FETCHES);
        let (address, _requested_paths) = serve(move |stream| {
            barrier.wait();
            write_response(stream, "200 OK", "<title>Page</title>")
        });
        let resolver = direct_resolver(TEST_TIMEOUT);
        let urls: Vec<String> = (0..MAX_CONCURRENT_FETCHES)
            .map(|index| format!("{address}/{index}"))
            .collect();

        resolver.prefetch(&urls);
        let titles: Vec<Option<String>> = urls.iter().map(|url| resolver.resolve(url)).collect();

        assert_eq!(
            titles,
            vec![Some("Page".to_string()); MAX_CONCURRENT_FETCHES]
        );
    }

    #[test]
    fn only_html_pages_have_a_title() {
        let titles = [
            "text/html",
            "Text/HTML; charset=utf-8",
            "application/xhtml+xml",
            "application/octet-stream",
            "text/plain",
        ]
        .map(|media_type| {
            let headers = format!("200 OK\r\nContent-Type: {media_type}");
            let (address, _requested_paths) =
                serve(move |stream| write_response(stream, &headers, "<title>Page</title>"));
            direct_resolver(TEST_TIMEOUT).resolve(&address)
        });

        let title = Some("Page".to_string());
        assert_eq!(titles, [title.clone(), title.clone(), title, None, None]);
    }

    #[test]
    fn title_too_far_in_the_page_is_not_looked_for() {
        let (address, _requested_paths) = serve(|stream| {
            let body = " ".repeat(MAX_PAGE_BYTES as usize) + "<title>Far</title>";
            write_response(stream, "200 OK", &body)
        });

        assert_eq!(direct_resolver(TEST_TIMEOUT).resolve(&address), None);
    }

    #[test]
    fn timeout_covers_the_whole_page() {
        // Each byte comes in time, but not the title.
        let (address, _requested_paths) = serve(|stream| {
            write!(stream, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n")?;
            for _ in 0..60 {
                stream.write_all(b" ")?;
                thread::sleep(Duration::from_millis(50));
            }
            stream.write_all(b"<title>Late</title>")
        });

        let resolver = direct_resolver(Duration::from_millis(500));

        assert_eq!(resolver.resolve(&address), None);
    }

    /// Fails when read: what follows the title must not be asked for.
    struct UnreadablePage;

    impl Read for UnreadablePage {
        fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("read too far"))
        }
    }

    #[test]
    fn page_is_not_read_after_its_title() {
        let page = "<TITLE>Page</TITLE><body>".as_bytes().chain(UnreadablePage);
        assert_eq!(read_title(page), Some("Page".to_string()));
    }

    /// Gives one byte at a time, as a slow network could.
    struct ByteByByte<'content>(&'content [u8]);

    impl Read for ByteByByte<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.0.read(&mut buffer[..1])
        }
    }

    #[test]
    fn title_split_between_reads_is_found() {
        let page = ByteByByte("<html><title>Été</title></html>".as_bytes());
        assert_eq!(read_title(page), Some("Été".to_string()));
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
}
