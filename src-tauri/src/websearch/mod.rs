use std::time::Duration;

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::AppError;
use crate::knowledge::KnowledgeCitation;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebSearchConfig {
    /// `"duckduckgo"` (zero-key default), `"searxng"`, `"brave"`, or `"tavily"`
    pub provider: String,
    #[serde(default)]
    pub searxng_url: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default = "default_max_results")]
    pub max_results: usize,
}

fn default_max_results() -> usize {
    5
}

impl Default for WebSearchConfig {
    fn default() -> Self {
        Self {
            provider: "duckduckgo".to_string(),
            searxng_url: None,
            api_key: None,
            max_results: 5,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebSearchResultItem {
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub domain: String,
}

/// Runs an opt-in privacy-first web search (only invoked when the user explicitly toggles Web Search on).
pub async fn run_privacy_web_search(
    http: &Client,
    query: &str,
    config: &WebSearchConfig,
) -> Result<Vec<WebSearchResultItem>, AppError> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    let cap = config.max_results.clamp(1, 10);

    match config.provider.trim().to_ascii_lowercase().as_str() {
        "searxng" => search_searxng(http, q, config.searxng_url.as_deref(), cap).await,
        "brave" => search_brave(http, q, config.api_key.as_deref(), cap).await,
        "tavily" => search_tavily(http, q, config.api_key.as_deref(), cap).await,
        _ => search_open_zero_key(http, q, cap).await,
    }
}

async fn search_searxng(
    http: &Client,
    query: &str,
    base_url: Option<&str>,
    limit: usize,
) -> Result<Vec<WebSearchResultItem>, AppError> {
    let base = base_url
        .map(str::trim)
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
        .ok_or_else(|| {
            AppError::InvalidInput("نشانی سرور SearXNG در تنظیمات جستجوی وب وارد نشده است.".into())
        })?
        .trim_end_matches('/');

    let resp = tokio::time::timeout(
        Duration::from_secs(15),
        http.get(format!("{base}/search"))
            .query(&[("q", query), ("format", "json")])
            .send(),
    )
    .await
    .map_err(|_| AppError::Provider("جستجوی SearXNG با وقفه مواجه شد.".into()))?
    .map_err(|e| AppError::Provider(format!("خطای اتصال به SearXNG: {e}")))?;

    if !resp.status().is_success() {
        return Err(AppError::Provider(format!(
            "خطای سرور SearXNG (HTTP {})",
            resp.status().as_u16()
        )));
    }

    let val: Value = resp
        .json()
        .await
        .map_err(|e| AppError::Provider(format!("پاسخ نامعتبر از SearXNG: {e}")))?;

    let mut out = Vec::new();
    if let Some(arr) = val.get("results").and_then(Value::as_array) {
        for item in arr.iter().take(limit) {
            let title = item
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let url = item.get("url").and_then(Value::as_str).unwrap_or("").trim();
            let snippet = item
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if !url.is_empty() {
                out.push(WebSearchResultItem {
                    title: if title.is_empty() {
                        url.to_string()
                    } else {
                        title.to_string()
                    },
                    domain: extract_domain(url),
                    url: url.to_string(),
                    snippet: snippet.to_string(),
                });
            }
        }
    }
    Ok(out)
}

async fn search_brave(
    http: &Client,
    query: &str,
    api_key: Option<&str>,
    limit: usize,
) -> Result<Vec<WebSearchResultItem>, AppError> {
    let key = api_key
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AppError::InvalidInput("کلید API جستجوی Brave در تنظیمات وارد نشده است.".into())
        })?;

    let resp = tokio::time::timeout(
        Duration::from_secs(15),
        http.get("https://api.search.brave.com/res/v1/web/search")
            .header("X-Subscription-Token", key)
            .header("Accept", "application/json")
            .query(&[("q", query), ("count", &limit.to_string())])
            .send(),
    )
    .await
    .map_err(|_| AppError::Provider("جستجوی Brave با وقفه مواجه شد.".into()))?
    .map_err(|e| AppError::Provider(format!("خطای اتصال به Brave Search: {e}")))?;

    if !resp.status().is_success() {
        return Err(AppError::Provider(format!(
            "خطای Brave Search (HTTP {}): کلید API یا سهمیه را بررسی کنید.",
            resp.status().as_u16()
        )));
    }

