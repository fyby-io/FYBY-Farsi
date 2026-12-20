use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use reqwest::{Client, StatusCode};
use serde::{Deserialize, Deserializer, Serialize};

use crate::error::AppError;
use crate::models::downloader::{apply_hf_mirror, should_send_hf_token};
use crate::models::{detect_gguf_shard_info, infer_quant_from_filename};

const HF_API_BASE: &str = "https://huggingface.co";
const HF_API_REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const DEFAULT_SEARCH_LIMIT: usize = 20;
const MAX_SEARCH_LIMIT: usize = 50;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HfModelSummary {
    pub repo_id: String,
    pub author: String,
    pub name: String,
    pub downloads: u64,
    pub likes: u64,
    pub last_modified: Option<String>,
    pub gated: bool,
    pub private: bool,
    pub tags: Vec<String>,
    pub pipeline_tag: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HfGgufShardSpec {
    pub rfilename: String,
    pub filename: String,
    pub size_bytes: u64,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HfGgufFileOption {
    pub id: String,
    pub filename: String,
    pub rfilename: String,
    pub display_name: String,
    pub quantization: String,
    pub size_bytes: u64,
    pub min_vram_mb: u64,
    pub is_mmproj: bool,
    pub shard_count: usize,
    pub shards: Vec<HfGgufShardSpec>,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HfRepoInspection {
    pub repo_id: String,
    pub files: Vec<HfGgufFileOption>,
}

#[derive(Debug, Clone, Default)]
pub struct HfSearchOptions {
    pub query: Option<String>,
    pub sort: Option<String>,
    pub limit: Option<usize>,
    pub hf_token: Option<String>,
    pub hf_mirror: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawHfModel {
    id: Option<String>,
    #[serde(rename = "modelId")]
    model_id: Option<String>,
    author: Option<String>,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    likes: u64,
    #[serde(rename = "lastModified")]
    last_modified: Option<String>,
    #[serde(default, deserialize_with = "deserialize_gated")]
    gated: bool,
    #[serde(default)]
    private: bool,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(rename = "pipeline_tag")]
    pipeline_tag: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HfTreeLfs {
    pub oid: Option<String>,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HfTreeEntry {
    #[serde(rename = "type")]
    pub entry_type: String,
    pub path: String,
    pub size: Option<u64>,
    pub lfs: Option<HfTreeLfs>,
}

fn deserialize_gated<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    Ok(match val {
        serde_json::Value::Bool(b) => b,
        serde_json::Value::String(s) => {
            let lower = s.trim().to_ascii_lowercase();
            !lower.is_empty() && lower != "false" && lower != "none"
        }
        _ => false,
    })
}

fn is_valid_repo_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && seg.len() <= 128
        && seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Parses a HuggingFace `owner/repo` identifier or full HuggingFace / mirror model URL
/// into a normalized `owner/repo` string.
pub fn parse_hf_repo_id(input: &str, hf_mirror: Option<&str>) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }

    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        let parsed = url::Url::parse(trimmed).ok()?;
        let host = parsed.host_str()?.to_ascii_lowercase();
        let allowed_host = host == "huggingface.co"
            || host == "www.huggingface.co"
            || host.ends_with(".huggingface.co")
            || hf_mirror
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .and_then(|raw| {
                    let with_scheme = if raw.starts_with("http://") || raw.starts_with("https://") {
                        raw.to_string()
                    } else {
                        format!("https://{raw}")
                    };
                    url::Url::parse(&with_scheme)
                        .ok()
                        .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
                })
                .is_some_and(|mirror_host| mirror_host == host);
        if !allowed_host {
            return None;
        }
        let segments: Vec<&str> = parsed.path_segments()?.filter(|s| !s.is_empty()).collect();
        if segments.len() < 2 {
            return None;
        }
        let mut idx = 0usize;
        if segments[0].eq_ignore_ascii_case("models") && segments.len() >= 3 {
            idx = 1;
        }
        let owner = segments.get(idx)?;
        let repo = segments.get(idx + 1)?;
        if is_valid_repo_segment(owner) && is_valid_repo_segment(repo) {
            return Some(format!("{owner}/{repo}"));
        }
        return None;
    }

    // Bare `owner/repo` (optionally with trailing slash)
    let cleaned = trimmed.trim_matches('/');
    let mut parts = cleaned.split('/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    if is_valid_repo_segment(owner) && is_valid_repo_segment(repo) {
        Some(format!("{owner}/{repo}"))
    } else {
        None
    }
}

/// Validates a repo-relative GGUF file path (e.g. `Q4_K_M/model-Q4_K_M.gguf` or `model.gguf`).
/// Rejects path traversal, backslashes, leading slashes, null bytes, or non-GGUF extensions.
pub fn validate_repo_rfilename(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed.contains(':')
    {
        return Err(AppError::InvalidInput(format!(
            "Invalid HuggingFace file path: {raw}"
        )));
    }
    let mut clean_segments = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(AppError::InvalidInput(format!(
                "Invalid HuggingFace file path segment: {raw}"
            )));
        }
        if seg.chars().any(|c| c.is_control()) {
            return Err(AppError::InvalidInput(format!(
                "Control character in HuggingFace file path: {raw}"
            )));
        }
        clean_segments.push(seg);
    }
    let joined = clean_segments.join("/");
    if !joined.to_ascii_lowercase().ends_with(".gguf") {
        return Err(AppError::InvalidInput(format!(
            "Only .gguf files are supported: {raw}"
        )));
    }
    Ok(joined)
}

