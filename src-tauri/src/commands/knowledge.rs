use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use tauri::State;

use crate::db::Conversation;
use crate::error::AppError;
use crate::knowledge::{
    extract_document_from_path, scan_folder_for_documents, KnowledgeCollection, KnowledgeDocument,
    KnowledgeImportSummary, KnowledgeSearchHit,
};
use crate::state::AppState;

#[tauri::command]
pub fn list_knowledge_collections(
    state: State<'_, AppState>,
) -> Result<Vec<KnowledgeCollection>, AppError> {
    state.db.list_knowledge_collections()
}

#[tauri::command]
pub fn create_knowledge_collection(
    state: State<'_, AppState>,
    name: String,
    description: Option<String>,
    source_folder: Option<String>,
) -> Result<KnowledgeCollection, AppError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput(
            "نام مجموعه اسناد نمی‌تواند خالی باشد.".into(),
        ));
    }
    state
        .db
        .create_knowledge_collection(trimmed, description.as_deref(), source_folder.as_deref())
}

#[tauri::command]
pub fn rename_knowledge_collection(
    state: State<'_, AppState>,
    id: String,
    name: String,
    description: Option<String>,
) -> Result<KnowledgeCollection, AppError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput(
            "نام مجموعه اسناد نمی‌تواند خالی باشد.".into(),
        ));
    }
    state
        .db
        .rename_knowledge_collection(&id, trimmed, description.as_deref())
}

#[tauri::command]
pub fn delete_knowledge_collection(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    state.db.delete_knowledge_collection(&id)
}

#[tauri::command]
pub fn list_knowledge_documents(
    state: State<'_, AppState>,
    collection_id: String,
) -> Result<Vec<KnowledgeDocument>, AppError> {
    state.db.list_knowledge_documents(&collection_id)
}

#[tauri::command]
pub fn delete_knowledge_document(
    state: State<'_, AppState>,
    document_id: String,
) -> Result<(), AppError> {
    state.db.delete_knowledge_document(&document_id)
}

#[tauri::command]
pub fn set_conversation_knowledge_collection(
    state: State<'_, AppState>,
    conversation_id: String,
    collection_id: Option<String>,
) -> Result<Conversation, AppError> {
    state
        .db
        .set_conversation_knowledge_collection(&conversation_id, collection_id.as_deref())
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
    tokio::task::spawn_blocking(move || -> Result<KnowledgeImportSummary, AppError> {
        if db.get_knowledge_collection(&collection_id)?.is_none() {
            return Err(AppError::InvalidInput("مجموعه اسناد یافت نشد.".into()));
        }
        let existing_docs = db.list_knowledge_documents(&collection_id)?;
        let existing_by_path: HashMap<String, String> = existing_docs
            .into_iter()
            .map(|d| (d.source_path, d.content_hash))
            .collect();

        let mut imported = 0usize;
        let mut updated = 0usize;
        let mut skipped_unchanged = 0usize;
        let mut failed = Vec::new();

        for raw in file_paths {
            let path = PathBuf::from(&raw);
            let fname = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&raw)
                .to_string();

            match extract_document_from_path(&path, None) {
                Ok(extracted) => {
                    if existing_by_path.get(&extracted.source_path) == Some(&extracted.content_hash) {
                        skipped_unchanged += 1;
                        continue;
                    }
                    match db.upsert_knowledge_document(&collection_id, &extracted) {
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
            .get_knowledge_collection(&collection_id)?
            .ok_or_else(|| AppError::Database("Failed to reload knowledge collection".into()))?;

        Ok(KnowledgeImportSummary {
            collection,
            imported,
            updated,
            skipped_unchanged,
            removed_missing: 0,
            failed,
        })
    })
    .await
    .map_err(|e| AppError::Io(format!("Import task failed: {e}")))?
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
                let col = db.create_knowledge_collection(&default_name, None, Some(&folder_path))?;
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
    let existing_by_rel: HashMap<String, (String, String)> = existing
        .iter()
        .map(|d| (d.relative_path.clone(), (d.id.clone(), d.content_hash.clone())))
        .collect();

    let mut seen_rels: HashSet<String> = HashSet::new();
    let mut imported = 0usize;
    let mut updated = 0usize;
    let mut skipped_unchanged = 0usize;
    let mut failed = Vec::new();

    for (abs_path, rel_path) in scanned {
        seen_rels.insert(rel_path.clone());
        match extract_document_from_path(abs_path, Some(rel_path)) {
            Ok(extracted) => {
                if let Some((_, old_hash)) = existing_by_rel.get(rel_path) {
                    if old_hash == &extracted.content_hash {
                        skipped_unchanged += 1;
                        continue;
                    }
                }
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
        if !seen_rels.contains(rel) {
            if db.delete_knowledge_document(doc_id).is_ok() {
                removed_missing += 1;
            }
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