    let val: Value = resp
        .json()
        .await
        .map_err(|e| AppError::Provider(format!("پاسخ نامعتبر از Brave Search: {e}")))?;

    let mut out = Vec::new();
    if let Some(arr) = val
        .get("web")
        .and_then(|w| w.get("results"))
        .and_then(Value::as_array)
    {
        for item in arr.iter().take(limit) {
            let title = item
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let url = item.get("url").and_then(Value::as_str).unwrap_or("").trim();
            let snippet = item
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if !url.is_empty() {
                out.push(WebSearchResultItem {
                    title: if title.is_empty() {
                        url.to_string()
                    } else {
                        title.to_string()
                    },
                    domain: extract_domain(url),
                    url: url.to_string(),
                    snippet: snippet.to_string(),
                });
            }
        }
    }
    Ok(out)
}

async fn search_tavily(
    http: &Client,
    query: &str,
    api_key: Option<&str>,
    limit: usize,
) -> Result<Vec<WebSearchResultItem>, AppError> {
    let key = api_key
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AppError::InvalidInput("کلید API جستجوی Tavily در تنظیمات وارد نشده است.".into())
        })?;

    let resp = tokio::time::timeout(
        Duration::from_secs(15),
        http.post("https://api.tavily.com/search")
            .json(&serde_json::json!({
                "api_key": key,
                "query": query,
                "max_results": limit,
                "include_answer": false
            }))
            .send(),
    )
    .await
    .map_err(|_| AppError::Provider("جستجوی Tavily با وقفه مواجه شد.".into()))?
    .map_err(|e| AppError::Provider(format!("خطای اتصال به Tavily: {e}")))?;

    if !resp.status().is_success() {
        return Err(AppError::Provider(format!(
            "خطای Tavily (HTTP {}): کلید API یا سهمیه را بررسی کنید.",
            resp.status().as_u16()
        )));
    }

    let val: Value = resp
        .json()
        .await
        .map_err(|e| AppError::Provider(format!("پاسخ نامعتبر از Tavily: {e}")))?;

    let mut out = Vec::new();
    if let Some(arr) = val.get("results").and_then(Value::as_array) {
        for item in arr.iter().take(limit) {
            let title = item
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let url = item.get("url").and_then(Value::as_str).unwrap_or("").trim();
            let snippet = item
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if !url.is_empty() {
                out.push(WebSearchResultItem {
                    title: if title.is_empty() {
                        url.to_string()
                    } else {
                        title.to_string()
                    },
                    domain: extract_domain(url),
                    url: url.to_string(),
                    snippet: snippet.to_string(),
                });
            }
        }
    }
    Ok(out)
}

/// Zero-key privacy search backed by official open JSON APIs:
/// 1. DuckDuckGo Instant Answer JSON API (`api.duckduckgo.com`)
/// 2. Wikimedia / Wikipedia Open Search API (`fa.wikipedia.org` for Persian queries + `en.wikipedia.org`)
///
/// Using structured official APIs guarantees reliable HTTP 200 responses with clean UTF-8
/// Persian/English excerpts without fragile HTML scraping.
async fn search_open_zero_key(
    http: &Client,
    query: &str,
    limit: usize,
) -> Result<Vec<WebSearchResultItem>, AppError> {
    let has_fa = contains_persian_script(query);
    let primary_wiki_lang = if has_fa { "fa" } else { "en" };
    let secondary_wiki_lang = if has_fa { "en" } else { "fa" };

    let (ddg_res, primary_wiki_res, secondary_wiki_res) = tokio::join!(
        fetch_ddg_instant(http, query, limit),
        fetch_wikipedia_search(http, primary_wiki_lang, query, limit),
        async {
            if has_fa {
                fetch_wikipedia_search(http, secondary_wiki_lang, query, 2).await
            } else {
                Ok(Vec::new())
            }
        }
    );

    let mut merged = Vec::new();
    let mut seen_urls = std::collections::HashSet::new();
    let mut push_unique = |items: Vec<WebSearchResultItem>| {
        for item in items {
            if merged.len() >= limit {
                break;
            }
            if seen_urls.insert(item.url.clone()) {
                merged.push(item);
            }
        }
    };

    let mut any_success = false;
    let mut first_err: Option<AppError> = None;

    match ddg_res {
        Ok(items) => {
            any_success = true;
            push_unique(items);
        }
        Err(e) => {
            if first_err.is_none() {
                first_err = Some(e);
            }
        }
    }
    match primary_wiki_res {
        Ok(items) => {
            any_success = true;
            push_unique(items);
        }
        Err(e) => {
            if first_err.is_none() {
                first_err = Some(e);
            }
        }
    }
    if let Ok(items) = secondary_wiki_res {
        any_success = true;
        push_unique(items);
    }

    if !any_success {
        return Err(first_err.unwrap_or_else(|| {
            AppError::Provider("جستجوی وب در دسترس نیست. اتصال اینترنت را بررسی کنید.".into())
        }));
    }
    Ok(merged)
}