/// Returns true when a GGUF filename represents a multimodal vision projector (`mmproj`)
/// rather than a standalone runnable LLM weight file.
pub fn is_mmproj_filename(name: &str) -> bool {
    name.to_ascii_lowercase().contains("mmproj")
}

fn is_windows_reserved_stem(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Converts a validated `owner/repo` ID into a safe, deterministic single directory name
/// (e.g. `bartowski--Qwen2.5-7B-Instruct-GGUF`) so generic filenames like `mmproj-F16.gguf`
/// or `model-00001-of-00002.gguf` from different repositories never collide on disk.
pub fn repo_storage_subdir_name(repo_id: &str) -> Result<String, AppError> {
    let normalized = parse_hf_repo_id(repo_id, None)
        .ok_or_else(|| AppError::InvalidInput(format!("Invalid HuggingFace repo ID: {repo_id}")))?;
    let raw_slug = normalized.replace('/', "--");
    let slug = raw_slug.trim_end_matches(['.', ' ']);
    if slug.is_empty()
        || slug == "."
        || slug == ".."
        || slug.contains("..")
        || is_windows_reserved_stem(slug)
    {
        return Err(AppError::InvalidInput(format!(
            "Unsafe HuggingFace repository directory name: {repo_id}"
        )));
    }
    let mut comps = Path::new(slug).components();
    match (comps.next(), comps.next()) {
        (Some(std::path::Component::Normal(_)), None) => Ok(slug.to_string()),
        _ => Err(AppError::InvalidInput(format!(
            "Unsafe HuggingFace repository directory name: {repo_id}"
        ))),
    }
}

/// Enforces safe basename sanitization before joining onto `models_dir()` so downloaded
/// files can never escape the models directory via path traversal and are always valid
/// on Windows NTFS (`<>:"|?*` replaced with `_`, trailing dots/spaces stripped).
pub fn sanitize_download_filename(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('\0')
        || trimmed.contains('\\')
        || trimmed.chars().any(|c| c.is_control())
    {
        return Err(AppError::InvalidInput(format!(
            "Unsafe download filename: {raw}"
        )));
    }
    let trimmed_bytes = trimmed.as_bytes();
    if trimmed_bytes.len() >= 2
        && trimmed_bytes[0].is_ascii_alphabetic()
        && trimmed_bytes[1] == b':'
    {
        return Err(AppError::InvalidInput(format!(
            "Unsafe download filename: {raw}"
        )));
    }
    if trimmed.split('/').any(|seg| seg == "." || seg == "..") {
        return Err(AppError::InvalidInput(format!(
            "Unsafe download filename: {raw}"
        )));
    }

    // Extract final path segment if a repo-relative path was provided
    let raw_basename = trimmed.rsplit('/').next().unwrap_or(trimmed).trim();
    let replaced: String = raw_basename
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            other => other,
        })
        .collect();
    let basename = replaced.trim_end_matches(['.', ' ']).trim();

    if basename.is_empty()
        || basename == "."
        || basename == ".."
        || basename.contains('/')
        || basename.contains('\\')
        || basename.contains("..")
        || is_windows_reserved_stem(basename)
    {
        return Err(AppError::InvalidInput(format!(
            "Unsafe download filename: {raw}"
        )));
    }
    if !basename.to_ascii_lowercase().ends_with(".gguf") || basename.len() <= ".gguf".len() {
        return Err(AppError::InvalidInput(format!(
            "Downloaded model filename must end with .gguf: {raw}"
        )));
    }
    // Verify via std::path::Component that only a single Normal component exists
    let mut comps = Path::new(basename).components();
    match (comps.next(), comps.next()) {
        (Some(std::path::Component::Normal(_)), None) => Ok(basename.to_string()),
        _ => Err(AppError::InvalidInput(format!(
            "Unsafe download filename: {raw}"
        ))),
    }
}

