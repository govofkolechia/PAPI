use reqwest::{Url, blocking::Client, redirect::Policy};
use std::{io::Read, time::Duration};

const SEARCH_ENDPOINT: &str = "https://html.duckduckgo.com/html/";
const MAX_RESPONSE_BYTES: u64 = 1_000_000;
const MAX_RESULTS: usize = 10;

const MAX_PAGE_BYTES: u64 = 2_000_000;
const MAX_PAGE_CHARS: usize = 200_000;

/// Readable, bounded representation of a fetched web page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetrievedPage {
    pub title: String,
    pub canonical_url: String,
    pub retrieved_unix: u64,
    pub text: String,
}

/// A candidate source discovered for a Cortex research task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResearchResult {
    pub title: String,
    pub url: String,
}

/// A discovered source paired with its retrieved, cleaned page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResearchedSource {
    pub discovered: ResearchResult,
    pub page: RetrievedPage,
}

/// Performs bounded web searches and page retrieval for Cortex.
#[derive(Debug, Clone)]
pub struct WebResearchProvider {
    client: Client,
}

impl Default for WebResearchProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl WebResearchProvider {
    pub fn new() -> Self {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(12))
            .redirect(Policy::none())
            .user_agent("PAPI-Cortex/1.0 (research source discovery)")
            .build()
            .unwrap_or_else(|_| Client::new());

        Self { client }
    }

    /// Fetch and extract readable text from one discovered page.
    ///
    /// Redirects are deliberately disabled. Only HTML and plain text responses
    /// are accepted, and the response body is capped before parsing.
    pub fn fetch_page(&self, source_url: &str) -> Result<RetrievedPage, String> {
        let url = Url::parse(source_url)
            .map_err(|error| format!("Invalid Cortex source URL: {error}"))?;
        validate_public_url(&url)?;

        let response = self.client.get(url.clone()).send()
            .map_err(|error| format!("Could not retrieve Cortex source: {error}"))?;
        if !response.status().is_success() {
            return Err(format!("Cortex source returned HTTP {}.", response.status()));
        }
        if response.url() != &url {
            return Err("Cortex source changed URL unexpectedly.".into());
        }

        let content_type = response.headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if content_type != "text/html" && content_type != "application/xhtml+xml"
            && content_type != "text/plain"
        {
            return Err(format!("Unsupported Cortex source content type '{content_type}'."));
        }
        if response.content_length().is_some_and(|length| length > MAX_PAGE_BYTES) {
            return Err("Cortex source exceeded the 2 MB size limit.".into());
        }

        let mut body = Vec::new();
        response.take(MAX_PAGE_BYTES + 1).read_to_end(&mut body)
            .map_err(|error| format!("Could not read Cortex source: {error}"))?;
        if body.len() as u64 > MAX_PAGE_BYTES {
            return Err("Cortex source exceeded the 2 MB size limit.".into());
        }

        let page = String::from_utf8_lossy(&body);
        let (title, text, canonical_url) = extract_page_content(&page, &url);
        if text.trim().is_empty() {
            return Err("Cortex source contained no readable text.".into());
        }

        Ok(RetrievedPage {
            title: if title.is_empty() { url.host_str().unwrap_or("Untitled source").to_string() } else { title },
            canonical_url,
            retrieved_unix: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_secs())
                .unwrap_or(0),
            text,
        })
    }

    /// Discover sources, then retrieve the requested number of usable pages.
    ///
    /// Individual page failures do not discard other successful sources. The
    /// number of fetches is capped to keep a single research pass predictable.
    pub fn search_and_fetch(
        &self,
        query: &str,
        max_pages: usize,
    ) -> Result<Vec<ResearchedSource>, String> {
        if !(1..=5).contains(&max_pages) {
            return Err("Cortex research fetch count must be between 1 and 5.".into());
        }

        let discovered = self.search(query)?;
        let mut fetched = Vec::new();
        let mut failures = Vec::new();

        for result in discovered.into_iter().take(max_pages) {
            match self.fetch_page(&result.url) {
                Ok(page) => fetched.push(ResearchedSource {
                    discovered: result,
                    page,
                }),
                Err(error) => failures.push(error),
            }
        }

        if fetched.is_empty() {
            return Err(if failures.is_empty() {
                "Cortex could not retrieve any discovered sources.".into()
            } else {
                format!("Cortex could not retrieve discovered sources: {}", failures.join("; "))
            });
        }

        Ok(fetched)
    }

    /// Search the public web and return up to ten external HTTP(S) sources.
    pub fn search(&self, query: &str) -> Result<Vec<ResearchResult>, String> {
        let query = query.trim();
        if query.is_empty() {
            return Err("Cortex research query cannot be empty.".into());
        }
        if query.chars().count() > 500 {
            return Err("Cortex research query exceeds 500 characters.".into());
        }

        let mut endpoint = Url::parse(SEARCH_ENDPOINT)
            .map_err(|error| format!("Invalid search endpoint: {error}"))?;
        endpoint.query_pairs_mut().append_pair("q", query);

        let response = self.client.get(endpoint).send()
            .map_err(|error| format!("Cortex web search failed: {error}"))?;
        if !response.status().is_success() {
            return Err(format!("Cortex web search returned HTTP {}.", response.status()));
        }
        if response.content_length().is_some_and(|length| length > MAX_RESPONSE_BYTES) {
            return Err("Cortex search response exceeded the size limit.".into());
        }

        let mut body = Vec::new();
        response.take(MAX_RESPONSE_BYTES + 1).read_to_end(&mut body)
            .map_err(|error| format!("Could not read Cortex search response: {error}"))?;
        if body.len() as u64 > MAX_RESPONSE_BYTES {
            return Err("Cortex search response exceeded the size limit.".into());
        }

        let html = String::from_utf8_lossy(&body);
        let results = parse_search_results(&html);
        if results.is_empty() {
            return Err("Cortex search returned no usable source links.".into());
        }
        Ok(results)
    }
}


