use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use base64::Engine;
use serde::Serialize;
use tauri::State;

use crate::commands::chat::estimate_persian_tokens;
use crate::db::Conversation;
use crate::error::AppError;
use crate::knowledge::{
    extract_chat_document_from_bytes, extract_document_from_path_if_changed,
    inline_knowledge_token_budget, parse_indexed_at_ms, render_extracted_document_text,
    scan_folder_for_documents, ExtractionOutcome, KnowledgeCollection, KnowledgeDocument,
    KnowledgeImportSummary, KnowledgeSearchHit, StoredFileFingerprint, MAX_KNOWLEDGE_FILE_BYTES,
    RACY_MTIME_GUARD_MS,
};
use crate::state::AppState;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatDocumentAttachmentResult {
    /// `"inline"` when full normalized text fits within the active model's inline token budget,
    /// or `"retrieval"` when indexed into an ephemeral conversation-scoped SQLite FTS5 collection.
    pub mode: String,
    pub file_name: String,
    pub file_kind: String,
    pub size_bytes: u64,
    pub char_count: usize,
    pub line_count: usize,
    pub section_count: usize,
    pub estimated_tokens: usize,
    pub token_budget: usize,
    pub text: Option<String>,
    pub collection_id: Option<String>,
    pub document_id: Option<String>,
}

/// Core pure-Rust handler for attaching a PDF or DOCX document directly in chat.
/// Extracted as a standalone function so unit tests can exercise both inline and
/// ephemeral FTS5 retrieval paths without a Tauri runtime handle.
pub fn process_chat_document_bytes(
    db: &crate::db::Database,
    file_name: &str,
    bytes: &[u8],
    conversation_id: Option<&str>,
    ephemeral_collection_id: Option<&str>,
    ctx_limit: usize,
    existing_inline_tokens: usize,
) -> Result<ChatDocumentAttachmentResult, AppError> {
    if bytes.len() as u64 > MAX_KNOWLEDGE_FILE_BYTES {
        return Err(AppError::InvalidInput(format!(
            "DOCUMENT_TOO_LARGE: حجم فایل «{file_name}» بیش از حد مجاز ۱۵ مگابایت است."
        )));
    }

    let extracted = extract_chat_document_from_bytes(file_name, bytes)?;
    let full_text = render_extracted_document_text(&extracted);
    let line_count = if full_text.is_empty() {
        0
    } else {
        full_text.lines().count().max(1)
    };
    let token_budget = inline_knowledge_token_budget(ctx_limit.max(2048));
    let estimated_tokens = estimate_persian_tokens(&full_text);
    let remaining_inline_budget = token_budget.saturating_sub(existing_inline_tokens);

    if estimated_tokens <= remaining_inline_budget {
        return Ok(ChatDocumentAttachmentResult {
            mode: "inline".to_string(),
            file_name: extracted.file_name,
            file_kind: extracted.file_kind,
            size_bytes: extracted.size_bytes,
            char_count: extracted.char_count,
            line_count,
            section_count: extracted.sections.len(),
            estimated_tokens,
            token_budget,
            text: Some(full_text),
            collection_id: None,
            document_id: None,
        });
    }

    // Oversized document -> index into hidden ephemeral conversation-scoped SQLite FTS5 collection
    let col = db.get_or_create_ephemeral_collection(conversation_id, ephemeral_collection_id)?;
    let (doc, _) = db.upsert_knowledge_document(&col.id, &extracted)?;

    Ok(ChatDocumentAttachmentResult {
        mode: "retrieval".to_string(),
        file_name: doc.file_name,
        file_kind: doc.file_kind,
        size_bytes: doc.size_bytes,
        char_count: doc.char_count,
        line_count,
        section_count: doc.section_count,
        estimated_tokens,
        token_budget,
        text: None,
        collection_id: Some(col.id),
        document_id: Some(doc.id),
    })
}

#[tauri::command]
pub async fn extract_chat_document(
    state: State<'_, AppState>,
    file_name: String,
    bytes_base64: String,
    conversation_id: Option<String>,
    ephemeral_collection_id: Option<String>,
    ctx_limit: Option<usize>,
    existing_inline_tokens: Option<usize>,
) -> Result<ChatDocumentAttachmentResult, AppError> {
    // Fast pre-decode length check (~4/3 base64 expansion + margin) to avoid allocating huge buffers
    let max_b64_len = ((MAX_KNOWLEDGE_FILE_BYTES as usize) * 4) / 3 + 1024;
    if bytes_base64.len() > max_b64_len {
        return Err(AppError::InvalidInput(format!(
            "DOCUMENT_TOO_LARGE: حجم فایل «{file_name}» بیش از حد مجاز ۱۵ مگابایت است."
        )));
    }

    let db = Arc::clone(&state.db);
    let effective_ctx = ctx_limit.unwrap_or(8192).max(2048);
    let prior_inline_tokens = existing_inline_tokens.unwrap_or(0);

    tokio::task::spawn_blocking(move || -> Result<ChatDocumentAttachmentResult, AppError> {
        let stripped = bytes_base64
            .split_once(',')
            .map(|(_, b)| b)
            .unwrap_or(bytes_base64.as_str())
            .trim();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(stripped)
            .map_err(|e| {
                AppError::InvalidInput(format!(
                    "DOCUMENT_DECODE_FAILED: رمزگشایی داده فایل ناموفق بود: {e}"
                ))
            })?;

        process_chat_document_bytes(
            &db,
            &file_name,
            &bytes,
            conversation_id.as_deref(),
            ephemeral_collection_id.as_deref(),
            effective_ctx,
            prior_inline_tokens,
        )
    })
    .await
    .map_err(|e| AppError::Io(format!("Document extraction task failed: {e}")))?
}