/// Builds a canonical `https://huggingface.co/{repo_id}/resolve/main/{rfilename}` URL
/// with safely percent-encoded path segments.
pub fn build_hf_resolve_url(repo_id: &str, rfilename: &str) -> Result<String, AppError> {
    let normalized_repo = parse_hf_repo_id(repo_id, None)
        .ok_or_else(|| AppError::InvalidInput(format!("Invalid HuggingFace repo ID: {repo_id}")))?;
    let validated_rfile = validate_repo_rfilename(rfilename)?;

    let mut url = url::Url::parse(HF_API_BASE)
        .map_err(|e| AppError::InvalidInput(format!("Failed to construct HF URL: {e}")))?;
    {
        let mut segs = url
            .path_segments_mut()
            .map_err(|_| AppError::InvalidInput("HF base URL cannot be a base".into()))?;
        for seg in normalized_repo.split('/') {
            segs.push(seg);
        }
        segs.push("resolve");
        segs.push("main");
        for seg in validated_rfile.split('/') {
            segs.push(seg);
        }
    }
    Ok(url.to_string())
}

/// Estimates minimum VRAM in MiB needed for full GPU offload of a GGUF file.
pub fn estimate_min_vram_mb(size_bytes: u64) -> u64 {
    let size_mb = (size_bytes as f64) / (1024.0 * 1024.0);
    ((size_mb * 1.25).ceil() as u64).saturating_add(512)
}

/// Estimates parameter count in billions from repo ID / filename (e.g. `7B`, `3.1B`, `14B`),
/// falling back to a byte-size heuristic.
pub fn estimate_params_b_from_name(repo_id: &str, filename: &str, size_bytes: u64) -> f32 {
    let combined = format!("{filename} {repo_id}").to_ascii_uppercase();
    for token in combined.split(|c: char| !c.is_ascii_alphanumeric() && c != '.') {
        if let Some(num_str) = token.strip_suffix('B') {
            if !num_str.is_empty() && num_str.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
                if let Ok(val) = num_str.parse::<f32>() {
                    if (0.1..=500.0).contains(&val) {
                        return val;
                    }
                }
            }
        }
    }
    let size_mb = size_bytes / (1024 * 1024);
    ((size_mb as f32) / 620.0).clamp(0.5, 120.0)
}

fn extract_lfs_sha256(lfs: Option<&HfTreeLfs>) -> Option<String> {
    let oid = lfs?.oid.as_deref()?.trim();
    if oid.len() == 64 && oid.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(oid.to_ascii_lowercase())
    } else {
        None
    }
}