fn validate_public_url(url: &Url) -> Result<(), String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err("Cortex sources must use HTTP or HTTPS.".into());
    }
    let Some(host) = url.host_str() else {
        return Err("Cortex source URL has no host.".into());
    };
    let host_lower = host.trim_end_matches('.').to_ascii_lowercase();
    if host_lower == "localhost" || !host_lower.contains('.') && host_lower != "localhost" {
        return Err("Cortex refuses local or single-label hostnames.".into());
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        let is_public = match ip {
            std::net::IpAddr::V4(ip) => {
                !ip.is_private()
                    && !ip.is_loopback()
                    && !ip.is_link_local()
                    && !ip.is_unspecified()
                    && !ip.is_multicast()
                    && !ip.is_broadcast()
                    && ip.octets()[0] != 0
                    && ip.octets()[0] != 100
                    && ip.octets()[0] < 224
            }
            std::net::IpAddr::V6(ip) => {
                !ip.is_loopback()
                    && !ip.is_unspecified()
                    && !ip.is_multicast()
                    && !ip.is_unique_local()
                    && !ip.is_unicast_link_local()
            }
        };
        if !is_public {
            return Err("Cortex refuses non-public IP addresses.".into());
        }
    }
    Ok(())
}

fn extract_page_content(input: &str, source_url: &Url) -> (String, String, String) {
    let title = extract_element(input, "title").unwrap_or_default();
    let canonical = extract_canonical(input)
        .and_then(|value| Url::parse(source_url.as_str()).ok()?.join(&value).ok())
        .filter(|url| validate_public_url(url).is_ok())
        .map(|url| url.to_string())
        .unwrap_or_else(|| source_url.to_string());

    let without_noise = remove_elements(input, &["script", "style", "noscript", "svg", "nav", "footer", "header"]);
    let text = clean_html_text(&without_noise);
    let text = text.chars().take(MAX_PAGE_CHARS).collect::<String>();
    (title, text, canonical)
}

fn extract_element(input: &str, tag: &str) -> Option<String> {
    let lower = input.to_ascii_lowercase();
    let open = format!("<{tag}");
    let start = lower.find(&open)?;
    let after_open = &input[start..];
    let content_start = after_open.find('>')? + 1;
    let content = &after_open[content_start..];
    let close = format!("</{tag}>");
    let end = content.to_ascii_lowercase().find(&close)?;
    let value = clean_html_text(&content[..end]);
    (!value.is_empty()).then_some(value)
}