#[tauri::command]
pub async fn remove_chat_document(
    state: State<'_, AppState>,
    document_id: String,
) -> Result<(), AppError> {
    state
        .db
        .run_blocking(move |db| db.delete_ephemeral_document(&document_id))
        .await
}

#[tauri::command]
pub async fn list_conversation_ephemeral_documents(
    state: State<'_, AppState>,
    conversation_id: String,
) -> Result<Vec<KnowledgeDocument>, AppError> {
    state
        .db
        .run_blocking(move |db| db.list_ephemeral_documents_for_conversation(&conversation_id))
        .await
}

#[tauri::command]
pub async fn bind_ephemeral_knowledge_collection(
    state: State<'_, AppState>,
    collection_id: String,
    conversation_id: String,
) -> Result<(), AppError> {
    state
        .db
        .run_blocking(move |db| {
            db.bind_ephemeral_collection_to_conversation(&collection_id, &conversation_id)
        })
        .await
}

#[tauri::command]
pub async fn list_knowledge_collections(
    state: State<'_, AppState>,
) -> Result<Vec<KnowledgeCollection>, AppError> {
    state
        .db
        .run_blocking(|db| db.list_knowledge_collections())
        .await
}

#[tauri::command]
pub async fn create_knowledge_collection(
    state: State<'_, AppState>,
    name: String,
    description: Option<String>,
    source_folder: Option<String>,
) -> Result<KnowledgeCollection, AppError> {
    let trimmed = name.trim().to_string();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput(
            "نام مجموعه اسناد نمی‌تواند خالی باشد.".into(),
        ));
    }
    state
        .db
        .run_blocking(move |db| {
            db.create_knowledge_collection(
                &trimmed,
                description.as_deref(),
                source_folder.as_deref(),
            )
        })
        .await
}

#[tauri::command]
pub async fn rename_knowledge_collection(
    state: State<'_, AppState>,
    id: String,
    name: String,
    description: Option<String>,
) -> Result<KnowledgeCollection, AppError> {
    let trimmed = name.trim().to_string();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput(
            "نام مجموعه اسناد نمی‌تواند خالی باشد.".into(),
        ));
    }
    state
        .db
        .run_blocking(move |db| {
            db.rename_knowledge_collection(&id, &trimmed, description.as_deref())
        })
        .await
}

#[tauri::command]
pub async fn delete_knowledge_collection(
    state: State<'_, AppState>,
    id: String,
) -> Result<(), AppError> {
    state
        .db
        .run_blocking(move |db| db.delete_knowledge_collection(&id))
        .await
}

#[tauri::command]
pub async fn list_knowledge_documents(
    state: State<'_, AppState>,
    collection_id: String,
) -> Result<Vec<KnowledgeDocument>, AppError> {
    state
        .db
        .run_blocking(move |db| db.list_knowledge_documents(&collection_id))
        .await
}

#[tauri::command]
pub async fn delete_knowledge_document(
    state: State<'_, AppState>,
    document_id: String,
) -> Result<(), AppError> {
    state
        .db
        .run_blocking(move |db| db.delete_knowledge_document(&document_id))
        .await
}

#[tauri::command]
pub async fn set_conversation_knowledge_collection(
    state: State<'_, AppState>,
    conversation_id: String,
    collection_id: Option<String>,
) -> Result<Conversation, AppError> {
    state
        .db
        .run_blocking(move |db| {
            db.set_conversation_knowledge_collection(&conversation_id, collection_id.as_deref())
        })
        .await
}