/// Filters HuggingFace tree entries to `.gguf` files, flags `mmproj` projectors, infers
/// quantization tags via `infer_quant_from_filename`, and groups split-GGUF shards via
/// `detect_gguf_shard_info` into a single logical entry with combined byte size.
pub fn group_tree_entries_into_gguf_options(entries: Vec<HfTreeEntry>) -> Vec<HfGgufFileOption> {
    let mut single_files: Vec<HfGgufFileOption> = Vec::new();
    // Key: (parent_dir, shard_prefix, total_shards) -> Vec<(shard_index, HfGgufShardSpec)>
    let mut shard_groups: BTreeMap<(String, String, usize), Vec<(usize, HfGgufShardSpec)>> =
        BTreeMap::new();

    for entry in entries {
        if entry.entry_type != "file" {
            continue;
        }
        if !entry.path.to_ascii_lowercase().ends_with(".gguf") {
            continue;
        }
        let Ok(rfilename) = validate_repo_rfilename(&entry.path) else {
            continue;
        };
        let Ok(filename) = sanitize_download_filename(&rfilename) else {
            continue;
        };
        let size_bytes = entry
            .lfs
            .as_ref()
            .and_then(|l| l.size)
            .or(entry.size)
            .unwrap_or(0);
        let sha256 = extract_lfs_sha256(entry.lfs.as_ref());

        let path = Path::new(&rfilename);
        if let Some(shard_info) = detect_gguf_shard_info(path) {
            let parent_dir = path
                .parent()
                .and_then(|p| p.to_str())
                .unwrap_or("")
                .to_string();
            let key = (
                parent_dir,
                shard_info.prefix.clone(),
                shard_info.total_shards,
            );
            shard_groups.entry(key).or_default().push((
                shard_info.shard_index,
                HfGgufShardSpec {
                    rfilename,
                    filename,
                    size_bytes,
                    sha256,
                },
            ));
        } else {
            let lower = filename.to_ascii_lowercase();
            let is_mmproj = lower.contains("mmproj");
            let quantization = infer_quant_from_filename(&filename.to_ascii_uppercase());
            single_files.push(HfGgufFileOption {
                id: rfilename.clone(),
                filename: filename.clone(),
                rfilename: rfilename.clone(),
                display_name: filename.clone(),
                quantization,
                size_bytes,
                min_vram_mb: estimate_min_vram_mb(size_bytes),
                is_mmproj,
                shard_count: 1,
                shards: vec![HfGgufShardSpec {
                    rfilename,
                    filename,
                    size_bytes,
                    sha256: sha256.clone(),
                }],
                sha256,
            });
        }
    }

    for ((_parent_dir, prefix, total_shards), mut items) in shard_groups {
        items.sort_by_key(|(idx, _)| *idx);
        items.dedup_by_key(|(idx, _)| *idx);
        // Reject incomplete shard sets: every shard 1..=total_shards must be present
        if total_shards == 0
            || items.len() != total_shards
            || !items
                .iter()
                .enumerate()
                .all(|(pos, (shard_idx, _))| *shard_idx == pos + 1)
        {
            continue;
        }
        let shards: Vec<HfGgufShardSpec> = items.into_iter().map(|(_, s)| s).collect();
        let Some(first) = shards.first().cloned() else {
            continue;
        };
        let combined_size: u64 = shards
            .iter()
            .fold(0u64, |acc, s| acc.saturating_add(s.size_bytes));
        let is_mmproj = is_mmproj_filename(&prefix);
        let quantization = infer_quant_from_filename(&prefix.to_ascii_uppercase());
        let display_name = format!("{prefix}.gguf");

        single_files.push(HfGgufFileOption {
            id: first.rfilename.clone(),
            filename: first.filename.clone(),
            rfilename: first.rfilename.clone(),
            display_name,
            quantization,
            size_bytes: combined_size,
            min_vram_mb: estimate_min_vram_mb(combined_size),
            is_mmproj,
            shard_count: total_shards,
            shards,
            sha256: None,
        });
    }

    single_files.sort_by(|a, b| {
        a.is_mmproj
            .cmp(&b.is_mmproj)
            .then_with(|| a.size_bytes.cmp(&b.size_bytes))
            .then_with(|| a.filename.cmp(&b.filename))
    });
    single_files
}