async fn fetch_ddg_instant(
    http: &Client,
    query: &str,
    limit: usize,
) -> Result<Vec<WebSearchResultItem>, AppError> {
    let resp = tokio::time::timeout(
        Duration::from_secs(12),
        http.get("https://api.duckduckgo.com/")
            .header(
                "User-Agent",
                concat!(
                    "FYBY/",
                    env!("CARGO_PKG_VERSION"),
                    " (Local Desktop AI Assistant)"
                ),
            )
            .query(&[
                ("q", query),
                ("format", "json"),
                ("no_html", "1"),
                ("skip_disambig", "1"),
            ])
            .send(),
    )
    .await
    .map_err(|_| AppError::Provider("جستجوی DuckDuckGo با وقفه مواجه شد.".into()))?
    .map_err(|e| AppError::Provider(format!("خطای شبکه در DuckDuckGo: {e}")))?;

    if !resp.status().is_success() {
        return Err(AppError::Provider(format!(
            "پاسخ غیرمنتظره DuckDuckGo (HTTP {})",
            resp.status().as_u16()
        )));
    }
    let val: Value = resp
        .json()
        .await
        .map_err(|e| AppError::Provider(format!("پاسخ نامعتبر DuckDuckGo: {e}")))?;
    Ok(parse_ddg_instant_json(&val, limit))
}

async fn fetch_wikipedia_search(
    http: &Client,
    lang: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<WebSearchResultItem>, AppError> {
    let endpoint = format!("https://{lang}.wikipedia.org/w/api.php");
    let limit_str = limit.clamp(1, 10).to_string();
    let resp = tokio::time::timeout(
        Duration::from_secs(12),
        http.get(&endpoint)
            .header(
                "User-Agent",
                concat!(
                    "FYBY/",
                    env!("CARGO_PKG_VERSION"),
                    " (Persian Local AI Desktop; https://github.com/fyby-io/FYBY-Farsi)"
                ),
            )
            .query(&[
                ("action", "query"),
                ("list", "search"),
                ("srsearch", query),
                ("srlimit", limit_str.as_str()),
                ("utf8", "1"),
                ("format", "json"),
            ])
            .send(),
    )
    .await
    .map_err(|_| AppError::Provider("جستجوی ویکی‌پدیا با وقفه مواجه شد.".into()))?
    .map_err(|e| AppError::Provider(format!("خطای شبکه در ویکی‌پدیا: {e}")))?;

    if !resp.status().is_success() {
        return Err(AppError::Provider(format!(
            "پاسخ غیرمنتظره ویکی‌پدیا (HTTP {})",
            resp.status().as_u16()
        )));
    }
    let val: Value = resp
        .json()
        .await
        .map_err(|e| AppError::Provider(format!("پاسخ نامعتبر ویکی‌پدیا: {e}")))?;
    Ok(parse_wikipedia_search_json(&val, lang, limit))
}

pub fn contains_persian_script(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(
            c as u32,
            0x0600..=0x06FF | 0x0750..=0x077F | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF
        )
    })
}

pub fn parse_ddg_instant_json(val: &Value, limit: usize) -> Vec<WebSearchResultItem> {
    let mut out = Vec::new();
    let heading = val
        .get("Heading")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let abstract_text = val
        .get("AbstractText")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let abstract_url = val
        .get("AbstractURL")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if !abstract_text.is_empty() && !abstract_url.is_empty() {
        out.push(WebSearchResultItem {
            title: if heading.is_empty() {
                abstract_url.to_string()
            } else {
                heading.to_string()
            },
            domain: extract_domain(abstract_url),
            url: abstract_url.to_string(),
            snippet: abstract_text.to_string(),
        });
    }

    if let Some(arr) = val.get("Results").and_then(Value::as_array) {
        for item in arr {
            if out.len() >= limit {
                break;
            }
            if let Some(parsed) = parse_ddg_topic_item(item) {
                out.push(parsed);
            }
        }
    }

    if let Some(arr) = val.get("RelatedTopics").and_then(Value::as_array) {
        for item in arr {
            if out.len() >= limit {
                break;
            }
            if let Some(sub_topics) = item.get("Topics").and_then(Value::as_array) {
                for sub in sub_topics {
                    if out.len() >= limit {
                        break;
                    }
                    if let Some(parsed) = parse_ddg_topic_item(sub) {
                        out.push(parsed);
                    }
                }
            } else if let Some(parsed) = parse_ddg_topic_item(item) {
                out.push(parsed);
            }
        }
    }
    out
}