#[tauri::command]
pub async fn search_knowledge(
    state: State<'_, AppState>,
    query: String,
    collection_id: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<KnowledgeSearchHit>, AppError> {
    let db = Arc::clone(&state.db);
    let max_hits = limit.unwrap_or(20).clamp(1, 50);
    tokio::task::spawn_blocking(move || {
        db.search_knowledge_sections(collection_id.as_deref(), &query, max_hits)
    })
    .await
    .map_err(|e| AppError::Database(format!("Knowledge search task failed: {e}")))?
}

#[tauri::command]
pub async fn import_knowledge_files(
    state: State<'_, AppState>,
    collection_id: String,
    file_paths: Vec<String>,
) -> Result<KnowledgeImportSummary, AppError> {
    let db = Arc::clone(&state.db);
    tokio::task::spawn_blocking(move || {
        import_knowledge_files_into_collection(&db, &collection_id, &file_paths)
    })
    .await
    .map_err(|e| AppError::Io(format!("Import task failed: {e}")))?
}

fn import_knowledge_files_into_collection(
    db: &crate::db::Database,
    collection_id: &str,
    file_paths: &[String],
) -> Result<KnowledgeImportSummary, AppError> {
    if db.get_knowledge_collection(collection_id)?.is_none() {
        return Err(AppError::InvalidInput("مجموعه اسناد یافت نشد.".into()));
    }
    let existing_docs = db.list_knowledge_documents(collection_id)?;
    let existing_by_path: HashMap<String, (String, StoredFileFingerprint)> = existing_docs
        .into_iter()
        .map(|d| {
            (
                d.source_path,
                (
                    d.id,
                    StoredFileFingerprint {
                        size_bytes: d.size_bytes,
                        modified_ms: d.modified_ms,
                        content_hash: d.content_hash,
                        indexed_at_ms: parse_indexed_at_ms(&d.indexed_at),
                    },
                ),
            )
        })
        .collect();

    let mut imported = 0usize;
    let mut updated = 0usize;
    let mut skipped_unchanged = 0usize;
    let mut failed = Vec::new();

    for raw in file_paths {
        let path = PathBuf::from(raw);
        let fname = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(raw)
            .to_string();
        let source_key = path.to_string_lossy();
        let existing_entry = existing_by_path.get(source_key.as_ref());
        let existing_fp = existing_entry.map(|(_, fp)| fp);

        match extract_document_from_path_if_changed(&path, None, existing_fp) {
            Ok(ExtractionOutcome::SkippedMetadataMatch) => {
                skipped_unchanged += 1;
            }
            Ok(ExtractionOutcome::SkippedHashMatch { modified_ms }) => {
                if let Some((doc_id, fp)) = existing_entry {
                    let was_racy = fp
                        .indexed_at_ms
                        .is_some_and(|idx_ms| (idx_ms - modified_ms).abs() <= RACY_MTIME_GUARD_MS);
                    if modified_ms != fp.modified_ms || was_racy {
                        if let Err(err) =
                            db.update_knowledge_document_modified_ms(doc_id, modified_ms)
                        {
                            failed.push(format!("{fname}: {err}"));
                            continue;
                        }
                    }
                }
                skipped_unchanged += 1;
            }
            Ok(ExtractionOutcome::Extracted(extracted)) => {
                match db.upsert_knowledge_document(collection_id, &extracted) {
                    Ok((_, was_updated)) => {
                        if was_updated {
                            updated += 1;
                        } else {
                            imported += 1;
                        }
                    }
                    Err(err) => failed.push(format!("{fname}: {err}")),
                }
            }
            Err(err) => failed.push(format!("{fname}: {err}")),
        }
    }

    let collection = db
        .get_knowledge_collection(collection_id)?
        .ok_or_else(|| AppError::Database("Failed to reload knowledge collection".into()))?;

    Ok(KnowledgeImportSummary {
        collection,
        imported,
        updated,
        skipped_unchanged,
        removed_missing: 0,
        failed,
    })
}

#[tauri::command]
pub async fn import_knowledge_folder(
    state: State<'_, AppState>,
    folder_path: String,
    collection_id: Option<String>,
    collection_name: Option<String>,
) -> Result<KnowledgeImportSummary, AppError> {
    let db = Arc::clone(&state.db);
    tokio::task::spawn_blocking(move || -> Result<KnowledgeImportSummary, AppError> {
        let root = PathBuf::from(&folder_path);
        let scanned = scan_folder_for_documents(&root)?;
        if scanned.is_empty() {
            return Err(AppError::InvalidInput(
                "هیچ فایل پشتیبانی‌شده‌ای (PDF، DOCX، Markdown، متن یا کد) در این پوشه یافت نشد."
                    .into(),
            ));
        }

        let target_id = match collection_id {
            Some(cid) => {
                if db.get_knowledge_collection(&cid)?.is_none() {
                    return Err(AppError::InvalidInput("مجموعه اسناد یافت نشد.".into()));
                }
                db.set_knowledge_collection_source_folder(&cid, Some(&folder_path))?;
                cid
            }
            None => {
                let default_name = collection_name
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| {
                        root.file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("Local Folder")
                            .to_string()
                    });
                let col =
                    db.create_knowledge_collection(&default_name, None, Some(&folder_path))?;
                col.id
            }
        };

        sync_scanned_folder_into_collection(&db, &target_id, &scanned)
    })
    .await
    .map_err(|e| AppError::Io(format!("Folder import task failed: {e}")))?
}

#[tauri::command]
pub async fn resync_knowledge_collection(
    state: State<'_, AppState>,
    collection_id: String,
) -> Result<KnowledgeImportSummary, AppError> {
    let db = Arc::clone(&state.db);
    tokio::task::spawn_blocking(move || -> Result<KnowledgeImportSummary, AppError> {
        let col = db
            .get_knowledge_collection(&collection_id)?
            .ok_or_else(|| AppError::InvalidInput("مجموعه اسناد یافت نشد.".into()))?;
        let Some(folder) = col.source_folder.as_deref() else {
            return Err(AppError::InvalidInput(
                "این مجموعه به پوشه محلی متصل نیست.".into(),
            ));
        };
        let root = PathBuf::from(folder);
        let scanned = scan_folder_for_documents(&root)?;
        sync_scanned_folder_into_collection(&db, &collection_id, &scanned)
    })
    .await
    .map_err(|e| AppError::Io(format!("Folder resync task failed: {e}")))?
}