fn map_hf_http_error(status: StatusCode, retry_after: Option<&str>, context: &str) -> AppError {
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => AppError::DownloadFailed(format!(
            "HTTP {} — دسترسی به {} مجاز نیست؛ برای مخازن محدود HuggingFace، توکن دسترسی (HF Token) را در تنظیمات وارد کنید.",
            status.as_u16(),
            context
        )),
        StatusCode::NOT_FOUND => AppError::DownloadFailed(format!(
            "HTTP 404 — مخزن یا فایل {} در HuggingFace یافت نشد.",
            context
        )),
        StatusCode::TOO_MANY_REQUESTS => {
            let retry_hint = retry_after
                .map(|s| format!("Retry-After: {s}s"))
                .unwrap_or_else(|| "rate limit".to_string());
            AppError::DownloadFailed(format!(
                "HTTP 429 — محدودیت نرخ درخواست HuggingFace ({retry_hint}). لطفاً کمی بعد دوباره تلاش کنید."
            ))
        }
        _ => AppError::DownloadFailed(format!(
            "HTTP {} while querying HuggingFace ({context})",
            status.as_u16()
        )),
    }
}

fn build_hf_get_request(
    client: &Client,
    canonical_url: &str,
    hf_token: Option<&str>,
    hf_mirror: Option<&str>,
) -> reqwest::RequestBuilder {
    let effective_url = apply_hf_mirror(canonical_url, hf_mirror);
    let send_token = should_send_hf_token(&effective_url, hf_mirror);
    let mut req = client
        .get(&effective_url)
        .timeout(HF_API_REQUEST_TIMEOUT)
        .header(
            reqwest::header::USER_AGENT,
            concat!("FYBY/", env!("CARGO_PKG_VERSION")),
        )
        .header(reqwest::header::ACCEPT, "application/json");
    if send_token {
        if let Some(token) = hf_token.map(str::trim).filter(|s| !s.is_empty()) {
            req = req.bearer_auth(token);
        }
    }
    req
}

/// Queries the HuggingFace models API filtered to GGUF models.
pub async fn search_hf_gguf_models(
    client: &Client,
    opts: &HfSearchOptions,
) -> Result<Vec<HfModelSummary>, AppError> {
    let limit = opts
        .limit
        .unwrap_or(DEFAULT_SEARCH_LIMIT)
        .clamp(1, MAX_SEARCH_LIMIT);
    let sort = match opts.sort.as_deref().map(str::trim) {
        Some("likes") => "likes",
        Some("lastModified") => "lastModified",
        Some("trendingScore") => "trendingScore",
        _ => "downloads",
    };

    let mut url = url::Url::parse(&format!("{HF_API_BASE}/api/models"))
        .map_err(|e| AppError::InvalidInput(format!("Invalid HF API URL: {e}")))?;
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("filter", "gguf");
        pairs.append_pair("sort", sort);
        pairs.append_pair("direction", "-1");
        pairs.append_pair("limit", &limit.to_string());
        if let Some(q) = opts
            .query
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            pairs.append_pair("search", q);
        }
    }

    let req = build_hf_get_request(
        client,
        url.as_str(),
        opts.hf_token.as_deref(),
        opts.hf_mirror.as_deref(),
    );

    let resp = req
        .send()
        .await
        .map_err(|e| AppError::DownloadFailed(format!("HuggingFace Hub request failed: {e}")))?;

    let status = resp.status();
    if !status.is_success() {
        let retry_after = resp
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);
        return Err(map_hf_http_error(
            status,
            retry_after.as_deref(),
            "HuggingFace Hub search",
        ));
    }

    let raw_models: Vec<RawHfModel> = resp.json().await.map_err(|e| {
        AppError::DownloadFailed(format!("Invalid HuggingFace search response: {e}"))
    })?;

    let results = raw_models
        .into_iter()
        .filter_map(|m| {
            let repo_id = m.id.or(m.model_id)?;
            let mut parts = repo_id.splitn(2, '/');
            let owner = parts.next().unwrap_or("").to_string();
            let name = parts.next().unwrap_or(&repo_id).to_string();
            let author = m.author.filter(|a| !a.is_empty()).unwrap_or(owner);
            Some(HfModelSummary {
                repo_id,
                author,
                name,
                downloads: m.downloads,
                likes: m.likes,
                last_modified: m.last_modified,
                gated: m.gated,
                private: m.private,
                tags: m.tags,
                pipeline_tag: m.pipeline_tag,
            })
        })
        .collect();

    Ok(results)
}

