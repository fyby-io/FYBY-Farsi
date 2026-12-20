use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::commands::chat::estimate_persian_tokens;
use crate::db::Database;
use crate::error::AppError;
use crate::normalization::{normalize_for_fts_index, normalize_persian_preserve_zwnj};

/// Safety limits for zero-embedding local document ingestion.
pub const MAX_KNOWLEDGE_FILE_BYTES: u64 = 15 * 1024 * 1024; // 15 MiB per file
/// Hard cap on decompressed `word/document.xml` bytes to defeat ZIP-bomb OOM DoS attacks.
pub const MAX_DOCX_XML_BYTES: usize = 32 * 1024 * 1024; // 32 MiB decompressed XML
pub const MAX_FOLDER_DOCUMENTS: usize = 400;
pub const MAX_FOLDER_DEPTH: usize = 8;
const TARGET_SECTION_CHARS: usize = 1600;
const HARD_SECTION_CHARS: usize = 2200;

const IGNORED_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    ".vscode",
    ".idea",
    ".next",
    ".nuxt",
    ".turbo",
    ".cache",
    ".cargo",
    ".venv",
    "venv",
    "__pycache__",
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    "coverage",
    "vendor",
    "bin",
    "obj",
];

const TEXT_CODE_EXTS: &[&str] = &[
    "txt", "md", "markdown", "json", "jsonl", "csv", "tsv", "yaml", "yml", "toml", "xml", "html",
    "htm", "css", "scss", "js", "jsx", "ts", "tsx", "mjs", "cjs", "py", "rs", "go", "java", "kt",
    "swift", "c", "h", "cpp", "hpp", "cc", "cs", "php", "rb", "sh", "bash", "zsh", "ps1", "sql",
    "ini", "cfg", "conf", "env", "log", "tex", "rst", "org",
];

const PERSIAN_STOPWORDS: &[&str] = &[
    "از",
    "در",
    "به",
    "با",
    "که",
    "را",
    "این",
    "آن",
    "ان",
    "برای",
    "براي",
    "است",
    "هست",
    "نیست",
    "می",
    "های",
    "ها",
    "یک",
    "چه",
    "چرا",
    "چگونه",
    "آیا",
    "ایا",
    "توضیح",
    "بده",
    "کن",
    "کنید",
    "شد",
    "شده",
    "شود",
    "بود",
    "باشد",
    "دارد",
    "دارند",
    "هم",
    "یا",
    "اما",
    "اگر",
    "تا",
    "بر",
    "پس",
    "من",
    "تو",
    "او",
    "ما",
    "شما",
    "آنها",
    "انها",
    "خود",
    "همه",
    "فقط",
    "خیلی",
    "بیشتر",
    "درباره",
    "مورد",
    "لطفا",
    "سلام",
    "میشه",
    "میشود",
    "بگو",
    "بنویس",
    "خلاصه",
    "فایل",
    "سند",
    "اسناد",
];