fn parse_ddg_topic_item(item: &Value) -> Option<WebSearchResultItem> {
    let url = item.get("FirstURL").and_then(Value::as_str)?.trim();
    let text = item.get("Text").and_then(Value::as_str)?.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) || text.is_empty() {
        return None;
    }
    let (title, snippet) = match text.split_once(" - ") {
        Some((t, rest)) if !t.trim().is_empty() => (t.trim().to_string(), rest.trim().to_string()),
        _ => (text.chars().take(72).collect::<String>(), text.to_string()),
    };
    Some(WebSearchResultItem {
        title,
        domain: extract_domain(url),
        url: url.to_string(),
        snippet,
    })
}

pub fn parse_wikipedia_search_json(
    val: &Value,
    lang: &str,
    limit: usize,
) -> Vec<WebSearchResultItem> {
    let mut out = Vec::new();
    let Some(arr) = val
        .get("query")
        .and_then(|q| q.get("search"))
        .and_then(Value::as_array)
    else {
        return out;
    };
    for item in arr.iter().take(limit) {
        let title = item
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if title.is_empty() {
            continue;
        }
        let raw_snippet = item.get("snippet").and_then(Value::as_str).unwrap_or("");
        let snippet = strip_tags_simple(raw_snippet);
        let page_id = item.get("pageid").and_then(Value::as_u64);
        let url = match page_id {
            Some(pid) => format!("https://{lang}.wikipedia.org/?curid={pid}"),
            None => format!(
                "https://{lang}.wikipedia.org/wiki/{}",
                title.replace(' ', "_")
            ),
        };
        out.push(WebSearchResultItem {
            title: title.to_string(),
            domain: format!("{lang}.wikipedia.org"),
            url,
            snippet,
        });
    }
    out
}

/// Lightweight zero-regex parser for DuckDuckGo HTML result blocks.
#[allow(dead_code)]
pub fn parse_duckduckgo_html(html: &str, limit: usize) -> Vec<WebSearchResultItem> {
    let mut results = Vec::new();
    let mut rest = html;
    while results.len() < limit {
        let Some(link_pos) = rest.find("class=\"result__a\"") else {
            break;
        };
        let chunk_start = link_pos.saturating_sub(240);
        let window = &rest[chunk_start..];
        let href = extract_attr(window, "href")
            .map(|h| unwrap_ddg_redirect(&h))
            .unwrap_or_default();
        let after_a = &rest[link_pos..];
        let title = after_a
            .find('>')
            .and_then(|gt| {
                let inner = &after_a[gt + 1..];
                inner
                    .find("</a>")
                    .map(|end| strip_tags_simple(&inner[..end]))
            })
            .unwrap_or_default();

        let snippet = after_a
            .find("result__snippet")
            .and_then(|sp| {
                let s = &after_a[sp..];
                let gt = s.find('>')?;
                let inner = &s[gt + 1..];
                let end = inner.find("</").unwrap_or(inner.len().min(320));
                Some(strip_tags_simple(&inner[..end]))
            })
            .unwrap_or_default();

        if href.starts_with("http://") || href.starts_with("https://") {
            results.push(WebSearchResultItem {
                title: if title.is_empty() {
                    href.clone()
                } else {
                    title
                },
                domain: extract_domain(&href),
                url: href,
                snippet,
            });
        }
        rest = &rest[link_pos + 17..];
    }
    results
}

fn extract_attr(slice: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=\"");
    let pos = slice.find(&needle)?;
    let tail = &slice[pos + needle.len()..];
    let end = tail.find('"')?;
    Some(tail[..end].replace("&amp;", "&"))
}