/// Fetches the GGUF file tree for a given `owner/repo` identifier or HuggingFace URL.
pub async fn inspect_hf_gguf_repo(
    client: &Client,
    repo_input: &str,
    hf_token: Option<&str>,
    hf_mirror: Option<&str>,
) -> Result<HfRepoInspection, AppError> {
    let repo_id = parse_hf_repo_id(repo_input, hf_mirror).ok_or_else(|| {
        AppError::InvalidInput(format!(
            "Invalid HuggingFace repository identifier or URL: {repo_input}"
        ))
    })?;

    let canonical_url = format!("{HF_API_BASE}/api/models/{repo_id}/tree/main?recursive=true");
    let req = build_hf_get_request(client, &canonical_url, hf_token, hf_mirror);

    let resp = req.send().await.map_err(|e| {
        AppError::DownloadFailed(format!("HuggingFace Hub request failed ({repo_id}): {e}"))
    })?;

    let status = resp.status();
    if !status.is_success() {
        let retry_after = resp
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);
        return Err(map_hf_http_error(status, retry_after.as_deref(), &repo_id));
    }

    let entries: Vec<HfTreeEntry> = resp
        .json()
        .await
        .map_err(|e| AppError::DownloadFailed(format!("Invalid HuggingFace tree response: {e}")))?;

    let files = group_tree_entries_into_gguf_options(entries);

    Ok(HfRepoInspection { repo_id, files })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn parses_repo_ids_and_urls_safely() {
        assert_eq!(
            parse_hf_repo_id("bartowski/Qwen2.5-7B-Instruct-GGUF", None).as_deref(),
            Some("bartowski/Qwen2.5-7B-Instruct-GGUF")
        );
        assert_eq!(
            parse_hf_repo_id(
                "https://huggingface.co/bartowski/Qwen2.5-7B-Instruct-GGUF/tree/main",
                None
            )
            .as_deref(),
            Some("bartowski/Qwen2.5-7B-Instruct-GGUF")
        );
        assert_eq!(
            parse_hf_repo_id(
                "https://huggingface.co/unsloth/gemma-3-4b-it-GGUF/blob/main/gemma-3-4b-it-Q4_K_M.gguf",
                None
            )
            .as_deref(),
            Some("unsloth/gemma-3-4b-it-GGUF")
        );
        assert_eq!(
            parse_hf_repo_id(
                "https://hf-mirror.com/Qwen/Qwen2.5-7B-Instruct-GGUF",
                Some("https://hf-mirror.com")
            )
            .as_deref(),
            Some("Qwen/Qwen2.5-7B-Instruct-GGUF")
        );
        // Rejects unrelated hosts, traversal, or plain keywords
        assert_eq!(parse_hf_repo_id("qwen 2.5", None), None);
        assert_eq!(parse_hf_repo_id("https://evil.example.com/a/b", None), None);
        assert_eq!(parse_hf_repo_id("../etc/passwd", None), None);
        assert_eq!(parse_hf_repo_id("owner/../repo", None), None);
    }

    #[test]
    fn sanitizes_download_filenames_and_blocks_traversal() {
        assert_eq!(
            sanitize_download_filename("Qwen2.5-7B-Q4_K_M.gguf").unwrap(),
            "Qwen2.5-7B-Q4_K_M.gguf"
        );
        assert_eq!(
            sanitize_download_filename("Q4_K_M/Qwen2.5-7B-Q4_K_M.gguf").unwrap(),
            "Qwen2.5-7B-Q4_K_M.gguf"
        );
        assert!(sanitize_download_filename("../evil.gguf").is_err());
        assert!(sanitize_download_filename("..\\evil.gguf").is_err());
        assert!(sanitize_download_filename("C:\\evil.gguf").is_err());
        assert!(sanitize_download_filename("C:evil.gguf").is_err());
        assert!(sanitize_download_filename("CON.gguf").is_err());
        assert!(sanitize_download_filename("model.bin").is_err());
        assert!(sanitize_download_filename("").is_err());

        // Windows-illegal characters (< > : " | ? *) are replaced and trailing dots/spaces stripped
        assert_eq!(
            sanitize_download_filename("bad<name>\"|?*.gguf").unwrap(),
            "bad_name_____.gguf"
        );
        assert_eq!(
            sanitize_download_filename("model:q4.gguf...  ").unwrap(),
            "model_q4.gguf"
        );
        assert_eq!(
            repo_storage_subdir_name("bartowski/Qwen2.5-7B-Instruct-GGUF").unwrap(),
            "bartowski--Qwen2.5-7B-Instruct-GGUF"
        );
    }

    #[test]
    fn rejects_incomplete_split_gguf_shard_sets() {
        let entries = vec![
            // Missing shard 3 of 3
            HfTreeEntry {
                entry_type: "file".into(),
                path: "Q4_K_M/Broken-00001-of-00003.gguf".into(),
                size: Some(1_000_000),
                lfs: None,
            },
            HfTreeEntry {
                entry_type: "file".into(),
                path: "Q4_K_M/Broken-00002-of-00003.gguf".into(),
                size: Some(1_000_000),
                lfs: None,
            },
            // Missing shard 1 of 2
            HfTreeEntry {
                entry_type: "file".into(),
                path: "Q8_0/MissingFirst-00002-of-00002.gguf".into(),
                size: Some(1_000_000),
                lfs: None,
            },
            // Complete 2-of-2 set
            HfTreeEntry {
                entry_type: "file".into(),
                path: "Q5_K_M/Good-00002-of-00002.gguf".into(),
                size: Some(2_000_000),
                lfs: None,
            },
            HfTreeEntry {
                entry_type: "file".into(),
                path: "Q5_K_M/Good-00001-of-00002.gguf".into(),
                size: Some(2_000_000),
                lfs: None,
            },
        ];

        let grouped = group_tree_entries_into_gguf_options(entries);
        assert_eq!(grouped.len(), 1);
        assert_eq!(grouped[0].display_name, "Good.gguf");
        assert_eq!(grouped[0].shard_count, 2);
        assert_eq!(grouped[0].shards[0].filename, "Good-00001-of-00002.gguf");
    }

    #[test]
    fn build_hf_get_request_omits_bearer_token_on_non_loopback_http_mirror_and_sets_timeout() {
        let client = Client::builder().no_proxy().build().unwrap();
        let req = build_hf_get_request(
            &client,
            "https://huggingface.co/api/models",
            Some("hf_top_secret"),
            Some("http://insecure-mirror.example.com"),
        )
        .build()
        .unwrap();
        assert_eq!(req.timeout(), Some(&HF_API_REQUEST_TIMEOUT));
        assert!(req.headers().get(reqwest::header::AUTHORIZATION).is_none());

        let https_req = build_hf_get_request(
            &client,
            "https://huggingface.co/api/models",
            Some("hf_top_secret"),
            Some("https://hf-mirror.com"),
        )
        .build()
        .unwrap();
        assert_eq!(
            https_req
                .headers()
                .get(reqwest::header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok()),
            Some("Bearer hf_top_secret")
        );
    }

    #[test]
    fn groups_split_gguf_shards_and_flags_mmproj() {
        let entries = vec![
            HfTreeEntry {
                entry_type: "file".into(),
                path: "README.md".into(),
                size: Some(2048),
                lfs: None,
            },
            HfTreeEntry {
                entry_type: "file".into(),
                path: "Q4_K_M/Qwen2.5-32B-Q4_K_M-00002-of-00003.gguf".into(),
                size: Some(2_000_000_000),
                lfs: Some(HfTreeLfs {
                    oid: Some("b".repeat(64)),
                    size: Some(2_000_000_000),
                }),
            },
            HfTreeEntry {
                entry_type: "file".into(),
                path: "Q4_K_M/Qwen2.5-32B-Q4_K_M-00001-of-00003.gguf".into(),
                size: Some(2_500_000_000),
                lfs: Some(HfTreeLfs {
                    oid: Some("a".repeat(64)),
                    size: Some(2_500_000_000),
                }),
            },
            HfTreeEntry {
                entry_type: "file".into(),
                path: "Q4_K_M/Qwen2.5-32B-Q4_K_M-00003-of-00003.gguf".into(),
                size: Some(1_500_000_000),
                lfs: Some(HfTreeLfs {
                    oid: Some("c".repeat(64)),
                    size: Some(1_500_000_000),
                }),
            },
            HfTreeEntry {
                entry_type: "file".into(),
                path: "Qwen2.5-32B-Q3_K_M.gguf".into(),
                size: Some(4_000_000_000),
                lfs: None,
            },
            HfTreeEntry {
                entry_type: "file".into(),
                path: "mmproj-model-f16.gguf".into(),
                size: Some(800_000_000),
                lfs: None,
            },
        ];

        let grouped = group_tree_entries_into_gguf_options(entries);
        assert_eq!(grouped.len(), 3);

        // Non-mmproj sorted by size ascending: Q3_K_M (4GB), split Q4_K_M (6GB), then mmproj
        assert_eq!(grouped[0].quantization, "Q3_K_M");
        assert_eq!(grouped[0].shard_count, 1);
        assert!(!grouped[0].is_mmproj);

        assert_eq!(grouped[1].quantization, "Q4_K_M");
        assert_eq!(grouped[1].shard_count, 3);
        assert_eq!(grouped[1].size_bytes, 6_000_000_000);
        assert_eq!(grouped[1].shards.len(), 3);
        assert_eq!(
            grouped[1].shards[0].filename,
            "Qwen2.5-32B-Q4_K_M-00001-of-00003.gguf"
        );
        assert_eq!(
            grouped[1].shards[2].filename,
            "Qwen2.5-32B-Q4_K_M-00003-of-00003.gguf"
        );

        assert!(grouped[2].is_mmproj);
        assert_eq!(grouped[2].quantization, "F16");
    }

    async fn spawn_mock_http(
        status_line: &'static str,
        body: String,
    ) -> (String, tokio::sync::oneshot::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req_str = String::from_utf8_lossy(&buf[..n]).to_string();
            let _ = tx.send(req_str);
            let resp = format!(
                "{status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        });
        (format!("http://{addr}"), rx)
    }

    #[tokio::test]
    async fn search_applies_mirror_and_scoped_bearer_token() {
        let body = r#"[{"id":"bartowski/Qwen2.5-7B-Instruct-GGUF","downloads":42000,"likes":120,"gated":"auto","tags":["gguf","text-generation"]}]"#.to_string();
        let (mirror_base, req_rx) = spawn_mock_http("HTTP/1.1 200 OK", body).await;

        let client = Client::builder().no_proxy().build().unwrap();
        let res = search_hf_gguf_models(
            &client,
            &HfSearchOptions {
                query: Some("qwen".into()),
                sort: Some("downloads".into()),
                limit: Some(10),
                hf_token: Some("hf_secret_123".into()),
                hf_mirror: Some(mirror_base),
            },
        )
        .await
        .unwrap();

        let captured = req_rx.await.unwrap();
        assert!(captured.contains("GET /api/models?filter=gguf"));
        assert!(captured.contains("search=qwen"));
        assert!(captured
            .to_ascii_lowercase()
            .contains("authorization: bearer hf_secret_123"));

        assert_eq!(res.len(), 1);
        assert_eq!(res[0].repo_id, "bartowski/Qwen2.5-7B-Instruct-GGUF");
        assert!(res[0].gated);
        assert_eq!(res[0].downloads, 42000);
    }

    #[tokio::test]
    async fn inspect_maps_401_404_429_errors_cleanly() {
        let client = Client::builder().no_proxy().build().unwrap();

        let (mirror_401, _) = spawn_mock_http("HTTP/1.1 401 Unauthorized", "{}".into()).await;
        let err_401 = inspect_hf_gguf_repo(&client, "meta/gated-repo", None, Some(&mirror_401))
            .await
            .unwrap_err();
        assert!(err_401.to_string().contains("HTTP 401"));

        let (mirror_404, _) = spawn_mock_http("HTTP/1.1 404 Not Found", "{}".into()).await;
        let err_404 = inspect_hf_gguf_repo(&client, "nobody/missing-repo", None, Some(&mirror_404))
            .await
            .unwrap_err();
        assert!(err_404.to_string().contains("HTTP 404"));

        let (mirror_429, _) = spawn_mock_http("HTTP/1.1 429 Too Many Requests", "{}".into()).await;
        let err_429 = inspect_hf_gguf_repo(&client, "bartowski/qwen", None, Some(&mirror_429))
            .await
            .unwrap_err();
        assert!(err_429.to_string().contains("HTTP 429"));
    }
}