const ENGLISH_STOPWORDS: &[&str] = &[
    "the",
    "and",
    "for",
    "with",
    "that",
    "this",
    "from",
    "are",
    "was",
    "were",
    "have",
    "has",
    "had",
    "not",
    "but",
    "what",
    "how",
    "why",
    "when",
    "where",
    "who",
    "which",
    "about",
    "into",
    "your",
    "our",
    "their",
    "there",
    "here",
    "can",
    "could",
    "would",
    "should",
    "will",
    "just",
    "please",
    "explain",
    "tell",
    "describe",
    "summarize",
    "summary",
    "give",
    "show",
    "find",
    "does",
    "did",
    "file",
    "files",
    "document",
    "documents",
    "folder",
    "page",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractedSection {
    pub ordinal: usize,
    pub heading: String,
    pub content: String,
    pub char_count: usize,
}

#[derive(Debug, Clone)]
pub struct ExtractedDocument {
    pub file_name: String,
    pub relative_path: String,
    pub source_path: String,
    pub file_kind: String,
    pub size_bytes: u64,
    pub modified_ms: i64,
    pub content_hash: String,
    pub char_count: usize,
    pub sections: Vec<ExtractedSection>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeCollection {
    pub id: String,
    pub name: String,
    pub description: String,
    pub source_folder: Option<String>,
    pub document_count: usize,
    pub section_count: usize,
    pub total_chars: usize,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeDocument {
    pub id: String,
    pub collection_id: String,
    pub file_name: String,
    pub relative_path: String,
    pub source_path: String,
    pub file_kind: String,
    pub size_bytes: u64,
    pub char_count: usize,
    pub section_count: usize,
    pub content_hash: String,
    pub modified_ms: i64,
    pub indexed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeSearchHit {
    pub section_id: String,
    pub document_id: String,
    pub collection_id: String,
    pub file_name: String,
    pub relative_path: String,
    pub file_kind: String,
    pub heading: String,
    pub excerpt: String,
    pub ordinal: usize,
    pub rank: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeCitation {
    pub document_id: String,
    pub file_name: String,
    pub relative_path: String,
    pub heading: String,
    pub excerpt: String,
    /// `"full"` (small collection injected directly), `"bm25"` (FTS5 match), or `"outline"` (fallback summary)
    pub mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeImportSummary {
    pub collection: KnowledgeCollection,
    pub imported: usize,
    pub updated: usize,
    pub skipped_unchanged: usize,
    pub removed_missing: usize,
    pub failed: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct KnowledgeGroundingContext {
    pub prompt_block: String,
    pub citations: Vec<KnowledgeCitation>,
    pub mode: String,
}

/// Classifies supported local knowledge file formats by extension.
pub fn classify_file_kind(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "pdf" => Some("pdf"),
        "docx" => Some("docx"),
        "md" | "markdown" => Some("markdown"),
        "txt" | "log" | "rst" | "org" | "tex" | "csv" | "tsv" => Some("text"),
        e if TEXT_CODE_EXTS.contains(&e) => Some("code"),
        _ => None,
    }
}

/// Computes SHA-256 hex digest of raw file bytes for incremental folder re-sync.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Extracts structured sections from a local file (PDF, DOCX, Markdown, Code, Plain Text).
pub fn extract_document_from_path(
    path: &Path,
    relative_path: Option<&str>,
) -> Result<ExtractedDocument, AppError> {
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() {
        return Err(AppError::InvalidInput(format!(
            "مسیر فایل معتبر نیست: {}",
            path.display()
        )));
    }
    let size_bytes = meta.len();
    if size_bytes == 0 {
        return Err(AppError::InvalidInput(format!(
            "فایل خالی است: {}",
            path.display()
        )));
    }
    if size_bytes > MAX_KNOWLEDGE_FILE_BYTES {
        return Err(AppError::InvalidInput(format!(
            "حجم فایل «{}» بیش از حد مجاز ۱۵ مگابایت است.",
            path.file_name().and_then(|n| n.to_str()).unwrap_or("file")
        )));
    }

    let file_kind = classify_file_kind(path).ok_or_else(|| {
        AppError::InvalidInput(format!(
            "فرمت فایل پشتیبانی نمی‌شود: {}",
            path.file_name().and_then(|n| n.to_str()).unwrap_or("file")
        ))
    })?;

    let bytes = std::fs::read(path)?;
    let content_hash = sha256_hex(&bytes);
    let modified_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("document")
        .to_string();
    let rel = relative_path
        .map(|s| s.replace('\\', "/"))
        .unwrap_or_else(|| file_name.clone());

    let sections = match file_kind {
        "pdf" => extract_pdf_sections(&bytes)?,
        "docx" => extract_docx_sections(&bytes)?,
        "markdown" => {
            let text = decode_utf8_text(&bytes)?;
            split_markdown_sections(&text)
        }
        "code" => {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let raw = decode_utf8_text(&bytes)?;
            let text = if ext == "html" || ext == "htm" {
                strip_html_to_text(&raw)
            } else {
                raw
            };
            split_line_numbered_sections(&text)
        }
        _ => {
            let text = decode_utf8_text(&bytes)?;
            split_plain_text_sections(&text)
        }
    };

    if sections.is_empty() {
        return Err(AppError::InvalidInput(format!(
            "متن قابل خواندنی در فایل «{file_name}» یافت نشد (در صورت اسکن تصویری بودن PDF، تصویر آن را در گفت‌وگو پیوست کنید)."
        )));
    }

    let char_count = sections.iter().map(|s| s.char_count).sum();

    Ok(ExtractedDocument {
        file_name,
        relative_path: rel,
        source_path: path.to_string_lossy().to_string(),
        file_kind: file_kind.to_string(),
        size_bytes,
        modified_ms,
        content_hash,
        char_count,
        sections,
    })
}

fn decode_utf8_text(bytes: &[u8]) -> Result<String, AppError> {
    // Reject obvious binary payloads (NUL bytes in prefix)
    let sample_len = bytes.len().min(4096);
    if bytes[..sample_len].contains(&0) {
        return Err(AppError::InvalidInput(
            "فایل باینری است و متن قابل استخراج ندارد.".into(),
        ));
    }
    let text = String::from_utf8_lossy(bytes);
    let cleaned = text.trim_start_matches('\u{FEFF}');
    Ok(normalize_persian_preserve_zwnj(cleaned))
}

/// Reserves ~30% of the active model context window for inline document injection
/// or grounded local knowledge (clamped to 1,600..10,000 tokens).
pub fn inline_knowledge_token_budget(ctx_limit: usize) -> usize {
    ((ctx_limit * 30) / 100).clamp(1600, 10000)
}

/// Extracts structured sections from raw PDF or DOCX bytes uploaded directly in chat.
/// Enforces `MAX_KNOWLEDGE_FILE_BYTES`, preserves Persian ZWNJ normalization, and catches panics.
pub fn extract_chat_document_from_bytes(
    file_name: &str,
    bytes: &[u8],
) -> Result<ExtractedDocument, AppError> {
    let clean_name = Path::new(file_name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("document")
        .trim()
        .to_string();
    let display_name = if clean_name.is_empty() {
        "document".to_string()
    } else {
        clean_name
    };

    let size_bytes = bytes.len() as u64;
    if size_bytes == 0 {
        return Err(AppError::InvalidInput(format!(
            "DOCUMENT_EMPTY: فایل «{display_name}» خالی است."
        )));
    }
    if size_bytes > MAX_KNOWLEDGE_FILE_BYTES {
        return Err(AppError::InvalidInput(format!(
            "DOCUMENT_TOO_LARGE: حجم فایل «{display_name}» بیش از حد مجاز ۱۵ مگابایت است."
        )));
    }

    let file_kind = classify_file_kind(Path::new(&display_name))
        .filter(|k| matches!(*k, "pdf" | "docx"))
        .ok_or_else(|| {
            AppError::InvalidInput(format!(
                "DOCUMENT_UNSUPPORTED: فرمت فایل پشتیبانی نمی‌شود: {display_name}"
            ))
        })?;

    let sections = match file_kind {
        "pdf" => extract_pdf_sections(bytes)?,
        "docx" => extract_docx_sections(bytes)?,
        _ => unreachable!(),
    };

    if sections.is_empty() {
        if file_kind == "pdf" {
            return Err(AppError::InvalidInput(format!(
                "PDF_SCANNED_OR_EMPTY: متن قابل خواندنی در فایل «{display_name}» یافت نشد (در صورت اسکن تصویری بودن PDF، تصویر صفحات آن را در گفت‌وگو پیوست کنید)."
            )));
        }
        return Err(AppError::InvalidInput(format!(
            "DOCUMENT_EMPTY: متن قابل خواندنی در فایل «{display_name}» یافت نشد."
        )));
    }

    let char_count = sections.iter().map(|s| s.char_count).sum();
    let content_hash = sha256_hex(bytes);
    let modified_ms = chrono::Utc::now().timestamp_millis();

    Ok(ExtractedDocument {
        file_name: display_name.clone(),
        relative_path: display_name.clone(),
        source_path: format!("chat-upload://{content_hash}/{display_name}"),
        file_kind: file_kind.to_string(),
        size_bytes,
        modified_ms,
        content_hash,
        char_count,
        sections,
    })
}

/// Renders an extracted document's sections into clean normalized full text for inline prompt injection.
pub fn render_extracted_document_text(doc: &ExtractedDocument) -> String {
    let mut parts = Vec::with_capacity(doc.sections.len());
    for sec in &doc.sections {
        let heading = sec.heading.trim();
        if heading.is_empty() || heading == "Document" {
            parts.push(sec.content.clone());
        } else {
            parts.push(format!("### {heading}\n{}", sec.content));
        }
    }
    parts.join("\n\n")
}

pub fn extract_pdf_sections(bytes: &[u8]) -> Result<Vec<ExtractedSection>, AppError> {
    let owned = bytes.to_vec();
    let extracted = std::panic::catch_unwind(move || pdf_extract::extract_text_from_mem(&owned))
        .map_err(|_| {
            AppError::InvalidInput("PDF_CORRUPT: خطای داخلی هنگام خواندن ساختار PDF.".into())
        })?
        .map_err(|e| {
            let err_str = e.to_string();
            let lower = err_str.to_ascii_lowercase();
            if lower.contains("encrypt") || lower.contains("password") || lower.contains("decrypt")
            {
                AppError::InvalidInput(
                    "PDF_ENCRYPTED: این فایل PDF رمزگذاری‌شده است و امکان استخراج متن آن وجود ندارد."
                        .into(),
                )
            } else {
                AppError::InvalidInput(format!(
                    "PDF_EXTRACT_FAILED: استخراج متن PDF ناموفق بود: {err_str}"
                ))
            }
        })?;

    let normalized = normalize_persian_preserve_zwnj(&extracted);
    let mut out = Vec::new();
    let pages: Vec<&str> = normalized.split('\u{000C}').collect();

    for (idx, raw_page) in pages.iter().enumerate() {
        let page_text = clean_extracted_whitespace(raw_page);
        if page_text.is_empty() {
            continue;
        }
        let base_heading = format!("Page {}", idx + 1);
        let chunks = split_into_sized_chunks(&page_text, TARGET_SECTION_CHARS, HARD_SECTION_CHARS);
        let total_chunks = chunks.len();
        for (part, chunk) in chunks.into_iter().enumerate() {
            let heading = if total_chunks > 1 {
                format!("{base_heading} (part {})", part + 1)
            } else {
                base_heading.clone()
            };
            let char_count = chunk.chars().count();
            out.push(ExtractedSection {
                ordinal: out.len(),
                heading,
                content: chunk,
                char_count,
            });
        }
    }

    Ok(out)
}

/// Pure-Rust DOCX extractor using `zip` + lightweight XML paragraph/heading parser
/// (zero Python, zero external binary, full UTF-8 Persian & table support).
pub fn extract_docx_sections(bytes: &[u8]) -> Result<Vec<ExtractedSection>, AppError> {
    let cursor = Cursor::new(bytes);
    let mut archive = zip::ZipArchive::new(cursor)
        .map_err(|e| AppError::InvalidInput(format!("فایل DOCX نامعتبر است: {e}")))?;

    let xml = {
        let doc_entry = archive.by_name("word/document.xml").map_err(|_| {
            AppError::InvalidInput("ساختار word/document.xml در فایل DOCX یافت نشد.".into())
        })?;
        // Read with a strict decompressed byte cap rather than trusting ZIP header `size()`
        // so crafted ZIP bombs cannot expand into multi-GB allocations.
        let mut xml_bytes = Vec::new();
        doc_entry
            .take((MAX_DOCX_XML_BYTES as u64) + 1)
            .read_to_end(&mut xml_bytes)
            .map_err(|e| AppError::InvalidInput(format!("خواندن متن DOCX ناموفق بود: {e}")))?;
        if xml_bytes.len() > MAX_DOCX_XML_BYTES {
            return Err(AppError::InvalidInput(
                "DOCUMENT_TOO_LARGE: حجم متن استخراج‌شده فایل DOCX بیش از حد مجاز ۳۲ مگابایت است."
                    .into(),
            ));
        }
        String::from_utf8(xml_bytes)
            .map_err(|e| AppError::InvalidInput(format!("خواندن متن DOCX ناموفق بود: {e}")))?
    };

    let paragraphs = parse_docx_paragraphs(&xml);
    if paragraphs.is_empty() {
        return Ok(Vec::new());
    }

    let mut sections: Vec<ExtractedSection> = Vec::new();
    let mut current_heading = "Document".to_string();
    let mut buf = String::new();

    let flush = |heading: &str, buf: &mut String, out: &mut Vec<ExtractedSection>| {
        let trimmed = clean_extracted_whitespace(buf);
        buf.clear();
        if trimmed.is_empty() {
            return;
        }
        let chunks = split_into_sized_chunks(&trimmed, TARGET_SECTION_CHARS, HARD_SECTION_CHARS);
        let total = chunks.len();
        for (i, chunk) in chunks.into_iter().enumerate() {
            let h = if total > 1 {
                format!("{heading} (part {})", i + 1)
            } else {
                heading.to_string()
            };
            let char_count = chunk.chars().count();
            out.push(ExtractedSection {
                ordinal: out.len(),
                heading: h,
                content: chunk,
                char_count,
            });
        }
    };

    for (is_heading, text) in paragraphs {
        let norm = normalize_persian_preserve_zwnj(&text);
        let trimmed = norm.trim();
        if trimmed.is_empty() {
            continue;
        }
        if is_heading && trimmed.chars().count() <= 140 {
            flush(&current_heading, &mut buf, &mut sections);
            current_heading = trimmed.to_string();
        } else {
            if !buf.is_empty() {
                buf.push_str("\n\n");
            }
            buf.push_str(trimmed);
        }
    }
    flush(&current_heading, &mut buf, &mut sections);

    Ok(sections)
}

fn parse_docx_paragraphs(xml: &str) -> Vec<(bool, String)> {
    let mut results = Vec::new();
    let mut rest = xml;

    while let Some(p_start) = find_xml_open_tag(rest, "w:p") {
        let after_start = &rest[p_start..];
        let Some(tag_end) = after_start.find('>') else {
            break;
        };
        // Self-closing <w:p/>
        if after_start[..tag_end].ends_with('/') {
            rest = &after_start[tag_end + 1..];
            continue;
        }
        let inner_start = &after_start[tag_end + 1..];
        let Some(p_end) = inner_start.find("</w:p>") else {
            break;
        };
        let p_body = &inner_start[..p_end];
        rest = &inner_start[p_end + "</w:p>".len()..];

        let is_heading = is_docx_heading_paragraph(p_body);
        let text = extract_docx_runs_text(p_body);
        if !text.trim().is_empty() {
            results.push((is_heading, text));
        }
    }

    results
}

fn find_xml_open_tag(haystack: &str, tag: &str) -> Option<usize> {
    let needle = format!("<{tag}");
    let mut offset = 0;
    while let Some(pos) = haystack[offset..].find(&needle) {
        let abs = offset + pos;
        let next_idx = abs + needle.len();
        let next_ch = haystack[next_idx..].chars().next();
        if matches!(
            next_ch,
            Some(' ') | Some('>') | Some('/') | Some('\t') | Some('\n') | Some('\r')
        ) {
            return Some(abs);
        }
        offset = next_idx;
    }
    None
}

fn is_docx_heading_paragraph(p_body: &str) -> bool {
    let Some(style_pos) = p_body.find("<w:pStyle") else {
        return false;
    };
    let slice = &p_body[style_pos..];
    let Some(end) = slice.find('>') else {
        return false;
    };
    let tag = &slice[..end].to_ascii_lowercase();
    tag.contains("heading") || tag.contains("title") || tag.contains("toc")
}

fn extract_docx_runs_text(p_body: &str) -> String {
    let mut out = String::new();
    let mut i = 0;
    let bytes = p_body.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let tail = &p_body[i..];
            if let Some(after_tag) = tail.strip_prefix("<w:t") {
                let next_ch = after_tag.chars().next();
                if matches!(next_ch, Some('>') | Some(' ')) {
                    if let Some(gt) = tail.find('>') {
                        let content_start = i + gt + 1;
                        if let Some(close_rel) = p_body[content_start..].find("</w:t>") {
                            let raw = &p_body[content_start..content_start + close_rel];
                            out.push_str(&decode_xml_entities(raw));
                            i = content_start + close_rel + "</w:t>".len();
                            continue;
                        }
                    }
                }
            } else if tail.starts_with("<w:tab") {
                out.push('\t');
            } else if tail.starts_with("<w:br") || tail.starts_with("<w:cr") {
                out.push('\n');
            }
            if let Some(gt) = tail.find('>') {
                i += gt + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn decode_xml_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut chars = input.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if ch == '&' {
            if let Some(semi_rel) = input[idx + 1..].find(';') {
                if semi_rel <= 12 {
                    let entity = &input[idx + 1..idx + 1 + semi_rel];
                    let decoded = match entity {
                        "amp" => Some('&'),
                        "lt" => Some('<'),
                        "gt" => Some('>'),
                        "quot" => Some('"'),
                        "apos" => Some('\''),
                        "nbsp" => Some(' '),
                        e if e.starts_with("#x") || e.starts_with("#X") => {
                            u32::from_str_radix(&e[2..], 16)
                                .ok()
                                .and_then(char::from_u32)
                        }
                        e if e.starts_with('#') => {
                            e[1..].parse::<u32>().ok().and_then(char::from_u32)
                        }
                        _ => None,
                    };
                    if let Some(d) = decoded {
                        out.push(d);
                        let target = idx + 1 + semi_rel + 1;
                        while let Some(&(next_idx, _)) = chars.peek() {
                            if next_idx < target {
                                chars.next();
                            } else {
                                break;
                            }
                        }
                        continue;
                    }
                }
            }
        }
        out.push(ch);
    }
    out
}

fn strip_html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    let mut skip_block: Option<&'static str> = None;
    let lower = html.to_ascii_lowercase();
    let mut i = 0;
    while i < html.len() {
        if let Some(end_tag) = skip_block {
            if let Some(pos) = lower[i..].find(end_tag) {
                i += pos + end_tag.len();
                skip_block = None;
                continue;
            } else {
                break;
            }
        }
        let ch = html[i..].chars().next().unwrap();
        if ch == '<' {
            if lower[i..].starts_with("<script") {
                skip_block = Some("</script>");
                continue;
            }
            if lower[i..].starts_with("<style") {
                skip_block = Some("</style>");
                continue;
            }
            in_tag = true;
            if lower[i..].starts_with("</p>")
                || lower[i..].starts_with("<br")
                || lower[i..].starts_with("</div>")
                || lower[i..].starts_with("</li>")
                || lower[i..].starts_with("</h")
            {
                out.push('\n');
            }
        } else if ch == '>' {
            in_tag = false;
        } else if !in_tag {
            out.push(ch);
        }
        i += ch.len_utf8();
    }
    decode_xml_entities(&out)
}

/// Heading-aware Markdown splitter preserving hierarchical breadcrumbs (`H1 > H2 > H3`).
pub fn split_markdown_sections(text: &str) -> Vec<ExtractedSection> {
    let mut sections: Vec<ExtractedSection> = Vec::new();
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut current_heading = "Overview".to_string();
    let mut buf = String::new();
    let mut in_fence = false;

    let flush = |heading: &str, buf: &mut String, out: &mut Vec<ExtractedSection>| {
        let trimmed = clean_extracted_whitespace(buf);
        buf.clear();
        if trimmed.is_empty() {
            return;
        }
        let chunks = split_into_sized_chunks(&trimmed, TARGET_SECTION_CHARS, HARD_SECTION_CHARS);
        let total = chunks.len();
        for (i, chunk) in chunks.into_iter().enumerate() {
            let h = if total > 1 {
                format!("{heading} (part {})", i + 1)
            } else {
                heading.to_string()
            };
            let char_count = chunk.chars().count();
            out.push(ExtractedSection {
                ordinal: out.len(),
                heading: h,
                content: chunk,
                char_count,
            });
        }
    };

    for line in text.lines() {
        let trimmed_start = line.trim_start();
        if trimmed_start.starts_with("```") || trimmed_start.starts_with("~~~") {
            in_fence = !in_fence;
        }

        if !in_fence && trimmed_start.starts_with('#') {
            let level = trimmed_start.chars().take_while(|&c| c == '#').count();
            let rest = trimmed_start[level..].trim();
            if (1..=6).contains(&level) && !rest.is_empty() {
                flush(&current_heading, &mut buf, &mut sections);
                while stack.last().is_some_and(|(lvl, _)| *lvl >= level) {
                    stack.pop();
                }
                stack.push((level, rest.trim_end_matches('#').trim().to_string()));
                current_heading = stack
                    .iter()
                    .map(|(_, h)| h.as_str())
                    .collect::<Vec<_>>()
                    .join(" > ");
                continue;
            }
        }

        if !buf.is_empty() {
            buf.push('\n');
        }
        buf.push_str(line);
    }

    flush(&current_heading, &mut buf, &mut sections);
    sections
}

/// Line-numbered splitter for code & structured config files so citations point to exact line ranges.
pub fn split_line_numbered_sections(text: &str) -> Vec<ExtractedSection> {
    let lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut start_line = 0usize;

    while start_line < lines.len() {
        let mut end_line = start_line;
        let mut chars = 0usize;
        while end_line < lines.len() {
            let line_len = lines[end_line].chars().count() + 1;
            if chars > 0 && chars + line_len > TARGET_SECTION_CHARS {
                break;
            }
            chars += line_len;
            end_line += 1;
            if chars >= HARD_SECTION_CHARS {
                break;
            }
        }
        if end_line == start_line {
            end_line += 1;
        }
        let body = lines[start_line..end_line].join("\n").trim().to_string();
        if !body.is_empty() {
            let char_count = body.chars().count();
            out.push(ExtractedSection {
                ordinal: out.len(),
                heading: format!("Lines {}–{}", start_line + 1, end_line),
                content: body,
                char_count,
            });
        }
        start_line = end_line;
    }

    out
}

pub fn split_plain_text_sections(text: &str) -> Vec<ExtractedSection> {
    let cleaned = clean_extracted_whitespace(text);
    if cleaned.is_empty() {
        return Vec::new();
    }
    let chunks = split_into_sized_chunks(&cleaned, TARGET_SECTION_CHARS, HARD_SECTION_CHARS);
    chunks
        .into_iter()
        .enumerate()
        .map(|(i, chunk)| {
            let char_count = chunk.chars().count();
            ExtractedSection {
                ordinal: i,
                heading: format!("Section {}", i + 1),
                content: chunk,
                char_count,
            }
        })
        .collect()
}

fn clean_extracted_whitespace(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut consecutive_blank = 0usize;
    for line in raw.replace("\r\n", "\n").lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            consecutive_blank += 1;
            if consecutive_blank <= 1 && !out.is_empty() {
                out.push('\n');
            }
        } else {
            consecutive_blank = 0;
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(trimmed);
        }
    }
    out.trim().to_string()
}

fn split_into_sized_chunks(text: &str, target: usize, hard_max: usize) -> Vec<String> {
    if text.chars().count() <= hard_max {
        return vec![text.to_string()];
    }

    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut current_chars = 0usize;

    for para in text.split("\n\n") {
        let p = para.trim();
        if p.is_empty() {
            continue;
        }
        let p_chars = p.chars().count();
        if p_chars > hard_max {
            if !current.is_empty() {
                chunks.push(std::mem::take(&mut current));
                current_chars = 0;
            }
            let mut slice = String::new();
            let mut slice_len = 0usize;
            for word in p.split_whitespace() {
                let w_len = word.chars().count() + 1;
                if slice_len > 0 && slice_len + w_len > target {
                    chunks.push(std::mem::take(&mut slice));
                    slice_len = 0;
                }
                if !slice.is_empty() {
                    slice.push(' ');
                }
                slice.push_str(word);
                slice_len += w_len;
            }
            if !slice.is_empty() {
                chunks.push(slice);
            }
            continue;
        }

        if current_chars > 0 && current_chars + p_chars + 2 > target {
            chunks.push(std::mem::take(&mut current));
            current_chars = 0;
        }
        if !current.is_empty() {
            current.push_str("\n\n");
            current_chars += 2;
        }
        current.push_str(p);
        current_chars += p_chars;
    }

    if !current.is_empty() {
        chunks.push(current);
    }

    chunks
}

/// Safely walks a user-selected folder recursively, respecting ignore rules,
/// depth limits, file size limits, and document count caps.
pub fn scan_folder_for_documents(root: &Path) -> Result<Vec<(PathBuf, String)>, AppError> {
    if !root.is_dir() {
        return Err(AppError::InvalidInput(format!(
            "پوشه انتخاب‌شده یافت نشد: {}",
            root.display()
        )));
    }

    let mut found = Vec::new();
    scan_dir_recursive(root, root, 0, &mut found)?;
    found.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(found)
}

fn scan_dir_recursive(
    root: &Path,
    dir: &Path,
    depth: usize,
    out: &mut Vec<(PathBuf, String)>,
) -> Result<(), AppError> {
    if depth > MAX_FOLDER_DEPTH || out.len() >= MAX_FOLDER_DOCUMENTS {
        return Ok(());
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return Ok(()),
    };

    for entry in entries.flatten() {
        if out.len() >= MAX_FOLDER_DOCUMENTS {
            break;
        }
        let path = entry.path();
        let file_name = entry.file_name();
        let name_str = file_name.to_string_lossy();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if name_str.starts_with('.') || IGNORED_DIRS.contains(&name_str.as_ref()) {
                continue;
            }
            scan_dir_recursive(root, &path, depth + 1, out)?;
        } else if ft.is_file() {
            if name_str.starts_with('.') {
                continue;
            }
            if classify_file_kind(&path).is_none() {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                if meta.len() == 0 || meta.len() > MAX_KNOWLEDGE_FILE_BYTES {
                    continue;
                }
            }
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((path, rel));
        }
    }
    Ok(())
}

/// Builds a high-recall Persian & English FTS5 BM25 query from a natural-language user prompt:
/// strips stopwords, normalizes Persian/Arabic variants & ZWNJ, and emits an OR-weighted
/// prefix query so BM25 naturally ranks sections matching more query concepts higher.
pub fn build_knowledge_bm25_query(raw_query: &str) -> Option<String> {
    let norm = normalize_for_fts_index(raw_query);
    let mut seen = HashSet::new();
    let mut keywords: Vec<String> = Vec::new();

    for token in norm.split(|c: char| !c.is_alphanumeric() && c != '_') {
        let t = token.trim();
        let char_len = t.chars().count();
        if char_len < 2 {
            continue;
        }
        if PERSIAN_STOPWORDS.contains(&t) || ENGLISH_STOPWORDS.contains(&t) {
            continue;
        }
        if seen.insert(t.to_string()) {
            keywords.push(t.to_string());
        }
    }

    if keywords.is_empty() {
        // Fallback: keep any non-trivial alphanumeric tokens even if short/common
        for token in norm.split(|c: char| !c.is_alphanumeric() && c != '_') {
            let t = token.trim();
            if t.chars().count() >= 2 && seen.insert(t.to_string()) {
                keywords.push(t.to_string());
            }
        }
    }

    if keywords.is_empty() {
        return None;
    }

    // Prioritize longer, more informative domain terms while preserving order up to 14 terms
    keywords.sort_by_key(|b| std::cmp::Reverse(b.chars().count()));
    keywords.truncate(14);

    let clauses: Vec<String> = keywords
        .into_iter()
        .map(|k| format!("\"{}\"*", k.replace('"', "")))
        .collect();

    Some(clauses.join(" OR "))
}

/// Zero-Embedding Hybrid Knowledge Context Builder (Codex / Claude Code pattern):
/// - **Mode A (`full`)**: Small collection fits inside budget -> injects full document text directly (0% retrieval loss).
/// - **Mode B (`bm25`)**: Larger collection -> runs Persian-normalized SQLite FTS5 BM25 search with heading/filename weighting + neighbor expansion + file outline.
/// - **Mode C (`outline`)**: Broad summary question with no keyword hits -> injects file outline + opening section of each document.
pub fn build_knowledge_grounding(
    db: &Database,
    collection_id: &str,
    user_query: &str,
    recent_user_hint: Option<&str>,
    ctx_limit: usize,
) -> Result<Option<KnowledgeGroundingContext>, AppError> {
    build_knowledge_grounding_with_budget(
        db,
        collection_id,
        user_query,
        recent_user_hint,
        inline_knowledge_token_budget(ctx_limit),
    )
}

/// Same as [`build_knowledge_grounding`], but accepts an explicit `token_budget` directly
/// so dual-source grounding (permanent KB + ephemeral chat docs) can split the budget cleanly
/// without exceeding small context windows (e.g., 4K).
pub fn build_knowledge_grounding_with_budget(
    db: &Database,
    collection_id: &str,
    user_query: &str,
    recent_user_hint: Option<&str>,
    token_budget: usize,
) -> Result<Option<KnowledgeGroundingContext>, AppError> {
    let Some(collection) = db.get_knowledge_collection(collection_id)? else {
        return Ok(None);
    };
    let docs = db.list_knowledge_documents(collection_id)?;
    if docs.is_empty() {
        return Ok(None);
    }

    let token_budget = token_budget.max(256);
    let est_full_tokens: usize = docs.iter().map(|d| (d.char_count / 2).max(16) + 24).sum();

    let mut prompt_block = String::new();
    prompt_block.push_str("\n\n<local_knowledge collection=\"");
    prompt_block.push_str(&collection.name);
    prompt_block.push_str("\">\n");
    prompt_block.push_str(
        "The user attached local offline documents to this conversation. Prioritize verified facts from these excerpts when answering, and cite sources naturally inline as `[filename · section]`. If the attached documents do not contain the requested fact, say so clearly instead of guessing.\n\n",
    );

    // Compact collection inventory so the model always knows what files exist
    prompt_block.push_str("Attached files:\n");
    for doc in docs.iter().take(40) {
        prompt_block.push_str(&format!(
            "- {} ({}, {} sections)\n",
            doc.relative_path, doc.file_kind, doc.section_count
        ));
    }
    if docs.len() > 40 {
        prompt_block.push_str(&format!("- ...and {} more files\n", docs.len() - 40));
    }
    prompt_block.push('\n');

    let mut used_tokens = estimate_persian_tokens(&prompt_block);
    let mut citations: Vec<KnowledgeCitation> = Vec::new();

    // Mode A: Small collection -> direct full reading (zero chunking loss!)
    if est_full_tokens <= token_budget {
        let all_sections = db.list_all_sections_for_collection(collection_id)?;
        let doc_map: HashMap<&str, &KnowledgeDocument> =
            docs.iter().map(|d| (d.id.as_str(), d)).collect();
        let mut cited_docs: HashSet<String> = HashSet::new();

        for sec in &all_sections {
            let Some(doc) = doc_map.get(sec.document_id.as_str()) else {
                continue;
            };
            let entry = format!(
                "### [{} · {}]\n{}\n\n",
                doc.relative_path, sec.heading, sec.content
            );
            let entry_tokens = estimate_persian_tokens(&entry);
            if used_tokens + entry_tokens > token_budget + 400 && !citations.is_empty() {
                break;
            }
            prompt_block.push_str(&entry);
            used_tokens += entry_tokens;

            if cited_docs.insert(doc.id.clone()) {
                citations.push(KnowledgeCitation {
                    document_id: doc.id.clone(),
                    file_name: doc.file_name.clone(),
                    relative_path: doc.relative_path.clone(),
                    heading: sec.heading.clone(),
                    excerpt: truncate_excerpt(&sec.content, 160),
                    mode: "full".to_string(),
                });
            }
        }

        prompt_block.push_str("</local_knowledge>");
        return Ok(Some(KnowledgeGroundingContext {
            prompt_block,
            citations,
            mode: "full".to_string(),
        }));
    }

    // Mode B: Zero-embedding Persian FTS5 BM25 retrieval + neighbor context expansion
    let combined_query = if user_query.chars().count() < 24 {
        match recent_user_hint {
            Some(prev) if !prev.trim().is_empty() => format!("{user_query} {prev}"),
            _ => user_query.to_string(),
        }
    } else {
        user_query.to_string()
    };

    let hits = db.search_knowledge_sections(Some(collection_id), &combined_query, 12)?;
    if !hits.is_empty() {
        let mut included_section_ids: HashSet<String> = HashSet::new();
        let mut seen_citation_keys: HashSet<String> = HashSet::new();

        for hit in &hits {
            if !included_section_ids.insert(hit.section_id.clone()) {
                continue;
            }
            let Some(sec_content) = db.get_knowledge_section_content(&hit.section_id)? else {
                continue;
            };

            let entry = format!(
                "### [{} · {}]\n{}\n\n",
                hit.relative_path, hit.heading, sec_content
            );
            let entry_tokens = estimate_persian_tokens(&entry);
            if used_tokens + entry_tokens > token_budget && !citations.is_empty() {
                break;
            }

            prompt_block.push_str(&entry);
            used_tokens += entry_tokens;

            let cite_key = format!("{}::{}", hit.document_id, hit.heading);
            if seen_citation_keys.insert(cite_key) {
                citations.push(KnowledgeCitation {
                    document_id: hit.document_id.clone(),
                    file_name: hit.file_name.clone(),
                    relative_path: hit.relative_path.clone(),
                    heading: hit.heading.clone(),
                    excerpt: truncate_excerpt(&sec_content, 160),
                    mode: "bm25".to_string(),
                });
            }

            // Expand next immediate section for top 3 hits if generous token room remains
            if citations.len() <= 3 && used_tokens + 450 < token_budget {
                if let Some((next_id, next_heading, next_content)) =
                    db.get_adjacent_knowledge_section(&hit.document_id, hit.ordinal + 1)?
                {
                    if included_section_ids.insert(next_id) {
                        let neighbor_entry = format!(
                            "### [{} · {} (continued)]\n{}\n\n",
                            hit.relative_path, next_heading, next_content
                        );
                        let n_tok = estimate_persian_tokens(&neighbor_entry);
                        if used_tokens + n_tok <= token_budget {
                            prompt_block.push_str(&neighbor_entry);
                            used_tokens += n_tok;
                        }
                    }
                }
            }
        }

        prompt_block.push_str("</local_knowledge>");
        return Ok(Some(KnowledgeGroundingContext {
            prompt_block,
            citations,
            mode: "bm25".to_string(),
        }));
    }

    // Mode C: Broad question fallback -> opening section of each document within budget
    for doc in &docs {
        let Some((_, heading, content)) = db.get_adjacent_knowledge_section(&doc.id, 0)? else {
            continue;
        };
        let entry = format!("### [{} · {}]\n{}\n\n", doc.relative_path, heading, content);
        let entry_tokens = estimate_persian_tokens(&entry);
        if used_tokens + entry_tokens > token_budget && !citations.is_empty() {
            break;
        }
        prompt_block.push_str(&entry);
        used_tokens += entry_tokens;
        citations.push(KnowledgeCitation {
            document_id: doc.id.clone(),
            file_name: doc.file_name.clone(),
            relative_path: doc.relative_path.clone(),
            heading,
            excerpt: truncate_excerpt(&content, 160),
            mode: "outline".to_string(),
        });
    }

    prompt_block.push_str("</local_knowledge>");
    Ok(Some(KnowledgeGroundingContext {
        prompt_block,
        citations,
        mode: "outline".to_string(),
    }))
}

pub fn truncate_excerpt(text: &str, max_chars: usize) -> String {
    let single_line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let count = single_line.chars().count();
    if count <= max_chars {
        single_line
    } else {
        let cut: String = single_line.chars().take(max_chars).collect();
        format!("{}…", cut.trim_end())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn splits_markdown_with_hierarchical_breadcrumbs() {
        let md = "# معماری سیستم\nمقدمه فارسی درباره فای بای.\n\n## جستجوی بدون امبدینگ\nاستفاده از FTS5 و BM25 برای بازیابی دقیق اسناد فارسی.";
        let sections = split_markdown_sections(md);
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].heading, "معماری سیستم");
        assert_eq!(sections[1].heading, "معماری سیستم > جستجوی بدون امبدینگ");
        assert!(sections[1].content.contains("BM25"));
    }

    #[test]
    fn extracts_docx_headings_and_persian_paragraphs() {
        let mut buf = Vec::new();
        {
            let mut zip_w = zip::ZipWriter::new(Cursor::new(&mut buf));
            let opts = zip::write::SimpleFileOptions::default();
            zip_w.start_file("word/document.xml", opts).unwrap();
            zip_w
                .write_all(
                    r#"<?xml version="1.0" encoding="UTF-8"?>
                    <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
                      <w:body>
                        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>گزارش فنی پروژه</w:t></w:r></w:p>
                        <w:p><w:r><w:t>متن فارسی با </w:t></w:r><w:r><w:t>عبارت &amp; علامت</w:t></w:r></w:p>
                      </w:body>
                    </w:document>"#
                        .as_bytes(),
                )
                .unwrap();
            zip_w.finish().unwrap();
        }
        let sections = extract_docx_sections(&buf).unwrap();
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].heading, "گزارش فنی پروژه");
        assert!(sections[0].content.contains("عبارت & علامت"));
    }

    #[test]
    fn builds_persian_and_english_bm25_query_without_stopwords() {
        let q = build_knowledge_bm25_query("لطفا درباره كِتابِ می‌خواهم و معماری Rust توضیح بده")
            .expect("query should not be empty");
        assert!(q.contains("\"کتاب\"*"));
        assert!(q.contains("\"معماری\"*"));
        assert!(q.contains("\"rust\"*"));
        assert!(!q.contains("\"درباره\"*"));
    }

    #[test]
    fn rejects_docx_zip_bomb_exceeding_decompressed_xml_cap() {
        let mut buf = Vec::new();
        {
            let mut zip_w = zip::ZipWriter::new(Cursor::new(&mut buf));
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zip_w.start_file("word/document.xml", opts).unwrap();
            zip_w
                .write_all(b"<w:document><w:body><w:p><w:r><w:t>")
                .unwrap();
            // Highly compressible 33 MiB payload compresses to ~33 KiB on disk
            let chunk = vec![b'A'; 1024 * 1024];
            for _ in 0..33 {
                zip_w.write_all(&chunk).unwrap();
            }
            zip_w
                .write_all(b"</w:t></w:r></w:p></w:body></w:document>")
                .unwrap();
            zip_w.finish().unwrap();
        }
        assert!(
            (buf.len() as u64) < MAX_KNOWLEDGE_FILE_BYTES,
            "compressed test zip bomb should be well under 15 MiB"
        );
        let err = extract_docx_sections(&buf)
            .expect_err("DOCX expanding past MAX_DOCX_XML_BYTES must be rejected");
        assert!(
            err.to_string().contains("DOCUMENT_TOO_LARGE"),
            "unexpected error: {err}"
        );
    }
}