fn unwrap_ddg_redirect(raw: &str) -> String {
    if let Ok(parsed) = url::Url::parse(
        if raw.starts_with("//") {
            format!("https:{raw}")
        } else {
            raw.to_string()
        }
        .as_str(),
    ) {
        for (k, v) in parsed.query_pairs() {
            if k == "uddg" && (v.starts_with("http://") || v.starts_with("https://")) {
                return v.into_owned();
            }
        }
        return parsed.to_string();
    }
    raw.to_string()
}

fn strip_tags_simple(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn extract_domain(raw_url: &str) -> String {
    url::Url::parse(raw_url)
        .ok()
        .and_then(|u| {
            u.host_str()
                .map(|h| h.trim_start_matches("www.").to_string())
        })
        .unwrap_or_else(|| "web".to_string())
}

pub fn build_web_search_grounding(
    items: &[WebSearchResultItem],
) -> (String, Vec<KnowledgeCitation>) {
    if items.is_empty() {
        return (String::new(), Vec::new());
    }
    let mut block = String::from(
        "\n\n<web_search_results>\nThe user explicitly enabled Privacy Web Search for this message. Use these live search excerpts when relevant and cite source titles/domains clearly.\n\n",
    );
    let mut citations = Vec::new();
    for (idx, item) in items.iter().enumerate() {
        block.push_str(&format!(
            "[{}] {} ({})\nURL: {}\n{}\n\n",
            idx + 1,
            item.title,
            item.domain,
            item.url,
            item.snippet
        ));
        citations.push(KnowledgeCitation {
            document_id: format!("web-{}", idx + 1),
            file_name: item.domain.clone(),
            relative_path: item.url.clone(),
            heading: item.title.clone(),
            excerpt: item.snippet.clone(),
            mode: "web".to_string(),
        });
    }
    block.push_str("</web_search_results>");
    (block, citations)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_duckduckgo_html_and_builds_web_citations() {
        let html = r#"
        <div class="result">
          <a href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fexample.com%2Fpersian-ai" class="result__a">Persian Offline AI Guide</a>
          <a class="result__snippet">A practical guide to running <b>Qwen3</b> locally with zero embeddings.</a>
        </div>"#;
        let items = parse_duckduckgo_html(html, 5);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].url, "https://example.com/persian-ai");
        assert_eq!(items[0].domain, "example.com");
        assert!(items[0].snippet.contains("Qwen3"));

        let (block, cites) = build_web_search_grounding(&items);
        assert!(block.contains("<web_search_results>"));
        assert_eq!(cites.len(), 1);
        assert_eq!(cites[0].mode, "web");
    }

    #[test]
    fn detects_persian_script_and_parses_open_json_apis() {
        assert!(contains_persian_script("هوش مصنوعی در ایران"));
        assert!(!contains_persian_script("Qwen3 local inference"));

        let ddg_val = serde_json::json!({
            "Heading": "Rust",
            "AbstractText": "Rust is a systems programming language focused on safety and speed.",
            "AbstractURL": "https://en.wikipedia.org/wiki/Rust_(programming_language)",
            "RelatedTopics": [
                {
                    "FirstURL": "https://www.rust-lang.org/",
                    "Text": "Rust Official - Language homepage and docs."
                }
            ]
        });
        let ddg_items = parse_ddg_instant_json(&ddg_val, 5);
        assert_eq!(ddg_items.len(), 2);
        assert_eq!(ddg_items[0].title, "Rust");
        assert_eq!(ddg_items[1].domain, "rust-lang.org");

        let wiki_val = serde_json::json!({
            "query": {
                "search": [
                    {
                        "title": "حافظ شیرازی",
                        "pageid": 12345,
                        "snippet": "<span class=\"searchmatch\">حافظ</span> شاعر بزرگ پارسی‌گوی قرن هشتم هجری است."
                    }
                ]
            }
        });
        let wiki_items = parse_wikipedia_search_json(&wiki_val, "fa", 5);
        assert_eq!(wiki_items.len(), 1);
        assert_eq!(wiki_items[0].title, "حافظ شیرازی");
        assert_eq!(wiki_items[0].url, "https://fa.wikipedia.org/?curid=12345");
        assert_eq!(wiki_items[0].domain, "fa.wikipedia.org");
        assert!(!wiki_items[0].snippet.contains("<span"));
        assert!(wiki_items[0].snippet.contains("حافظ شاعر"));
    }
}
