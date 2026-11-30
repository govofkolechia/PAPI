use reqwest::{Url, blocking::Client, redirect::Policy};
use std::{io::Read, time::Duration};

const SEARCH_ENDPOINT: &str = "https://html.duckduckgo.com/html/";
const MAX_RESPONSE_BYTES: u64 = 1_000_000;
const MAX_RESULTS: usize = 10;

/// A candidate source discovered for a Cortex research task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResearchResult {
    pub title: String,
    pub url: String,
}

/// Performs bounded web searches for Cortex. This module discovers sources;
/// page retrieval and claim extraction are handled by later research stages.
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
