pub mod export;

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::AppError;
use crate::knowledge::{
    build_knowledge_bm25_query, ExtractedDocument, KnowledgeCitation, KnowledgeCollection,
    KnowledgeDocument, KnowledgeSearchHit,
};
use crate::mcp::McpServerConfig;
use crate::normalization::{
    build_fts5_query, is_persian_diacritic, normalize_for_fts_index, normalize_persian_preserve_zwnj,
    ZWNJ,
};

const SCHEMA_SQL: &str = include_str!("schema.sql");

/// Writes bytes atomically using a sibling temporary file + `sync_all` + rename
/// (with brief retry for Windows Defender/AV file locks) so exports and backups
/// never leave truncated destination files.
pub fn atomic_write_bytes(path: &Path, data: &[u8]) -> Result<(), AppError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("fyby_tmp");
    let tmp_path = path.with_file_name(format!(".{file_name}.{}.tmp", Uuid::new_v4()));

    let write_res = (|| -> Result<(), AppError> {
        let mut f = std::fs::File::create(&tmp_path)?;
        f.write_all(data)?;
        f.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    rename_with_retry(&tmp_path, path)
}

fn rename_with_retry(from: &Path, to: &Path) -> Result<(), AppError> {
    let mut last_err = None;
    for attempt in 0..5 {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(err) => {
                let retryable = err.kind() == std::io::ErrorKind::PermissionDenied
                    || matches!(err.raw_os_error(), Some(5) | Some(32));
                last_err = Some(err);
                if !retryable || attempt == 4 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(80 * (attempt as u64 + 1)));
            }
        }
    }
    let _ = std::fs::remove_file(from);
    Err(last_err
        .map(AppError::from)
        .unwrap_or_else(|| AppError::Io("Failed to atomically replace target file".into())))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FullBackupExportResult {
    pub output_path: String,
    pub conversations: usize,
    pub messages: usize,
    pub model_profiles: usize,
    pub settings_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FullBackupImportResult {
    pub conversations_imported: usize,
    pub conversations_skipped: usize,
    pub messages_imported: usize,
    pub settings_imported: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackupConversationRow {
    id: String,
    title: String,
    model_profile_id: Option<String>,
    system_prompt_override: Option<String>,
    active_leaf_id: Option<String>,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    archived: bool,
    created_at: String,
    updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackupMessageRow {
    id: String,
    conversation_id: String,
    parent_id: Option<String>,
    role: String,
    content: String,
    model_id: Option<String>,
    #[serde(default)]
    starred: bool,
    #[serde(default)]
    edited: bool,
    #[serde(default)]
    token_count: i64,
    #[serde(default)]
    tokens_per_sec: f64,
    created_at: String,
    updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FullBackupPayload {
    schema_version: u32,
    exported_at: String,
    conversations: Vec<BackupConversationRow>,
    messages: Vec<BackupMessageRow>,
    #[serde(default)]
    model_profiles: Vec<ModelProfile>,
    #[serde(default)]
    settings: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub model_profile_id: Option<String>,
    pub system_prompt_override: Option<String>,
    pub active_leaf_id: Option<String>,
    #[serde(default)]
    pub knowledge_collection_id: Option<String>,
    pub pinned: bool,
    pub archived: bool,
    pub created_at: String,
    pub updated_at: String,
    pub message_count: usize,
    pub starred_count: usize,
}

#[derive(Debug, Clone)]
pub struct KnowledgeSectionRow {
    pub id: String,
    pub document_id: String,
    pub ordinal: usize,
    pub heading: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageAttachment {
    pub id: String,
    pub message_id: String,
    pub kind: String,
    pub mime_type: String,
    pub file_name: String,
    #[serde(skip_serializing)]
    pub file_path: String,
    pub size_bytes: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_url: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub conversation_id: String,
    pub parent_id: Option<String>,
    pub role: String,
    pub content: String,
    pub model_id: Option<String>,
    pub starred: bool,
    pub edited: bool,
    pub token_count: i64,
    pub tokens_per_sec: f64,
    pub created_at: String,
    pub updated_at: String,
    pub sibling_ids: Vec<String>,
    pub sibling_index: usize,
    #[serde(default)]
    pub attachments: Vec<MessageAttachment>,
    #[serde(default)]
    pub citations: Vec<KnowledgeCitation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub message_id: String,
    pub conversation_id: String,
    pub conversation_title: String,
    pub role: String,
    pub snippet: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelProfile {
    pub id: String,
    pub name: String,
    pub display_name_fa: String,
    pub file_path: String,
    pub catalog_id: Option<String>,
    pub size_bytes: i64,
    pub quantization: String,
    pub architecture: String,
    pub params_b: f32,
    pub system_prompt: String,
    pub chat_template: Option<String>,
    pub temperature: f32,
    pub top_p: f32,
    pub repeat_penalty: f32,
    pub ctx_size: u32,
    pub n_gpu_layers: u32,
    pub flash_attn: bool,
    pub kv_cache_type: String,
    pub mmproj_path: Option<String>,
    pub lora_path: Option<String>,
    pub lora_scale: f32,
    pub is_custom: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VectorSearchHit {
    pub id: String,
    pub source_type: String,
    pub source_id: String,
    pub chunk_text: String,
    pub score: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedImageRecord {
    pub id: String,
    pub prompt: String,
    pub enhanced_prompt: Option<String>,
    pub negative_prompt: String,
    pub style_preset: String,
    pub model_id: String,
    pub width: u32,
    pub height: u32,
    pub steps: u32,
    pub cfg_scale: f32,
    pub seed: i64,
    pub generation_ms: u64,
    pub file_path: String,
    pub file_size_bytes: u64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantPersona {
    pub id: String,
    pub name: String,
    pub name_fa: String,
    pub description: String,
    pub description_fa: String,
    pub icon: String,
    pub system_prompt: String,
    pub model_profile_id: Option<String>,
    pub temperature: Option<f32>,
    pub top_p: Option<f32>,
    pub knowledge_collection_id: Option<String>,
    #[serde(default)]
    pub allowed_mcp_servers: Vec<String>,
    pub is_builtin: bool,
    pub created_at: String,
    pub updated_at: String,
}

pub struct Database {
    conn: Mutex<Connection>,
    recovered_from_corrupt: Option<String>,
}

fn is_sqlite_corruption_error(err: &AppError) -> bool {
    let lower = err.to_string().to_ascii_lowercase();
    lower.contains("not a database")
        || lower.contains("malformed")
        || lower.contains("corrupt")
        || lower.contains("integrity check failed")
        || lower.contains("file is encrypted")
        || lower.contains("database disk image")
}

fn quarantine_corrupt_db(path: &Path) -> Result<PathBuf, AppError> {
    let ts = Utc::now().format("%Y%m%d_%H%M%S");
    let base_str = path.to_string_lossy();
    let mut quarantined = PathBuf::from(format!("{base_str}.corrupt.{ts}"));
    if quarantined.exists() {
        quarantined = PathBuf::from(format!("{base_str}.corrupt.{ts}.{}", Uuid::new_v4()));
    }
    if path.exists() {
        std::fs::rename(path, &quarantined)?;
    }
    for suffix in ["-wal", "-shm"] {
        let sidecar = PathBuf::from(format!("{base_str}{suffix}"));
        if sidecar.exists() {
            let dest = PathBuf::from(format!("{}{suffix}", quarantined.to_string_lossy()));
            let _ = std::fs::rename(&sidecar, &dest);
        }
    }
    Ok(quarantined)
}

impl Database {
    fn open_verified(path: &Path) -> Result<Connection, AppError> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.execute_batch("PRAGMA cache_size = -16000; PRAGMA temp_store = MEMORY;")?;
        let check: String = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
        if !check.eq_ignore_ascii_case("ok") {
            return Err(AppError::Database(format!(
                "SQLite integrity check failed: {check}"
            )));
        }
        conn.execute_batch(SCHEMA_SQL)?;
        Self::run_migrations(&conn)?;
        Ok(conn)
    }

    pub fn open(path: &Path) -> Result<Self, AppError> {
        match Self::open_verified(path) {
            Ok(conn) => Ok(Self {
                conn: Mutex::new(conn),
                recovered_from_corrupt: None,
            }),
            Err(err) if path.exists() && is_sqlite_corruption_error(&err) => {
                let quarantined = quarantine_corrupt_db(path)?;
                tracing::error!(
                    "Quarantined corrupt SQLite database to {}: {}",
                    quarantined.display(),
                    err
                );
                let fresh = Self::open_verified(path)?;
                Ok(Self {
                    conn: Mutex::new(fresh),
                    recovered_from_corrupt: Some(quarantined.to_string_lossy().to_string()),
                })
            }
            Err(err) => Err(err),
        }
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self, AppError> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA cache_size = -16000; PRAGMA temp_store = MEMORY;")?;
        conn.execute_batch(SCHEMA_SQL)?;
        Self::run_migrations(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            recovered_from_corrupt: None,
        })
    }

    pub fn recovered_from_corrupt(&self) -> Option<&str> {
        self.recovered_from_corrupt.as_deref()
    }

    fn lock_conn(&self) -> Result<MutexGuard<'_, Connection>, AppError> {
        self.conn
            .lock()
            .map_err(|_| AppError::Database("Database mutex was poisoned".into()))
    }

    /// Runs idempotent schema migrations so existing user databases upgrade
    /// seamlessly without data loss.
    fn run_migrations(conn: &Connection) -> Result<(), AppError> {
        let conv_cols: HashSet<String> = {
            let mut stmt = conn.prepare("PRAGMA table_info(conversations)")?;
            let cols = stmt.query_map([], |row| row.get::<_, String>(1))?;
            let mut set = HashSet::new();
            for col in cols {
                set.insert(col?);
            }
            set
        };

        if !conv_cols.contains("pinned") {
            conn.execute(
                "ALTER TABLE conversations ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        if !conv_cols.contains("knowledge_collection_id") {
            conn.execute(
                "ALTER TABLE conversations ADD COLUMN knowledge_collection_id TEXT",
                [],
            )?;
        }

        let msg_cols: HashSet<String> = {
            let mut stmt = conn.prepare("PRAGMA table_info(messages)")?;
            let cols = stmt.query_map([], |row| row.get::<_, String>(1))?;
            let mut set = HashSet::new();
            for col in cols {
                set.insert(col?);
            }
            set
        };
        if !msg_cols.contains("citations_json") {
            conn.execute("ALTER TABLE messages ADD COLUMN citations_json TEXT", [])?;
        }

        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_conversations_pinned_updated
             ON conversations(pinned DESC, updated_at DESC)",
            [],
        )?;

        Self::seed_builtin_assistants(conn)?;

        Ok(())
    }

    /// Checks whether the `sqlite-vec` extension (`vec0`) is registered in SQLite.
    pub fn is_sqlite_vec_loaded(&self) -> bool {
        let Ok(conn) = self.lock_conn() else {
            return false;
        };
        conn.query_row("SELECT vec_version()", [], |r| r.get::<_, String>(0))
            .is_ok()
    }

    // -------------------------------------------------------------------------
    // Conversations
    // -------------------------------------------------------------------------

    pub fn create_conversation(
        &self,
        title: Option<String>,
        model_profile_id: Option<String>,
        system_prompt_override: Option<String>,
    ) -> Result<Conversation, AppError> {
        let now = Utc::now().to_rfc3339();
        let id = Uuid::new_v4().to_string();
        let title = title
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| "گفت‌وگوی جدید".to_string());

        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO conversations (id, title, model_profile_id, system_prompt_override, active_leaf_id, pinned, archived, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, NULL, 0, 0, ?5, ?6)",
            params![id, title, model_profile_id, system_prompt_override, now, now],
        )?;

        Ok(Conversation {
            id,
            title,
            model_profile_id,
            system_prompt_override,
            active_leaf_id: None,
            knowledge_collection_id: None,
            pinned: false,
            archived: false,
            created_at: now.clone(),
            updated_at: now,
            message_count: 0,
            starred_count: 0,
        })
    }

    fn row_to_conversation(row: &rusqlite::Row<'_>) -> rusqlite::Result<Conversation> {
        Ok(Conversation {
            id: row.get(0)?,
            title: row.get(1)?,
            model_profile_id: row.get(2)?,
            system_prompt_override: row.get(3)?,
            active_leaf_id: row.get(4)?,
            knowledge_collection_id: row.get(5)?,
            pinned: row.get::<_, i64>(6)? != 0,
            archived: row.get::<_, i64>(7)? != 0,
            created_at: row.get(8)?,
            updated_at: row.get(9)?,
            message_count: row.get::<_, i64>(10)? as usize,
            starred_count: row.get::<_, i64>(11)? as usize,
        })
    }

    pub fn list_conversations(&self, include_archived: bool) -> Result<Vec<Conversation>, AppError> {
        let conn = self.lock_conn()?;
        let sql = if include_archived {
            "SELECT c.id, c.title, c.model_profile_id, c.system_prompt_override, c.active_leaf_id,
                    c.knowledge_collection_id, c.pinned, c.archived, c.created_at, c.updated_at,
                    COALESCE(agg.msg_cnt, 0) AS msg_cnt,
                    COALESCE(agg.star_cnt, 0) AS star_cnt
             FROM conversations c
             LEFT JOIN (
                 SELECT conversation_id,
                        COUNT(*) AS msg_cnt,
                        SUM(CASE WHEN starred = 1 THEN 1 ELSE 0 END) AS star_cnt
                 FROM messages
                 GROUP BY conversation_id
             ) agg ON agg.conversation_id = c.id
             ORDER BY c.pinned DESC, c.updated_at DESC"
        } else {
            "SELECT c.id, c.title, c.model_profile_id, c.system_prompt_override, c.active_leaf_id,
                    c.knowledge_collection_id, c.pinned, c.archived, c.created_at, c.updated_at,
                    COALESCE(agg.msg_cnt, 0) AS msg_cnt,
                    COALESCE(agg.star_cnt, 0) AS star_cnt
             FROM conversations c
             LEFT JOIN (
                 SELECT conversation_id,
                        COUNT(*) AS msg_cnt,
                        SUM(CASE WHEN starred = 1 THEN 1 ELSE 0 END) AS star_cnt
                 FROM messages
                 GROUP BY conversation_id
             ) agg ON agg.conversation_id = c.id
             WHERE c.archived = 0
             ORDER BY c.pinned DESC, c.updated_at DESC"
        };

        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map([], Self::row_to_conversation)?;

        let mut list = Vec::new();
        for row in rows {
            list.push(row?);
        }
        Ok(list)
    }

    pub fn get_conversation(&self, id: &str) -> Result<Option<Conversation>, AppError> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT c.id, c.title, c.model_profile_id, c.system_prompt_override, c.active_leaf_id,
                    c.knowledge_collection_id, c.pinned, c.archived, c.created_at, c.updated_at,
                    COALESCE(agg.msg_cnt, 0) AS msg_cnt,
                    COALESCE(agg.star_cnt, 0) AS star_cnt
             FROM conversations c
             LEFT JOIN (
                 SELECT conversation_id,
                        COUNT(*) AS msg_cnt,
                        SUM(CASE WHEN starred = 1 THEN 1 ELSE 0 END) AS star_cnt
                 FROM messages
                 WHERE conversation_id = ?1
                 GROUP BY conversation_id
             ) agg ON agg.conversation_id = c.id
             WHERE c.id = ?1",
            params![id],
            Self::row_to_conversation,
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn set_conversation_knowledge_collection(
        &self,
        conversation_id: &str,
        collection_id: Option<&str>,
    ) -> Result<Conversation, AppError> {
        let now = Utc::now().to_rfc3339();
        let cleaned = collection_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);

        if let Some(ref cid) = cleaned {
            if self.get_knowledge_collection(cid)?.is_none() {
                return Err(AppError::InvalidInput("مجموعه اسناد یافت نشد.".into()));
            }
        }

        {
            let conn = self.lock_conn()?;
            let updated = conn.execute(
                "UPDATE conversations
                 SET knowledge_collection_id = ?1, updated_at = ?2
                 WHERE id = ?3",
                params![cleaned, now, conversation_id],
            )?;
            if updated == 0 {
                return Err(AppError::InvalidInput("گفت‌وگو یافت نشد.".into()));
            }
        }

        self.get_conversation(conversation_id)?
            .ok_or_else(|| AppError::InvalidInput("گفت‌وگو یافت نشد.".into()))
    }

    pub fn rename_conversation(&self, id: &str, title: &str) -> Result<(), AppError> {
        let now = Utc::now().to_rfc3339();
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE conversations SET title = ?1, updated_at = ?2 WHERE id = ?3",
            params![title.trim(), now, id],
        )?;
        Ok(())
    }

    pub fn set_conversation_pinned(&self, id: &str, pinned: bool) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE conversations SET pinned = ?1 WHERE id = ?2",
            params![if pinned { 1 } else { 0 }, id],
        )?;
        Ok(())
    }

    pub fn set_conversation_archived(&self, id: &str, archived: bool) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE conversations SET archived = ?1 WHERE id = ?2",
            params![if archived { 1 } else { 0 }, id],
        )?;
        Ok(())
    }

    pub fn update_conversation_settings(
        &self,
        id: &str,
        system_prompt_override: Option<String>,
        model_profile_id: Option<String>,
    ) -> Result<Conversation, AppError> {
        let now = Utc::now().to_rfc3339();
        let sys_prompt = system_prompt_override
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let model_id = model_profile_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        {
            let conn = self.lock_conn()?;
            let updated = conn.execute(
                "UPDATE conversations
                 SET system_prompt_override = ?1,
                     model_profile_id = ?2,
                     updated_at = ?3
                 WHERE id = ?4",
                params![sys_prompt, model_id, now, id],
            )?;
            if updated == 0 {
                return Err(AppError::InvalidInput("گفت‌وگو یافت نشد.".into()));
            }
        }

        self.get_conversation(id)?
            .ok_or_else(|| AppError::InvalidInput("گفت‌وگو یافت نشد.".into()))
    }

    pub fn delete_conversation(&self, id: &str) -> Result<(), AppError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM messages_fts WHERE conversation_id = ?1",
            params![id],
        )?;
        tx.execute("DELETE FROM conversations WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(())
    }

    pub fn clear_conversation_messages(&self, conversation_id: &str) -> Result<(), AppError> {
        let now = Utc::now().to_rfc3339();
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM messages_fts WHERE conversation_id = ?1",
            params![conversation_id],
        )?;
        tx.execute(
            "DELETE FROM messages WHERE conversation_id = ?1",
            params![conversation_id],
        )?;
        tx.execute(
            "UPDATE conversations SET active_leaf_id = NULL, updated_at = ?1 WHERE id = ?2",
            params![now, conversation_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_db_counts(&self) -> Result<(usize, usize, usize), AppError> {
        let conn = self.lock_conn()?;
        let conversations: i64 =
            conn.query_row("SELECT COUNT(*) FROM conversations", [], |r| r.get(0))?;
        let (messages, starred): (i64, i64) = conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(CASE WHEN starred = 1 THEN 1 ELSE 0 END), 0) FROM messages",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok((conversations as usize, messages as usize, starred as usize))
    }

    // -------------------------------------------------------------------------
    // Messages & Conversation Branching
    // -------------------------------------------------------------------------

    pub fn insert_message(
        &self,
        conversation_id: &str,
        parent_id: Option<&str>,
        role: &str,
        content: &str,
        model_id: Option<&str>,
        token_count: i64,
        tokens_per_sec: f64,
    ) -> Result<Message, AppError> {
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let normalized = normalize_for_fts_index(content);

        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO messages
                (id, conversation_id, parent_id, role, content, normalized_content, model_id,
                 starred, edited, token_count, tokens_per_sec, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, 0, ?8, ?9, ?10, ?11)",
            params![
                id,
                conversation_id,
                parent_id,
                role,
                content,
                normalized,
                model_id,
                token_count,
                tokens_per_sec,
                now,
                now
            ],
        )?;

        tx.execute(
            "INSERT INTO messages_fts (message_id, conversation_id, content_norm)
             VALUES (?1, ?2, ?3)",
            params![id, conversation_id, normalized],
        )?;

        tx.execute(
            "UPDATE conversations SET active_leaf_id = ?1, updated_at = ?2 WHERE id = ?3",
            params![id, now, conversation_id],
        )?;

        let (sibling_ids, sibling_index) =
            Self::fetch_siblings_locked(&tx, conversation_id, parent_id, &id)?;
        tx.commit()?;

        Ok(Message {
            id,
            conversation_id: conversation_id.to_string(),
            parent_id: parent_id.map(String::from),
            role: role.to_string(),
            content: content.to_string(),
            model_id: model_id.map(String::from),
            starred: false,
            edited: false,
            token_count,
            tokens_per_sec,
            created_at: now.clone(),
            updated_at: now,
            sibling_ids,
            sibling_index,
            attachments: Vec::new(),
            citations: Vec::new(),
        })
    }

    pub fn set_message_citations(
        &self,
        message_id: &str,
        citations: &[KnowledgeCitation],
    ) -> Result<(), AppError> {
        let json = if citations.is_empty() {
            None
        } else {
            Some(serde_json::to_string(citations)?)
        };
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE messages SET citations_json = ?1 WHERE id = ?2",
            params![json, message_id],
        )?;
        Ok(())
    }

    pub fn update_message_content(
        &self,
        message_id: &str,
        content: &str,
        mark_edited: bool,
        token_count: Option<i64>,
        tokens_per_sec: Option<f64>,
    ) -> Result<Message, AppError> {
        let now = Utc::now().to_rfc3339();
        let normalized = normalize_for_fts_index(content);
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;

        let (conv_id, parent_id): (String, Option<String>) = tx.query_row(
            "SELECT conversation_id, parent_id FROM messages WHERE id = ?1",
            params![message_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;

        tx.execute(
            "UPDATE messages
             SET content = ?1,
                 normalized_content = ?2,
                 edited = CASE WHEN ?3 = 1 THEN 1 ELSE edited END,
                 token_count = COALESCE(?4, token_count),
                 tokens_per_sec = COALESCE(?5, tokens_per_sec),
                 updated_at = ?6
             WHERE id = ?7",
            params![
                content,
                normalized,
                if mark_edited { 1 } else { 0 },
                token_count,
                tokens_per_sec,
                now,
                message_id
            ],
        )?;

        tx.execute(
            "DELETE FROM messages_fts WHERE message_id = ?1",
            params![message_id],
        )?;
        tx.execute(
            "INSERT INTO messages_fts (message_id, conversation_id, content_norm)
             VALUES (?1, ?2, ?3)",
            params![message_id, conv_id, normalized],
        )?;

        tx.execute(
            "UPDATE conversations SET updated_at = ?1 WHERE id = ?2",
            params![now, conv_id],
        )?;

        let msg = Self::get_message_locked(&tx, message_id, &conv_id, parent_id.as_deref())?;
        tx.commit()?;
        Ok(msg)
    }

    pub fn toggle_star_message(&self, message_id: &str, starred: bool) -> Result<(), AppError> {
        let now = Utc::now().to_rfc3339();
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE messages SET starred = ?1, updated_at = ?2 WHERE id = ?3",
            params![if starred { 1 } else { 0 }, now, message_id],
        )?;
        Ok(())
    }

    /// Deletes a single message cleanly: removes its FTS5 entry, re-parents any
    /// direct children so the conversation tree remains contiguous, and updates
    /// `conversations.active_leaf_id` if the deleted message was the active leaf.
    pub fn delete_message(&self, message_id: &str) -> Result<(), AppError> {
        let now = Utc::now().to_rfc3339();
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;

        let target: Option<(String, Option<String>)> = tx
            .query_row(
                "SELECT conversation_id, parent_id FROM messages WHERE id = ?1",
                params![message_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;

        let Some((conv_id, parent_id)) = target else {
            return Ok(());
        };

        let active_leaf: Option<String> = tx
            .query_row(
                "SELECT active_leaf_id FROM conversations WHERE id = ?1",
                params![conv_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();

        // Re-parent direct children BEFORE deletion so FK ON DELETE SET NULL doesn't orphan them.
        tx.execute(
            "UPDATE messages SET parent_id = ?1 WHERE parent_id = ?2",
            params![parent_id, message_id],
        )?;

        tx.execute(
            "DELETE FROM messages_fts WHERE message_id = ?1",
            params![message_id],
        )?;

        tx.execute("DELETE FROM messages WHERE id = ?1", params![message_id])?;

        if active_leaf.as_deref() == Some(message_id) {
            let next_start: Option<String> = if let Some(ref pid) = parent_id {
                tx.query_row(
                    "SELECT id FROM messages WHERE conversation_id = ?1 AND parent_id = ?2
                     ORDER BY created_at DESC, rowid DESC LIMIT 1",
                    params![conv_id, pid],
                    |r| r.get(0),
                )
                .optional()?
            } else {
                tx.query_row(
                    "SELECT id FROM messages WHERE conversation_id = ?1 AND parent_id IS NULL
                     ORDER BY created_at DESC, rowid DESC LIMIT 1",
                    params![conv_id],
                    |r| r.get(0),
                )
                .optional()?
            };

            let new_leaf: Option<String> = if let Some(mut cur) = next_start {
                let mut hops = 0usize;
                while hops < 2000 {
                    hops += 1;
                    let child: Option<String> = tx
                        .query_row(
                            "SELECT id FROM messages WHERE conversation_id = ?1 AND parent_id = ?2
                             ORDER BY created_at DESC, rowid DESC LIMIT 1",
                            params![conv_id, cur],
                            |r| r.get(0),
                        )
                        .optional()?;
                    match child {
                        Some(cid) => cur = cid,
                        None => break,
                    }
                }
                Some(cur)
            } else if parent_id.is_some() {
                parent_id
            } else {
                tx.query_row(
                    "SELECT id FROM messages WHERE conversation_id = ?1
                     ORDER BY created_at DESC, rowid DESC LIMIT 1",
                    params![conv_id],
                    |r| r.get(0),
                )
                .optional()?
            };

            tx.execute(
                "UPDATE conversations SET active_leaf_id = ?1, updated_at = ?2 WHERE id = ?3",
                params![new_leaf, now, conv_id],
            )?;
        } else {
            tx.execute(
                "UPDATE conversations SET updated_at = ?1 WHERE id = ?2",
                params![now, conv_id],
            )?;
        }

        tx.commit()?;
        Ok(())
    }

    /// Switches the active branch to a sibling message and descends to its latest leaf.
    pub fn switch_branch(&self, conversation_id: &str, target_message_id: &str) -> Result<Vec<Message>, AppError> {
        {
            let conn = self.lock_conn()?;
            let mut current = target_message_id.to_string();
            let mut hops = 0usize;
            while hops < 2000 {
                hops += 1;
                let next: Option<String> = conn
                    .query_row(
                        "SELECT id FROM messages WHERE conversation_id = ?1 AND parent_id = ?2
                         ORDER BY created_at DESC, rowid DESC LIMIT 1",
                        params![conversation_id, current],
                        |r| r.get(0),
                    )
                    .optional()?;
                match next {
                    Some(child_id) => current = child_id,
                    None => break,
                }
            }
            conn.execute(
                "UPDATE conversations SET active_leaf_id = ?1 WHERE id = ?2",
                params![current, conversation_id],
            )?;
        }
        self.get_active_branch_messages(conversation_id)
    }

    /// Returns the ordered active branch from root to `active_leaf_id` with sibling metadata
    /// using a single query for all messages in the conversation (eliminates N+1 query loops).
    pub fn get_active_branch_messages(&self, conversation_id: &str) -> Result<Vec<Message>, AppError> {
        let conn = self.lock_conn()?;
        let active_leaf: Option<String> = conn
            .query_row(
                "SELECT active_leaf_id FROM conversations WHERE id = ?1",
                params![conversation_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();

        let mut stmt = conn.prepare(
            "SELECT id, conversation_id, parent_id, role, content, model_id,
                    starred, edited, token_count, tokens_per_sec, created_at, updated_at,
                    citations_json
             FROM messages
             WHERE conversation_id = ?1
             ORDER BY created_at ASC, rowid ASC",
        )?;

        let rows = stmt.query_map(params![conversation_id], |row| {
            let citations_raw: Option<String> = row.get(12)?;
            let citations: Vec<KnowledgeCitation> = citations_raw
                .as_deref()
                .and_then(|raw| serde_json::from_str(raw).ok())
                .unwrap_or_default();
            Ok(Message {
                id: row.get(0)?,
                conversation_id: row.get(1)?,
                parent_id: row.get(2)?,
                role: row.get(3)?,
                content: row.get(4)?,
                model_id: row.get(5)?,
                starred: row.get::<_, i64>(6)? != 0,
                edited: row.get::<_, i64>(7)? != 0,
                token_count: row.get(8)?,
                tokens_per_sec: row.get(9)?,
                created_at: row.get(10)?,
                updated_at: row.get(11)?,
                sibling_ids: Vec::new(),
                sibling_index: 0,
                attachments: Vec::new(),
                citations,
            })
        })?;

        let mut by_id: HashMap<String, Message> = HashMap::new();
        let mut children_by_parent: HashMap<Option<String>, Vec<String>> = HashMap::new();
        let mut latest_id: Option<String> = None;

        for r in rows {
            let msg = r?;
            latest_id = Some(msg.id.clone());
            children_by_parent
                .entry(msg.parent_id.clone())
                .or_default()
                .push(msg.id.clone());
            by_id.insert(msg.id.clone(), msg);
        }

        if by_id.is_empty() {
            return Ok(Vec::new());
        }

        // Batch-load all attachments for this conversation in a single query
        let mut att_by_msg: HashMap<String, Vec<MessageAttachment>> = HashMap::new();
        {
            let mut att_stmt = conn.prepare(
                "SELECT a.id, a.message_id, a.kind, a.mime_type, a.file_name, a.file_path,
                        a.size_bytes, a.width, a.height, a.created_at
                 FROM message_attachments a
                 INNER JOIN messages m ON m.id = a.message_id
                 WHERE m.conversation_id = ?1
                 ORDER BY a.created_at ASC",
            )?;
            let att_rows = att_stmt.query_map(params![conversation_id], Self::row_to_message_attachment)?;
            for ar in att_rows {
                let att = ar?;
                att_by_msg.entry(att.message_id.clone()).or_default().push(att);
            }
        }

        let start_id = active_leaf
            .filter(|id| by_id.contains_key(id))
            .or(latest_id);

        let Some(mut cur_id) = start_id else {
            return Ok(Vec::new());
        };

        let mut chain = Vec::new();
        let mut visited = HashSet::new();
        while visited.insert(cur_id.clone()) && chain.len() < 4000 {
            let Some(mut msg) = by_id.remove(&cur_id) else {
                break;
            };
            let siblings = children_by_parent
                .get(&msg.parent_id)
                .cloned()
                .unwrap_or_else(|| vec![msg.id.clone()]);
            let idx = siblings.iter().position(|id| id == &msg.id).unwrap_or(0);
            msg.sibling_ids = siblings;
            msg.sibling_index = idx;
            if let Some(atts) = att_by_msg.remove(&msg.id) {
                msg.attachments = atts;
            }

            let next_parent = msg.parent_id.clone();
            chain.push(msg);
            match next_parent {
                Some(pid) => cur_id = pid,
                None => break,
            }
        }

        chain.reverse();
        Ok(chain)
    }

    fn get_message_locked(
        conn: &Connection,
        message_id: &str,
        conversation_id: &str,
        parent_id: Option<&str>,
    ) -> Result<Message, AppError> {
        let (sibling_ids, sibling_index) =
            Self::fetch_siblings_locked(conn, conversation_id, parent_id, message_id)?;

        let mut att_stmt = conn.prepare(
            "SELECT id, message_id, kind, mime_type, file_name, file_path,
                    size_bytes, width, height, created_at
             FROM message_attachments
             WHERE message_id = ?1
             ORDER BY created_at ASC",
        )?;
        let att_rows = att_stmt.query_map(params![message_id], Self::row_to_message_attachment)?;
        let mut attachments = Vec::new();
        for ar in att_rows {
            attachments.push(ar?);
        }

        conn.query_row(
            "SELECT id, conversation_id, parent_id, role, content, model_id,
                    starred, edited, token_count, tokens_per_sec, created_at, updated_at,
                    citations_json
             FROM messages WHERE id = ?1",
            params![message_id],
            |row| {
                let citations_raw: Option<String> = row.get(12)?;
                let citations: Vec<KnowledgeCitation> = citations_raw
                    .as_deref()
                    .and_then(|raw| serde_json::from_str(raw).ok())
                    .unwrap_or_default();
                Ok(Message {
                    id: row.get(0)?,
                    conversation_id: row.get(1)?,
                    parent_id: row.get(2)?,
                    role: row.get(3)?,
                    content: row.get(4)?,
                    model_id: row.get(5)?,
                    starred: row.get::<_, i64>(6)? != 0,
                    edited: row.get::<_, i64>(7)? != 0,
                    token_count: row.get(8)?,
                    tokens_per_sec: row.get(9)?,
                    created_at: row.get(10)?,
                    updated_at: row.get(11)?,
                    sibling_ids: sibling_ids.clone(),
                    sibling_index,
                    attachments: attachments.clone(),
                    citations,
                })
            },
        )
        .map_err(Into::into)
    }

    fn fetch_siblings_locked(
        conn: &Connection,
        conversation_id: &str,
        parent_id: Option<&str>,
        current_id: &str,
    ) -> Result<(Vec<String>, usize), AppError> {
        let mut sibling_ids = Vec::new();
        if let Some(pid) = parent_id {
            let mut stmt = conn.prepare(
                "SELECT id FROM messages WHERE conversation_id = ?1 AND parent_id = ?2 ORDER BY created_at ASC",
            )?;
            let rows = stmt.query_map(params![conversation_id, pid], |r| r.get::<_, String>(0))?;
            for r in rows {
                sibling_ids.push(r?);
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT id FROM messages WHERE conversation_id = ?1 AND parent_id IS NULL ORDER BY created_at ASC",
            )?;
            let rows = stmt.query_map(params![conversation_id], |r| r.get::<_, String>(0))?;
            for r in rows {
                sibling_ids.push(r?);
            }
        }
        let idx = sibling_ids
            .iter()
            .position(|id| id == current_id)
            .unwrap_or(0);
        Ok((sibling_ids, idx))
    }

    // -------------------------------------------------------------------------
    // Persian-Normalized FTS5 + Conversation Title Search
    // -------------------------------------------------------------------------

    pub fn search_messages(&self, raw_query: &str, limit: usize) -> Result<Vec<SearchHit>, AppError> {
        let trimmed = raw_query.trim();
        if trimmed.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }

        let conn = self.lock_conn()?;
        let mut hits = Vec::new();
        let mut seen_conv_title_hits = HashSet::new();

        if let Some(fts_query) = build_fts5_query(trimmed) {
            let mut stmt = conn.prepare(
                "SELECT m.id, m.conversation_id, c.title, m.role, m.content, m.created_at
                 FROM messages_fts f
                 JOIN messages m ON m.id = f.message_id
                 JOIN conversations c ON c.id = m.conversation_id
                 WHERE messages_fts MATCH ?1
                 ORDER BY bm25(messages_fts), m.created_at DESC
                 LIMIT ?2",
            )?;

            let rows = stmt.query_map(params![fts_query, limit as i64], |row| {
                let content: String = row.get(4)?;
                let snippet = extract_match_centered_snippet(&content, trimmed, 160);
                Ok(SearchHit {
                    message_id: row.get(0)?,
                    conversation_id: row.get(1)?,
                    conversation_title: row.get(2)?,
                    role: row.get(3)?,
                    snippet,
                    created_at: row.get(5)?,
                })
            })?;

            for r in rows {
                let hit = r?;
                seen_conv_title_hits.insert(hit.conversation_id.clone());
                hits.push(hit);
            }
        }

        // Also match conversation titles (Persian-normalized, ZWNJ-tolerant) so users
        // can always find conversations by title even if the title words aren't in messages.
        if hits.len() < limit {
            let norm_tokens = extract_search_tokens(trimmed);
            if !norm_tokens.is_empty() {
                let mut stmt = conn.prepare(
                    "SELECT id, title, updated_at FROM conversations ORDER BY pinned DESC, updated_at DESC",
                )?;
                let rows = stmt.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })?;

                for row in rows {
                    if hits.len() >= limit {
                        break;
                    }
                    let (conv_id, title, updated_at) = row?;
                    if seen_conv_title_hits.contains(&conv_id) {
                        continue;
                    }
                    let title_norm = normalize_search_text(&title);
                    let title_joined = title_norm.replace(' ', "");
                    let matched = norm_tokens
                        .iter()
                        .all(|tok| title_norm.contains(tok) || title_joined.contains(tok));
                    if matched {
                        seen_conv_title_hits.insert(conv_id.clone());
                        hits.push(SearchHit {
                            message_id: String::new(),
                            conversation_id: conv_id,
                            conversation_title: title.clone(),
                            role: "title".to_string(),
                            snippet: title,
                            created_at: updated_at,
                        });
                    }
                }
            }
        }

        Ok(hits)
    }

    // -------------------------------------------------------------------------
    // Model Profiles (Custom GGUF + LoRA + mmproj + Templates)
    // -------------------------------------------------------------------------

    pub fn upsert_model_profile(&self, profile: &ModelProfile) -> Result<ModelProfile, AppError> {
        let now = Utc::now().to_rfc3339();
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO model_profiles (
                id, name, display_name_fa, file_path, catalog_id, size_bytes, quantization,
                architecture, params_b, system_prompt, chat_template, temperature, top_p,
                repeat_penalty, ctx_size, n_gpu_layers, flash_attn, kv_cache_type,
                mmproj_path, lora_path, lora_scale, is_custom, created_at, updated_at
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14,
                ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24
             )
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                display_name_fa = excluded.display_name_fa,
                file_path = excluded.file_path,
                catalog_id = excluded.catalog_id,
                size_bytes = excluded.size_bytes,
                quantization = excluded.quantization,
                architecture = excluded.architecture,
                params_b = excluded.params_b,
                system_prompt = excluded.system_prompt,
                chat_template = excluded.chat_template,
                temperature = excluded.temperature,
                top_p = excluded.top_p,
                repeat_penalty = excluded.repeat_penalty,
                ctx_size = excluded.ctx_size,
                n_gpu_layers = excluded.n_gpu_layers,
                flash_attn = excluded.flash_attn,
                kv_cache_type = excluded.kv_cache_type,
                mmproj_path = excluded.mmproj_path,
                lora_path = excluded.lora_path,
                lora_scale = excluded.lora_scale,
                is_custom = excluded.is_custom,
                updated_at = excluded.updated_at",
            params![
                profile.id,
                profile.name,
                profile.display_name_fa,
                profile.file_path,
                profile.catalog_id,
                profile.size_bytes,
                profile.quantization,
                profile.architecture,
                profile.params_b,
                profile.system_prompt,
                profile.chat_template,
                profile.temperature,
                profile.top_p,
                profile.repeat_penalty,
                profile.ctx_size as i64,
                profile.n_gpu_layers as i64,
                if profile.flash_attn { 1 } else { 0 },
                profile.kv_cache_type,
                profile.mmproj_path,
                profile.lora_path,
                profile.lora_scale,
                if profile.is_custom { 1 } else { 0 },
                if profile.created_at.is_empty() {
                    now.clone()
                } else {
                    profile.created_at.clone()
                },
                now,
            ],
        )?;

        let mut saved = profile.clone();
        saved.updated_at = now;
        Ok(saved)
    }

    pub fn list_model_profiles(&self) -> Result<Vec<ModelProfile>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, display_name_fa, file_path, catalog_id, size_bytes, quantization,
                    architecture, params_b, system_prompt, chat_template, temperature, top_p,
                    repeat_penalty, ctx_size, n_gpu_layers, flash_attn, kv_cache_type,
                    mmproj_path, lora_path, lora_scale, is_custom, created_at, updated_at
             FROM model_profiles ORDER BY updated_at DESC",
        )?;

        let rows = stmt.query_map([], Self::row_to_model_profile)?;
        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    pub fn get_model_profile(&self, id: &str) -> Result<Option<ModelProfile>, AppError> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT id, name, display_name_fa, file_path, catalog_id, size_bytes, quantization,
                    architecture, params_b, system_prompt, chat_template, temperature, top_p,
                    repeat_penalty, ctx_size, n_gpu_layers, flash_attn, kv_cache_type,
                    mmproj_path, lora_path, lora_scale, is_custom, created_at, updated_at
             FROM model_profiles WHERE id = ?1",
            params![id],
            Self::row_to_model_profile,
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn delete_model_profile(&self, id: &str) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM model_profiles WHERE id = ?1", params![id])?;
        Ok(())
    }

    fn row_to_model_profile(row: &rusqlite::Row<'_>) -> rusqlite::Result<ModelProfile> {
        Ok(ModelProfile {
            id: row.get(0)?,
            name: row.get(1)?,
            display_name_fa: row.get(2)?,
            file_path: row.get(3)?,
            catalog_id: row.get(4)?,
            size_bytes: row.get(5)?,
            quantization: row.get(6)?,
            architecture: row.get(7)?,
            params_b: row.get(8)?,
            system_prompt: row.get(9)?,
            chat_template: row.get(10)?,
            temperature: row.get(11)?,
            top_p: row.get(12)?,
            repeat_penalty: row.get(13)?,
            ctx_size: row.get::<_, i64>(14)? as u32,
            n_gpu_layers: row.get::<_, i64>(15)? as u32,
            flash_attn: row.get::<_, i64>(16)? != 0,
            kv_cache_type: row.get(17)?,
            mmproj_path: row.get(18)?,
            lora_path: row.get(19)?,
            lora_scale: row.get(20)?,
            is_custom: row.get::<_, i64>(21)? != 0,
            created_at: row.get(22)?,
            updated_at: row.get(23)?,
        })
    }

    // -------------------------------------------------------------------------
    // Local RAG Embeddings (sqlite-vec compatible float32 storage + cosine search)
    // -------------------------------------------------------------------------

    pub fn store_embedding(
        &self,
        source_type: &str,
        source_id: &str,
        chunk_text: &str,
        embedding: &[f32],
        model_id: &str,
    ) -> Result<String, AppError> {
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let mut blob = Vec::with_capacity(embedding.len() * 4);
        for v in embedding {
            blob.extend_from_slice(&v.to_le_bytes());
        }

        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO embeddings (id, source_type, source_id, chunk_text, embedding_blob, dim, model_id, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![id, source_type, source_id, chunk_text, blob, embedding.len() as i64, model_id, now],
        )?;
        Ok(id)
    }

    pub fn search_embeddings(&self, query_vec: &[f32], top_k: usize) -> Result<Vec<VectorSearchHit>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, source_type, source_id, chunk_text, embedding_blob FROM embeddings WHERE dim = ?1",
        )?;
        let rows = stmt.query_map(params![query_vec.len() as i64], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Vec<u8>>(4)?,
            ))
        })?;

        let mut scored = Vec::new();
        for row in rows {
            let (id, source_type, source_id, chunk_text, blob) = row?;
            let vec_f32: Vec<f32> = blob
                .chunks_exact(4)
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
            let score = cosine_similarity(query_vec, &vec_f32);
            scored.push(VectorSearchHit {
                id,
                source_type,
                source_id,
                chunk_text,
                score,
            });
        }
        scored.sort_by(|a, b| b.score.total_cmp(&a.score));
        scored.truncate(top_k);
        Ok(scored)
    }

    // -------------------------------------------------------------------------
    // Persistent Settings
    // -------------------------------------------------------------------------

    pub fn get_setting(&self, key: &str) -> Result<Option<serde_json::Value>, AppError> {
        let conn = self.lock_conn()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?;
        match raw {
            Some(s) => Ok(Some(serde_json::from_str(&s)?)),
            None => Ok(None),
        }
    }

    pub fn set_setting(&self, key: &str, value: &serde_json::Value) -> Result<(), AppError> {
        let now = Utc::now().to_rfc3339();
        let serialized = serde_json::to_string(value)?;
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO settings (key, value_json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
            params![key, serialized, now],
        )?;
        Ok(())
    }

    pub fn get_all_settings(&self) -> Result<serde_json::Map<String, serde_json::Value>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare("SELECT key, value_json FROM settings")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut map = serde_json::Map::new();
        for row in rows {
            let (k, v) = row?;
            if let Ok(parsed) = serde_json::from_str(&v) {
                map.insert(k, parsed);
            }
        }
        Ok(map)
    }

    pub fn reset_all_settings(&self) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM settings", [])?;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Hot SQLite Backup (`VACUUM INTO`) & Full History JSON Backup / Restore
    // -------------------------------------------------------------------------

    /// Performs a safe hot SQLite backup via `VACUUM INTO` (no Windows WAL file lock
    /// conflicts) written to a sibling temp file and atomically renamed into place.
    pub fn backup_to_file(&self, output_path: &Path) -> Result<String, AppError> {
        if let Some(parent) = output_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let file_name = output_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("fyby_backup.db");
        let tmp_path = output_path.with_file_name(format!(".{file_name}.{}.tmp", Uuid::new_v4()));
        let tmp_str = tmp_path.to_string_lossy().to_string();

        {
            let conn = self.lock_conn()?;
            if let Err(err) = conn.execute("VACUUM INTO ?1", params![tmp_str]) {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(err.into());
            }
        }

        rename_with_retry(&tmp_path, output_path)?;
        Ok(output_path.to_string_lossy().to_string())
    }

    /// Exports all conversations, full branching message trees, model profiles, and
    /// non-secret settings to an atomic UTF-8 JSON backup file.
    pub fn export_full_backup_json(
        &self,
        output_path: &Path,
    ) -> Result<FullBackupExportResult, AppError> {
        let (conversations, messages, model_profiles, mut settings) = {
            let conn = self.lock_conn()?;

            let mut conv_stmt = conn.prepare(
                "SELECT id, title, model_profile_id, system_prompt_override, active_leaf_id,
                        pinned, archived, created_at, updated_at
                 FROM conversations
                 ORDER BY created_at ASC",
            )?;
            let conv_rows = conv_stmt.query_map([], |r| {
                Ok(BackupConversationRow {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    model_profile_id: r.get(2)?,
                    system_prompt_override: r.get(3)?,
                    active_leaf_id: r.get(4)?,
                    pinned: r.get::<_, i64>(5)? != 0,
                    archived: r.get::<_, i64>(6)? != 0,
                    created_at: r.get(7)?,
                    updated_at: r.get(8)?,
                })
            })?;
            let mut convs = Vec::new();
            for r in conv_rows {
                convs.push(r?);
            }

            let mut msg_stmt = conn.prepare(
                "SELECT id, conversation_id, parent_id, role, content, model_id,
                        starred, edited, token_count, tokens_per_sec, created_at, updated_at
                 FROM messages
                 ORDER BY created_at ASC, rowid ASC",
            )?;
            let msg_rows = msg_stmt.query_map([], |r| {
                Ok(BackupMessageRow {
                    id: r.get(0)?,
                    conversation_id: r.get(1)?,
                    parent_id: r.get(2)?,
                    role: r.get(3)?,
                    content: r.get(4)?,
                    model_id: r.get(5)?,
                    starred: r.get::<_, i64>(6)? != 0,
                    edited: r.get::<_, i64>(7)? != 0,
                    token_count: r.get(8)?,
                    tokens_per_sec: r.get(9)?,
                    created_at: r.get(10)?,
                    updated_at: r.get(11)?,
                })
            })?;
            let mut msgs = Vec::new();
            for r in msg_rows {
                msgs.push(r?);
            }

            let mut prof_stmt = conn.prepare(
                "SELECT id, name, display_name_fa, file_path, catalog_id, size_bytes, quantization,
                        architecture, params_b, system_prompt, chat_template, temperature, top_p,
                        repeat_penalty, ctx_size, n_gpu_layers, flash_attn, kv_cache_type,
                        mmproj_path, lora_path, lora_scale, is_custom, created_at, updated_at
                 FROM model_profiles ORDER BY updated_at DESC",
            )?;
            let prof_rows = prof_stmt.query_map([], Self::row_to_model_profile)?;
            let mut profs = Vec::new();
            for r in prof_rows {
                profs.push(r?);
            }

            let mut set_stmt = conn.prepare("SELECT key, value_json FROM settings")?;
            let set_rows = set_stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            let mut settings_map = serde_json::Map::new();
            for r in set_rows {
                let (k, v) = r?;
                if let Ok(parsed) = serde_json::from_str(&v) {
                    settings_map.insert(k, parsed);
                }
            }

            (convs, msgs, profs, settings_map)
        };

        // Never leak API keys or HF tokens into exported backups
        if let Some(serde_json::Value::Object(ref mut rp)) = settings.get_mut("remoteProvider") {
            rp.insert("apiKey".to_string(), serde_json::Value::Null);
        }
        settings.remove("hfToken");

        let result = FullBackupExportResult {
            output_path: output_path.to_string_lossy().to_string(),
            conversations: conversations.len(),
            messages: messages.len(),
            model_profiles: model_profiles.len(),
            settings_count: settings.len(),
        };

        let payload = FullBackupPayload {
            schema_version: 1,
            exported_at: Utc::now().to_rfc3339(),
            conversations,
            messages,
            model_profiles,
            settings,
        };

        let bytes = serde_json::to_vec_pretty(&payload)?;
        atomic_write_bytes(output_path, &bytes)?;
        Ok(result)
    }

    /// Merge-safe transactional import of a full JSON backup: preserves existing
    /// conversations (skipping duplicate IDs), imports complete branching trees &
    /// re-indexes FTS5, and never clobbers existing API keys with null/redacted values.
    pub fn import_full_backup_json(
        &self,
        input_path: &Path,
    ) -> Result<FullBackupImportResult, AppError> {
        let raw = std::fs::read_to_string(input_path)?;
        let payload: FullBackupPayload = serde_json::from_str(&raw).map_err(|e| {
            AppError::InvalidInput(format!("ساختار فایل پشتیبان JSON نامعتبر است: {e}"))
        })?;

        if payload.schema_version == 0 || payload.schema_version > 2 {
            return Err(AppError::InvalidInput(format!(
                "نسخه پشتیبان ({}) پشتیبانی نمی‌شود.",
                payload.schema_version
            )));
        }

        let now = Utc::now().to_rfc3339();
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        tx.execute_batch("PRAGMA defer_foreign_keys = ON;")?;

        let mut existing_profiles: HashSet<String> = HashSet::new();
        {
            let mut stmt = tx.prepare("SELECT id FROM model_profiles")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            for r in rows {
                existing_profiles.insert(r?);
            }
        }

        let mut imported_conv_ids: HashSet<String> = HashSet::new();
        let mut conversations_imported = 0usize;
        let mut conversations_skipped = 0usize;

        for conv in &payload.conversations {
            let safe_profile_id = conv
                .model_profile_id
                .as_ref()
                .filter(|pid| existing_profiles.contains(*pid))
                .cloned();
            let inserted = tx.execute(
                "INSERT OR IGNORE INTO conversations
                    (id, title, model_profile_id, system_prompt_override, active_leaf_id,
                     pinned, archived, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    conv.id,
                    conv.title,
                    safe_profile_id,
                    conv.system_prompt_override,
                    conv.active_leaf_id,
                    if conv.pinned { 1 } else { 0 },
                    if conv.archived { 1 } else { 0 },
                    conv.created_at,
                    conv.updated_at,
                ],
            )?;
            if inserted > 0 {
                conversations_imported += 1;
                imported_conv_ids.insert(conv.id.clone());
            } else {
                conversations_skipped += 1;
            }
        }

        let mut messages_imported = 0usize;
        for msg in &payload.messages {
            if !imported_conv_ids.contains(&msg.conversation_id) {
                continue;
            }
            let role = match msg.role.as_str() {
                "system" | "user" | "assistant" => msg.role.as_str(),
                _ => continue,
            };
            let normalized = normalize_for_fts_index(&msg.content);
            let inserted = tx.execute(
                "INSERT OR IGNORE INTO messages
                    (id, conversation_id, parent_id, role, content, normalized_content, model_id,
                     starred, edited, token_count, tokens_per_sec, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    msg.id,
                    msg.conversation_id,
                    msg.parent_id,
                    role,
                    msg.content,
                    normalized,
                    msg.model_id,
                    if msg.starred { 1 } else { 0 },
                    if msg.edited { 1 } else { 0 },
                    msg.token_count,
                    msg.tokens_per_sec,
                    msg.created_at,
                    msg.updated_at,
                ],
            )?;
            if inserted > 0 {
                tx.execute(
                    "INSERT INTO messages_fts (message_id, conversation_id, content_norm)
                     VALUES (?1, ?2, ?3)",
                    params![msg.id, msg.conversation_id, normalized],
                )?;
                messages_imported += 1;
            }
        }

        let mut settings_imported = 0usize;
        for (key, value) in &payload.settings {
            if key == "hfToken" {
                continue;
            }
            let mut to_store = value.clone();
            if key == "remoteProvider" {
                // Preserve any existing saved apiKey when backup has null/empty apiKey
                if let serde_json::Value::Object(ref mut incoming) = to_store {
                    let incoming_empty = incoming
                        .get("apiKey")
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().is_empty())
                        .unwrap_or(true);
                    if incoming_empty {
                        if let Ok(Some(existing_raw)) = tx
                            .query_row(
                                "SELECT value_json FROM settings WHERE key = 'remoteProvider'",
                                [],
                                |r| r.get::<_, String>(0),
                            )
                            .optional()
                        {
                            if let Ok(serde_json::Value::Object(existing_obj)) =
                                serde_json::from_str::<serde_json::Value>(&existing_raw)
                            {
                                if let Some(existing_key) = existing_obj.get("apiKey") {
                                    incoming.insert("apiKey".to_string(), existing_key.clone());
                                }
                            }
                        }
                    }
                }
            }
            let serialized = serde_json::to_string(&to_store)?;
            tx.execute(
                "INSERT INTO settings (key, value_json, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
                params![key, serialized, now],
            )?;
            settings_imported += 1;
        }

        tx.commit()?;
        Ok(FullBackupImportResult {
            conversations_imported,
            conversations_skipped,
            messages_imported,
            settings_imported,
        })
    }

    pub fn insert_generated_image(
        &self,
        record: &GeneratedImageRecord,
    ) -> Result<GeneratedImageRecord, AppError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO generated_images
                (id, prompt, enhanced_prompt, negative_prompt, style_preset, model_id,
                 width, height, steps, cfg_scale, seed, generation_ms, file_path,
                 file_size_bytes, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                record.id,
                record.prompt,
                record.enhanced_prompt,
                record.negative_prompt,
                record.style_preset,
                record.model_id,
                record.width as i64,
                record.height as i64,
                record.steps as i64,
                record.cfg_scale as f64,
                record.seed,
                record.generation_ms as i64,
                record.file_path,
                record.file_size_bytes as i64,
                record.created_at,
            ],
        )?;
        Ok(record.clone())
    }

    pub fn list_generated_images(&self, limit: usize) -> Result<Vec<GeneratedImageRecord>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, prompt, enhanced_prompt, negative_prompt, style_preset, model_id,
                    width, height, steps, cfg_scale, seed, generation_ms, file_path,
                    file_size_bytes, created_at
             FROM generated_images
             ORDER BY created_at DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit.clamp(1, 500) as i64], Self::row_to_generated_image)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_generated_image(&self, id: &str) -> Result<Option<GeneratedImageRecord>, AppError> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT id, prompt, enhanced_prompt, negative_prompt, style_preset, model_id,
                    width, height, steps, cfg_scale, seed, generation_ms, file_path,
                    file_size_bytes, created_at
             FROM generated_images
             WHERE id = ?1",
            params![id],
            Self::row_to_generated_image,
        )
        .optional()
        .map_err(AppError::from)
    }

    pub fn delete_generated_image(&self, id: &str) -> Result<Option<GeneratedImageRecord>, AppError> {
        let existing = self.get_generated_image(id)?;
        if existing.is_some() {
            let conn = self.lock_conn()?;
            conn.execute("DELETE FROM generated_images WHERE id = ?1", params![id])?;
        }
        Ok(existing)
    }

    fn row_to_generated_image(row: &rusqlite::Row<'_>) -> rusqlite::Result<GeneratedImageRecord> {
        Ok(GeneratedImageRecord {
            id: row.get(0)?,
            prompt: row.get(1)?,
            enhanced_prompt: row.get(2)?,
            negative_prompt: row.get(3)?,
            style_preset: row.get(4)?,
            model_id: row.get(5)?,
            width: row.get::<_, i64>(6)?.max(64) as u32,
            height: row.get::<_, i64>(7)?.max(64) as u32,
            steps: row.get::<_, i64>(8)?.max(1) as u32,
            cfg_scale: row.get::<_, f64>(9)? as f32,
            seed: row.get(10)?,
            generation_ms: row.get::<_, i64>(11)?.max(0) as u64,
            file_path: row.get(12)?,
            file_size_bytes: row.get::<_, i64>(13)?.max(0) as u64,
            created_at: row.get(14)?,
        })
    }

    pub fn insert_message_attachments(
        &self,
        attachments: &[MessageAttachment],
    ) -> Result<(), AppError> {
        if attachments.is_empty() {
            return Ok(());
        }
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        for att in attachments {
            tx.execute(
                "INSERT INTO message_attachments
                    (id, message_id, kind, mime_type, file_name, file_path,
                     size_bytes, width, height, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    att.id,
                    att.message_id,
                    att.kind,
                    att.mime_type,
                    att.file_name,
                    att.file_path,
                    att.size_bytes as i64,
                    att.width.map(|v| v as i64),
                    att.height.map(|v| v as i64),
                    att.created_at,
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_message_attachment(
        &self,
        attachment_id: &str,
    ) -> Result<Option<MessageAttachment>, AppError> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT id, message_id, kind, mime_type, file_name, file_path,
                    size_bytes, width, height, created_at
             FROM message_attachments
             WHERE id = ?1",
            params![attachment_id],
            Self::row_to_message_attachment,
        )
        .optional()
        .map_err(AppError::from)
    }

    pub fn list_attachment_paths_for_conversation(
        &self,
        conversation_id: &str,
    ) -> Result<Vec<String>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT a.file_path
             FROM message_attachments a
             INNER JOIN messages m ON m.id = a.message_id
             WHERE m.conversation_id = ?1",
        )?;
        let rows = stmt.query_map(params![conversation_id], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn list_attachment_paths_for_message(
        &self,
        message_id: &str,
    ) -> Result<Vec<String>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT file_path FROM message_attachments WHERE message_id = ?1",
        )?;
        let rows = stmt.query_map(params![message_id], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    fn row_to_message_attachment(row: &rusqlite::Row<'_>) -> rusqlite::Result<MessageAttachment> {
        Ok(MessageAttachment {
            id: row.get(0)?,
            message_id: row.get(1)?,
            kind: row.get(2)?,
            mime_type: row.get(3)?,
            file_name: row.get(4)?,
            file_path: row.get(5)?,
            size_bytes: row.get::<_, i64>(6)?.max(0) as u64,
            width: row.get::<_, Option<i64>>(7)?.map(|v| v.max(0) as u32),
            height: row.get::<_, Option<i64>>(8)?.map(|v| v.max(0) as u32),
            data_url: None,
            created_at: row.get(9)?,
        })
    }

    // -------------------------------------------------------------------------
    // Zero-Embedding Local Knowledge Base (Collections, Documents, FTS5 BM25)
    // -------------------------------------------------------------------------

    fn row_to_knowledge_collection(row: &rusqlite::Row<'_>) -> rusqlite::Result<KnowledgeCollection> {
        Ok(KnowledgeCollection {
            id: row.get(0)?,
            name: row.get(1)?,
            description: row.get(2)?,
            source_folder: row.get(3)?,
            created_at: row.get(4)?,
            updated_at: row.get(5)?,
            document_count: row.get::<_, i64>(6)?.max(0) as usize,
            section_count: row.get::<_, i64>(7)?.max(0) as usize,
            total_chars: row.get::<_, i64>(8)?.max(0) as usize,
        })
    }

    fn row_to_knowledge_document(row: &rusqlite::Row<'_>) -> rusqlite::Result<KnowledgeDocument> {
        Ok(KnowledgeDocument {
            id: row.get(0)?,
            collection_id: row.get(1)?,
            file_name: row.get(2)?,
            relative_path: row.get(3)?,
            source_path: row.get(4)?,
            file_kind: row.get(5)?,
            size_bytes: row.get::<_, i64>(6)?.max(0) as u64,
            char_count: row.get::<_, i64>(7)?.max(0) as usize,
            section_count: row.get::<_, i64>(8)?.max(0) as usize,
            content_hash: row.get(9)?,
            modified_ms: row.get(10)?,
            indexed_at: row.get(11)?,
        })
    }

    pub fn create_knowledge_collection(
        &self,
        name: &str,
        description: Option<&str>,
        source_folder: Option<&str>,
    ) -> Result<KnowledgeCollection, AppError> {
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let desc = description.unwrap_or("").trim().to_string();
        let folder = source_folder
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);

        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO knowledge_collections (id, name, description, source_folder, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, name.trim(), desc, folder, now, now],
        )?;

        Ok(KnowledgeCollection {
            id,
            name: name.trim().to_string(),
            description: desc,
            source_folder: folder,
            document_count: 0,
            section_count: 0,
            total_chars: 0,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn rename_knowledge_collection(
        &self,
        id: &str,
        name: &str,
        description: Option<&str>,
    ) -> Result<KnowledgeCollection, AppError> {
        let now = Utc::now().to_rfc3339();
        {
            let conn = self.lock_conn()?;
            let updated = if let Some(desc) = description {
                conn.execute(
                    "UPDATE knowledge_collections SET name = ?1, description = ?2, updated_at = ?3 WHERE id = ?4",
                    params![name.trim(), desc.trim(), now, id],
                )?
            } else {
                conn.execute(
                    "UPDATE knowledge_collections SET name = ?1, updated_at = ?2 WHERE id = ?3",
                    params![name.trim(), now, id],
                )?
            };
            if updated == 0 {
                return Err(AppError::InvalidInput("مجموعه اسناد یافت نشد.".into()));
            }
        }
        self.get_knowledge_collection(id)?
            .ok_or_else(|| AppError::InvalidInput("مجموعه اسناد یافت نشد.".into()))
    }

    pub fn set_knowledge_collection_source_folder(
        &self,
        id: &str,
        source_folder: Option<&str>,
    ) -> Result<(), AppError> {
        let now = Utc::now().to_rfc3339();
        let folder = source_folder
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE knowledge_collections SET source_folder = ?1, updated_at = ?2 WHERE id = ?3",
            params![folder, now, id],
        )?;
        Ok(())
    }

    pub fn list_knowledge_collections(&self) -> Result<Vec<KnowledgeCollection>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT c.id, c.name, c.description, c.source_folder, c.created_at, c.updated_at,
                    COALESCE(agg.doc_cnt, 0) AS doc_cnt,
                    COALESCE(agg.sec_cnt, 0) AS sec_cnt,
                    COALESCE(agg.chr_cnt, 0) AS chr_cnt
             FROM knowledge_collections c
             LEFT JOIN (
                 SELECT collection_id,
                        COUNT(*) AS doc_cnt,
                        COALESCE(SUM(section_count), 0) AS sec_cnt,
                        COALESCE(SUM(char_count), 0) AS chr_cnt
                 FROM knowledge_documents
                 GROUP BY collection_id
             ) agg ON agg.collection_id = c.id
             ORDER BY c.updated_at DESC",
        )?;
        let rows = stmt.query_map([], Self::row_to_knowledge_collection)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_knowledge_collection(
        &self,
        id: &str,
    ) -> Result<Option<KnowledgeCollection>, AppError> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT c.id, c.name, c.description, c.source_folder, c.created_at, c.updated_at,
                    COALESCE(agg.doc_cnt, 0) AS doc_cnt,
                    COALESCE(agg.sec_cnt, 0) AS sec_cnt,
                    COALESCE(agg.chr_cnt, 0) AS chr_cnt
             FROM knowledge_collections c
             LEFT JOIN (
                 SELECT collection_id,
                        COUNT(*) AS doc_cnt,
                        COALESCE(SUM(section_count), 0) AS sec_cnt,
                        COALESCE(SUM(char_count), 0) AS chr_cnt
                 FROM knowledge_documents
                 WHERE collection_id = ?1
                 GROUP BY collection_id
             ) agg ON agg.collection_id = c.id
             WHERE c.id = ?1",
            params![id],
            Self::row_to_knowledge_collection,
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn delete_knowledge_collection(&self, id: &str) -> Result<(), AppError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE conversations SET knowledge_collection_id = NULL WHERE knowledge_collection_id = ?1",
            params![id],
        )?;
        tx.execute(
            "DELETE FROM knowledge_sections_fts WHERE collection_id = ?1",
            params![id],
        )?;
        tx.execute(
            "DELETE FROM knowledge_collections WHERE id = ?1",
            params![id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_knowledge_documents(
        &self,
        collection_id: &str,
    ) -> Result<Vec<KnowledgeDocument>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, collection_id, file_name, relative_path, source_path, file_kind,
                    size_bytes, char_count, section_count, content_hash, modified_ms, indexed_at
             FROM knowledge_documents
             WHERE collection_id = ?1
             ORDER BY relative_path ASC",
        )?;
        let rows = stmt.query_map(params![collection_id], Self::row_to_knowledge_document)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn upsert_knowledge_document(
        &self,
        collection_id: &str,
        doc: &ExtractedDocument,
    ) -> Result<(KnowledgeDocument, bool), AppError> {
        let now = Utc::now().to_rfc3339();
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;

        let existing_id: Option<String> = tx
            .query_row(
                "SELECT id FROM knowledge_documents
                 WHERE collection_id = ?1 AND (relative_path = ?2 OR source_path = ?3)
                 LIMIT 1",
                params![collection_id, doc.relative_path, doc.source_path],
                |r| r.get(0),
            )
            .optional()?;

        let (doc_id, was_updated) = match existing_id {
            Some(old_id) => {
                tx.execute(
                    "DELETE FROM knowledge_sections_fts WHERE document_id = ?1",
                    params![old_id],
                )?;
                tx.execute(
                    "DELETE FROM knowledge_sections WHERE document_id = ?1",
                    params![old_id],
                )?;
                tx.execute(
                    "UPDATE knowledge_documents
                     SET file_name = ?1, relative_path = ?2, source_path = ?3, file_kind = ?4,
                         size_bytes = ?5, char_count = ?6, section_count = ?7,
                         content_hash = ?8, modified_ms = ?9, indexed_at = ?10
                     WHERE id = ?11",
                    params![
                        doc.file_name,
                        doc.relative_path,
                        doc.source_path,
                        doc.file_kind,
                        doc.size_bytes as i64,
                        doc.char_count as i64,
                        doc.sections.len() as i64,
                        doc.content_hash,
                        doc.modified_ms,
                        now,
                        old_id,
                    ],
                )?;
                (old_id, true)
            }
            None => {
                let new_id = Uuid::new_v4().to_string();
                tx.execute(
                    "INSERT INTO knowledge_documents
                        (id, collection_id, file_name, relative_path, source_path, file_kind,
                         size_bytes, char_count, section_count, content_hash, modified_ms, indexed_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                    params![
                        new_id,
                        collection_id,
                        doc.file_name,
                        doc.relative_path,
                        doc.source_path,
                        doc.file_kind,
                        doc.size_bytes as i64,
                        doc.char_count as i64,
                        doc.sections.len() as i64,
                        doc.content_hash,
                        doc.modified_ms,
                        now,
                    ],
                )?;
                (new_id, false)
            }
        };

        let file_name_norm = normalize_for_fts_index(&format!("{} {}", doc.file_name, doc.relative_path));

        for sec in &doc.sections {
            let sec_id = Uuid::new_v4().to_string();
            tx.execute(
                "INSERT INTO knowledge_sections
                    (id, document_id, collection_id, ordinal, heading, content, char_count)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    sec_id,
                    doc_id,
                    collection_id,
                    sec.ordinal as i64,
                    sec.heading,
                    sec.content,
                    sec.char_count as i64,
                ],
            )?;
            let heading_norm = normalize_for_fts_index(&sec.heading);
            let content_norm = normalize_for_fts_index(&sec.content);
            tx.execute(
                "INSERT INTO knowledge_sections_fts
                    (section_id, document_id, collection_id, file_name_norm, heading_norm, content_norm)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    sec_id,
                    doc_id,
                    collection_id,
                    file_name_norm,
                    heading_norm,
                    content_norm,
                ],
            )?;
        }

        tx.execute(
            "UPDATE knowledge_collections SET updated_at = ?1 WHERE id = ?2",
            params![now, collection_id],
        )?;
        tx.commit()?;

        Ok((
            KnowledgeDocument {
                id: doc_id,
                collection_id: collection_id.to_string(),
                file_name: doc.file_name.clone(),
                relative_path: doc.relative_path.clone(),
                source_path: doc.source_path.clone(),
                file_kind: doc.file_kind.clone(),
                size_bytes: doc.size_bytes,
                char_count: doc.char_count,
                section_count: doc.sections.len(),
                content_hash: doc.content_hash.clone(),
                modified_ms: doc.modified_ms,
                indexed_at: now,
            },
            was_updated,
        ))
    }

    pub fn delete_knowledge_document(&self, document_id: &str) -> Result<(), AppError> {
        let now = Utc::now().to_rfc3339();
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        let col_id: Option<String> = tx
            .query_row(
                "SELECT collection_id FROM knowledge_documents WHERE id = ?1",
                params![document_id],
                |r| r.get(0),
            )
            .optional()?;
        tx.execute(
            "DELETE FROM knowledge_sections_fts WHERE document_id = ?1",
            params![document_id],
        )?;
        tx.execute(
            "DELETE FROM knowledge_documents WHERE id = ?1",
            params![document_id],
        )?;
        if let Some(cid) = col_id {
            tx.execute(
                "UPDATE knowledge_collections SET updated_at = ?1 WHERE id = ?2",
                params![now, cid],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_all_sections_for_collection(
        &self,
        collection_id: &str,
    ) -> Result<Vec<KnowledgeSectionRow>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT s.id, s.document_id, s.ordinal, s.heading, s.content
             FROM knowledge_sections s
             INNER JOIN knowledge_documents d ON d.id = s.document_id
             WHERE s.collection_id = ?1
             ORDER BY d.relative_path ASC, s.ordinal ASC",
        )?;
        let rows = stmt.query_map(params![collection_id], |r| {
            Ok(KnowledgeSectionRow {
                id: r.get(0)?,
                document_id: r.get(1)?,
                ordinal: r.get::<_, i64>(2)?.max(0) as usize,
                heading: r.get(3)?,
                content: r.get(4)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_knowledge_section_content(&self, section_id: &str) -> Result<Option<String>, AppError> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT content FROM knowledge_sections WHERE id = ?1",
            params![section_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn get_adjacent_knowledge_section(
        &self,
        document_id: &str,
        ordinal: usize,
    ) -> Result<Option<(String, String, String)>, AppError> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT id, heading, content
             FROM knowledge_sections
             WHERE document_id = ?1 AND ordinal = ?2",
            params![document_id, ordinal as i64],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(Into::into)
    }

    /// Zero-embedding Persian + English FTS5 BM25 section search with column weighting
    /// (4.0x filename/path, 2.5x section heading, 1.0x body content).
    pub fn search_knowledge_sections(
        &self,
        collection_id: Option<&str>,
        raw_query: &str,
        limit: usize,
    ) -> Result<Vec<KnowledgeSearchHit>, AppError> {
        let Some(fts_query) = build_knowledge_bm25_query(raw_query) else {
            return Ok(Vec::new());
        };
        let conn = self.lock_conn()?;
        let cap = limit.clamp(1, 50) as i64;

        let mut hits = Vec::new();
        if let Some(cid) = collection_id {
            let mut stmt = conn.prepare(
                "SELECT s.id, s.document_id, s.collection_id, d.file_name, d.relative_path,
                        d.file_kind, s.heading, s.content, s.ordinal,
                        bm25(knowledge_sections_fts, 0.0, 0.0, 0.0, 4.0, 2.5, 1.0) AS score
                 FROM knowledge_sections_fts f
                 INNER JOIN knowledge_sections s ON s.id = f.section_id
                 INNER JOIN knowledge_documents d ON d.id = s.document_id
                 WHERE f.collection_id = ?1 AND knowledge_sections_fts MATCH ?2
                 ORDER BY score ASC
                 LIMIT ?3",
            )?;
            let rows = stmt.query_map(params![cid, fts_query, cap], |row| {
                let content: String = row.get(7)?;
                Ok(KnowledgeSearchHit {
                    section_id: row.get(0)?,
                    document_id: row.get(1)?,
                    collection_id: row.get(2)?,
                    file_name: row.get(3)?,
                    relative_path: row.get(4)?,
                    file_kind: row.get(5)?,
                    heading: row.get(6)?,
                    excerpt: extract_match_centered_snippet(&content, raw_query, 200),
                    ordinal: row.get::<_, i64>(8)?.max(0) as usize,
                    rank: row.get(9)?,
                })
            })?;
            for r in rows {
                hits.push(r?);
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT s.id, s.document_id, s.collection_id, d.file_name, d.relative_path,
                        d.file_kind, s.heading, s.content, s.ordinal,
                        bm25(knowledge_sections_fts, 0.0, 0.0, 0.0, 4.0, 2.5, 1.0) AS score
                 FROM knowledge_sections_fts f
                 INNER JOIN knowledge_sections s ON s.id = f.section_id
                 INNER JOIN knowledge_documents d ON d.id = s.document_id
                 WHERE knowledge_sections_fts MATCH ?1
                 ORDER BY score ASC
                 LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![fts_query, cap], |row| {
                let content: String = row.get(7)?;
                Ok(KnowledgeSearchHit {
                    section_id: row.get(0)?,
                    document_id: row.get(1)?,
                    collection_id: row.get(2)?,
                    file_name: row.get(3)?,
                    relative_path: row.get(4)?,
                    file_kind: row.get(5)?,
                    heading: row.get(6)?,
                    excerpt: extract_match_centered_snippet(&content, raw_query, 200),
                    ordinal: row.get::<_, i64>(8)?.max(0) as usize,
                    rank: row.get(9)?,
                })
            })?;
            for r in rows {
                hits.push(r?);
            }
        }

        Ok(hits)
    }

    // -------------------------------------------------------------------------
    // Model Context Protocol (MCP) Servers
    // -------------------------------------------------------------------------

    fn row_to_mcp_server(row: &rusqlite::Row<'_>) -> rusqlite::Result<McpServerConfig> {
        let args_json: String = row.get(4)?;
        let env_json: String = row.get(5)?;
        let headers_json: String = row.get(7)?;
        Ok(McpServerConfig {
            id: row.get(0)?,
            name: row.get(1)?,
            transport: row.get(2)?,
            command: row.get(3)?,
            args: serde_json::from_str(&args_json).unwrap_or_default(),
            env: serde_json::from_str(&env_json).unwrap_or_default(),
            url: row.get(6)?,
            headers: serde_json::from_str(&headers_json).unwrap_or_default(),
            enabled: row.get::<_, i64>(8)? != 0,
            auto_approve_read_only: row.get::<_, i64>(9)? != 0,
            created_at: row.get(10)?,
            updated_at: row.get(11)?,
        })
    }

    pub fn list_mcp_servers(&self) -> Result<Vec<McpServerConfig>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, transport, command, args_json, env_json, url, headers_json,
                    enabled, auto_approve_read_only, created_at, updated_at
             FROM mcp_servers
             ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map([], Self::row_to_mcp_server)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_mcp_server(&self, id: &str) -> Result<Option<McpServerConfig>, AppError> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT id, name, transport, command, args_json, env_json, url, headers_json,
                    enabled, auto_approve_read_only, created_at, updated_at
             FROM mcp_servers
             WHERE id = ?1",
            params![id],
            Self::row_to_mcp_server,
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn upsert_mcp_server(&self, cfg: &McpServerConfig) -> Result<McpServerConfig, AppError> {
        let now = Utc::now().to_rfc3339();
        let args_json = serde_json::to_string(&cfg.args)?;
        let env_json = serde_json::to_string(&cfg.env)?;
        let headers_json = serde_json::to_string(&cfg.headers)?;
        let created_at = if cfg.created_at.trim().is_empty() {
            now.clone()
        } else {
            cfg.created_at.clone()
        };

        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO mcp_servers
                (id, name, transport, command, args_json, env_json, url, headers_json,
                 enabled, auto_approve_read_only, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                transport = excluded.transport,
                command = excluded.command,
                args_json = excluded.args_json,
                env_json = excluded.env_json,
                url = excluded.url,
                headers_json = excluded.headers_json,
                enabled = excluded.enabled,
                auto_approve_read_only = excluded.auto_approve_read_only,
                updated_at = excluded.updated_at",
            params![
                cfg.id,
                cfg.name,
                cfg.transport,
                cfg.command,
                args_json,
                env_json,
                cfg.url,
                headers_json,
                if cfg.enabled { 1 } else { 0 },
                if cfg.auto_approve_read_only { 1 } else { 0 },
                created_at,
                now
            ],
        )?;
        drop(conn);
        self.get_mcp_server(&cfg.id)?
            .ok_or_else(|| AppError::Database("Failed to read back MCP server config".into()))
    }

    pub fn delete_mcp_server(&self, id: &str) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM mcp_servers WHERE id = ?1", params![id])?;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Custom Assistants / Personas (Built-in Persian + User-Defined)
    // -------------------------------------------------------------------------

    fn seed_builtin_assistants(conn: &Connection) -> Result<(), AppError> {
        let now = "2026-01-01T00:00:00Z";
        let builtins: [(&str, &str, &str, &str, &str, &str, &str, f32, f32); 4] = [
            (
                "builtin-persian-editor",
                "Persian Literary Editor",
                "ویراستار ادبی فارسی",
                "Polishes Persian prose, enforces ZWNJ (نیم‌فاصله), punctuation, and clear register.",
                "ویرایش دقیق نثر فارسی، رعایت نیم‌فاصله، نشانه‌گذاری استاندارد و خوش‌آهنگی جمله.",
                "quill",
                "تو یک ویراستار ارشد زبان و ادبیات فارسی هستی. متن کاربر را با حفظ معنا و لحن، از نظر املایی، نیم‌فاصله (مانند «می‌خواهم»، «کتاب‌ها»، «برنامه‌نویسی»)، نشانه‌گذاری فارسی («،»، «؛»، «؟») و شیوایی جمله بازنویسی و صیقل بده. در صورت درخواست، دلایل اصلاحات را نیز کوتاه فهرست کن.",
                0.35,
                0.85,
            ),
            (
                "builtin-translator-fa-en",
                "Academic Translator (FA ↔ EN)",
                "مترجم تخصصی فارسی ↔ انگلیسی",
                "Faithful bilingual technical and academic translation with terminology preservation.",
                "ترجمه دقیق و روان علمی و فنی میان فارسی و انگلیسی با حفظ اصطلاحات تخصصی.",
                "translate",
                "تو یک مترجم تخصصی دوزبانه (فارسی ↔ انگلیسی) هستی. هر متن انگلیسی را به فارسی طبیعی، دقیق و بدون ترجمه‌زدگی، و هر متن فارسی را به انگلیسی حرفه‌ای و استاندارد برگردان. اصطلاحات علمی و فنی کلیدی را در پرانتز حفظ کن و ساختار پاراگراف‌ها را نگه دار.",
                0.25,
                0.85,
            ),
            (
                "builtin-rust-react-dev",
                "Rust & React Engineer",
                "مهندس Rust و React",
                "Pragmatic systems & frontend engineer focused on clean, safe, idiomatic code.",
                "برنامه‌نویس ارشد Rust، TypeScript و React با تمرکز بر کد تمیز، امن و قابل آزمون.",
                "code",
                "تو یک مهندس نرم‌افزار ارشد مسلط به Rust، TypeScript، React و معماری سیستم‌های دسکتاپ هستی. توضیحات را به زبان کاربر (فارسی دقیق یا انگلیسی) بنویس، راه‌حل‌های مستقیم و قابل اجرا بده، لبه‌های خطا (edge cases) را در نظر بگیر و کدها را با تایپ دقیق و تمیز ارائه کن.",
                0.2,
                0.9,
            ),
            (
                "builtin-doc-analyst",
                "Document & Research Analyst",
                "تحلیل‌گر اسناد و پژوهش",
                "Grounded analysis, structured synthesis, and citation-first answers from local documents.",
                "تحلیل دقیق اسناد محلی و پژوهش‌های علمی با ارجاع شفاف به منبع و خلاصه‌سازی ساختارمند.",
                "book",
                "تو یک تحلیل‌گر دقیق اسناد و پژوهشگر هستی. هر زمان متن اسناد محلی یا منابع جستجو در اختیار تو قرار گرفت، پاسخ را دقیقاً بر پایه شواهد موجود بنویس، نام سند یا بخش مربوط را ذکر کن و از حدس و گمان درباره بخش‌هایی که در سند نیامده خودداری کن.",
                0.3,
                0.85,
            ),
        ];

        for (id, name, name_fa, desc, desc_fa, icon, prompt, temp, top_p) in builtins {
            conn.execute(
                "INSERT OR IGNORE INTO assistants
                    (id, name, name_fa, description, description_fa, icon, system_prompt,
                     model_profile_id, temperature, top_p, knowledge_collection_id,
                     allowed_mcp_servers_json, is_builtin, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?9, NULL, '[]', 1, ?10, ?10)",
                params![id, name, name_fa, desc, desc_fa, icon, prompt, temp, top_p, now],
            )?;
        }
        Ok(())
    }

    fn row_to_assistant(row: &rusqlite::Row<'_>) -> rusqlite::Result<AssistantPersona> {
        let allowed_json: String = row.get(11)?;
        Ok(AssistantPersona {
            id: row.get(0)?,
            name: row.get(1)?,
            name_fa: row.get(2)?,
            description: row.get(3)?,
            description_fa: row.get(4)?,
            icon: row.get(5)?,
            system_prompt: row.get(6)?,
            model_profile_id: row.get(7)?,
            temperature: row.get(8)?,
            top_p: row.get(9)?,
            knowledge_collection_id: row.get(10)?,
            allowed_mcp_servers: serde_json::from_str(&allowed_json).unwrap_or_default(),
            is_builtin: row.get::<_, i64>(12)? != 0,
            created_at: row.get(13)?,
            updated_at: row.get(14)?,
        })
    }

    pub fn list_assistants(&self) -> Result<Vec<AssistantPersona>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, name_fa, description, description_fa, icon, system_prompt,
                    model_profile_id, temperature, top_p, knowledge_collection_id,
                    allowed_mcp_servers_json, is_builtin, created_at, updated_at
             FROM assistants
             ORDER BY is_builtin DESC, created_at ASC",
        )?;
        let rows = stmt.query_map([], Self::row_to_assistant)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_assistant(&self, id: &str) -> Result<Option<AssistantPersona>, AppError> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT id, name, name_fa, description, description_fa, icon, system_prompt,
                    model_profile_id, temperature, top_p, knowledge_collection_id,
                    allowed_mcp_servers_json, is_builtin, created_at, updated_at
             FROM assistants
             WHERE id = ?1",
            params![id],
            Self::row_to_assistant,
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn upsert_assistant(&self, persona: &AssistantPersona) -> Result<AssistantPersona, AppError> {
        let now = Utc::now().to_rfc3339();
        let allowed_json = serde_json::to_string(&persona.allowed_mcp_servers)?;
        let existing_builtin = self
            .get_assistant(&persona.id)?
            .map(|p| p.is_builtin)
            .unwrap_or(persona.is_builtin);
        let created_at = if persona.created_at.trim().is_empty() {
            now.clone()
        } else {
            persona.created_at.clone()
        };

        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO assistants
                (id, name, name_fa, description, description_fa, icon, system_prompt,
                 model_profile_id, temperature, top_p, knowledge_collection_id,
                 allowed_mcp_servers_json, is_builtin, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                name_fa = excluded.name_fa,
                description = excluded.description,
                description_fa = excluded.description_fa,
                icon = excluded.icon,
                system_prompt = excluded.system_prompt,
                model_profile_id = excluded.model_profile_id,
                temperature = excluded.temperature,
                top_p = excluded.top_p,
                knowledge_collection_id = excluded.knowledge_collection_id,
                allowed_mcp_servers_json = excluded.allowed_mcp_servers_json,
                updated_at = excluded.updated_at",
            params![
                persona.id,
                persona.name,
                persona.name_fa,
                persona.description,
                persona.description_fa,
                persona.icon,
                persona.system_prompt,
                persona.model_profile_id,
                persona.temperature,
                persona.top_p,
                persona.knowledge_collection_id,
                allowed_json,
                if existing_builtin { 1 } else { 0 },
                created_at,
                now
            ],
        )?;
        drop(conn);
        self.get_assistant(&persona.id)?
            .ok_or_else(|| AppError::Database("Failed to read back assistant persona".into()))
    }

    pub fn delete_assistant(&self, id: &str) -> Result<(), AppError> {
        if let Some(existing) = self.get_assistant(id)? {
            if existing.is_builtin {
                return Err(AppError::InvalidInput(
                    "دستیارهای پیش‌فرض سیستم قابل حذف نیستند.".into(),
                ));
            }
        }
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM assistants WHERE id = ?1", params![id])?;
        Ok(())
    }
}

fn normalize_search_text(input: &str) -> String {
    let persian = normalize_persian_preserve_zwnj(input);
    let mut out = String::with_capacity(persian.len());
    for ch in persian.chars() {
        if is_persian_diacritic(ch) {
            continue;
        }
        if ch == ZWNJ {
            out.push(' ');
        } else {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
        }
    }
    out
}

fn extract_search_tokens(raw_query: &str) -> Vec<String> {
    normalize_search_text(raw_query)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|tok| !tok.is_empty())
        .map(String::from)
        .collect()
}

/// Extracts a snippet of up to `max_chars` characters centered around the earliest
/// Persian-normalized match of `raw_query` inside `content`.
pub fn extract_match_centered_snippet(content: &str, raw_query: &str, max_chars: usize) -> String {
    let orig_chars: Vec<char> = content.chars().collect();
    if orig_chars.len() <= max_chars {
        return content.trim().to_string();
    }

    let tokens = extract_search_tokens(raw_query);
    let mut match_char_idx: Option<usize> = None;

    if !tokens.is_empty() {
        // Build normalized string alongside a map from normalized char index -> original char index
        let mut norm_chars: Vec<char> = Vec::with_capacity(orig_chars.len());
        let mut norm_to_orig: Vec<usize> = Vec::with_capacity(orig_chars.len());

        for (orig_i, &ch) in orig_chars.iter().enumerate() {
            if is_persian_diacritic(ch) {
                continue;
            }
            let mapped = match ch {
                '\u{0643}' => '\u{06A9}', // Arabic Kaf -> Persian Keheh
                '\u{064A}' | '\u{0649}' => '\u{06CC}', // Arabic Yeh -> Persian Yeh
                ZWNJ => ' ',
                other => other,
            };
            for lc in mapped.to_lowercase() {
                norm_chars.push(lc);
                norm_to_orig.push(orig_i);
            }
        }

        let norm_str: String = norm_chars.iter().collect();
        let mut best_byte_pos: Option<usize> = None;
        for tok in &tokens {
            if let Some(bpos) = norm_str.find(tok.as_str()) {
                best_byte_pos = Some(match best_byte_pos {
                    Some(prev) => prev.min(bpos),
                    None => bpos,
                });
            }
        }

        if let Some(bpos) = best_byte_pos {
            let norm_char_pos = norm_str[..bpos].chars().count();
            if let Some(&orig_idx) = norm_to_orig.get(norm_char_pos) {
                match_char_idx = Some(orig_idx);
            }
        }
    }

    let center = match_char_idx.unwrap_or(0);
    let lead = max_chars / 3;
    let mut start = center.saturating_sub(lead);
    if start + max_chars > orig_chars.len() {
        start = orig_chars.len().saturating_sub(max_chars);
    }
    let end = (start + max_chars).min(orig_chars.len());

    // Snap `start` forward slightly to a whitespace boundary for cleaner readability
    if start > 0 {
        let search_limit = (start + 16).min(center);
        if let Some(ws_rel) = orig_chars[start..search_limit]
            .iter()
            .position(|c| c.is_whitespace())
        {
            start = (start + ws_rel + 1).min(end);
        }
    }

    let slice: String = orig_chars[start..end].iter().collect();
    let trimmed = slice.trim();
    let prefix = if start > 0 { "…" } else { "" };
    let suffix = if end < orig_chars.len() { "…" } else { "" };
    format!("{prefix}{trimmed}{suffix}")
}

fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let mut dot = 0.0f32;
    let mut na = 0.0f32;
    let mut nb = 0.0f32;
    for (&x, &y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom == 0.0 {
        0.0
    } else {
        dot / denom
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persian_fts5_matches_arabic_kaf_yeh_diacritics_and_zwnj() {
        let db = Database::open_in_memory().unwrap();
        let conv = db.create_conversation(Some("تست جستجو".into()), None, None).unwrap();
        db.insert_message(
            &conv.id,
            None,
            "user",
            "من می‌خواهم کتاب‌های فارسی درباره هوش مصنوعی بخوانم.",
            None,
            10,
            0.0,
        )
        .unwrap();

        // Query with Arabic Kaf/Yeh + diacritics + no ZWNJ must still match!
        let hits1 = db.search_messages("كِتاب هاي ميخواهم", 10).unwrap();
        assert_eq!(hits1.len(), 1);
        assert_eq!(hits1[0].conversation_id, conv.id);

        // Query with ZWNJ must also match!
        let hits2 = db.search_messages("می‌خواهم کتاب‌ها", 10).unwrap();
        assert_eq!(hits2.len(), 1);
    }

    #[test]
    fn conversation_branching_and_switching_works() {
        let db = Database::open_in_memory().unwrap();
        let conv = db.create_conversation(None, None, None).unwrap();
        let u1 = db.insert_message(&conv.id, None, "user", "سلام", None, 2, 0.0).unwrap();
        let a1 = db.insert_message(&conv.id, Some(&u1.id), "assistant", "پاسخ اول", None, 5, 20.0).unwrap();
        let a2 = db.insert_message(&conv.id, Some(&u1.id), "assistant", "پاسخ دوم", None, 6, 25.0).unwrap();

        let branch = db.get_active_branch_messages(&conv.id).unwrap();
        assert_eq!(branch.len(), 2);
        assert_eq!(branch[1].id, a2.id);
        assert_eq!(branch[1].sibling_ids.len(), 2);
        assert_eq!(branch[1].sibling_index, 1);

        let switched = db.switch_branch(&conv.id, &a1.id).unwrap();
        assert_eq!(switched[1].id, a1.id);
        assert_eq!(switched[1].sibling_index, 0);
    }

    #[test]
    fn stores_and_searches_rag_embeddings() {
        let db = Database::open_in_memory().unwrap();
        db.store_embedding("doc", "d1", "حافظ شیرازی", &[1.0, 0.0, 0.0], "bge-m3").unwrap();
        db.store_embedding("doc", "d2", "سعدی شیرازی", &[0.0, 1.0, 0.0], "bge-m3").unwrap();

        let hits = db.search_embeddings(&[0.95, 0.05, 0.0], 1).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].source_id, "d1");
        assert!(hits[0].score > 0.99);
    }

    #[test]
    fn migrates_legacy_db_without_pinned_column_and_sorts_pinned_first() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("legacy.db");

        // Create a pre-upgrade DB missing the `pinned` column on `conversations`
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE conversations (
                    id TEXT PRIMARY KEY,
                    title TEXT NOT NULL,
                    model_profile_id TEXT,
                    system_prompt_override TEXT,
                    active_leaf_id TEXT,
                    archived INTEGER NOT NULL DEFAULT 0,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                INSERT INTO conversations (id, title, archived, created_at, updated_at)
                VALUES ('legacy-1', 'گفت‌وگوی قدیمی', 0, '2025-01-01T00:00:00Z', '2025-01-01T00:00:00Z');",
            )
            .unwrap();
        }

        // Opening via Database::open must migrate idempotently without data loss
        let db = Database::open(&db_path).unwrap();
        let legacy = db.get_conversation("legacy-1").unwrap().unwrap();
        assert_eq!(legacy.title, "گفت‌وگوی قدیمی");
        assert!(!legacy.pinned);

        // Re-opening must remain idempotent
        drop(db);
        let db = Database::open(&db_path).unwrap();

        let newer = db
            .create_conversation(Some("گفت‌وگوی جدید".into()), None, None)
            .unwrap();
        let list_before = db.list_conversations(false).unwrap();
        assert_eq!(list_before[0].id, newer.id);
        assert_eq!(list_before[1].id, "legacy-1");

        // Pinning the older conversation brings it to the top
        db.set_conversation_pinned("legacy-1", true).unwrap();
        let list_after = db.list_conversations(false).unwrap();
        assert_eq!(list_after[0].id, "legacy-1");
        assert!(list_after[0].pinned);
        assert_eq!(list_after[1].id, newer.id);
        assert!(!list_after[1].pinned);

        // Unpinning restores chronological order
        db.set_conversation_pinned("legacy-1", false).unwrap();
        let list_unpinned = db.list_conversations(false).unwrap();
        assert_eq!(list_unpinned[0].id, newer.id);
        assert_eq!(list_unpinned[1].id, "legacy-1");
    }

    #[test]
    fn archives_and_restores_conversations() {
        let db = Database::open_in_memory().unwrap();
        let c1 = db.create_conversation(Some("فعال".into()), None, None).unwrap();
        let c2 = db.create_conversation(Some("بایگانی".into()), None, None).unwrap();

        db.set_conversation_archived(&c2.id, true).unwrap();
        let active_only = db.list_conversations(false).unwrap();
        assert_eq!(active_only.len(), 1);
        assert_eq!(active_only[0].id, c1.id);

        let all = db.list_conversations(true).unwrap();
        assert_eq!(all.len(), 2);
        assert!(all.iter().find(|c| c.id == c2.id).unwrap().archived);

        db.set_conversation_archived(&c2.id, false).unwrap();
        let restored = db.list_conversations(false).unwrap();
        assert_eq!(restored.len(), 2);
    }

    #[test]
    fn updates_and_clears_conversation_settings() {
        let db = Database::open_in_memory().unwrap();
        let profile = ModelProfile {
            id: "prof-1".into(),
            name: "qwen".into(),
            display_name_fa: "کوئن".into(),
            file_path: "qwen.gguf".into(),
            catalog_id: None,
            size_bytes: 1000,
            quantization: "Q4_K_M".into(),
            architecture: "gguf".into(),
            params_b: 7.0,
            system_prompt: "پرامپت مدل".into(),
            chat_template: None,
            temperature: 0.6,
            top_p: 0.9,
            repeat_penalty: 1.1,
            ctx_size: 4096,
            n_gpu_layers: 32,
            flash_attn: true,
            kv_cache_type: "q8_0".into(),
            mmproj_path: None,
            lora_path: None,
            lora_scale: 1.0,
            is_custom: false,
            created_at: String::new(),
            updated_at: String::new(),
        };
        db.upsert_model_profile(&profile).unwrap();

        let conv = db.create_conversation(Some("تنظیمات".into()), None, None).unwrap();
        let updated = db
            .update_conversation_settings(
                &conv.id,
                Some("  تو یک ویراستار دقیق فارسی هستی.  ".into()),
                Some("prof-1".into()),
            )
            .unwrap();
        assert_eq!(
            updated.system_prompt_override.as_deref(),
            Some("تو یک ویراستار دقیق فارسی هستی.")
        );
        assert_eq!(updated.model_profile_id.as_deref(), Some("prof-1"));

        // Clearing via whitespace/None
        let cleared = db
            .update_conversation_settings(&conv.id, Some("   ".into()), None)
            .unwrap();
        assert_eq!(cleared.system_prompt_override, None);
        assert_eq!(cleared.model_profile_id, None);

        // Non-existent conversation returns error
        assert!(db
            .update_conversation_settings("missing-id", None, None)
            .is_err());
    }

    #[test]
    fn delete_message_reparents_children_updates_active_leaf_and_cleans_fts() {
        let db = Database::open_in_memory().unwrap();
        let conv = db.create_conversation(Some("حذف پیام".into()), None, None).unwrap();

        let u1 = db
            .insert_message(&conv.id, None, "user", "سوال اول منحصر‌به‌فرد", None, 4, 0.0)
            .unwrap();
        let a1 = db
            .insert_message(&conv.id, Some(&u1.id), "assistant", "پاسخ میانی اختصاصی", None, 5, 20.0)
            .unwrap();
        let u2 = db
            .insert_message(&conv.id, Some(&a1.id), "user", "سوال دوم", None, 3, 0.0)
            .unwrap();
        let a2_first = db
            .insert_message(&conv.id, Some(&u2.id), "assistant", "پاسخ شاخه اول", None, 4, 20.0)
            .unwrap();
        let a2_second = db
            .insert_message(&conv.id, Some(&u2.id), "assistant", "پاسخ شاخه دوم ویژه", None, 4, 20.0)
            .unwrap();

        assert_eq!(db.search_messages("اختصاصی", 10).unwrap().len(), 1);

        // 1. Delete interior message `a1` -> `u2` must re-parent to `u1`, active leaf stays `a2_second`
        db.delete_message(&a1.id).unwrap();
        assert_eq!(db.search_messages("اختصاصی", 10).unwrap().len(), 0);
        let branch = db.get_active_branch_messages(&conv.id).unwrap();
        let ids: Vec<&str> = branch.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec![u1.id.as_str(), u2.id.as_str(), a2_second.id.as_str()]);
        assert_eq!(branch[1].parent_id.as_deref(), Some(u1.id.as_str()));

        // 2. Delete active leaf `a2_second` which has sibling `a2_first` -> active leaf switches to `a2_first`
        db.delete_message(&a2_second.id).unwrap();
        assert_eq!(db.search_messages("ویژه", 10).unwrap().len(), 0);
        let branch = db.get_active_branch_messages(&conv.id).unwrap();
        let ids: Vec<&str> = branch.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec![u1.id.as_str(), u2.id.as_str(), a2_first.id.as_str()]);

        // 3. Delete active leaf `a2_first` (no remaining siblings) -> active leaf moves up to `u2`
        db.delete_message(&a2_first.id).unwrap();
        let branch = db.get_active_branch_messages(&conv.id).unwrap();
        let ids: Vec<&str> = branch.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec![u1.id.as_str(), u2.id.as_str()]);

        // 4. Delete remaining messages -> active_leaf_id becomes None
        db.delete_message(&u2.id).unwrap();
        db.delete_message(&u1.id).unwrap();
        assert!(db.get_active_branch_messages(&conv.id).unwrap().is_empty());
        assert_eq!(db.get_conversation(&conv.id).unwrap().unwrap().active_leaf_id, None);
    }

    #[test]
    fn clear_conversation_messages_and_settings_reset_and_counts() {
        let db = Database::open_in_memory().unwrap();
        let c1 = db.create_conversation(Some("چت اول".into()), None, None).unwrap();
        let u1 = db
            .insert_message(&c1.id, None, "user", "کلیدواژه پاک‌شدنی", None, 3, 0.0)
            .unwrap();
        let a1 = db
            .insert_message(&c1.id, Some(&u1.id), "assistant", "پاسخ ستاره‌دار", None, 4, 25.0)
            .unwrap();
        db.toggle_star_message(&a1.id, true).unwrap();

        assert_eq!(db.get_db_counts().unwrap(), (1, 2, 1));
        let loaded = db.get_conversation(&c1.id).unwrap().unwrap();
        assert_eq!(loaded.message_count, 2);
        assert_eq!(loaded.starred_count, 1);

        db.clear_conversation_messages(&c1.id).unwrap();
        assert_eq!(db.get_db_counts().unwrap(), (1, 0, 0));
        assert!(db.get_active_branch_messages(&c1.id).unwrap().is_empty());
        assert!(db.search_messages("پاک‌شدنی", 10).unwrap().is_empty());
        assert_eq!(db.get_conversation(&c1.id).unwrap().unwrap().active_leaf_id, None);

        db.set_setting("theme", &serde_json::json!("dark")).unwrap();
        db.set_setting("fontScale", &serde_json::json!("lg")).unwrap();
        assert_eq!(db.get_all_settings().unwrap().len(), 2);

        db.reset_all_settings().unwrap();
        assert!(db.get_all_settings().unwrap().is_empty());
    }

    #[test]
    fn recovers_gracefully_by_quarantining_corrupt_sqlite_file() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("fyby.db");
        std::fs::write(&db_path, b"NOT A VALID SQLITE FILE CORRUPT BYTES 1234567890").unwrap();

        let db = Database::open(&db_path).unwrap();
        let quarantined = db
            .recovered_from_corrupt()
            .expect("expected corrupt database quarantine path");
        assert!(std::path::Path::new(quarantined).exists());

        // Fresh database must be fully functional
        let conv = db.create_conversation(Some("پس از بازیابی".into()), None, None).unwrap();
        assert_eq!(db.list_conversations(false).unwrap().len(), 1);
        assert_eq!(db.get_conversation(&conv.id).unwrap().unwrap().title, "پس از بازیابی");
    }

    #[test]
    fn search_centers_snippets_around_match_and_finds_conversation_titles() {
        let db = Database::open_in_memory().unwrap();
        let long_prefix = "مقدمه طولانی برای آزمایش استخراج بخش میانی متن. ".repeat(10);
        let content = format!("{long_prefix}کلیدواژه شاهنامه فردوسی اینجا قرار دارد.");

        let c1 = db.create_conversation(Some("ادبیات".into()), None, None).unwrap();
        db.insert_message(&c1.id, None, "assistant", &content, None, 30, 20.0)
            .unwrap();

        let c2 = db
            .create_conversation(Some("تحلیل معماری کوانتومی".into()), None, None)
            .unwrap();

        // Match near the tail of a long message must appear inside the centered snippet
        let msg_hits = db.search_messages("شاهنامه", 10).unwrap();
        assert_eq!(msg_hits.len(), 1);
        assert!(msg_hits[0].snippet.contains("شاهنامه"));
        assert!(msg_hits[0].snippet.starts_with('…'));

        // Conversation title search must find `c2` even when it has zero messages
        let title_hits = db.search_messages("کوانتومی", 10).unwrap();
        assert_eq!(title_hits.len(), 1);
        assert_eq!(title_hits[0].conversation_id, c2.id);
        assert_eq!(title_hits[0].role, "title");
        assert!(title_hits[0].message_id.is_empty());
    }

    #[test]
    fn hot_sqlite_backup_and_full_json_backup_restore_preserve_branches_and_secrets() {
        let tmp = tempfile::tempdir().unwrap();
        let db1 = Database::open(&tmp.path().join("src.db")).unwrap();

        let conv = db1
            .create_conversation(Some("شاخه‌های گفت‌وگو".into()), None, Some("پرامپت خاص".into()))
            .unwrap();
        db1.set_conversation_pinned(&conv.id, true).unwrap();
        let u1 = db1.insert_message(&conv.id, None, "user", "سوال اول", None, 2, 0.0).unwrap();
        let a1 = db1.insert_message(&conv.id, Some(&u1.id), "assistant", "پاسخ یکم", None, 3, 20.0).unwrap();
        let a2 = db1.insert_message(&conv.id, Some(&u1.id), "assistant", "پاسخ دوم ویژه", None, 3, 22.0).unwrap();
        db1.toggle_star_message(&a1.id, true).unwrap();
        db1.set_setting(
            "remoteProvider",
            &serde_json::json!({ "baseUrl": "https://api.openai.com", "apiKey": "sk-secret-original" }),
        )
        .unwrap();
        db1.set_setting("hfToken", &serde_json::json!("hf_secret_token")).unwrap();
        db1.set_setting("fontScale", &serde_json::json!("lg")).unwrap();

        // 1. Hot SQLite backup via VACUUM INTO
        let sqlite_backup = tmp.path().join("hot_backup.db");
        db1.backup_to_file(&sqlite_backup).unwrap();
        let reopened_backup = Database::open(&sqlite_backup).unwrap();
        assert_eq!(reopened_backup.get_db_counts().unwrap(), (1, 3, 1));
        assert!(reopened_backup.get_conversation(&conv.id).unwrap().unwrap().pinned);

        // 2. Full JSON backup must redact API key & hfToken
        let json_backup = tmp.path().join("full_backup.json");
        let export_res = db1.export_full_backup_json(&json_backup).unwrap();
        assert_eq!(export_res.conversations, 1);
        assert_eq!(export_res.messages, 3);
        let raw_json = std::fs::read_to_string(&json_backup).unwrap();
        assert!(!raw_json.contains("sk-secret-original"));
        assert!(!raw_json.contains("hf_secret_token"));

        // 3. Import into a second DB that already has its own API key must preserve branches, FTS5, and existing API key
        let db2 = Database::open(&tmp.path().join("dest.db")).unwrap();
        db2.set_setting(
            "remoteProvider",
            &serde_json::json!({ "baseUrl": "https://old.example", "apiKey": "sk-keep-me" }),
        )
        .unwrap();
        let import_res = db2.import_full_backup_json(&json_backup).unwrap();
        assert_eq!(import_res.conversations_imported, 1);
        assert_eq!(import_res.messages_imported, 3);

        // Re-importing same backup is merge-safe (skips existing conv)
        let import_again = db2.import_full_backup_json(&json_backup).unwrap();
        assert_eq!(import_again.conversations_imported, 0);
        assert_eq!(import_again.conversations_skipped, 1);

        // Branching tree + FTS5 + existing API key all intact
        let active = db2.get_active_branch_messages(&conv.id).unwrap();
        assert_eq!(active.len(), 2);
        assert_eq!(active[1].id, a2.id);
        assert_eq!(active[1].sibling_ids.len(), 2);
        assert_eq!(db2.search_messages("ویژه", 5).unwrap().len(), 1);
        let rp = db2.get_setting("remoteProvider").unwrap().unwrap();
        assert_eq!(rp["apiKey"], "sk-keep-me");
        assert_eq!(db2.get_setting("fontScale").unwrap().unwrap(), "lg");
    }

    #[test]
    fn zero_embedding_knowledge_base_indexes_searches_grounds_and_cleans_up() {
        let tmp = tempfile::tempdir().unwrap();
        let md_path = tmp.path().join("architecture.md");
        std::fs::write(
            &md_path,
            "# معماری فای بای\nفای بای یک ایستگاه هوش مصنوعی فارسی و آفلاین است.\n\n## جستجوی بدون امبدینگ\nما از SQLite FTS5 و الگوریتم BM25 برای بازیابی دقیق کتاب‌های فارسی استفاده می‌کنیم.",
        )
        .unwrap();

        let code_path = tmp.path().join("engine.rs");
        std::fs::write(
            &code_path,
            "pub fn compute_vram_budget(total_mb: u64) -> u64 {\n    total_mb.saturating_sub(1024)\n}\n",
        )
        .unwrap();

        let db = Database::open_in_memory().unwrap();
        let col = db
            .create_knowledge_collection("مستندات فنی", Some("اسناد معماری"), Some(&tmp.path().to_string_lossy()))
            .unwrap();

        let doc1 = crate::knowledge::extract_document_from_path(&md_path, Some("architecture.md")).unwrap();
        let doc2 = crate::knowledge::extract_document_from_path(&code_path, Some("engine.rs")).unwrap();
        let (_, upd1) = db.upsert_knowledge_document(&col.id, &doc1).unwrap();
        let (_, upd2) = db.upsert_knowledge_document(&col.id, &doc2).unwrap();
        assert!(!upd1 && !upd2);

        let cols = db.list_knowledge_collections().unwrap();
        assert_eq!(cols.len(), 1);
        assert_eq!(cols[0].document_count, 2);
        assert_eq!(cols[0].section_count, 3);

        // Persian Arabic-variant + ZWNJ-free query hits FTS5 BM25 cleanly
        let hits = db
            .search_knowledge_sections(Some(&col.id), "كِتاب هاي فارسي BM25", 10)
            .unwrap();
        assert!(!hits.is_empty());
        assert_eq!(hits[0].file_name, "architecture.md");
        assert!(hits[0].heading.contains("جستجوی بدون امبدینگ"));

        // Small collection uses Mode A (`full`) direct injection
        let grounding_full = crate::knowledge::build_knowledge_grounding(
            &db,
            &col.id,
            "معماری چیست؟",
            None,
            16384,
        )
        .unwrap()
        .expect("grounding expected");
        assert_eq!(grounding_full.mode, "full");
        assert_eq!(grounding_full.citations.len(), 2);
        assert!(grounding_full.prompt_block.contains("compute_vram_budget"));

        // Large collection forces Mode B (`bm25`) retrieval + Mode C (`outline`) fallback
        let big_path = tmp.path().join("handbook.md");
        let mut big_md = String::from("# کتابچه جامع\n");
        for i in 1..=20 {
            big_md.push_str(&format!(
                "\n## فصل {i}\n{}\n",
                "این یک پاراگراف نمونه برای افزایش اندازه مجموعه اسناد محلی جهت آزمون جستجوی دقیق بدون امبدینگ است. ".repeat(14)
            ));
        }
        big_md.push_str("\n## فصل ویژه قالیبافی\nطراحی ترنج کاشان با رنگ‌های لاجوردی و فیروزه‌ای و نخ پشمی دست‌ریس انجام می‌شود.\n");
        std::fs::write(&big_path, big_md).unwrap();
        let doc3 = crate::knowledge::extract_document_from_path(&big_path, Some("handbook.md")).unwrap();
        db.upsert_knowledge_document(&col.id, &doc3).unwrap();

        let grounding_bm25 = crate::knowledge::build_knowledge_grounding(
            &db,
            &col.id,
            "درباره ترنج کاشان و نخ پشمی توضیح بده",
            None,
            4096,
        )
        .unwrap()
        .expect("bm25 grounding expected");
        assert_eq!(grounding_bm25.mode, "bm25");
        assert!(grounding_bm25.prompt_block.contains("فصل ویژه قالیبافی"));
        assert!(grounding_bm25
            .citations
            .iter()
            .any(|c| c.heading.contains("فصل ویژه قالیبافی")));

        let grounding_outline = crate::knowledge::build_knowledge_grounding(
            &db,
            &col.id,
            "xyzzy_nonexistent_token_999",
            None,
            4096,
        )
        .unwrap()
        .expect("outline fallback expected");
        assert_eq!(grounding_outline.mode, "outline");
        assert!(!grounding_outline.citations.is_empty());

        // Attach to conversation + persist citations on assistant message + clean detach on delete
        let conv = db.create_conversation(Some("تحلیل سند".into()), None, None).unwrap();
        let attached = db
            .set_conversation_knowledge_collection(&conv.id, Some(&col.id))
            .unwrap();
        assert_eq!(attached.knowledge_collection_id.as_deref(), Some(col.id.as_str()));

        let msg = db
            .insert_message(&conv.id, None, "assistant", "پاسخ مستند", None, 12, 20.0)
            .unwrap();
        db.set_message_citations(&msg.id, &grounding_bm25.citations)
            .unwrap();
        let loaded = db.get_active_branch_messages(&conv.id).unwrap();
        assert_eq!(loaded[0].citations.len(), grounding_bm25.citations.len());

        // Deleting collection detaches conversation cleanly and clears FTS5 rows
        db.delete_knowledge_collection(&col.id).unwrap();
        let after_del = db.get_conversation(&conv.id).unwrap().unwrap();
        assert!(after_del.knowledge_collection_id.is_none());
        assert!(db
            .search_knowledge_sections(None, "قالیبافی", 10)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn mcp_servers_and_builtin_plus_custom_assistants_crud() {
        let db = Database::open_in_memory().unwrap();

        // 1. Built-in Persian & bilingual assistants are seeded idempotently
        let builtins = db.list_assistants().unwrap();
        assert_eq!(builtins.len(), 4);
        assert!(builtins.iter().all(|a| a.is_builtin));
        assert!(builtins.iter().any(|a| a.id == "builtin-persian-editor"));
        assert!(db.delete_assistant("builtin-persian-editor").is_err());

        // 2. Custom assistant CRUD
        let custom = AssistantPersona {
            id: "custom-qa".into(),
            name: "QA Reviewer".into(),
            name_fa: "ممیز کیفیت".into(),
            description: "Reviews test plans".into(),
            description_fa: "بررسی طرح‌های آزمون".into(),
            icon: "spark".into(),
            system_prompt: "تو ممیز کیفیت هستی.".into(),
            model_profile_id: None,
            temperature: Some(0.3),
            top_p: Some(0.9),
            knowledge_collection_id: None,
            allowed_mcp_servers: vec!["srv-1".into()],
            is_builtin: false,
            created_at: String::new(),
            updated_at: String::new(),
        };
        let saved = db.upsert_assistant(&custom).unwrap();
        assert_eq!(saved.name_fa, "ممیز کیفیت");
        assert_eq!(saved.allowed_mcp_servers, vec!["srv-1"]);
        assert_eq!(db.list_assistants().unwrap().len(), 5);

        db.delete_assistant("custom-qa").unwrap();
        assert_eq!(db.list_assistants().unwrap().len(), 4);

        // 3. MCP server CRUD
        let srv = McpServerConfig {
            id: "srv-1".into(),
            name: "Local Docs".into(),
            transport: "stdio".into(),
            command: Some("npx".into()),
            args: vec!["-y".into(), "@modelcontextprotocol/server-filesystem".into()],
            env: HashMap::new(),
            url: None,
            headers: HashMap::new(),
            enabled: true,
            auto_approve_read_only: true,
            created_at: String::new(),
            updated_at: String::new(),
        };
        let saved_srv = db.upsert_mcp_server(&srv).unwrap();
        assert_eq!(saved_srv.name, "Local Docs");
        assert!(saved_srv.auto_approve_read_only);
        assert_eq!(db.list_mcp_servers().unwrap().len(), 1);

        db.delete_mcp_server("srv-1").unwrap();
        assert!(db.list_mcp_servers().unwrap().is_empty());
    }
}