fn extract_canonical(input: &str) -> Option<String> {
    let lower = input.to_ascii_lowercase();
    let mut offset = 0;
    while let Some(index) = lower[offset..].find("<link") {
        let start = offset + index;
        let tail = &input[start..];
        let end = tail.find('>')?;
        let attrs = &tail[5..end];
        let rel = attribute(attrs, "rel").unwrap_or_default();
        if rel.split_whitespace().any(|part| part.eq_ignore_ascii_case("canonical")) {
            return attribute(attrs, "href");
        }
        offset = start + end + 1;
        if offset >= input.len() { break; }
    }
    None
}

fn remove_elements(input: &str, tags: &[&str]) -> String {
    let mut output = String::with_capacity(input.len());
    let lower = input.to_ascii_lowercase();
    let mut cursor = 0;
    while cursor < input.len() {
        let next = tags.iter()
            .filter_map(|tag| lower[cursor..].find(&format!("<{tag}")).map(|index| (index, *tag)))
            .min_by_key(|(index, _)| *index);
        let Some((relative, tag)) = next else {
            output.push_str(&input[cursor..]);
            break;
        };
        let start = cursor + relative;
        output.push_str(&input[cursor..start]);
        let after_open = &input[start..];
        let Some(open_end) = after_open.find('>') else { break };
        let content_start = start + open_end + 1;
        let close = format!("</{tag}>");
        let Some(close_relative) = lower[content_start..].find(&close) else {
            cursor = content_start;
            continue;
        };
        cursor = content_start + close_relative + close.len();
    }
    output
}

fn parse_search_results(html: &str) -> Vec<ResearchResult> {
    let mut results = Vec::new();
    let mut remaining = html;

    while let Some(anchor_start) = remaining.find("<a ") {
        remaining = &remaining[anchor_start + 3..];
        let Some(tag_end) = remaining.find('>') else { break };
        let attributes = &remaining[..tag_end];

        if !attribute(attributes, "class")
            .is_some_and(|class| class.split_whitespace().any(|item| item == "result__a"))
        {
            remaining = &remaining[tag_end + 1..];
            continue;
        }

        let Some(href) = attribute(attributes, "href") else {
            remaining = &remaining[tag_end + 1..];
            continue;
        };
        let after_tag = &remaining[tag_end + 1..];
        let Some(text_end) = after_tag.find("</a>") else { break };
        let title = clean_html_text(&after_tag[..text_end]);
        remaining = &after_tag[text_end + 4..];

        let Ok(base) = Url::parse(SEARCH_ENDPOINT) else { continue };
        let Ok(link) = base.join(&href) else { continue };
        let destination = if link.host_str().is_some_and(|host| host.ends_with("duckduckgo.com")) {
            link.query_pairs()
                .find(|(key, _)| key == "uddg")
                .map(|(_, value)| value.into_owned())
        } else {
            Some(link.to_string())
        };

        let Some(destination) = destination else { continue };
        let Ok(url) = Url::parse(&destination) else { continue };
        if !matches!(url.scheme(), "http" | "https")
            || url.host_str().is_none()
            || title.is_empty()
            || results.iter().any(|result: &ResearchResult| result.url == url.as_str())
        {
            continue;
        }

        results.push(ResearchResult {
            title,
            url: url.to_string(),
        });
        if results.len() == MAX_RESULTS {
            break;
        }
    }

    results
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    let mut cursor = 0;

    while cursor < bytes.len() {
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        let start = cursor;
        while cursor < bytes.len()
            && (bytes[cursor].is_ascii_alphanumeric() || bytes[cursor] == b'-' || bytes[cursor] == b'_')
        {
            cursor += 1;
        }
        if start == cursor {
            cursor += 1;
            continue;
        }

        let key = &tag[start..cursor];
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() || bytes[cursor] != b'=' {
            continue;
        }
        cursor += 1;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() {
            break;
        }

        let quote = bytes[cursor];
        let (value_start, value_end) = if quote == b'\'' || quote == b'"' {
            cursor += 1;
            let start = cursor;
            while cursor < bytes.len() && bytes[cursor] != quote {
                cursor += 1;
            }
            let end = cursor;
            cursor = (cursor + 1).min(bytes.len());
            (start, end)
        } else {
            let start = cursor;
            while cursor < bytes.len() && !bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            (start, cursor)
        };

        if key.eq_ignore_ascii_case(name) {
            return Some(decode_entities(&tag[value_start..value_end]));
        }
    }
    None
}