fn sync_scanned_folder_into_collection(
    db: &crate::db::Database,
    collection_id: &str,
    scanned: &[(PathBuf, String)],
) -> Result<KnowledgeImportSummary, AppError> {
    let existing = db.list_knowledge_documents(collection_id)?;
    let existing_by_rel: HashMap<String, (String, StoredFileFingerprint)> = existing
        .into_iter()
        .map(|d| {
            (
                d.relative_path,
                (
                    d.id,
                    StoredFileFingerprint {
                        size_bytes: d.size_bytes,
                        modified_ms: d.modified_ms,
                        content_hash: d.content_hash,
                        indexed_at_ms: parse_indexed_at_ms(&d.indexed_at),
                    },
                ),
            )
        })
        .collect();

    let mut seen_rels: HashSet<String> = HashSet::new();
    let mut imported = 0usize;
    let mut updated = 0usize;
    let mut skipped_unchanged = 0usize;
    let mut failed = Vec::new();

    for (abs_path, rel_path) in scanned {
        seen_rels.insert(rel_path.clone());
        let existing_entry = existing_by_rel.get(rel_path);
        let existing_fp = existing_entry.map(|(_, fp)| fp);

        match extract_document_from_path_if_changed(abs_path, Some(rel_path), existing_fp) {
            Ok(ExtractionOutcome::SkippedMetadataMatch) => {
                skipped_unchanged += 1;
            }
            Ok(ExtractionOutcome::SkippedHashMatch { modified_ms }) => {
                if let Some((doc_id, fp)) = existing_entry {
                    let was_racy = fp
                        .indexed_at_ms
                        .is_some_and(|idx_ms| (idx_ms - modified_ms).abs() <= RACY_MTIME_GUARD_MS);
                    if modified_ms != fp.modified_ms || was_racy {
                        if let Err(err) =
                            db.update_knowledge_document_modified_ms(doc_id, modified_ms)
                        {
                            failed.push(format!("{rel_path}: {err}"));
                            continue;
                        }
                    }
                }
                skipped_unchanged += 1;
            }
            Ok(ExtractionOutcome::Extracted(extracted)) => {
                match db.upsert_knowledge_document(collection_id, &extracted) {
                    Ok((_, was_updated)) => {
                        if was_updated {
                            updated += 1;
                        } else {
                            imported += 1;
                        }
                    }
                    Err(err) => failed.push(format!("{rel_path}: {err}")),
                }
            }
            Err(err) => failed.push(format!("{rel_path}: {err}")),
        }
    }

    // Remove docs that were deleted from the linked folder
    let mut removed_missing = 0usize;
    for (rel, (doc_id, _)) in &existing_by_rel {
        if !seen_rels.contains(rel) && db.delete_knowledge_document(doc_id).is_ok() {
            removed_missing += 1;
        }
    }

    let collection = db
        .get_knowledge_collection(collection_id)?
        .ok_or_else(|| AppError::Database("Failed to reload knowledge collection".into()))?;

    Ok(KnowledgeImportSummary {
        collection,
        imported,
        updated,
        skipped_unchanged,
        removed_missing,
        failed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    use crate::db::Database;
    use crate::knowledge::build_knowledge_grounding;

    fn make_docx_bytes(heading: &str, body_paragraphs: &[&str]) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut zip_w = zip::ZipWriter::new(Cursor::new(&mut buf));
            let opts = zip::write::SimpleFileOptions::default();
            zip_w.start_file("word/document.xml", opts).unwrap();
            let mut xml = String::from(
                r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#,
            );
            xml.push_str(&format!(
                r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>{heading}</w:t></w:r></w:p>"#
            ));
            for p in body_paragraphs {
                xml.push_str(&format!(r#"<w:p><w:r><w:t>{p}</w:t></w:r></w:p>"#));
            }
            xml.push_str("</w:body></w:document>");
            zip_w.write_all(xml.as_bytes()).unwrap();
            zip_w.finish().unwrap();
        }
        buf
    }

    #[test]
    fn short_persian_docx_attaches_inline_preserving_zwnj() {
        let db = Database::open_in_memory().unwrap();
        let docx = make_docx_bytes(
            "قرارداد همکاری",
            &["این متن فارسی شامل نیم‌فاصله و عبارت‌های دقیق قرارداد است."],
        );

        let result =
            process_chat_document_bytes(&db, "contract.docx", &docx, None, None, 8192, 0).unwrap();
        assert_eq!(result.mode, "inline");
        assert_eq!(result.file_kind, "docx");
        assert!(result.collection_id.is_none());
        assert!(result.document_id.is_none());
        let text = result.text.expect("inline mode must return extracted text");
        assert!(text.contains("قرارداد همکاری"));
        assert!(text.contains("نیم\u{200c}فاصله"));
    }

    #[test]
    fn large_docx_falls_back_to_hidden_ephemeral_fts5_retrieval_and_cleans_up() {
        let db = Database::open_in_memory().unwrap();
        let conv = db
            .create_conversation(Some("Large doc chat".into()), None, None)
            .unwrap();

        // Generate a large Persian+English DOCX exceeding the ~2457-token inline budget for ctx=8192
        let repeated_para = "بخش فنی سیستم فای بای شامل معماری جستجوی سریع FTS5 و رتبه‌بندی BM25 برای اسناد فارسی و انگلیسی است. ".repeat(35);
        let paragraphs: Vec<&str> = (0..12).map(|_| repeated_para.as_str()).collect();
        let docx = make_docx_bytes("راهنمای جامع معماری", &paragraphs);

        let result =
            process_chat_document_bytes(&db, "manual.docx", &docx, Some(&conv.id), None, 8192, 0)
                .unwrap();

        assert_eq!(result.mode, "retrieval");
        assert!(result.text.is_none());
        let col_id = result
            .collection_id
            .expect("retrieval must return collection_id");
        let doc_id = result
            .document_id
            .expect("retrieval must return document_id");
        db.verify_fts5_integrity().unwrap();

        // Hidden from permanent Knowledge Base collections and global KB search
        assert!(db.list_knowledge_collections().unwrap().is_empty());
        assert!(db
            .search_knowledge_sections(None, "معماری FTS5", 10)
            .unwrap()
            .is_empty());

        // Grounding on the conversation's ephemeral collection returns BM25 citations
        let eph = db
            .get_ephemeral_collection_for_conversation(&conv.id)
            .unwrap()
            .expect("ephemeral collection should exist for conversation");
        assert_eq!(eph.id, col_id);

        let grounding = build_knowledge_grounding(&db, &eph.id, "معماری FTS5 و BM25", None, 8192)
            .unwrap()
            .expect("grounding should be built");
        assert_eq!(grounding.mode, "bm25");
        assert!(!grounding.citations.is_empty());
        assert_eq!(grounding.citations[0].file_name, "manual.docx");

        // Removing the document chip deletes FTS5 rows and the now-empty ephemeral collection
        db.delete_ephemeral_document(&doc_id).unwrap();
        db.verify_fts5_integrity().unwrap();
        assert!(db
            .search_knowledge_sections(Some(&col_id), "FTS5", 10)
            .unwrap()
            .is_empty());
        assert!(db
            .get_ephemeral_collection_for_conversation(&conv.id)
            .unwrap()
            .is_none());
    }

    #[test]
    fn clear_and_delete_conversation_clean_up_ephemeral_fts5_records() {
        let db = Database::open_in_memory().unwrap();
        let repeated_para =
            "محتوای قرارداد بزرگ شامل بندهای حقوقی و تعهدات مالی طرفین است. ".repeat(40);
        let paragraphs: Vec<&str> = (0..12).map(|_| repeated_para.as_str()).collect();
        let docx = make_docx_bytes("بندهای قرارداد", &paragraphs);

        // 1. Test clear_conversation_messages cleanup
        let conv1 = db
            .create_conversation(Some("Clear test".into()), None, None)
            .unwrap();
        let res1 =
            process_chat_document_bytes(&db, "big1.docx", &docx, Some(&conv1.id), None, 8192, 0)
                .unwrap();
        let col1 = res1.collection_id.unwrap();
        assert!(!db
            .search_knowledge_sections(Some(&col1), "تعهدات مالی", 5)
            .unwrap()
            .is_empty());

        db.clear_conversation_messages(&conv1.id).unwrap();
        db.verify_fts5_integrity().unwrap();
        assert!(db
            .search_knowledge_sections(Some(&col1), "تعهدات مالی", 5)
            .unwrap()
            .is_empty());
        assert!(db
            .get_ephemeral_collection_for_conversation(&conv1.id)
            .unwrap()
            .is_none());

        // 2. Test pending -> bind -> delete_conversation cleanup
        let pending_res =
            process_chat_document_bytes(&db, "big2.docx", &docx, None, None, 8192, 0).unwrap();
        let col2 = pending_res.collection_id.unwrap();
        let conv2 = db
            .create_conversation(Some("Delete test".into()), None, None)
            .unwrap();
        db.bind_ephemeral_collection_to_conversation(&col2, &conv2.id)
            .unwrap();
        assert_eq!(
            db.list_ephemeral_documents_for_conversation(&conv2.id)
                .unwrap()
                .len(),
            1
        );

        db.delete_conversation(&conv2.id).unwrap();
        db.verify_fts5_integrity().unwrap();
        assert!(db
            .search_knowledge_sections(Some(&col2), "تعهدات مالی", 5)
            .unwrap()
            .is_empty());
        assert!(db.get_knowledge_collection(&col2).unwrap().is_none());
    }

    #[test]
    fn rejects_oversized_and_corrupted_pdf_without_panicking() {
        let db = Database::open_in_memory().unwrap();

        // > 15 MiB limit
        let huge = vec![0u8; (MAX_KNOWLEDGE_FILE_BYTES as usize) + 1];
        let err_size = process_chat_document_bytes(&db, "huge.pdf", &huge, None, None, 8192, 0)
            .expect_err("files > 15 MiB must be rejected");
        assert!(err_size.to_string().contains("DOCUMENT_TOO_LARGE"));

        // Malformed PDF bytes must return Err without panicking
        let bad_pdf = b"%PDF-1.4\nnot valid pdf structure at all";
        let err_pdf = process_chat_document_bytes(&db, "broken.pdf", bad_pdf, None, None, 8192, 0)
            .expect_err("corrupted PDF must return an error");
        assert!(
            err_pdf.to_string().contains("PDF_"),
            "unexpected error: {err_pdf}"
        );
    }

    #[test]
    fn ephemeral_endpoints_cannot_mutate_or_delete_permanent_knowledge_base() {
        let db = Database::open_in_memory().unwrap();
        let perm_col = db
            .create_knowledge_collection("Permanent KB", None, None)
            .unwrap();
        let docx = make_docx_bytes(
            "Permanent Policy",
            &["This permanent handbook must never be deleted via ephemeral endpoints."],
        );
        let extracted = extract_chat_document_from_bytes("policy.docx", &docx).unwrap();
        let (perm_doc, _) = db
            .upsert_knowledge_document(&perm_col.id, &extracted)
            .unwrap();

        // 1. Passing permanent collection_id to get_or_create_ephemeral_collection must NOT reuse it
        let eph = db
            .get_or_create_ephemeral_collection(None, Some(&perm_col.id))
            .unwrap();
        assert_ne!(
            eph.id, perm_col.id,
            "permanent KB collection must never be reused as an ephemeral collection"
        );

        // 2. delete_ephemeral_document must reject deleting permanent KB docs and leave them intact
        let err = db
            .delete_ephemeral_document(&perm_doc.id)
            .expect_err("deleting a permanent KB document via ephemeral endpoint must fail");
        assert!(err.to_string().contains("پایگاه دانش"));
        assert_eq!(db.list_knowledge_documents(&perm_col.id).unwrap().len(), 1);
        db.verify_fts5_integrity().unwrap();
    }

    #[test]
    fn cumulative_inline_tokens_switch_subsequent_docs_to_retrieval_and_startup_purges_pending() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("ephemeral_test.db");

        let medium_para =
            "مستند فنی پروژه شامل جزئیات معماری و تنظیمات پایگاه داده است. ".repeat(25);
        let docx = make_docx_bytes("بخش اول", &[&medium_para, &medium_para]);
        let col_id;
        {
            let db = Database::open(&db_path).unwrap();
            // First attach fits inline with 0 prior tokens (ctx=4096 -> budget=1600)
            let first =
                process_chat_document_bytes(&db, "part1.docx", &docx, None, None, 4096, 0).unwrap();
            assert_eq!(first.mode, "inline");
            assert!(first.estimated_tokens > 0 && first.estimated_tokens < first.token_budget);

            // Second attach with prior inline tokens leaving less than estimated_tokens switches to retrieval
            let second = process_chat_document_bytes(
                &db,
                "part2.docx",
                &docx,
                None,
                None,
                4096,
                first
                    .token_budget
                    .saturating_sub(first.estimated_tokens / 2),
            )
            .unwrap();
            assert_eq!(second.mode, "retrieval");
            col_id = second.collection_id.expect("pending collection id");
            db.verify_fts5_integrity().unwrap();
        }

        // Re-opening the DB runs `run_migrations` which must purge stale `pending:*` collections cleanly
        let reopened = Database::open(&db_path).unwrap();
        assert!(reopened
            .get_knowledge_collection(&col_id)
            .unwrap()
            .is_none());
        assert!(reopened
            .search_knowledge_sections(Some(&col_id), "معماری", 10)
            .unwrap()
            .is_empty());
        reopened.verify_fts5_integrity().unwrap();
    }

    #[test]
    fn dual_source_halved_budget_keeps_4k_context_bounded() {
        let db = Database::open_in_memory().unwrap();
        let long_para =
            "جزئیات کامل سیستم مدیریت منابع محلی و معماری حافظه در فای بای. ".repeat(40);
        let paragraphs: Vec<&str> = (0..10).map(|_| long_para.as_str()).collect();
        let docx = make_docx_bytes("معماری منابع", &paragraphs);
        let extracted = extract_chat_document_from_bytes("arch.docx", &docx).unwrap();
        let col = db.create_knowledge_collection("KB", None, None).unwrap();
        db.upsert_knowledge_document(&col.id, &extracted).unwrap();

        let total_budget = inline_knowledge_token_budget(4096); // 1600
        let half_budget = (total_budget / 2).max(400); // 800
        let grounding = crate::knowledge::build_knowledge_grounding_with_budget(
            &db,
            &col.id,
            "معماری حافظه و منابع محلی",
            None,
            half_budget,
        )
        .unwrap()
        .expect("grounding built");
        let block_tokens = estimate_persian_tokens(&grounding.prompt_block);
        assert!(
            block_tokens <= half_budget + 120,
            "halved grounding block ({block_tokens} tokens) should stay bounded near half_budget ({half_budget})"
        );
    }

    #[test]
    fn benchmark_resync_100_unchanged_docx_and_markdown_files() {
        let dir = tempfile::tempdir().unwrap();
        let para =
            "مستند فنی پروژه فای بای شامل جزئیات معماری، جستجوی FTS5 و پردازش متن فارسی است. "
                .repeat(20);

        for i in 0..50 {
            let docx_bytes = make_docx_bytes(
                &format!("فصل {i}"),
                &[
                    &format!("پاراگراف اول سند {i}: {para}"),
                    &format!("پاراگراف دوم سند {i}: {para}"),
                ],
            );
            std::fs::write(dir.path().join(format!("doc_{i:02}.docx")), docx_bytes).unwrap();
        }
        for i in 0..50 {
            let md = format!("# راهنمای شماره {i}\n\n{para}\n\n## بخش دوم {i}\n\n{para}\n");
            std::fs::write(dir.path().join(format!("note_{i:02}.md")), md).unwrap();
        }

        let db = Database::open_in_memory().unwrap();
        let col = db
            .create_knowledge_collection("Benchmark KB", None, Some(&dir.path().to_string_lossy()))
            .unwrap();

        let scanned = scan_folder_for_documents(dir.path()).unwrap();
        assert_eq!(scanned.len(), 100);

        crate::knowledge::reset_parse_invocations();
        let t0 = std::time::Instant::now();
        let first = sync_scanned_folder_into_collection(&db, &col.id, &scanned).unwrap();
        let first_elapsed = t0.elapsed();
        assert_eq!(first.imported, 100);
        assert_eq!(first.skipped_unchanged, 0);
        assert!(first.failed.is_empty());
        assert_eq!(crate::knowledge::parse_invocation_count(), 100);

        crate::knowledge::reset_parse_invocations();
        let t1 = std::time::Instant::now();
        let second = sync_scanned_folder_into_collection(&db, &col.id, &scanned).unwrap();
        let second_elapsed = t1.elapsed();
        assert_eq!(second.imported, 0);
        assert_eq!(second.updated, 0);
        assert_eq!(second.skipped_unchanged, 100);
        assert_eq!(second.removed_missing, 0);
        assert!(second.failed.is_empty());
        assert_eq!(
            crate::knowledge::parse_invocation_count(),
            0,
            "unchanged second resync must invoke zero document parsers"
        );

        println!(
            "BENCHMARK_100_FILES: first_sync_ms={:.3} second_resync_ms={:.3}",
            first_elapsed.as_secs_f64() * 1000.0,
            second_elapsed.as_secs_f64() * 1000.0
        );
    }

    fn touch_file_mtime(path: &std::path::Path, time: std::time::SystemTime) {
        let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        f.set_modified(time).unwrap();
    }

    fn disk_modified_ms(path: &std::path::Path) -> i64 {
        std::fs::metadata(path)
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64
    }

    #[test]
    fn folder_resync_uses_stage1_and_stage2_gates_and_handles_edits_and_deletions() {
        let dir = tempfile::tempdir().unwrap();
        let docx_path = dir.path().join("spec.docx");
        let md_path = dir.path().join("guide.md");

        let docx_bytes = make_docx_bytes(
            "معماری هسته",
            &["این سند فارسی درباره همگام‌سازی سریع پوشه‌ها است."],
        );
        std::fs::write(&docx_path, &docx_bytes).unwrap();
        let md_v1 = "# راهنما\nنسخه اول با کلیدواژه_آلفا برای تست است.\n";
        let md_v2 = "# راهنما\nنسخه دوم با کلیدواژه_گاما برای تست است.\n";
        assert_eq!(md_v1.len(), md_v2.len());
        std::fs::write(&md_path, md_v1).unwrap();

        let db = Database::open_in_memory().unwrap();
        let col = db
            .create_knowledge_collection(
                "Incremental Sync KB",
                None,
                Some(&dir.path().to_string_lossy()),
            )
            .unwrap();

        // 1. Initial sync parses both files.
        let scanned = scan_folder_for_documents(dir.path()).unwrap();
        crate::knowledge::reset_parse_invocations();
        let s1 = sync_scanned_folder_into_collection(&db, &col.id, &scanned).unwrap();
        assert_eq!(s1.imported, 2);
        assert_eq!(s1.updated, 0);
        assert_eq!(s1.skipped_unchanged, 0);
        assert_eq!(s1.removed_missing, 0);
        assert!(s1.failed.is_empty());
        assert_eq!(crate::knowledge::parse_invocation_count(), 2);

        // 2. Unchanged resync skips both in Stage 1 with 0 parses and keeps both rows.
        crate::knowledge::reset_parse_invocations();
        let s2 = sync_scanned_folder_into_collection(&db, &col.id, &scanned).unwrap();
        assert_eq!(s2.imported, 0);
        assert_eq!(s2.updated, 0);
        assert_eq!(s2.skipped_unchanged, 2);
        assert_eq!(s2.removed_missing, 0);
        assert_eq!(crate::knowledge::parse_invocation_count(), 0);

        // 3. Touch DOCX mtime without content change -> Stage 2 skips parse and refreshes modified_ms.
        touch_file_mtime(
            &docx_path,
            std::time::SystemTime::now() + std::time::Duration::from_secs(10),
        );
        let touched_ms = disk_modified_ms(&docx_path);

        crate::knowledge::reset_parse_invocations();
        let s3 = sync_scanned_folder_into_collection(&db, &col.id, &scanned).unwrap();
        assert_eq!(s3.skipped_unchanged, 2);
        assert_eq!(s3.updated, 0);
        assert_eq!(crate::knowledge::parse_invocation_count(), 0);

        let docs_after_touch = db.list_knowledge_documents(&col.id).unwrap();
        let docx_row = docs_after_touch
            .iter()
            .find(|d| d.relative_path == "spec.docx")
            .unwrap();
        assert_eq!(
            docx_row.modified_ms, touched_ms,
            "Stage 2 hash match must refresh modified_ms so subsequent resyncs hit Stage 1"
        );

        // 4. Stored modified_ms == 0 falls through Stage 1 to Stage 2, skips parsing, and heals modified_ms.
        db.update_knowledge_document_modified_ms(&docx_row.id, 0)
            .unwrap();
        crate::knowledge::reset_parse_invocations();
        let s4 = sync_scanned_folder_into_collection(&db, &col.id, &scanned).unwrap();
        assert_eq!(s4.skipped_unchanged, 2);
        assert_eq!(crate::knowledge::parse_invocation_count(), 0);
        let healed = db
            .list_knowledge_documents(&col.id)
            .unwrap()
            .into_iter()
            .find(|d| d.id == docx_row.id)
            .unwrap();
        assert_eq!(healed.modified_ms, touched_ms);

        // 5. Same-length content edit with newer mtime reparses only the edited file and updates FTS5.
        std::fs::write(&md_path, md_v2).unwrap();
        touch_file_mtime(
            &md_path,
            std::time::SystemTime::now() + std::time::Duration::from_secs(20),
        );
        crate::knowledge::reset_parse_invocations();
        let s5 = sync_scanned_folder_into_collection(&db, &col.id, &scanned).unwrap();
        assert_eq!(s5.imported, 0);
        assert_eq!(s5.updated, 1);
        assert_eq!(s5.skipped_unchanged, 1);
        assert_eq!(s5.removed_missing, 0);
        assert_eq!(crate::knowledge::parse_invocation_count(), 1);
        assert!(
            !db.search_knowledge_sections(Some(&col.id), "کلیدواژه_گاما", 5)
                .unwrap()
                .is_empty(),
            "updated content must be indexed in FTS5"
        );
        assert!(
            db.search_knowledge_sections(Some(&col.id), "کلیدواژه_آلفا", 5)
                .unwrap()
                .is_empty(),
            "stale content must be removed from FTS5"
        );
        db.verify_fts5_integrity().unwrap();

        // 6. Deleting a file from the folder removes it and increments removed_missing.
        std::fs::remove_file(&docx_path).unwrap();
        let scanned_after_delete = scan_folder_for_documents(dir.path()).unwrap();
        assert_eq!(scanned_after_delete.len(), 1);
        crate::knowledge::reset_parse_invocations();
        let s6 = sync_scanned_folder_into_collection(&db, &col.id, &scanned_after_delete).unwrap();
        assert_eq!(s6.imported, 0);
        assert_eq!(s6.updated, 0);
        assert_eq!(s6.skipped_unchanged, 1);
        assert_eq!(s6.removed_missing, 1);
        assert_eq!(crate::knowledge::parse_invocation_count(), 0);
        assert_eq!(db.list_knowledge_documents(&col.id).unwrap().len(), 1);
        db.verify_fts5_integrity().unwrap();
    }

    #[test]
    fn import_knowledge_files_uses_two_stage_gate_and_refreshes_modified_ms() {
        let dir = tempfile::tempdir().unwrap();
        let docx_path = dir.path().join("report.docx");
        let md_path = dir.path().join("summary.md");

        let docx_bytes = make_docx_bytes("گزارش", &["متن گزارش فصلی."]);
        std::fs::write(&docx_path, &docx_bytes).unwrap();
        let md_v1 = "# Summary\nalpha value\n";
        let md_v2 = "# Summary\ngamma value\n";
        assert_eq!(md_v1.len(), md_v2.len());
        std::fs::write(&md_path, md_v1).unwrap();

        let paths = vec![
            docx_path.to_string_lossy().to_string(),
            md_path.to_string_lossy().to_string(),
        ];

        let db = Database::open_in_memory().unwrap();
        let col = db
            .create_knowledge_collection("File Import KB", None, None)
            .unwrap();

        // 1. First import parses both files.
        crate::knowledge::reset_parse_invocations();
        let r1 = import_knowledge_files_into_collection(&db, &col.id, &paths).unwrap();
        assert_eq!(r1.imported, 2);
        assert_eq!(r1.updated, 0);
        assert_eq!(r1.skipped_unchanged, 0);
        assert_eq!(r1.removed_missing, 0);
        assert!(r1.failed.is_empty());
        assert_eq!(crate::knowledge::parse_invocation_count(), 2);

        // 2. Reimport unchanged -> Stage 1 skips both with 0 parses.
        crate::knowledge::reset_parse_invocations();
        let r2 = import_knowledge_files_into_collection(&db, &col.id, &paths).unwrap();
        assert_eq!(r2.imported, 0);
        assert_eq!(r2.updated, 0);
        assert_eq!(r2.skipped_unchanged, 2);
        assert_eq!(crate::knowledge::parse_invocation_count(), 0);

        // 3. Touch DOCX mtime -> Stage 2 skips parse and updates modified_ms.
        touch_file_mtime(
            &docx_path,
            std::time::SystemTime::now() + std::time::Duration::from_secs(12),
        );
        let touched_ms = disk_modified_ms(&docx_path);

        crate::knowledge::reset_parse_invocations();
        let r3 = import_knowledge_files_into_collection(&db, &col.id, &paths).unwrap();
        assert_eq!(r3.skipped_unchanged, 2);
        assert_eq!(r3.updated, 0);
        assert_eq!(crate::knowledge::parse_invocation_count(), 0);
        let docx_row = db
            .list_knowledge_documents(&col.id)
            .unwrap()
            .into_iter()
            .find(|d| d.file_name == "report.docx")
            .unwrap();
        assert_eq!(docx_row.modified_ms, touched_ms);

        // 4. Same-length content edit with newer mtime -> reparses edited file only.
        std::fs::write(&md_path, md_v2).unwrap();
        touch_file_mtime(
            &md_path,
            std::time::SystemTime::now() + std::time::Duration::from_secs(24),
        );
        crate::knowledge::reset_parse_invocations();
        let r4 = import_knowledge_files_into_collection(&db, &col.id, &paths).unwrap();
        assert_eq!(r4.imported, 0);
        assert_eq!(r4.updated, 1);
        assert_eq!(r4.skipped_unchanged, 1);
        assert_eq!(r4.removed_missing, 0);
        assert_eq!(crate::knowledge::parse_invocation_count(), 1);
        db.verify_fts5_integrity().unwrap();
    }
}