fn clean_html_text(input: &str) -> String {
    let mut output = String::new();
    let mut inside_tag = false;
    for character in input.chars() {
        match character {
            '<' => inside_tag = true,
            '>' => inside_tag = false,
            _ if !inside_tag => output.push(character),
            _ => {}
        }
    }
    decode_entities(&output).split_whitespace().collect::<Vec<_>>().join(" ")
}

fn decode_entities(input: &str) -> String {
    input
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_search_and_fetch_limits_before_network_access() {
        let provider = WebResearchProvider::new();
        assert!(provider.search_and_fetch("valid query", 0).is_err());
        assert!(provider.search_and_fetch("valid query", 6).is_err());
        assert!(provider.search_and_fetch("", 1).is_err());
    }

    #[test]
    fn extracts_title_text_and_canonical_url() {
        let source = Url::parse("https://example.com/page").unwrap();
        let html = r#"<html><head><title>Example Guide</title><link rel="canonical" href="/guide"></head><body><nav>Menu</nav><main><p>Hello <b>world</b>.</p><script>secret()</script></main></body></html>"#;
        let (title, text, canonical) = extract_page_content(html, &source);
        assert_eq!(title, "Example Guide");
        assert!(text.contains("Hello world."));
        assert!(!text.contains("Menu"));
        assert!(!text.contains("secret"));
        assert_eq!(canonical, "https://example.com/guide");
    }

    #[test]
    fn rejects_local_and_non_http_source_urls() {
        assert!(validate_public_url(&Url::parse("http://localhost/page").unwrap()).is_err());
        assert!(validate_public_url(&Url::parse("http://127.0.0.1/page").unwrap()).is_err());
        assert!(validate_public_url(&Url::parse("file:///etc/passwd").unwrap()).is_err());
    }

    #[test]
    fn caps_extracted_page_text() {
        let source = Url::parse("https://example.com/").unwrap();
        let html = format!("<body>{}</body>", "x".repeat(MAX_PAGE_CHARS + 100));
        let (_, text, _) = extract_page_content(&html, &source);
        assert_eq!(text.chars().count(), MAX_PAGE_CHARS);
    }

    #[test]
    fn extracts_external_search_results_and_unwraps_tracking_links() {
        let html = r#"
            <a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fexample.com%2Frust">
                Rust &amp; Ownership
            </a>
            <a class="result__a" href="https://example.org/docs">
                <b>Official</b> Docs
            </a>
        "#;

        let results = parse_search_results(html);
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].title, "Rust & Ownership");
        assert_eq!(results[0].url, "https://example.com/rust");
        assert_eq!(results[1].title, "Official Docs");
        assert_eq!(results[1].url, "https://example.org/docs");
    }

    #[test]
    fn ignores_non_result_and_non_http_links() {
        let html = r#"
            <a class="header" href="https://example.com">Header</a>
            <a class="result__a" href="javascript:alert(1)">Unsafe</a>
            <a class="result__a" href="file:///etc/passwd">Local file</a>
        "#;
        assert!(parse_search_results(html).is_empty());
    }

    #[test]
    fn removes_duplicate_results_and_limits_result_count() {
        let mut html = String::new();
        for _ in 0..12 {
            html.push_str(r#"<a class="result__a" href="https://example.com">Example</a>"#);
        }
        assert_eq!(parse_search_results(&html).len(), 1);
    }

    #[test]
    fn rejects_empty_and_overlong_queries_before_network_access() {
        let provider = WebResearchProvider::new();
        assert!(provider.search("  ").is_err());
        assert!(provider.search(&"x".repeat(501)).is_err());
    }
}
