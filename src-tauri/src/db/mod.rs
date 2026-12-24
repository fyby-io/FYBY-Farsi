pub mod export;

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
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
    build_fts5_query, is_persian_diacritic, normalize_for_fts_index,
    normalize_persian_preserve_zwnj, ZWNJ,
};
use crate::providers::openai_compat::RemoteApiFormat;

const SCHEMA_SQL: &str = include_str!("schema.sql");

const CONVERSATION_SELECT_COLUMNS: &str =
    "c.id, c.title, c.model_profile_id, c.system_prompt_override, c.active_leaf_id, \
     c.knowledge_collection_id, c.pinned, c.archived, c.created_at, c.updated_at, \
     COALESCE(agg.msg_cnt, 0) AS msg_cnt, \
     COALESCE(agg.star_cnt, 0) AS star_cnt";

const MESSAGE_SELECT_COLUMNS: &str = "id, conversation_id, parent_id, role, content, model_id, \
     starred, edited, token_count, tokens_per_sec, created_at, updated_at, \
     citations_json";

const KNOWLEDGE_COLLECTION_SELECT_COLUMNS: &str =
    "c.id, c.name, c.description, c.source_folder, c.created_at, c.updated_at, \
     COALESCE(agg.doc_cnt, 0) AS doc_cnt, \
     COALESCE(agg.sec_cnt, 0) AS sec_cnt, \
     COALESCE(agg.chr_cnt, 0) AS chr_cnt";

const KNOWLEDGE_SEARCH_SELECT_FROM: &str =
    "SELECT s.id, s.document_id, s.collection_id, d.file_name, d.relative_path,
            d.file_kind, s.heading, s.content, s.ordinal,
            bm25(knowledge_sections_fts, 4.0, 2.5, 1.0) AS score
     FROM knowledge_sections_fts f
     INNER JOIN knowledge_sections s ON s.rowid = f.rowid
     INNER JOIN knowledge_documents d ON d.id = s.document_id";

struct RemoteProviderUpsert<'a> {
    id: &'a str,
    label: &'a str,
    preset_id: Option<&'a str>,
    base_url: &'a str,
    api_key: Option<&'a str>,
    default_model: &'a str,
    format_str: &'a str,
    created_at: &'a str,
    updated_at: &'a str,
}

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

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteProviderProfile {
    pub id: String,
    pub label: String,
    pub preset_id: Option<String>,
    pub base_url: String,
    pub api_key: Option<String>,
    pub default_model: String,
    pub format: RemoteApiFormat,
    pub created_at: String,
    pub updated_at: String,
}

impl std::fmt::Debug for RemoteProviderProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteProviderProfile")
            .field("id", &self.id)
            .field("label", &self.label)
            .field("preset_id", &self.preset_id)
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("default_model", &self.default_model)
            .field("format", &self.format)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .finish()
    }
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
    remote_providers: Vec<RemoteProviderProfile>,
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

#[derive(Debug, Clone)]
pub struct KnowledgeGroundingSearchHit {
    pub section_id: String,
    pub document_id: String,
    pub file_name: String,
    pub relative_path: String,
    pub heading: String,
    pub content: String,
    pub ordinal: usize,
    pub rank: f64,
}

#[derive(Debug, Clone)]
pub struct KnowledgeOpeningSectionRow {
    pub document_id: String,
    pub file_name: String,
    pub relative_path: String,
    pub heading: String,
    pub content: String,
}

#[derive(Debug, Clone)]
pub struct AdjacentKnowledgeSection {
    pub id: String,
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

#[derive(Debug, Clone)]
pub(crate) struct ExportConversationRow {
    pub id: String,
    pub system_prompt_override: Option<String>,
    pub active_leaf_id: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct ExportMessageRow {
    pub id: String,
    pub conversation_id: String,
    pub parent_id: Option<String>,
    pub role: String,
    pub content: String,
    pub starred: bool,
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
        Self::prepare_legacy_tables_for_schema(&conn)?;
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
        Self::prepare_legacy_tables_for_schema(&conn)?;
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

    /// Executes a synchronous database closure on Tokio's blocking thread pool so
    /// async Tauri commands never stall Tokio worker threads on SQLite locks or I/O.
    pub async fn run_blocking<F, T>(self: &Arc<Self>, f: F) -> Result<T, AppError>
    where
        F: FnOnce(&Database) -> Result<T, AppError> + Send + 'static,
        T: Send + 'static,
    {
        let db = Arc::clone(self);
        tokio::task::spawn_blocking(move || f(&db))
            .await
            .map_err(|e| AppError::Database(format!("Blocking database task failed: {e}")))?
    }

    fn lock_conn(&self) -> Result<MutexGuard<'_, Connection>, AppError> {
        self.conn
            .lock()
            .map_err(|_| AppError::Database("Database mutex was poisoned".into()))
    }

    #[cfg(test)]
    pub(crate) fn lock_conn_for_test(&self) -> MutexGuard<'_, Connection> {
        self.conn
            .lock()
            .expect("database mutex should not be poisoned")
    }

    /// Adds normalized text columns to existing legacy tables (`conversations`,
    /// `knowledge_sections`, `knowledge_collections`) before `SCHEMA_SQL` executes,
    /// so `CREATE TRIGGER IF NOT EXISTS` statements referencing those columns
    /// validate cleanly on pre-migration databases.
    fn prepare_legacy_tables_for_schema(conn: &Connection) -> Result<(), AppError> {
        Self::ensure_conversation_norm_column(conn)?;
        Self::ensure_knowledge_section_norm_columns(conn)?;
        Self::ensure_knowledge_collection_ephemeral_column(conn)
    }

    fn ensure_conversation_norm_column(conn: &Connection) -> Result<(), AppError> {
        let conv_cols: HashSet<String> = {
            let mut stmt = conn.prepare("PRAGMA table_info(conversations)")?;
            let cols = stmt.query_map([], |row| row.get::<_, String>(1))?;
            let mut set = HashSet::new();
            for col in cols {
                set.insert(col?);
            }
            set
        };
        if !conv_cols.is_empty() && !conv_cols.contains("normalized_title") {
            conn.execute(
                "ALTER TABLE conversations ADD COLUMN normalized_title TEXT NOT NULL DEFAULT ''",
                [],
            )?;
        }
        Ok(())
    }

    fn ensure_knowledge_collection_ephemeral_column(conn: &Connection) -> Result<(), AppError> {
        let kb_cols: HashSet<String> = {
            let mut stmt = conn.prepare("PRAGMA table_info(knowledge_collections)")?;
            let cols = stmt.query_map([], |row| row.get::<_, String>(1))?;
            let mut set = HashSet::new();
            for col in cols {
                set.insert(col?);
            }
            set
        };
        if !kb_cols.is_empty() && !kb_cols.contains("ephemeral_conversation_id") {
            conn.execute(
                "ALTER TABLE knowledge_collections ADD COLUMN ephemeral_conversation_id TEXT",
                [],
            )?;
        }
        Ok(())
    }

    fn ensure_knowledge_section_norm_columns(conn: &Connection) -> Result<(), AppError> {
        let sec_cols: HashSet<String> = {
            let mut stmt = conn.prepare("PRAGMA table_info(knowledge_sections)")?;
            let cols = stmt.query_map([], |row| row.get::<_, String>(1))?;
            let mut set = HashSet::new();
            for col in cols {
                set.insert(col?);
            }
            set
        };
        if sec_cols.is_empty() {
            return Ok(());
        }
        for col in ["file_name_norm", "heading_norm", "content_norm"] {
            if !sec_cols.contains(col) {
                conn.execute(
                    &format!(
                        "ALTER TABLE knowledge_sections ADD COLUMN {col} TEXT NOT NULL DEFAULT ''"
                    ),
                    [],
                )?;
            }
        }
        Ok(())
    }

    fn is_external_content_fts5(
        conn: &Connection,
        table_name: &str,
        content_table: &str,
    ) -> Result<bool, AppError> {
        let sql: Option<String> = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = ?1",
                params![table_name],
                |r| r.get(0),
            )
            .optional()?;
        let Some(sql) = sql else {
            return Ok(false);
        };
        let compact: String = sql
            .chars()
            .filter(|c| !c.is_whitespace())
            .flat_map(|c| c.to_lowercase())
            .collect();
        let has_content = compact.contains(&format!("content='{content_table}'"))
            || compact.contains(&format!("content=\"{content_table}\""))
            || compact.contains(&format!("content={content_table}"));
        let has_rowid = compact.contains("content_rowid='rowid'")
            || compact.contains("content_rowid=\"rowid\"")
            || compact.contains("content_rowid=rowid");
        Ok(has_content && has_rowid)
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

        let kb_cols: HashSet<String> = {
            let mut stmt = conn.prepare("PRAGMA table_info(knowledge_collections)")?;
            let cols = stmt.query_map([], |row| row.get::<_, String>(1))?;
            let mut set = HashSet::new();
            for col in cols {
                set.insert(col?);
            }
            set
        };
        if !kb_cols.contains("ephemeral_conversation_id") {
            conn.execute(
                "ALTER TABLE knowledge_collections ADD COLUMN ephemeral_conversation_id TEXT",
                [],
            )?;
        }
        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_knowledge_collections_ephemeral
             ON knowledge_collections(ephemeral_conversation_id)",
            [],
        )?;

        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_conversations_pinned_updated
             ON conversations(pinned DESC, updated_at DESC)",
            [],
        )?;

        let messages_fts_is_ext = Self::is_external_content_fts5(conn, "messages_fts", "messages")?;
        let knowledge_fts_is_ext =
            Self::is_external_content_fts5(conn, "knowledge_sections_fts", "knowledge_sections")?;
        let conversations_fts_is_ext =
            Self::is_external_content_fts5(conn, "conversations_fts", "conversations")?;

        if !messages_fts_is_ext || !knowledge_fts_is_ext || !conversations_fts_is_ext {
            let tx = conn.unchecked_transaction()?;

            if !messages_fts_is_ext {
                tx.execute_batch(
                    "DROP TRIGGER IF EXISTS messages_ai;
                     DROP TRIGGER IF EXISTS messages_ad;
                     DROP TRIGGER IF EXISTS messages_au;
                     DROP TABLE IF EXISTS messages_fts;

                     CREATE VIRTUAL TABLE messages_fts USING fts5(
                         normalized_content,
                         content='messages',
                         content_rowid='rowid',
                         tokenize = 'unicode61 remove_diacritics 2'
                     );

                     CREATE TRIGGER messages_ai AFTER INSERT ON messages BEGIN
                         INSERT INTO messages_fts(rowid, normalized_content)
                         VALUES (new.rowid, new.normalized_content);
                     END;

                     CREATE TRIGGER messages_ad AFTER DELETE ON messages BEGIN
                         INSERT INTO messages_fts(messages_fts, rowid, normalized_content)
                         VALUES ('delete', old.rowid, old.normalized_content);
                     END;

                     CREATE TRIGGER messages_au AFTER UPDATE OF normalized_content ON messages BEGIN
                         INSERT INTO messages_fts(messages_fts, rowid, normalized_content)
                         VALUES ('delete', old.rowid, old.normalized_content);
                         INSERT INTO messages_fts(rowid, normalized_content)
                         VALUES (new.rowid, new.normalized_content);
                     END;

                     INSERT INTO messages_fts(messages_fts) VALUES('rebuild');",
                )?;
            }

            if !knowledge_fts_is_ext {
                tx.execute_batch(
                    "DROP TRIGGER IF EXISTS knowledge_sections_ai;
                     DROP TRIGGER IF EXISTS knowledge_sections_ad;
                     DROP TRIGGER IF EXISTS knowledge_sections_au;
                     DROP TABLE IF EXISTS knowledge_sections_fts;",
                )?;

                Self::ensure_knowledge_section_norm_columns(&tx)?;

                let rows_to_backfill: Vec<(i64, String, String, String, String)> = {
                    let mut stmt = tx.prepare(
                        "SELECT s.rowid,
                                COALESCE(d.file_name, ''),
                                COALESCE(d.relative_path, ''),
                                s.heading,
                                s.content
                         FROM knowledge_sections s
                         LEFT JOIN knowledge_documents d ON d.id = s.document_id",
                    )?;
                    let mapped = stmt.query_map([], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                    })?;
                    let mut out = Vec::new();
                    for row in mapped {
                        out.push(row?);
                    }
                    out
                };

                {
                    let mut upd = tx.prepare(
                        "UPDATE knowledge_sections
                         SET file_name_norm = ?1, heading_norm = ?2, content_norm = ?3
                         WHERE rowid = ?4",
                    )?;
                    for (rowid, file_name, relative_path, heading, content) in rows_to_backfill {
                        let file_name_norm =
                            normalize_for_fts_index(&format!("{file_name} {relative_path}"));
                        let heading_norm = normalize_for_fts_index(&heading);
                        let content_norm = normalize_for_fts_index(&content);
                        upd.execute(params![file_name_norm, heading_norm, content_norm, rowid])?;
                    }
                }

                tx.execute_batch(
                    "CREATE VIRTUAL TABLE knowledge_sections_fts USING fts5(
                         file_name_norm,
                         heading_norm,
                         content_norm,
                         content='knowledge_sections',
                         content_rowid='rowid',
                         tokenize = 'unicode61 remove_diacritics 2'
                     );

                     CREATE TRIGGER knowledge_sections_ai AFTER INSERT ON knowledge_sections BEGIN
                         INSERT INTO knowledge_sections_fts(rowid, file_name_norm, heading_norm, content_norm)
                         VALUES (new.rowid, new.file_name_norm, new.heading_norm, new.content_norm);
                     END;

                     CREATE TRIGGER knowledge_sections_ad AFTER DELETE ON knowledge_sections BEGIN
                         INSERT INTO knowledge_sections_fts(knowledge_sections_fts, rowid, file_name_norm, heading_norm, content_norm)
                         VALUES ('delete', old.rowid, old.file_name_norm, old.heading_norm, old.content_norm);
                     END;

                     CREATE TRIGGER knowledge_sections_au AFTER UPDATE OF file_name_norm, heading_norm, content_norm ON knowledge_sections BEGIN
                         INSERT INTO knowledge_sections_fts(knowledge_sections_fts, rowid, file_name_norm, heading_norm, content_norm)
                         VALUES ('delete', old.rowid, old.file_name_norm, old.heading_norm, old.content_norm);
                         INSERT INTO knowledge_sections_fts(rowid, file_name_norm, heading_norm, content_norm)
                         VALUES (new.rowid, new.file_name_norm, new.heading_norm, new.content_norm);
                     END;

                     INSERT INTO knowledge_sections_fts(knowledge_sections_fts) VALUES('rebuild');",
                )?;
            }

            if !conversations_fts_is_ext {
                tx.execute_batch(
                    "DROP TRIGGER IF EXISTS conversations_ai;
                     DROP TRIGGER IF EXISTS conversations_ad;
                     DROP TRIGGER IF EXISTS conversations_au;
                     DROP TABLE IF EXISTS conversations_fts;",
                )?;

                Self::ensure_conversation_norm_column(&tx)?;

                tx.execute_batch(
                    "CREATE VIRTUAL TABLE conversations_fts USING fts5(
                         normalized_title,
                         content='conversations',
                         content_rowid='rowid',
                         tokenize = 'unicode61 remove_diacritics 2'
                     );

                     CREATE TRIGGER conversations_ai AFTER INSERT ON conversations BEGIN
                         INSERT INTO conversations_fts(rowid, normalized_title)
                         VALUES (new.rowid, new.normalized_title);
                     END;

                     CREATE TRIGGER conversations_ad AFTER DELETE ON conversations BEGIN
                         INSERT INTO conversations_fts(conversations_fts, rowid, normalized_title)
                         VALUES ('delete', old.rowid, old.normalized_title);
                     END;

                     CREATE TRIGGER conversations_au AFTER UPDATE OF normalized_title ON conversations BEGIN
                         INSERT INTO conversations_fts(conversations_fts, rowid, normalized_title)
                         VALUES ('delete', old.rowid, old.normalized_title);
                         INSERT INTO conversations_fts(rowid, normalized_title)
                         VALUES (new.rowid, new.normalized_title);
                     END;

                     INSERT INTO conversations_fts(conversations_fts) VALUES('rebuild');",
                )?;
            }

            tx.commit()?;
        }

        // Backfill `normalized_title` for legacy conversations and ensure `conversations_fts`
        // is populated when first created against an existing `conversations` table.
        let conversations_fts_needs_rebuild: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM conversations)
                 AND NOT EXISTS(SELECT 1 FROM conversations_fts_docsize)",
            [],
            |r| r.get(0),
        )?;

        let conversation_title_updates: Vec<(i64, String)> = {
            let mut stmt = conn.prepare(
                "SELECT rowid, title
                 FROM conversations
                 WHERE TRIM(title) != '' AND normalized_title = ''",
            )?;
            let mapped =
                stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
            let mut out = Vec::new();
            for row in mapped {
                let (rowid, title) = row?;
                let norm = normalize_title_for_fts_index(&title);
                if !norm.is_empty() {
                    out.push((rowid, norm));
                }
            }
            out
        };

        if !conversation_title_updates.is_empty() || conversations_fts_needs_rebuild {
            let tx = conn.unchecked_transaction()?;
            if conversations_fts_needs_rebuild {
                tx.execute("DROP TRIGGER IF EXISTS conversations_au", [])?;
            }
            if !conversation_title_updates.is_empty() {
                let mut upd =
                    tx.prepare("UPDATE conversations SET normalized_title = ?1 WHERE rowid = ?2")?;
                for (rowid, norm) in conversation_title_updates {
                    upd.execute(params![norm, rowid])?;
                }
            }
            if conversations_fts_needs_rebuild {
                tx.execute_batch(
                    "CREATE TRIGGER conversations_au AFTER UPDATE OF normalized_title ON conversations BEGIN
                         INSERT INTO conversations_fts(conversations_fts, rowid, normalized_title)
                         VALUES ('delete', old.rowid, old.normalized_title);
                         INSERT INTO conversations_fts(rowid, normalized_title)
                         VALUES (new.rowid, new.normalized_title);
                     END;

                     INSERT INTO conversations_fts(conversations_fts) VALUES('rebuild');",
                )?;
            }
            tx.commit()?;
        }

        // Recover searchability for any streaming messages checkpointed right before a hard
        // crash (`SIGKILL`/power loss) before final `update_message_content` populated FTS5.
        let unindexed_messages: Vec<(i64, String)> = {
            let mut stmt = conn.prepare(
                "SELECT rowid, content
                 FROM messages
                 WHERE content != '' AND normalized_content = ''",
            )?;
            let mapped = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            let mut out = Vec::new();
            for row in mapped {
                out.push(row?);
            }
            out
        };

        if !unindexed_messages.is_empty() {
            let tx = conn.unchecked_transaction()?;
            {
                let mut upd =
                    tx.prepare("UPDATE messages SET normalized_content = ?1 WHERE rowid = ?2")?;
                for (rowid, content) in unindexed_messages {
                    let norm = normalize_for_fts_index(&content);
                    if !norm.is_empty() {
                        upd.execute(params![norm, rowid])?;
                    }
                }
            }
            tx.commit()?;
        }

        // Purge orphaned unbound ephemeral chat collections (`pending:*`) left behind if
        // a previous session closed before sending a message. Explicitly delete child rows
        // first so external-content FTS5 `knowledge_sections_ad` triggers fire cleanly.
        {
            let tx = conn.unchecked_transaction()?;
            tx.execute(
                "DELETE FROM knowledge_sections
                 WHERE collection_id IN (
                     SELECT id FROM knowledge_collections WHERE ephemeral_conversation_id LIKE 'pending:%'
                 )",
                [],
            )?;
            tx.execute(
                "DELETE FROM knowledge_documents
                 WHERE collection_id IN (
                     SELECT id FROM knowledge_collections WHERE ephemeral_conversation_id LIKE 'pending:%'
                 )",
                [],
            )?;
            tx.execute(
                "DELETE FROM knowledge_collections WHERE ephemeral_conversation_id LIKE 'pending:%'",
                [],
            )?;
            tx.commit()?;
        }

        Self::seed_builtin_assistants(conn)?;
        Self::migrate_legacy_remote_provider(conn)?;

        Ok(())
    }

    /// Extracts a normalized `(scheme, host, port)` origin key for HTTP(S) URLs
    /// so redacted backup imports only preserve a saved API key when the target
    /// endpoint matches the exact same origin.
    fn normalized_http_origin(raw_url: &str) -> Option<String> {
        let parsed = url::Url::parse(raw_url.trim()).ok()?;
        let scheme = parsed.scheme();
        if scheme != "http" && scheme != "https" {
            return None;
        }
        let host = parsed.host_str()?.to_ascii_lowercase();
        let port = parsed.port_or_known_default()?;
        Some(format!("{scheme}://{host}:{port}"))
    }

    fn same_remote_origin(a: &str, b: &str) -> bool {
        match (
            Self::normalized_http_origin(a),
            Self::normalized_http_origin(b),
        ) {
            (Some(oa), Some(ob)) => oa == ob,
            _ => false,
        }
    }

    fn infer_remote_preset_id(id: &str, base_url: &str) -> Option<String> {
        let id_lower = id.trim().to_ascii_lowercase();
        for preset in ["openai", "anthropic", "openrouter", "ollama", "lm-studio"] {
            if id_lower == preset || id_lower == format!("remote-{preset}") {
                return Some(preset.to_string());
            }
        }
        let parsed = url::Url::parse(base_url.trim()).ok()?;
        if parsed.scheme() != "http" && parsed.scheme() != "https" {
            return None;
        }
        let host = parsed.host_str()?.to_ascii_lowercase();
        let port = parsed.port();
        if host == "api.openai.com" {
            Some("openai".to_string())
        } else if host == "api.anthropic.com" {
            Some("anthropic".to_string())
        } else if host == "openrouter.ai" || host.ends_with(".openrouter.ai") {
            Some("openrouter".to_string())
        } else if port == Some(11434) {
            Some("ollama".to_string())
        } else if port == Some(1234) {
            Some("lm-studio".to_string())
        } else {
            None
        }
    }

    /// Idempotent startup migration: copies any legacy single-slot `remoteProvider`
    /// setting into the `remote_providers` table, sets `activeRemoteProviderId`,
    /// scrubs plaintext `apiKey` from legacy `settings.remoteProvider`, and writes
    /// `remoteProvidersMigrated = true` so deleting the last profile never resurrects it.
    fn migrate_legacy_remote_provider(conn: &Connection) -> Result<(), AppError> {
        let migrated_flag: Option<String> = conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = 'remoteProvidersMigrated'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let already_migrated = migrated_flag
            .as_deref()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if already_migrated {
            return Ok(());
        }

        let existing_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM remote_providers", [], |r| r.get(0))?;

        let legacy_raw: Option<String> = conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = 'remoteProvider'",
                [],
                |r| r.get(0),
            )
            .optional()?;

        if existing_count == 0 && legacy_raw.is_none() {
            return Ok(());
        }

        let now = Utc::now().to_rfc3339();
        let tx = conn.unchecked_transaction()?;

        if let Some(raw) = legacy_raw {
            if let Ok(serde_json::Value::Object(mut obj)) =
                serde_json::from_str::<serde_json::Value>(&raw)
            {
                if existing_count == 0 {
                    let id = obj
                        .get("id")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("remote-default")
                        .to_string();
                    let base_url = obj
                        .get("baseUrl")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("http://127.0.0.1:11434")
                        .to_string();
                    let label = obj
                        .get("label")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Remote Provider")
                        .to_string();
                    let preset_id = obj
                        .get("presetId")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .or_else(|| Self::infer_remote_preset_id(&id, &base_url));
                    let api_key = obj
                        .get("apiKey")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let default_model = obj
                        .get("defaultModel")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .unwrap_or("")
                        .to_string();
                    let format = match obj.get("format").and_then(|v| v.as_str()) {
                        Some("anthropic_messages") => "anthropic_messages",
                        _ => "open_ai_compatible",
                    };

                    tx.execute(
                        "INSERT OR IGNORE INTO remote_providers
                            (id, label, preset_id, base_url, api_key, default_model, format, created_at, updated_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                        params![
                            id,
                            label,
                            preset_id,
                            base_url,
                            api_key,
                            default_model,
                            format,
                            now,
                            now
                        ],
                    )?;

                    let existing_active: Option<String> = tx
                        .query_row(
                            "SELECT value_json FROM settings WHERE key = 'activeRemoteProviderId'",
                            [],
                            |r| r.get(0),
                        )
                        .optional()?;
                    let has_active = existing_active
                        .as_deref()
                        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
                        .and_then(|v| v.as_str().map(|s| !s.trim().is_empty()))
                        .unwrap_or(false);
                    if !has_active {
                        let active_json = serde_json::to_string(&id)?;
                        tx.execute(
                            "INSERT INTO settings (key, value_json, updated_at) VALUES ('activeRemoteProviderId', ?1, ?2)
                             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
                            params![active_json, now],
                        )?;
                    }
                }

                // Scrub any plaintext API key from legacy `settings.remoteProvider`
                if obj.contains_key("apiKey") {
                    obj.insert("apiKey".to_string(), serde_json::Value::Null);
                    let scrubbed_json = serde_json::to_string(&serde_json::Value::Object(obj))?;
                    tx.execute(
                        "INSERT INTO settings (key, value_json, updated_at) VALUES ('remoteProvider', ?1, ?2)
                         ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
                        params![scrubbed_json, now],
                    )?;
                }
            }
        }

        tx.execute(
            "INSERT INTO settings (key, value_json, updated_at) VALUES ('remoteProvidersMigrated', 'true', ?1)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
            params![now],
        )?;

        tx.commit()?;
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
        let normalized_title = normalize_title_for_fts_index(&title);

        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO conversations (id, title, normalized_title, model_profile_id, system_prompt_override, active_leaf_id, pinned, archived, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, NULL, 0, 0, ?6, ?7)",
            params![
                id,
                title,
                normalized_title,
                model_profile_id,
                system_prompt_override,
                now,
                now
            ],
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

    fn build_conversation_query(msg_subquery_where: &str, outer_clause: &str) -> String {
        format!(
            "SELECT {CONVERSATION_SELECT_COLUMNS}
             FROM conversations c
             LEFT JOIN (
                 SELECT conversation_id,
                        COUNT(*) AS msg_cnt,
                        SUM(CASE WHEN starred = 1 THEN 1 ELSE 0 END) AS star_cnt
                 FROM messages
                 {msg_subquery_where}
                 GROUP BY conversation_id
             ) agg ON agg.conversation_id = c.id
             {outer_clause}"
        )
    }

    pub fn list_conversations(
        &self,
        include_archived: bool,
    ) -> Result<Vec<Conversation>, AppError> {
        let conn = self.lock_conn()?;
        let outer_clause = if include_archived {
            "ORDER BY c.pinned DESC, c.updated_at DESC"
        } else {
            "WHERE c.archived = 0
             ORDER BY c.pinned DESC, c.updated_at DESC"
        };
        let sql = Self::build_conversation_query("", outer_clause);

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], Self::row_to_conversation)?;

        let mut list = Vec::new();
        for row in rows {
            list.push(row?);
        }
        Ok(list)
    }

    pub fn get_conversation(&self, id: &str) -> Result<Option<Conversation>, AppError> {
        let conn = self.lock_conn()?;
        let sql = Self::build_conversation_query("WHERE conversation_id = ?1", "WHERE c.id = ?1");
        conn.query_row(&sql, params![id], Self::row_to_conversation)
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
        let trimmed = title.trim();
        let normalized_title = normalize_title_for_fts_index(trimmed);
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE conversations SET title = ?1, normalized_title = ?2, updated_at = ?3 WHERE id = ?4",
            params![trimmed, normalized_title, now, id],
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

    /// Explicitly deletes ephemeral collection child rows in FTS5-safe order so
    /// `knowledge_sections_ad` fires (SQLite `ON DELETE CASCADE` skips triggers on
    /// external-content FTS5 tables).
    fn delete_ephemeral_collections_in_tx(
        tx: &rusqlite::Transaction<'_>,
        conversation_id: &str,
    ) -> rusqlite::Result<()> {
        tx.execute(
            "DELETE FROM knowledge_sections
             WHERE collection_id IN (
                 SELECT id FROM knowledge_collections WHERE ephemeral_conversation_id = ?1
             )",
            params![conversation_id],
        )?;
        tx.execute(
            "DELETE FROM knowledge_documents
             WHERE collection_id IN (
                 SELECT id FROM knowledge_collections WHERE ephemeral_conversation_id = ?1
             )",
            params![conversation_id],
        )?;
        tx.execute(
            "DELETE FROM knowledge_collections WHERE ephemeral_conversation_id = ?1",
            params![conversation_id],
        )?;
        Ok(())
    }

    pub fn delete_conversation(&self, id: &str) -> Result<(), AppError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        // Explicitly delete child rows so `knowledge_sections_ad` and `messages_ad` fire
        // (SQLite ON DELETE CASCADE skips triggers on external-content FTS5 tables).
        Self::delete_ephemeral_collections_in_tx(&tx, id)?;
        tx.execute(
            "DELETE FROM messages WHERE conversation_id = ?1",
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
        Self::delete_ephemeral_collections_in_tx(&tx, conversation_id)?;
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

    #[allow(clippy::too_many_arguments)]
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
            "UPDATE conversations SET updated_at = ?1 WHERE id = ?2",
            params![now, conv_id],
        )?;

        let msg = Self::get_message_locked(&tx, message_id, &conv_id, parent_id.as_deref())?;
        tx.commit()?;
        Ok(msg)
    }

    /// Persists raw streaming content for crash recovery without touching
    /// `normalized_content`, so `messages_au` does not fire during active streaming.
    pub fn checkpoint_message_content(
        &self,
        message_id: &str,
        content: &str,
    ) -> Result<(), AppError> {
        let now = Utc::now().to_rfc3339();
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE messages
             SET content = ?1,
                 updated_at = ?2
             WHERE id = ?3",
            params![content, now, message_id],
        )?;
        Ok(())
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

    pub fn get_message_conversation_id(
        &self,
        message_id: &str,
    ) -> Result<Option<String>, AppError> {
        let conn = self.lock_conn()?;
        let conv_id: Option<String> = conn
            .query_row(
                "SELECT conversation_id FROM messages WHERE id = ?1",
                params![message_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(conv_id)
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
    pub fn switch_branch(
        &self,
        conversation_id: &str,
        target_message_id: &str,
    ) -> Result<Vec<Message>, AppError> {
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

    fn row_to_message(
        row: &rusqlite::Row<'_>,
        sibling_ids: Vec<String>,
        sibling_index: usize,
        attachments: Vec<MessageAttachment>,
    ) -> rusqlite::Result<Message> {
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
            sibling_ids,
            sibling_index,
            attachments,
            citations,
        })
    }

    /// Returns the ordered active branch from root to `active_leaf_id` with sibling metadata
    /// using a single query for all messages in the conversation (eliminates N+1 query loops).
    pub fn get_active_branch_messages(
        &self,
        conversation_id: &str,
    ) -> Result<Vec<Message>, AppError> {
        let conn = self.lock_conn()?;
        let active_leaf: Option<String> = conn
            .query_row(
                "SELECT active_leaf_id FROM conversations WHERE id = ?1",
                params![conversation_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();

        let sql = format!(
            "SELECT {MESSAGE_SELECT_COLUMNS}
             FROM messages
             WHERE conversation_id = ?1
             ORDER BY created_at ASC, rowid ASC"
        );
        let mut stmt = conn.prepare(&sql)?;

        let rows = stmt.query_map(params![conversation_id], |row| {
            Self::row_to_message(row, Vec::new(), 0, Vec::new())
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
            let att_rows =
                att_stmt.query_map(params![conversation_id], Self::row_to_message_attachment)?;
            for ar in att_rows {
                let att = ar?;
                att_by_msg
                    .entry(att.message_id.clone())
                    .or_default()
                    .push(att);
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

    /// Bulk-fetches eligible conversations and minimal message rows for JSONL dataset export
    /// in at most two SQLite queries inside a single deferred read transaction.
    pub(crate) fn load_export_dataset_rows(
        &self,
        starred_only: bool,
    ) -> Result<(Vec<ExportConversationRow>, Vec<ExportMessageRow>), AppError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Deferred)?;

        let conv_sql = if starred_only {
            "SELECT c.id, c.system_prompt_override, c.active_leaf_id
             FROM conversations c
             WHERE EXISTS (
                 SELECT 1 FROM messages m
                 WHERE m.conversation_id = c.id AND m.starred = 1
             )
             ORDER BY c.pinned DESC, c.updated_at DESC"
        } else {
            "SELECT c.id, c.system_prompt_override, c.active_leaf_id
             FROM conversations c
             WHERE EXISTS (
                 SELECT 1 FROM messages m
                 WHERE m.conversation_id = c.id
             )
             ORDER BY c.pinned DESC, c.updated_at DESC"
        };

        let mut conversations = Vec::new();
        {
            let mut stmt = tx.prepare(conv_sql)?;
            let rows = stmt.query_map([], |row| {
                Ok(ExportConversationRow {
                    id: row.get(0)?,
                    system_prompt_override: row.get(1)?,
                    active_leaf_id: row.get(2)?,
                })
            })?;
            for row in rows {
                conversations.push(row?);
            }
        }

        if conversations.is_empty() {
            tx.commit()?;
            return Ok((conversations, Vec::new()));
        }

        let msg_sql = if starred_only {
            "SELECT m.id, m.conversation_id, m.parent_id, m.role, m.content, m.starred
             FROM messages m
             WHERE m.conversation_id IN (
                 SELECT DISTINCT conversation_id FROM messages WHERE starred = 1
             )
             ORDER BY m.conversation_id, m.created_at ASC, m.rowid ASC"
        } else {
            "SELECT id, conversation_id, parent_id, role, content, starred
             FROM messages
             ORDER BY conversation_id, created_at ASC, rowid ASC"
        };

        let mut messages = Vec::new();
        {
            let mut stmt = tx.prepare(msg_sql)?;
            let rows = stmt.query_map([], |row| {
                Ok(ExportMessageRow {
                    id: row.get(0)?,
                    conversation_id: row.get(1)?,
                    parent_id: row.get(2)?,
                    role: row.get(3)?,
                    content: row.get(4)?,
                    starred: row.get::<_, i64>(5)? != 0,
                })
            })?;
            for row in rows {
                messages.push(row?);
            }
        }

        tx.commit()?;
        Ok((conversations, messages))
    }

    #[cfg(test)]
    pub(crate) fn count_select_queries<F, T>(&self, f: F) -> (usize, T)
    where
        F: FnOnce(&Database) -> T,
    {
        use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
        use std::sync::atomic::{AtomicUsize, Ordering};

        unsafe extern "C" fn trace_cb(
            mask: c_uint,
            ctx: *mut c_void,
            _p: *mut c_void,
            x: *mut c_void,
        ) -> c_int {
            if mask == rusqlite::ffi::SQLITE_TRACE_STMT as c_uint && !ctx.is_null() && !x.is_null()
            {
                let sql = CStr::from_ptr(x as *const c_char).to_string_lossy();
                let trimmed = sql.trim_start();
                if trimmed.len() >= 6 && trimmed[..6].eq_ignore_ascii_case("SELECT") {
                    let counter = &*(ctx as *const AtomicUsize);
                    counter.fetch_add(1, Ordering::SeqCst);
                }
            }
            0
        }

        struct TraceGuard<'a>(&'a Database);
        impl Drop for TraceGuard<'_> {
            fn drop(&mut self) {
                if let Ok(conn) = self.0.lock_conn() {
                    unsafe {
                        rusqlite::ffi::sqlite3_trace_v2(
                            conn.handle(),
                            0,
                            None,
                            std::ptr::null_mut(),
                        );
                    }
                }
            }
        }

        let counter = Box::new(AtomicUsize::new(0));
        let counter_ptr = (&*counter as *const AtomicUsize) as *mut c_void;
        {
            let conn = self.lock_conn().unwrap();
            unsafe {
                rusqlite::ffi::sqlite3_trace_v2(
                    conn.handle(),
                    rusqlite::ffi::SQLITE_TRACE_STMT as c_uint,
                    Some(trace_cb),
                    counter_ptr,
                );
            }
        }
        let _guard = TraceGuard(self);
        let result = f(self);
        drop(_guard);
        (counter.load(Ordering::SeqCst), result)
    }

    #[cfg(test)]
    pub(crate) fn exec_batch_for_test(&self, sql: &str) {
        let conn = self.lock_conn().unwrap();
        conn.execute_batch(sql).unwrap();
    }

    #[cfg(test)]
    pub(crate) fn explain_query_plan_for_test(&self, sql: &str) -> Vec<String> {
        let conn = self.lock_conn().unwrap();
        let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let rows = stmt.query_map([], |row| row.get::<_, String>(3)).unwrap();
        rows.map(|r| r.unwrap()).collect()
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

        let sql = format!("SELECT {MESSAGE_SELECT_COLUMNS} FROM messages WHERE id = ?1");
        conn.query_row(&sql, params![message_id], |row| {
            Self::row_to_message(row, sibling_ids, sibling_index, attachments)
        })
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

    pub fn search_messages(
        &self,
        raw_query: &str,
        limit: usize,
    ) -> Result<Vec<SearchHit>, AppError> {
        let trimmed = raw_query.trim();
        if trimmed.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }

        let conn = self.lock_conn()?;
        let mut hits = Vec::new();
        let mut seen_conv_title_hits = HashSet::new();
        let fts_query = build_fts5_query(trimmed);

        if let Some(ref fts_query) = fts_query {
            let mut stmt = conn.prepare(
                "SELECT m.id, m.conversation_id, c.title, m.role, m.content, m.created_at
                 FROM messages_fts f
                 JOIN messages m ON m.rowid = f.rowid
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

        // Also match conversation titles via external-content FTS5 (Persian-normalized,
        // ZWNJ- and space-collapsed-tolerant) with a bounded SQLite LIMIT.
        if hits.len() < limit {
            if let Some(ref fts_query) = fts_query {
                let mut stmt = conn.prepare(
                    "SELECT c.id, c.title, c.updated_at
                     FROM conversations_fts f
                     JOIN conversations c ON c.rowid = f.rowid
                     WHERE conversations_fts MATCH ?1
                     ORDER BY c.pinned DESC, c.updated_at DESC
                     LIMIT ?2",
                )?;
                let rows = stmt.query_map(params![fts_query, limit as i64], |r| {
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

    pub fn search_embeddings(
        &self,
        query_vec: &[f32],
        top_k: usize,
    ) -> Result<Vec<VectorSearchHit>, AppError> {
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
        conn.execute("DELETE FROM remote_providers", [])?;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Named Multi-Provider Remote API Profiles
    // -------------------------------------------------------------------------

    fn row_to_remote_provider(row: &rusqlite::Row<'_>) -> rusqlite::Result<RemoteProviderProfile> {
        let format_str: String = row.get(6)?;
        let format = match format_str.as_str() {
            "anthropic_messages" => RemoteApiFormat::AnthropicMessages,
            _ => RemoteApiFormat::OpenAiCompatible,
        };
        Ok(RemoteProviderProfile {
            id: row.get(0)?,
            label: row.get(1)?,
            preset_id: row.get(2)?,
            base_url: row.get(3)?,
            api_key: row.get(4)?,
            default_model: row.get(5)?,
            format,
            created_at: row.get(7)?,
            updated_at: row.get(8)?,
        })
    }

    fn remote_format_str(format: &RemoteApiFormat) -> &'static str {
        match format {
            RemoteApiFormat::OpenAiCompatible => "open_ai_compatible",
            RemoteApiFormat::AnthropicMessages => "anthropic_messages",
        }
    }

    pub fn list_remote_providers(&self) -> Result<Vec<RemoteProviderProfile>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, label, preset_id, base_url, api_key, default_model, format, created_at, updated_at
             FROM remote_providers
             ORDER BY created_at ASC, id ASC",
        )?;
        let rows = stmt.query_map([], Self::row_to_remote_provider)?;
        let mut profiles = Vec::new();
        for row in rows {
            profiles.push(row?);
        }
        Ok(profiles)
    }

    pub fn get_remote_provider(&self, id: &str) -> Result<Option<RemoteProviderProfile>, AppError> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT id, label, preset_id, base_url, api_key, default_model, format, created_at, updated_at
             FROM remote_providers
             WHERE id = ?1",
            params![id],
            Self::row_to_remote_provider,
        )
        .optional()
        .map_err(AppError::from)
    }

    fn upsert_remote_provider_conn(
        conn: &Connection,
        row: &RemoteProviderUpsert<'_>,
    ) -> rusqlite::Result<()> {
        conn.execute(
            "INSERT INTO remote_providers
                (id, label, preset_id, base_url, api_key, default_model, format, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET
                label = excluded.label,
                preset_id = excluded.preset_id,
                base_url = excluded.base_url,
                api_key = excluded.api_key,
                default_model = excluded.default_model,
                format = excluded.format,
                updated_at = excluded.updated_at",
            params![
                row.id,
                row.label,
                row.preset_id,
                row.base_url,
                row.api_key,
                row.default_model,
                row.format_str,
                row.created_at,
                row.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn upsert_remote_provider(
        &self,
        profile: &RemoteProviderProfile,
    ) -> Result<RemoteProviderProfile, AppError> {
        let conn = self.lock_conn()?;
        let format_str = Self::remote_format_str(&profile.format);
        Self::upsert_remote_provider_conn(
            &conn,
            &RemoteProviderUpsert {
                id: &profile.id,
                label: &profile.label,
                preset_id: profile.preset_id.as_deref(),
                base_url: &profile.base_url,
                api_key: profile.api_key.as_deref(),
                default_model: &profile.default_model,
                format_str,
                created_at: &profile.created_at,
                updated_at: &profile.updated_at,
            },
        )?;
        let saved = conn.query_row(
            "SELECT id, label, preset_id, base_url, api_key, default_model, format, created_at, updated_at
             FROM remote_providers
             WHERE id = ?1",
            params![profile.id],
            Self::row_to_remote_provider,
        )?;
        Ok(saved)
    }

    pub fn delete_remote_provider(&self, id: &str) -> Result<bool, AppError> {
        let conn = self.lock_conn()?;
        let affected = conn.execute("DELETE FROM remote_providers WHERE id = ?1", params![id])?;
        Ok(affected > 0)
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

        // `VACUUM INTO` may renumber implicit `rowid`s on tables with TEXT PRIMARY KEY;
        // rebuild external-content FTS5 indexes in the backup file to prevent rowid drift.
        {
            let backup_conn = Connection::open(&tmp_path)?;
            if let Err(err) = backup_conn.execute_batch(
                "INSERT INTO messages_fts(messages_fts) VALUES('rebuild');
                 INSERT INTO conversations_fts(conversations_fts) VALUES('rebuild');
                 INSERT INTO knowledge_sections_fts(knowledge_sections_fts) VALUES('rebuild');",
            ) {
                drop(backup_conn);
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
        let (conversations, messages, model_profiles, mut remote_providers, mut settings) = {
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

            let mut rp_stmt = conn.prepare(
                "SELECT id, label, preset_id, base_url, api_key, default_model, format, created_at, updated_at
                 FROM remote_providers ORDER BY created_at ASC, id ASC",
            )?;
            let rp_rows = rp_stmt.query_map([], Self::row_to_remote_provider)?;
            let mut rps = Vec::new();
            for r in rp_rows {
                rps.push(r?);
            }

            let mut set_stmt = conn.prepare("SELECT key, value_json FROM settings")?;
            let set_rows =
                set_stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            let mut settings_map = serde_json::Map::new();
            for r in set_rows {
                let (k, v) = r?;
                if let Ok(parsed) = serde_json::from_str(&v) {
                    settings_map.insert(k, parsed);
                }
            }

            (convs, msgs, profs, rps, settings_map)
        };

        // Never leak API keys or HF tokens into exported backups
        for rp in &mut remote_providers {
            rp.api_key = None;
        }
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
            remote_providers,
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
            let normalized_title = normalize_title_for_fts_index(&conv.title);
            let inserted = tx.execute(
                "INSERT OR IGNORE INTO conversations
                    (id, title, normalized_title, model_profile_id, system_prompt_override, active_leaf_id,
                     pinned, archived, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    conv.id,
                    conv.title,
                    normalized_title,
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
                messages_imported += 1;
            }
        }

        // Capture any unmigrated legacy `settings.remoteProvider` before overwriting `settings`
        // so legacy-only backup restores can still preserve same-origin keys safely.
        let existing_legacy_rp: Option<(String, Option<String>)> = tx
            .query_row(
                "SELECT value_json FROM settings WHERE key = 'remoteProvider'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
            .and_then(|v| match v {
                serde_json::Value::Object(obj) => {
                    let url = obj
                        .get("baseUrl")
                        .and_then(|x| x.as_str())
                        .map(str::trim)
                        .unwrap_or("")
                        .to_string();
                    let key = obj
                        .get("apiKey")
                        .and_then(|x| x.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    Some((url, key))
                }
                _ => None,
            });

        // Import named remote provider profiles first, skipping blank IDs and preserving
        // existing saved API keys ONLY when the normalized origin (scheme + host + port) matches.
        let mut imported_remote_profiles_count = 0usize;
        let mut first_imported_profile_id: Option<String> = None;
        for profile in &payload.remote_providers {
            let profile_id = profile.id.trim();
            if profile_id.is_empty() {
                continue;
            }
            let base_url = profile.base_url.trim();
            let label = {
                let trimmed = profile.label.trim();
                if trimmed.is_empty() {
                    "Custom Provider"
                } else {
                    trimmed
                }
            };
            let preset_id = profile
                .preset_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| Self::infer_remote_preset_id(profile_id, base_url));
            let incoming_key = profile
                .api_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let resolved_key = if incoming_key.is_some() {
                incoming_key
            } else {
                let existing_row: Option<(Option<String>, String)> = tx
                    .query_row(
                        "SELECT api_key, base_url FROM remote_providers WHERE id = ?1",
                        params![profile_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                match existing_row {
                    Some((existing_key, existing_base_url))
                        if Self::same_remote_origin(&existing_base_url, base_url) =>
                    {
                        existing_key.filter(|s| !s.trim().is_empty())
                    }
                    _ => None,
                }
            };
            let format_str = Self::remote_format_str(&profile.format);
            let created_at = if profile.created_at.trim().is_empty() {
                now.as_str()
            } else {
                profile.created_at.as_str()
            };
            Self::upsert_remote_provider_conn(
                &tx,
                &RemoteProviderUpsert {
                    id: profile_id,
                    label,
                    preset_id: preset_id.as_deref(),
                    base_url,
                    api_key: resolved_key.as_deref(),
                    default_model: profile.default_model.trim(),
                    format_str,
                    created_at,
                    updated_at: &now,
                },
            )?;
            if first_imported_profile_id.is_none() {
                first_imported_profile_id = Some(profile_id.to_string());
            }
            imported_remote_profiles_count += 1;
        }

        let mut settings_imported = 0usize;
        for (key, value) in &payload.settings {
            if key == "hfToken" || key == "remoteProvidersMigrated" {
                continue;
            }
            let mut to_store = value.clone();
            if key == "remoteProvider" {
                if let serde_json::Value::Object(ref mut incoming) = to_store {
                    // For legacy-only backups (no named `remote_providers` array), migrate
                    // the legacy `remoteProvider` object directly into `remote_providers`
                    // while enforcing normalized origin matching before preserving any saved key.
                    if imported_remote_profiles_count == 0 {
                        let legacy_id = incoming
                            .get("id")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .unwrap_or("remote-default")
                            .to_string();
                        let base_url = incoming
                            .get("baseUrl")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .unwrap_or("http://127.0.0.1:11434")
                            .to_string();
                        let label = incoming
                            .get("label")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .unwrap_or("Remote Provider")
                            .to_string();
                        let preset_id = incoming
                            .get("presetId")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .or_else(|| Self::infer_remote_preset_id(&legacy_id, &base_url));
                        let default_model = incoming
                            .get("defaultModel")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .unwrap_or("")
                            .to_string();
                        let format_str = match incoming.get("format").and_then(|v| v.as_str()) {
                            Some("anthropic_messages") => "anthropic_messages",
                            _ => "open_ai_compatible",
                        };
                        let incoming_key = incoming
                            .get("apiKey")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        let resolved_key = if incoming_key.is_some() {
                            incoming_key
                        } else {
                            let existing_row: Option<(Option<String>, String)> = tx
                                .query_row(
                                    "SELECT api_key, base_url FROM remote_providers WHERE id = ?1",
                                    params![legacy_id],
                                    |r| Ok((r.get(0)?, r.get(1)?)),
                                )
                                .optional()?;
                            match existing_row {
                                Some((existing_key, existing_base_url))
                                    if Self::same_remote_origin(&existing_base_url, &base_url) =>
                                {
                                    existing_key.filter(|s| !s.trim().is_empty())
                                }
                                Some(_) => None,
                                None => match existing_legacy_rp.as_ref() {
                                    Some((legacy_url, legacy_key))
                                        if Self::same_remote_origin(legacy_url, &base_url) =>
                                    {
                                        legacy_key.clone()
                                    }
                                    _ => None,
                                },
                            }
                        };

                        Self::upsert_remote_provider_conn(
                            &tx,
                            &RemoteProviderUpsert {
                                id: &legacy_id,
                                label: &label,
                                preset_id: preset_id.as_deref(),
                                base_url: &base_url,
                                api_key: resolved_key.as_deref(),
                                default_model: &default_model,
                                format_str,
                                created_at: &now,
                                updated_at: &now,
                            },
                        )?;
                        if first_imported_profile_id.is_none() {
                            first_imported_profile_id = Some(legacy_id);
                        }
                        imported_remote_profiles_count += 1;
                    }

                    // Never store plaintext API keys in legacy `settings.remoteProvider`
                    incoming.insert("apiKey".to_string(), serde_json::Value::Null);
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

        if imported_remote_profiles_count > 0 {
            tx.execute(
                "INSERT INTO settings (key, value_json, updated_at) VALUES ('remoteProvidersMigrated', 'true', ?1)
                 ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
                params![now],
            )?;

            let current_active: Option<String> = tx
                .query_row(
                    "SELECT value_json FROM settings WHERE key = 'activeRemoteProviderId'",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                .and_then(|v| {
                    v.as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                });

            let active_exists = match current_active.as_deref() {
                Some(active_id) => tx
                    .query_row(
                        "SELECT 1 FROM remote_providers WHERE id = ?1",
                        params![active_id],
                        |r| r.get::<_, i64>(0),
                    )
                    .optional()?
                    .is_some(),
                None => false,
            };

            if !active_exists {
                if let Some(fallback_id) = first_imported_profile_id {
                    let active_json = serde_json::to_string(&fallback_id)?;
                    tx.execute(
                        "INSERT INTO settings (key, value_json, updated_at) VALUES ('activeRemoteProviderId', ?1, ?2)
                         ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
                        params![active_json, now],
                    )?;
                }
            }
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

    pub fn list_generated_images(
        &self,
        limit: usize,
    ) -> Result<Vec<GeneratedImageRecord>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, prompt, enhanced_prompt, negative_prompt, style_preset, model_id,
                    width, height, steps, cfg_scale, seed, generation_ms, file_path,
                    file_size_bytes, created_at
             FROM generated_images
             ORDER BY created_at DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(
            params![limit.clamp(1, 500) as i64],
            Self::row_to_generated_image,
        )?;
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

    pub fn delete_generated_image(
        &self,
        id: &str,
    ) -> Result<Option<GeneratedImageRecord>, AppError> {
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
        let mut stmt =
            conn.prepare("SELECT file_path FROM message_attachments WHERE message_id = ?1")?;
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

    fn row_to_knowledge_collection(
        row: &rusqlite::Row<'_>,
    ) -> rusqlite::Result<KnowledgeCollection> {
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

    fn build_knowledge_collection_query(doc_subquery_where: &str, outer_clause: &str) -> String {
        format!(
            "SELECT {KNOWLEDGE_COLLECTION_SELECT_COLUMNS}
             FROM knowledge_collections c
             LEFT JOIN (
                 SELECT collection_id,
                        COUNT(*) AS doc_cnt,
                        COALESCE(SUM(section_count), 0) AS sec_cnt,
                        COALESCE(SUM(char_count), 0) AS chr_cnt
                 FROM knowledge_documents
                 {doc_subquery_where}
                 GROUP BY collection_id
             ) agg ON agg.collection_id = c.id
             {outer_clause}"
        )
    }

    pub fn list_knowledge_collections(&self) -> Result<Vec<KnowledgeCollection>, AppError> {
        let conn = self.lock_conn()?;
        let sql = Self::build_knowledge_collection_query(
            "",
            "WHERE c.ephemeral_conversation_id IS NULL
             ORDER BY c.updated_at DESC",
        );
        let mut stmt = conn.prepare(&sql)?;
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
        let sql =
            Self::build_knowledge_collection_query("WHERE collection_id = ?1", "WHERE c.id = ?1");
        conn.query_row(&sql, params![id], Self::row_to_knowledge_collection)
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
        // Explicitly delete child rows so `knowledge_sections_ad` fires (ON DELETE CASCADE skips triggers).
        tx.execute(
            "DELETE FROM knowledge_sections WHERE collection_id = ?1",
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

    pub fn update_knowledge_document_modified_ms(
        &self,
        document_id: &str,
        modified_ms: i64,
    ) -> Result<(), AppError> {
        let now = Utc::now().to_rfc3339();
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE knowledge_documents SET modified_ms = ?1, indexed_at = ?2 WHERE id = ?3",
            params![modified_ms, now, document_id],
        )?;
        Ok(())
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

        let file_name_norm =
            normalize_for_fts_index(&format!("{} {}", doc.file_name, doc.relative_path));

        for sec in &doc.sections {
            let sec_id = Uuid::new_v4().to_string();
            let heading_norm = normalize_for_fts_index(&sec.heading);
            let content_norm = normalize_for_fts_index(&sec.content);
            tx.execute(
                "INSERT INTO knowledge_sections
                    (id, document_id, collection_id, ordinal, heading, content, char_count,
                     file_name_norm, heading_norm, content_norm)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    sec_id,
                    doc_id,
                    collection_id,
                    sec.ordinal as i64,
                    sec.heading,
                    sec.content,
                    sec.char_count as i64,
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
        // Explicitly delete child rows so `knowledge_sections_ad` fires (ON DELETE CASCADE skips triggers).
        tx.execute(
            "DELETE FROM knowledge_sections WHERE document_id = ?1",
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

    const SQL_EPHEMERAL_COLLECTION_ID_FOR_CONVERSATION: &'static str = "SELECT id
         FROM knowledge_collections
         WHERE ephemeral_conversation_id = ?1
         ORDER BY updated_at DESC
         LIMIT 1";

    const SQL_EPHEMERAL_COLLECTION_ROW_FOR_CONVERSATION: &'static str =
        "SELECT id, name, description, source_folder, created_at, updated_at
         FROM knowledge_collections
         WHERE ephemeral_conversation_id = ?1
         ORDER BY updated_at DESC
         LIMIT 1";

    const SQL_EPHEMERAL_COLLECTION_ROW_BY_ID: &'static str =
        "SELECT id, name, description, source_folder, created_at, updated_at, ephemeral_conversation_id
         FROM knowledge_collections
         WHERE id = ?1 AND ephemeral_conversation_id IS NOT NULL";

    const SQL_KNOWLEDGE_DOCUMENTS_AGG_FOR_COLLECTION: &'static str = "SELECT COUNT(*) AS doc_cnt,
                COALESCE(SUM(section_count), 0) AS sec_cnt,
                COALESCE(SUM(char_count), 0) AS chr_cnt
         FROM knowledge_documents
         WHERE collection_id = ?1";

    fn aggregate_knowledge_documents_for_collection(
        conn: &Connection,
        collection_id: &str,
    ) -> Result<(usize, usize, usize), AppError> {
        let (doc_cnt, sec_cnt, chr_cnt): (i64, i64, i64) = conn.query_row(
            Self::SQL_KNOWLEDGE_DOCUMENTS_AGG_FOR_COLLECTION,
            params![collection_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        Ok((
            doc_cnt.max(0) as usize,
            sec_cnt.max(0) as usize,
            chr_cnt.max(0) as usize,
        ))
    }

    /// Returns an existing ephemeral conversation-scoped collection or creates a new hidden one.
    /// Hidden collections have `ephemeral_conversation_id IS NOT NULL` so they never appear
    /// in the user's permanent Knowledge Base list.
    pub fn get_or_create_ephemeral_collection(
        &self,
        conversation_id: Option<&str>,
        existing_collection_id: Option<&str>,
    ) -> Result<KnowledgeCollection, AppError> {
        if let Some(conv_id) = conversation_id.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(existing) = self.get_ephemeral_collection_for_conversation(conv_id)? {
                return Ok(existing);
            }
        }
        if let Some(col_id) = existing_collection_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            // Strictly require `ephemeral_conversation_id IS NOT NULL` so permanent
            // Knowledge Base collections can never be reused or mutated as ephemeral indexes.
            let conn = self.lock_conn()?;
            let existing = conn
                .query_row(
                    Self::SQL_EPHEMERAL_COLLECTION_ROW_BY_ID,
                    params![col_id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, Option<String>>(3)?,
                            row.get::<_, String>(4)?,
                            row.get::<_, String>(5)?,
                            row.get::<_, String>(6)?,
                        ))
                    },
                )
                .optional()?;
            if let Some((
                id,
                name,
                description,
                source_folder,
                created_at,
                updated_at,
                existing_eph_key,
            )) = existing
            {
                let target_conv = conversation_id.map(str::trim).filter(|s| !s.is_empty());
                let scope_matches = match target_conv {
                    None => existing_eph_key.starts_with("pending:"),
                    Some(cid) => {
                        existing_eph_key == cid || existing_eph_key.starts_with("pending:")
                    }
                };
                if scope_matches {
                    let (document_count, section_count, total_chars) =
                        Self::aggregate_knowledge_documents_for_collection(&conn, &id)?;
                    return Ok(KnowledgeCollection {
                        id,
                        name,
                        description,
                        source_folder,
                        document_count,
                        section_count,
                        total_chars,
                        created_at,
                        updated_at,
                    });
                }
            }
        }

        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let ephemeral_key = conversation_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("pending:{id}"));
        let name = "Chat Attachment".to_string();
        let desc = "Ephemeral conversation-scoped document retrieval index".to_string();

        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO knowledge_collections
                (id, name, description, source_folder, ephemeral_conversation_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, NULL, ?4, ?5, ?6)",
            params![id, name, desc, ephemeral_key, now, now],
        )?;

        Ok(KnowledgeCollection {
            id,
            name,
            description: desc,
            source_folder: None,
            document_count: 0,
            section_count: 0,
            total_chars: 0,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn get_ephemeral_collection_id_for_conversation(
        &self,
        conversation_id: &str,
    ) -> Result<Option<String>, AppError> {
        let conn = self.lock_conn()?;
        conn.query_row(
            Self::SQL_EPHEMERAL_COLLECTION_ID_FOR_CONVERSATION,
            params![conversation_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn get_ephemeral_collection_for_conversation(
        &self,
        conversation_id: &str,
    ) -> Result<Option<KnowledgeCollection>, AppError> {
        let conn = self.lock_conn()?;
        let base = conn
            .query_row(
                Self::SQL_EPHEMERAL_COLLECTION_ROW_FOR_CONVERSATION,
                params![conversation_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                    ))
                },
            )
            .optional()?;
        let Some((id, name, description, source_folder, created_at, updated_at)) = base else {
            return Ok(None);
        };
        let (document_count, section_count, total_chars) =
            Self::aggregate_knowledge_documents_for_collection(&conn, &id)?;
        Ok(Some(KnowledgeCollection {
            id,
            name,
            description,
            source_folder,
            document_count,
            section_count,
            total_chars,
            created_at,
            updated_at,
        }))
    }

    pub fn bind_ephemeral_collection_to_conversation(
        &self,
        collection_id: &str,
        conversation_id: &str,
    ) -> Result<(), AppError> {
        let now = Utc::now().to_rfc3339();
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE knowledge_collections
             SET ephemeral_conversation_id = ?1, updated_at = ?2
             WHERE id = ?3 AND ephemeral_conversation_id IS NOT NULL",
            params![conversation_id, now, collection_id],
        )?;
        Ok(())
    }

    pub fn delete_ephemeral_collections_for_conversation(
        &self,
        conversation_id: &str,
    ) -> Result<(), AppError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        Self::delete_ephemeral_collections_in_tx(&tx, conversation_id)?;
        tx.commit()?;
        Ok(())
    }

    /// Removes an ephemeral chat document and its FTS5 rows; if its parent ephemeral
    /// collection has no remaining documents, removes the empty ephemeral collection as well.
    /// Rejects attempts to delete documents belonging to permanent Knowledge Base collections.
    pub fn delete_ephemeral_document(&self, document_id: &str) -> Result<(), AppError> {
        let now = Utc::now().to_rfc3339();
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        let col_info: Option<(String, Option<String>)> = tx
            .query_row(
                "SELECT d.collection_id, c.ephemeral_conversation_id
                 FROM knowledge_documents d
                 INNER JOIN knowledge_collections c ON c.id = d.collection_id
                 WHERE d.id = ?1",
                params![document_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;

        let Some((cid, ephemeral_conv_id)) = col_info else {
            return Ok(());
        };
        if ephemeral_conv_id.is_none() {
            return Err(AppError::InvalidInput(
                "امکان حذف سند پایگاه دانش دائمی از طریق مسیر پیوست موقت وجود ندارد.".into(),
            ));
        }

        // Delete `knowledge_sections` explicitly before parent rows so `knowledge_sections_ad` fires.
        tx.execute(
            "DELETE FROM knowledge_sections WHERE document_id = ?1",
            params![document_id],
        )?;
        tx.execute(
            "DELETE FROM knowledge_documents WHERE id = ?1",
            params![document_id],
        )?;

        let remaining: i64 = tx.query_row(
            "SELECT COUNT(*) FROM knowledge_documents WHERE collection_id = ?1",
            params![cid],
            |r| r.get(0),
        )?;
        if remaining == 0 {
            tx.execute(
                "DELETE FROM knowledge_sections WHERE collection_id = ?1",
                params![cid],
            )?;
            tx.execute(
                "DELETE FROM knowledge_collections WHERE id = ?1",
                params![cid],
            )?;
        } else {
            tx.execute(
                "UPDATE knowledge_collections SET updated_at = ?1 WHERE id = ?2",
                params![now, cid],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    #[cfg(test)]
    pub fn verify_fts5_integrity(&self) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO messages_fts(messages_fts) VALUES('integrity-check')",
            [],
        )?;
        conn.execute(
            "INSERT INTO conversations_fts(conversations_fts) VALUES('integrity-check')",
            [],
        )?;
        conn.execute(
            "INSERT INTO knowledge_sections_fts(knowledge_sections_fts) VALUES('integrity-check')",
            [],
        )?;
        Ok(())
    }

    pub fn list_ephemeral_documents_for_conversation(
        &self,
        conversation_id: &str,
    ) -> Result<Vec<KnowledgeDocument>, AppError> {
        let Some(col_id) = self.get_ephemeral_collection_id_for_conversation(conversation_id)?
        else {
            return Ok(Vec::new());
        };
        self.list_knowledge_documents(&col_id)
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

    pub fn list_opening_sections_for_collection(
        &self,
        collection_id: &str,
    ) -> Result<Vec<KnowledgeOpeningSectionRow>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT d.id, d.file_name, d.relative_path, s.heading, s.content
             FROM knowledge_documents d
             INNER JOIN knowledge_sections s
                 ON s.document_id = d.id AND s.ordinal = 0
             WHERE d.collection_id = ?1
             ORDER BY d.relative_path ASC",
        )?;
        let rows = stmt.query_map(params![collection_id], |r| {
            Ok(KnowledgeOpeningSectionRow {
                document_id: r.get(0)?,
                file_name: r.get(1)?,
                relative_path: r.get(2)?,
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

    pub fn get_adjacent_knowledge_sections_batch(
        &self,
        keys: &[(&str, usize)],
    ) -> Result<HashMap<(String, usize), AdjacentKnowledgeSection>, AppError> {
        if keys.is_empty() {
            return Ok(HashMap::new());
        }

        let mut unique_keys: Vec<(&str, usize)> = Vec::with_capacity(keys.len());
        let mut seen: HashSet<(&str, usize)> = HashSet::with_capacity(keys.len());
        for &(doc_id, ordinal) in keys {
            if seen.insert((doc_id, ordinal)) {
                unique_keys.push((doc_id, ordinal));
            }
        }

        let conn = self.lock_conn()?;
        let mut out: HashMap<(String, usize), AdjacentKnowledgeSection> =
            HashMap::with_capacity(unique_keys.len());

        // Chunk at 400 pairs (800 bind parameters) to stay well within SQLite parameter limits;
        // Mode B passes at most 12 pairs (24 bind parameters), executing in a single query.
        for chunk in unique_keys.chunks(400) {
            let mut sql = String::from(
                "SELECT document_id, ordinal, id, heading, content
                 FROM knowledge_sections
                 WHERE ",
            );
            let mut bind_values: Vec<rusqlite::types::Value> = Vec::with_capacity(chunk.len() * 2);
            for (idx, &(doc_id, ordinal)) in chunk.iter().enumerate() {
                if idx > 0 {
                    sql.push_str(" OR ");
                }
                let p1 = idx * 2 + 1;
                let p2 = idx * 2 + 2;
                sql.push_str(&format!("(document_id = ?{p1} AND ordinal = ?{p2})"));
                bind_values.push(rusqlite::types::Value::Text(doc_id.to_string()));
                bind_values.push(rusqlite::types::Value::Integer(ordinal as i64));
            }

            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(bind_values.iter()), |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?.max(0) as usize,
                    AdjacentKnowledgeSection {
                        id: r.get(2)?,
                        heading: r.get(3)?,
                        content: r.get(4)?,
                    },
                ))
            })?;
            for r in rows {
                let (doc_id, ordinal, section) = r?;
                out.insert((doc_id, ordinal), section);
            }
        }

        Ok(out)
    }

    /// Internal collection-scoped FTS5 BM25 search for prompt grounding that retains full
    /// `s.content` to avoid per-hit follow-up queries without altering IPC `KnowledgeSearchHit`.
    pub fn search_knowledge_sections_for_grounding(
        &self,
        collection_id: &str,
        raw_query: &str,
        limit: usize,
    ) -> Result<Vec<KnowledgeGroundingSearchHit>, AppError> {
        let Some(fts_query) = build_knowledge_bm25_query(raw_query) else {
            return Ok(Vec::new());
        };
        let conn = self.lock_conn()?;
        let cap = limit.clamp(1, 50) as i64;

        let mut stmt = conn.prepare(
            "SELECT s.id, s.document_id, d.file_name, d.relative_path,
                    s.heading, s.content, s.ordinal,
                    bm25(knowledge_sections_fts, 4.0, 2.5, 1.0) AS score
             FROM knowledge_sections_fts f
             INNER JOIN knowledge_sections s ON s.rowid = f.rowid
             INNER JOIN knowledge_documents d ON d.id = s.document_id
             WHERE s.collection_id = ?1 AND knowledge_sections_fts MATCH ?2
             ORDER BY score ASC
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![collection_id, fts_query, cap], |row| {
            Ok(KnowledgeGroundingSearchHit {
                section_id: row.get(0)?,
                document_id: row.get(1)?,
                file_name: row.get(2)?,
                relative_path: row.get(3)?,
                heading: row.get(4)?,
                content: row.get(5)?,
                ordinal: row.get::<_, i64>(6)?.max(0) as usize,
                rank: row.get(7)?,
            })
        })?;
        let mut hits = Vec::new();
        for r in rows {
            hits.push(r?);
        }
        Ok(hits)
    }

    pub fn get_knowledge_section_content(
        &self,
        section_id: &str,
    ) -> Result<Option<String>, AppError> {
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

    fn row_to_knowledge_search_hit(
        row: &rusqlite::Row<'_>,
        raw_query: &str,
    ) -> rusqlite::Result<KnowledgeSearchHit> {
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
            let sql = format!(
                "{KNOWLEDGE_SEARCH_SELECT_FROM}
                 WHERE s.collection_id = ?1 AND knowledge_sections_fts MATCH ?2
                 ORDER BY score ASC
                 LIMIT ?3"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params![cid, fts_query, cap], |row| {
                Self::row_to_knowledge_search_hit(row, raw_query)
            })?;
            for r in rows {
                hits.push(r?);
            }
        } else {
            let sql = format!(
                "{KNOWLEDGE_SEARCH_SELECT_FROM}
                 INNER JOIN knowledge_collections c ON c.id = d.collection_id
                 WHERE c.ephemeral_conversation_id IS NULL AND knowledge_sections_fts MATCH ?1
                 ORDER BY score ASC
                 LIMIT ?2"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params![fts_query, cap], |row| {
                Self::row_to_knowledge_search_hit(row, raw_query)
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
        type BuiltinAssistantSpec = (
            &'static str,
            &'static str,
            &'static str,
            &'static str,
            &'static str,
            &'static str,
            &'static str,
            f32,
            f32,
        );
        let now = "2026-01-01T00:00:00Z";
        let builtins: [BuiltinAssistantSpec; 4] = [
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

    pub fn upsert_assistant(
        &self,
        persona: &AssistantPersona,
    ) -> Result<AssistantPersona, AppError> {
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

/// Normalizes a conversation title for `conversations_fts` indexing by combining
/// `normalize_for_fts_index` with adjacent normalized word bigrams (`words[i] + words[i+1]`)
/// and a full space-collapsed normalized form so space-collapsed Persian queries (e.g.
/// `"کتابهای"` / `"میخواهم"`) match at any offset in a multi-word title (e.g.
/// `"راهنمای کتاب های فارسی"`).
fn normalize_title_for_fts_index(title: &str) -> String {
    let base = normalize_for_fts_index(title);
    if base.trim().is_empty() {
        return String::new();
    }

    let plain = normalize_for_fts_index(&title.replace(ZWNJ, " "));
    let words: Vec<&str> = plain
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|w| !w.is_empty())
        .collect();

    let mut seen: std::collections::HashSet<String> =
        base.split_whitespace().map(String::from).collect();
    let mut extras = Vec::new();

    for pair in words.windows(2) {
        let bigram = format!("{}{}", pair[0], pair[1]);
        if !bigram.is_empty() && seen.insert(bigram.clone()) {
            extras.push(bigram);
        }
    }

    let collapsed: String = words.concat();
    if !collapsed.is_empty() && collapsed != base && seen.insert(collapsed.clone()) {
        extras.push(collapsed);
    }

    if extras.is_empty() {
        base
    } else {
        format!("{base} {}", extras.join(" "))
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
                '\u{0643}' => '\u{06A9}',              // Arabic Kaf -> Persian Keheh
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
        let conv = db
            .create_conversation(Some("تست جستجو".into()), None, None)
            .unwrap();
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
        let u1 = db
            .insert_message(&conv.id, None, "user", "سلام", None, 2, 0.0)
            .unwrap();
        let a1 = db
            .insert_message(
                &conv.id,
                Some(&u1.id),
                "assistant",
                "پاسخ اول",
                None,
                5,
                20.0,
            )
            .unwrap();
        let a2 = db
            .insert_message(
                &conv.id,
                Some(&u1.id),
                "assistant",
                "پاسخ دوم",
                None,
                6,
                25.0,
            )
            .unwrap();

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
        db.store_embedding("doc", "d1", "حافظ شیرازی", &[1.0, 0.0, 0.0], "bge-m3")
            .unwrap();
        db.store_embedding("doc", "d2", "سعدی شیرازی", &[0.0, 1.0, 0.0], "bge-m3")
            .unwrap();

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
        let c1 = db
            .create_conversation(Some("فعال".into()), None, None)
            .unwrap();
        let c2 = db
            .create_conversation(Some("بایگانی".into()), None, None)
            .unwrap();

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

        let conv = db
            .create_conversation(Some("تنظیمات".into()), None, None)
            .unwrap();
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
        let conv = db
            .create_conversation(Some("حذف پیام".into()), None, None)
            .unwrap();

        let u1 = db
            .insert_message(&conv.id, None, "user", "سوال اول منحصر‌به‌فرد", None, 4, 0.0)
            .unwrap();
        let a1 = db
            .insert_message(
                &conv.id,
                Some(&u1.id),
                "assistant",
                "پاسخ میانی اختصاصی",
                None,
                5,
                20.0,
            )
            .unwrap();
        let u2 = db
            .insert_message(&conv.id, Some(&a1.id), "user", "سوال دوم", None, 3, 0.0)
            .unwrap();
        let a2_first = db
            .insert_message(
                &conv.id,
                Some(&u2.id),
                "assistant",
                "پاسخ شاخه اول",
                None,
                4,
                20.0,
            )
            .unwrap();
        let a2_second = db
            .insert_message(
                &conv.id,
                Some(&u2.id),
                "assistant",
                "پاسخ شاخه دوم ویژه",
                None,
                4,
                20.0,
            )
            .unwrap();

        assert_eq!(db.search_messages("اختصاصی", 10).unwrap().len(), 1);

        // 1. Delete interior message `a1` -> `u2` must re-parent to `u1`, active leaf stays `a2_second`
        db.delete_message(&a1.id).unwrap();
        assert_eq!(db.search_messages("اختصاصی", 10).unwrap().len(), 0);
        let branch = db.get_active_branch_messages(&conv.id).unwrap();
        let ids: Vec<&str> = branch.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![u1.id.as_str(), u2.id.as_str(), a2_second.id.as_str()]
        );
        assert_eq!(branch[1].parent_id.as_deref(), Some(u1.id.as_str()));

        // 2. Delete active leaf `a2_second` which has sibling `a2_first` -> active leaf switches to `a2_first`
        db.delete_message(&a2_second.id).unwrap();
        assert_eq!(db.search_messages("ویژه", 10).unwrap().len(), 0);
        let branch = db.get_active_branch_messages(&conv.id).unwrap();
        let ids: Vec<&str> = branch.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![u1.id.as_str(), u2.id.as_str(), a2_first.id.as_str()]
        );

        // 3. Delete active leaf `a2_first` (no remaining siblings) -> active leaf moves up to `u2`
        db.delete_message(&a2_first.id).unwrap();
        let branch = db.get_active_branch_messages(&conv.id).unwrap();
        let ids: Vec<&str> = branch.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec![u1.id.as_str(), u2.id.as_str()]);

        // 4. Delete remaining messages -> active_leaf_id becomes None
        db.delete_message(&u2.id).unwrap();
        db.delete_message(&u1.id).unwrap();
        assert!(db.get_active_branch_messages(&conv.id).unwrap().is_empty());
        assert_eq!(
            db.get_conversation(&conv.id)
                .unwrap()
                .unwrap()
                .active_leaf_id,
            None
        );
    }

    #[test]
    fn clear_conversation_messages_and_settings_reset_and_counts() {
        let db = Database::open_in_memory().unwrap();
        let c1 = db
            .create_conversation(Some("چت اول".into()), None, None)
            .unwrap();
        let u1 = db
            .insert_message(&c1.id, None, "user", "کلیدواژه پاک‌شدنی", None, 3, 0.0)
            .unwrap();
        let a1 = db
            .insert_message(
                &c1.id,
                Some(&u1.id),
                "assistant",
                "پاسخ ستاره‌دار",
                None,
                4,
                25.0,
            )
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
        assert_eq!(
            db.get_conversation(&c1.id).unwrap().unwrap().active_leaf_id,
            None
        );

        db.set_setting("theme", &serde_json::json!("dark")).unwrap();
        db.set_setting("fontScale", &serde_json::json!("lg"))
            .unwrap();
        assert_eq!(db.get_all_settings().unwrap().len(), 2);

        db.reset_all_settings().unwrap();
        assert!(db.get_all_settings().unwrap().is_empty());
    }

    #[test]
    fn recovers_gracefully_by_quarantining_corrupt_sqlite_file() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("fyby.db");
        std::fs::write(
            &db_path,
            b"NOT A VALID SQLITE FILE CORRUPT BYTES 1234567890",
        )
        .unwrap();

        let db = Database::open(&db_path).unwrap();
        let quarantined = db
            .recovered_from_corrupt()
            .expect("expected corrupt database quarantine path");
        assert!(std::path::Path::new(quarantined).exists());

        // Fresh database must be fully functional
        let conv = db
            .create_conversation(Some("پس از بازیابی".into()), None, None)
            .unwrap();
        assert_eq!(db.list_conversations(false).unwrap().len(), 1);
        assert_eq!(
            db.get_conversation(&conv.id).unwrap().unwrap().title,
            "پس از بازیابی"
        );
    }

    #[test]
    fn search_centers_snippets_around_match_and_finds_conversation_titles() {
        let db = Database::open_in_memory().unwrap();
        let long_prefix = "مقدمه طولانی برای آزمایش استخراج بخش میانی متن. ".repeat(10);
        let content = format!("{long_prefix}کلیدواژه شاهنامه فردوسی اینجا قرار دارد.");

        let c1 = db
            .create_conversation(Some("ادبیات".into()), None, None)
            .unwrap();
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
            .create_conversation(
                Some("شاخه‌های گفت‌وگو".into()),
                None,
                Some("پرامپت خاص".into()),
            )
            .unwrap();
        db1.set_conversation_pinned(&conv.id, true).unwrap();
        let u1 = db1
            .insert_message(&conv.id, None, "user", "سوال اول", None, 2, 0.0)
            .unwrap();
        let a1 = db1
            .insert_message(
                &conv.id,
                Some(&u1.id),
                "assistant",
                "پاسخ یکم",
                None,
                3,
                20.0,
            )
            .unwrap();
        let a2 = db1
            .insert_message(
                &conv.id,
                Some(&u1.id),
                "assistant",
                "پاسخ دوم ویژه",
                None,
                3,
                22.0,
            )
            .unwrap();
        db1.toggle_star_message(&a1.id, true).unwrap();
        db1.set_setting(
            "remoteProvider",
            &serde_json::json!({ "baseUrl": "https://api.openai.com", "apiKey": "sk-secret-original" }),
        )
        .unwrap();
        db1.set_setting("hfToken", &serde_json::json!("hf_secret_token"))
            .unwrap();
        db1.set_setting("fontScale", &serde_json::json!("lg"))
            .unwrap();

        // 1. Hot SQLite backup via VACUUM INTO
        let sqlite_backup = tmp.path().join("hot_backup.db");
        db1.backup_to_file(&sqlite_backup).unwrap();
        let reopened_backup = Database::open(&sqlite_backup).unwrap();
        assert_eq!(reopened_backup.get_db_counts().unwrap(), (1, 3, 1));
        assert!(
            reopened_backup
                .get_conversation(&conv.id)
                .unwrap()
                .unwrap()
                .pinned
        );

        // 2. Full JSON backup must redact API key & hfToken
        let json_backup = tmp.path().join("full_backup.json");
        let export_res = db1.export_full_backup_json(&json_backup).unwrap();
        assert_eq!(export_res.conversations, 1);
        assert_eq!(export_res.messages, 3);
        let raw_json = std::fs::read_to_string(&json_backup).unwrap();
        assert!(!raw_json.contains("sk-secret-original"));
        assert!(!raw_json.contains("hf_secret_token"));

        // 3. Import into a second DB that already has a same-origin API key must preserve branches, FTS5, and existing API key
        let db2 = Database::open(&tmp.path().join("dest.db")).unwrap();
        db2.set_setting(
            "remoteProvider",
            &serde_json::json!({ "baseUrl": "https://api.openai.com", "apiKey": "sk-keep-me" }),
        )
        .unwrap();
        let import_res = db2.import_full_backup_json(&json_backup).unwrap();
        assert_eq!(import_res.conversations_imported, 1);
        assert_eq!(import_res.messages_imported, 3);

        // Re-importing same backup is merge-safe (skips existing conv)
        let import_again = db2.import_full_backup_json(&json_backup).unwrap();
        assert_eq!(import_again.conversations_imported, 0);
        assert_eq!(import_again.conversations_skipped, 1);

        // Branching tree + FTS5 + migrated same-origin API key intact; legacy settings key scrubbed
        let active = db2.get_active_branch_messages(&conv.id).unwrap();
        assert_eq!(active.len(), 2);
        assert_eq!(active[1].id, a2.id);
        assert_eq!(active[1].sibling_ids.len(), 2);
        assert_eq!(db2.search_messages("ویژه", 5).unwrap().len(), 1);
        let rp = db2.get_setting("remoteProvider").unwrap().unwrap();
        assert!(rp["apiKey"].is_null());
        let migrated_rp = db2.get_remote_provider("remote-default").unwrap().unwrap();
        assert_eq!(migrated_rp.api_key.as_deref(), Some("sk-keep-me"));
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
            .create_knowledge_collection(
                "مستندات فنی",
                Some("اسناد معماری"),
                Some(&tmp.path().to_string_lossy()),
            )
            .unwrap();

        let doc1 = crate::knowledge::extract_document_from_path(&md_path, Some("architecture.md"))
            .unwrap();
        let doc2 =
            crate::knowledge::extract_document_from_path(&code_path, Some("engine.rs")).unwrap();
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
        let grounding_full =
            crate::knowledge::build_knowledge_grounding(&db, &col.id, "معماری چیست؟", None, 16384)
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
        let doc3 =
            crate::knowledge::extract_document_from_path(&big_path, Some("handbook.md")).unwrap();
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
        let conv = db
            .create_conversation(Some("تحلیل سند".into()), None, None)
            .unwrap();
        let attached = db
            .set_conversation_knowledge_collection(&conv.id, Some(&col.id))
            .unwrap();
        assert_eq!(
            attached.knowledge_collection_id.as_deref(),
            Some(col.id.as_str())
        );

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
            args: vec![
                "-y".into(),
                "@modelcontextprotocol/server-filesystem".into(),
            ],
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

    fn assert_db_and_fts_integrity(db: &Database) {
        let conn = db.lock_conn().unwrap();
        let integrity: String = conn
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            integrity, "ok",
            "PRAGMA integrity_check failed: {integrity}"
        );
        conn.execute(
            "INSERT INTO messages_fts(messages_fts) VALUES('integrity-check')",
            [],
        )
        .expect("messages_fts integrity-check failed");
        conn.execute(
            "INSERT INTO knowledge_sections_fts(knowledge_sections_fts) VALUES('integrity-check')",
            [],
        )
        .expect("knowledge_sections_fts integrity-check failed");
        conn.execute(
            "INSERT INTO conversations_fts(conversations_fts) VALUES('integrity-check')",
            [],
        )
        .expect("conversations_fts integrity-check failed");
    }

    #[test]
    fn migrates_legacy_standalone_fts5_tables_and_backfills_knowledge_columns_idempotently() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("legacy_fts5.db");

        // Build a legacy database with standalone FTS5 tables and no normalized columns on knowledge_sections
        {
            let raw = Connection::open(&db_path).unwrap();
            raw.execute_batch(
                "PRAGMA foreign_keys = ON;
                 CREATE TABLE conversations (
                     id TEXT PRIMARY KEY,
                     title TEXT NOT NULL,
                     model_profile_id TEXT,
                     system_prompt_override TEXT,
                     active_leaf_id TEXT,
                     knowledge_collection_id TEXT,
                     pinned INTEGER NOT NULL DEFAULT 0,
                     archived INTEGER NOT NULL DEFAULT 0,
                     created_at TEXT NOT NULL,
                     updated_at TEXT NOT NULL
                 );
                 CREATE TABLE messages (
                     id TEXT PRIMARY KEY,
                     conversation_id TEXT NOT NULL,
                     parent_id TEXT,
                     role TEXT NOT NULL,
                     content TEXT NOT NULL,
                     normalized_content TEXT NOT NULL,
                     model_id TEXT,
                     citations_json TEXT,
                     starred INTEGER NOT NULL DEFAULT 0,
                     edited INTEGER NOT NULL DEFAULT 0,
                     token_count INTEGER NOT NULL DEFAULT 0,
                     tokens_per_sec REAL NOT NULL DEFAULT 0.0,
                     created_at TEXT NOT NULL,
                     updated_at TEXT NOT NULL,
                     FOREIGN KEY (conversation_id) REFERENCES conversations(id) ON DELETE CASCADE
                 );
                 CREATE VIRTUAL TABLE messages_fts USING fts5(
                     message_id UNINDEXED,
                     conversation_id UNINDEXED,
                     content_norm,
                     tokenize = 'unicode61 remove_diacritics 2'
                 );
                 CREATE TABLE knowledge_collections (
                     id TEXT PRIMARY KEY,
                     name TEXT NOT NULL,
                     description TEXT NOT NULL DEFAULT '',
                     source_folder TEXT,
                     created_at TEXT NOT NULL,
                     updated_at TEXT NOT NULL
                 );
                 CREATE TABLE knowledge_documents (
                     id TEXT PRIMARY KEY,
                     collection_id TEXT NOT NULL,
                     file_name TEXT NOT NULL,
                     relative_path TEXT NOT NULL,
                     source_path TEXT NOT NULL,
                     file_kind TEXT NOT NULL DEFAULT 'text',
                     size_bytes INTEGER NOT NULL DEFAULT 0,
                     char_count INTEGER NOT NULL DEFAULT 0,
                     section_count INTEGER NOT NULL DEFAULT 0,
                     content_hash TEXT NOT NULL,
                     modified_ms INTEGER NOT NULL DEFAULT 0,
                     indexed_at TEXT NOT NULL,
                     FOREIGN KEY (collection_id) REFERENCES knowledge_collections(id) ON DELETE CASCADE
                 );
                 CREATE TABLE knowledge_sections (
                     id TEXT PRIMARY KEY,
                     document_id TEXT NOT NULL,
                     collection_id TEXT NOT NULL,
                     ordinal INTEGER NOT NULL,
                     heading TEXT NOT NULL DEFAULT '',
                     content TEXT NOT NULL,
                     char_count INTEGER NOT NULL DEFAULT 0,
                     FOREIGN KEY (document_id) REFERENCES knowledge_documents(id) ON DELETE CASCADE,
                     FOREIGN KEY (collection_id) REFERENCES knowledge_collections(id) ON DELETE CASCADE
                 );
                 CREATE VIRTUAL TABLE knowledge_sections_fts USING fts5(
                     section_id UNINDEXED,
                     document_id UNINDEXED,
                     collection_id UNINDEXED,
                     file_name_norm,
                     heading_norm,
                     content_norm,
                     tokenize = 'unicode61 remove_diacritics 2'
                 );",
            )
            .unwrap();

            let msg_content = "می‌خواهم کتاب‌های قدیمی شاهنامه را بررسی کنم.";
            let msg_norm = normalize_for_fts_index(msg_content);
            raw.execute(
                "INSERT INTO conversations (id, title, created_at, updated_at)
                 VALUES ('c-legacy', 'گفت‌وگوی قدیمی', '2025-01-01T00:00:00Z', '2025-01-01T00:00:00Z')",
                [],
            )
            .unwrap();
            raw.execute(
                "INSERT INTO messages (id, conversation_id, role, content, normalized_content, created_at, updated_at)
                 VALUES ('m-legacy', 'c-legacy', 'user', ?1, ?2, '2025-01-01T00:00:01Z', '2025-01-01T00:00:01Z')",
                params![msg_content, msg_norm],
            )
            .unwrap();
            raw.execute(
                "INSERT INTO messages_fts (message_id, conversation_id, content_norm)
                 VALUES ('m-legacy', 'c-legacy', ?1)",
                params![msg_norm],
            )
            .unwrap();

            raw.execute(
                "INSERT INTO knowledge_collections (id, name, description, created_at, updated_at)
                 VALUES ('col-1', 'مستندات', '', '2025-01-01T00:00:00Z', '2025-01-01T00:00:00Z')",
                [],
            )
            .unwrap();
            raw.execute(
                "INSERT INTO knowledge_documents
                    (id, collection_id, file_name, relative_path, source_path, file_kind, size_bytes, char_count, section_count, content_hash, modified_ms, indexed_at)
                 VALUES ('doc-1', 'col-1', 'قالیبافی.md', 'docs/قالیبافی.md', '/tmp/قالیبافی.md', 'markdown', 100, 80, 1, 'h1', 0, '2025-01-01T00:00:00Z')",
                [],
            )
            .unwrap();
            raw.execute(
                "INSERT INTO knowledge_sections (id, document_id, collection_id, ordinal, heading, content, char_count)
                 VALUES ('sec-1', 'doc-1', 'col-1', 0, 'طراحی ترنج کاشان', 'رنگ‌های لاجوردی و فیروزه‌ای با نخ پشمی دست‌ریس.', 48)",
                [],
            )
            .unwrap();
            raw.execute(
                "INSERT INTO knowledge_sections_fts (section_id, document_id, collection_id, file_name_norm, heading_norm, content_norm)
                 VALUES ('sec-1', 'doc-1', 'col-1', ?1, ?2, ?3)",
                params![
                    normalize_for_fts_index("قالیبافی.md docs/قالیبافی.md"),
                    normalize_for_fts_index("طراحی ترنج کاشان"),
                    normalize_for_fts_index("رنگ‌های لاجوردی و فیروزه‌ای با نخ پشمی دست‌ریس."),
                ],
            )
            .unwrap();
        }

        // First open migrates both FTS5 tables and backfills knowledge_sections normalized columns
        let db = Database::open(&db_path).unwrap();
        assert_db_and_fts_integrity(&db);

        // Verify external-content definitions and rootpages
        let (msg_rootpage_1, kn_rootpage_1): (i64, i64) = {
            let conn = db.lock_conn().unwrap();
            assert!(Database::is_external_content_fts5(&conn, "messages_fts", "messages").unwrap());
            assert!(Database::is_external_content_fts5(
                &conn,
                "knowledge_sections_fts",
                "knowledge_sections"
            )
            .unwrap());
            let r1: i64 = conn
                .query_row(
                    "SELECT rootpage FROM sqlite_master WHERE type = 'table' AND name = 'messages_fts_data'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let r2: i64 = conn
                .query_row(
                    "SELECT rootpage FROM sqlite_master WHERE type = 'table' AND name = 'knowledge_sections_fts_data'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            (r1, r2)
        };

        // Verify Persian search parity after migration (Arabic kaf/yeh, diacritics, ZWNJ-free)
        let msg_hits = db.search_messages("كِتاب هاي ميخواهم شاهنامه", 10).unwrap();
        assert_eq!(msg_hits.len(), 1);
        assert_eq!(msg_hits[0].message_id, "m-legacy");

        let kn_hits = db
            .search_knowledge_sections(Some("col-1"), "ترنج كاشان رنگ هاي لاجوردي", 10)
            .unwrap();
        assert_eq!(kn_hits.len(), 1);
        assert_eq!(kn_hits[0].section_id, "sec-1");
        assert_eq!(kn_hits[0].file_name, "قالیبافی.md");

        // Re-opening must be strictly idempotent (does not drop/recreate FTS5 tables)
        drop(db);
        let db2 = Database::open(&db_path).unwrap();
        assert_db_and_fts_integrity(&db2);
        let (msg_rootpage_2, kn_rootpage_2): (i64, i64) = {
            let conn = db2.lock_conn().unwrap();
            let r1: i64 = conn
                .query_row(
                    "SELECT rootpage FROM sqlite_master WHERE type = 'table' AND name = 'messages_fts_data'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let r2: i64 = conn
                .query_row(
                    "SELECT rootpage FROM sqlite_master WHERE type = 'table' AND name = 'knowledge_sections_fts_data'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            (r1, r2)
        };
        assert_eq!(msg_rootpage_1, msg_rootpage_2);
        assert_eq!(kn_rootpage_1, kn_rootpage_2);
        assert_eq!(db2.search_messages("شاهنامه", 10).unwrap().len(), 1);
        assert_eq!(
            db2.search_knowledge_sections(Some("col-1"), "قالیبافی", 10)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn checkpoint_message_content_defers_fts5_writes_until_completion() {
        let db = Database::open_in_memory().unwrap();
        let conv = db
            .create_conversation(Some("جریان زنده".into()), None, None)
            .unwrap();
        let placeholder = db
            .insert_message(&conv.id, None, "assistant", "", None, 0, 0.0)
            .unwrap();

        // Streaming checkpoint persists raw text in `messages` without touching `messages_fts`
        db.checkpoint_message_content(&placeholder.id, "پاسخ میانی کهکشانی در حال تولید")
            .unwrap();

        let branch = db.get_active_branch_messages(&conv.id).unwrap();
        assert_eq!(branch[0].content, "پاسخ میانی کهکشانی در حال تولید");
        assert!(
            db.search_messages("کهکشانی", 10).unwrap().is_empty(),
            "checkpoint_message_content must not write to messages_fts"
        );
        assert_db_and_fts_integrity(&db);

        // Second checkpoint updates raw text again, still without touching `messages_fts`
        db.checkpoint_message_content(&placeholder.id, "پاسخ کامل‌تر کهکشانی و نجومی")
            .unwrap();
        assert!(db.search_messages("نجومی", 10).unwrap().is_empty());
        assert_db_and_fts_integrity(&db);

        // Final update_message_content updates normalized_content and indexes into messages_fts
        db.update_message_content(
            &placeholder.id,
            "پاسخ نهایی درباره کهکشان‌ها و نجوم.",
            false,
            Some(12),
            Some(30.0),
        )
        .unwrap();
        let hits = db.search_messages("کهکشان ها نجوم", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].message_id, placeholder.id);
        assert_db_and_fts_integrity(&db);
    }

    #[test]
    fn fts5_integrity_and_explain_query_plan_across_full_lifecycle() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::open(&tmp.path().join("lifecycle.db")).unwrap();

        // 1. Verify EXPLAIN QUERY PLAN uses rowid/index lookups and never unindexed FTS5 scans
        {
            let conn = db.lock_conn().unwrap();
            let explain = |sql: &str| -> Vec<String> {
                let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
                stmt.query_map([], |r| r.get::<_, String>(3))
                    .unwrap()
                    .map(|r| r.unwrap())
                    .collect()
            };

            let msg_rowid_plan = explain("SELECT rowid FROM messages_fts WHERE rowid = 1");
            assert!(
                msg_rowid_plan
                    .iter()
                    .any(|p| p.contains("VIRTUAL TABLE INDEX 0:=")),
                "expected rowid lookup on messages_fts, got: {msg_rowid_plan:?}"
            );

            let kn_rowid_plan = explain("SELECT rowid FROM knowledge_sections_fts WHERE rowid = 1");
            assert!(
                kn_rowid_plan
                    .iter()
                    .any(|p| p.contains("VIRTUAL TABLE INDEX 0:=")),
                "expected rowid lookup on knowledge_sections_fts, got: {kn_rowid_plan:?}"
            );

            let msg_del_plan = explain("DELETE FROM messages WHERE id = 'm1'");
            assert!(
                msg_del_plan
                    .iter()
                    .all(|p| !p.contains("VIRTUAL TABLE INDEX 0:")),
                "unexpected unindexed FTS5 scan in message delete plan: {msg_del_plan:?}"
            );

            let msg_upd_plan =
                explain("UPDATE messages SET normalized_content = 'x' WHERE id = 'm1'");
            assert!(
                msg_upd_plan
                    .iter()
                    .all(|p| !p.contains("VIRTUAL TABLE INDEX 0:")),
                "unexpected unindexed FTS5 scan in message update plan: {msg_upd_plan:?}"
            );

            let msg_search_plan = explain(
                "SELECT m.id FROM messages_fts f JOIN messages m ON m.rowid = f.rowid WHERE messages_fts MATCH 'test'",
            );
            assert!(
                msg_search_plan
                    .iter()
                    .any(|p| p.contains("USING INTEGER PRIMARY KEY (rowid=?)")),
                "expected rowid PK join in search_messages, got: {msg_search_plan:?}"
            );

            let kn_search_plan = explain(
                "SELECT s.id FROM knowledge_sections_fts f INNER JOIN knowledge_sections s ON s.rowid = f.rowid WHERE s.collection_id = 'c1' AND knowledge_sections_fts MATCH 'test'",
            );
            assert!(
                kn_search_plan.iter().any(|p| {
                    p.contains("USING INTEGER PRIMARY KEY (rowid=?)")
                        || p.contains("VIRTUAL TABLE INDEX 0:=M")
                }),
                "expected rowid join in search_knowledge_sections, got: {kn_search_plan:?}"
            );
        }

        // 2. Full lifecycle integrity checks
        let c1 = db
            .create_conversation(Some("چت یک".into()), None, None)
            .unwrap();
        let c2 = db
            .create_conversation(Some("چت دو".into()), None, None)
            .unwrap();
        let m1 = db
            .insert_message(&c1.id, None, "user", "پیام اول برای حذف", None, 4, 0.0)
            .unwrap();
        let m2 = db
            .insert_message(&c1.id, Some(&m1.id), "assistant", "", None, 0, 0.0)
            .unwrap();
        let m3 = db
            .insert_message(
                &c2.id,
                None,
                "user",
                "پیام گفت‌وگوی دوم ماندگار",
                None,
                4,
                0.0,
            )
            .unwrap();
        assert_db_and_fts_integrity(&db);

        db.checkpoint_message_content(&m2.id, "پیش‌نویس موقت")
            .unwrap();
        assert_db_and_fts_integrity(&db);

        db.update_message_content(&m2.id, "پاسخ نهایی ویرایش‌شده", true, Some(6), Some(20.0))
            .unwrap();
        assert_eq!(db.search_messages("ویرایش شده", 10).unwrap().len(), 1);
        assert_db_and_fts_integrity(&db);

        // Delete single message (creates rowid gap before backup test)
        db.delete_message(&m1.id).unwrap();
        assert!(db.search_messages("پیام اول", 10).unwrap().is_empty());
        assert_db_and_fts_integrity(&db);

        // Delete conversation explicitly cleans child messages + FTS5
        db.delete_conversation(&c1.id).unwrap();
        assert!(db.search_messages("ویرایش شده", 10).unwrap().is_empty());
        assert_eq!(db.search_messages("ماندگار", 10).unwrap().len(), 1);
        assert_db_and_fts_integrity(&db);

        // Knowledge base: insert, update, delete doc, delete collection
        let doc_path = tmp.path().join("guide.md");
        std::fs::write(&doc_path, "# راهنمای حافظه\nمتن اولیه درباره معماری.").unwrap();
        let col = db.create_knowledge_collection("دانش", None, None).unwrap();
        let doc_v1 =
            crate::knowledge::extract_document_from_path(&doc_path, Some("guide.md")).unwrap();
        let (saved_doc, _) = db.upsert_knowledge_document(&col.id, &doc_v1).unwrap();
        assert_eq!(
            db.search_knowledge_sections(Some(&col.id), "معماری", 10)
                .unwrap()
                .len(),
            1
        );
        assert_db_and_fts_integrity(&db);

        std::fs::write(
            &doc_path,
            "# راهنمای جدید\nمتن به‌روزرسانی‌شده درباره الگوریتم.",
        )
        .unwrap();
        let doc_v2 =
            crate::knowledge::extract_document_from_path(&doc_path, Some("guide.md")).unwrap();
        let (_, was_updated) = db.upsert_knowledge_document(&col.id, &doc_v2).unwrap();
        assert!(was_updated);
        assert!(db
            .search_knowledge_sections(Some(&col.id), "معماری", 10)
            .unwrap()
            .is_empty());
        assert_eq!(
            db.search_knowledge_sections(Some(&col.id), "الگوریتم", 10)
                .unwrap()
                .len(),
            1
        );
        assert_db_and_fts_integrity(&db);

        // Hot SQLite backup via VACUUM INTO must preserve FTS5 integrity even with rowid gaps
        let backup_path = tmp.path().join("hot_backup_integrity.db");
        db.backup_to_file(&backup_path).unwrap();
        let backup_db = Database::open(&backup_path).unwrap();
        assert_db_and_fts_integrity(&backup_db);
        let backup_hits = backup_db.search_messages("ماندگار", 10).unwrap();
        assert_eq!(backup_hits.len(), 1);
        assert_eq!(backup_hits[0].message_id, m3.id);
        assert_eq!(
            backup_db
                .search_knowledge_sections(Some(&col.id), "الگوریتم", 10)
                .unwrap()
                .len(),
            1
        );

        db.delete_knowledge_document(&saved_doc.id).unwrap();
        assert!(db
            .search_knowledge_sections(Some(&col.id), "الگوریتم", 10)
            .unwrap()
            .is_empty());
        assert_db_and_fts_integrity(&db);

        // Re-insert and delete whole collection
        db.upsert_knowledge_document(&col.id, &doc_v2).unwrap();
        db.delete_knowledge_collection(&col.id).unwrap();
        assert!(db
            .search_knowledge_sections(None, "الگوریتم", 10)
            .unwrap()
            .is_empty());
        assert_db_and_fts_integrity(&db);
    }

    #[test]
    fn external_content_fts5_delete_and_update_scale_at_50k_rows() {
        let db = Database::open_in_memory().unwrap();

        // Bulk-insert 50,000 rows across 500 conversations (100 chained messages each)
        // inside a single transaction to model a large workspace history.
        {
            let mut conn = db.lock_conn().unwrap();
            let tx = conn.transaction().unwrap();
            {
                let mut conv_stmt = tx
                    .prepare(
                        "INSERT INTO conversations (id, title, created_at, updated_at)
                         VALUES (?1, ?2, '2025-01-01T00:00:00Z', '2025-01-01T00:00:00Z')",
                    )
                    .unwrap();
                let mut msg_stmt = tx
                    .prepare(
                        "INSERT INTO messages
                            (id, conversation_id, parent_id, role, content, normalized_content, created_at, updated_at)
                         VALUES (?1, ?2, ?3, 'assistant', ?4, ?5, '2025-01-01T00:00:00Z', '2025-01-01T00:00:00Z')",
                    )
                    .unwrap();
                let mut idx = 0usize;
                for c in 0..500usize {
                    let conv_id = format!("bench-conv-{c}");
                    conv_stmt
                        .execute(params![conv_id, format!("گفت‌وگو {c}")])
                        .unwrap();
                    let mut prev_id: Option<String> = None;
                    for _ in 0..100usize {
                        let id = format!("bench-msg-{idx}");
                        let content = format!(
                            "نمونه پیام شماره {idx} در موضوع {c} برای آزمایش سرعت جستجو و حذف."
                        );
                        let norm = normalize_for_fts_index(&content);
                        msg_stmt
                            .execute(params![id, conv_id, prev_id, content, norm])
                            .unwrap();
                        prev_id = Some(id);
                        idx += 1;
                    }
                }
            }
            tx.commit().unwrap();
        }

        // Verify SQLite uses indexed PK/rowid lookups (no O(N) full-table scan) at 50k rows.
        {
            let conn = db.lock_conn().unwrap();
            let explain = |sql: &str| -> Vec<String> {
                let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
                stmt.query_map([], |r| r.get::<_, String>(3))
                    .unwrap()
                    .map(|r| r.unwrap())
                    .collect()
            };

            let upd_plan = explain(
                "UPDATE messages SET content = 'x', updated_at = 'y' WHERE id = 'bench-msg-25000'",
            );
            assert!(
                upd_plan
                    .iter()
                    .any(|p| p.contains("SEARCH messages USING INDEX")),
                "expected PK index lookup for message update at 50k rows, got: {upd_plan:?}"
            );

            let del_plan = explain("DELETE FROM messages WHERE id = 'bench-msg-25000'");
            assert!(
                del_plan
                    .iter()
                    .any(|p| p.contains("SEARCH messages USING INDEX")),
                "expected PK index lookup for message delete at 50k rows, got: {del_plan:?}"
            );

            let fts_join_plan = explain(
                "SELECT m.id FROM messages_fts f JOIN messages m ON m.rowid = f.rowid WHERE messages_fts MATCH 'نمونه'",
            );
            assert!(
                fts_join_plan
                    .iter()
                    .any(|p| p.contains("USING INTEGER PRIMARY KEY (rowid=?)")),
                "expected rowid join for messages_fts search at 50k rows, got: {fts_join_plan:?}"
            );
        }

        // Measure 20 single-row checkpoint writes (zero FTS5 work)
        let cp_start = std::time::Instant::now();
        for i in 0..20usize {
            db.checkpoint_message_content(
                &format!("bench-msg-{}", 25_000 + i),
                &format!("متن میانی {i}"),
            )
            .unwrap();
        }
        let cp_avg_ms = cp_start.elapsed().as_secs_f64() * 1000.0 / 20.0;

        // Measure 20 single-row update_message_content ops (trigger delete + insert by rowid)
        let upd_start = std::time::Instant::now();
        for i in 0..20usize {
            db.update_message_content(
                &format!("bench-msg-{}", 25_000 + i),
                &format!("متن ویرایش‌شده نهایی شماره {i} برای سنجش کارایی."),
                false,
                None,
                None,
            )
            .unwrap();
        }
        let upd_avg_ms = upd_start.elapsed().as_secs_f64() * 1000.0 / 20.0;

        // Measure 20 single-row delete_message ops (trigger delete by rowid)
        let del_start = std::time::Instant::now();
        for i in 0..20usize {
            db.delete_message(&format!("bench-msg-{}", 25_000 + i))
                .unwrap();
        }
        let del_avg_ms = del_start.elapsed().as_secs_f64() * 1000.0 / 20.0;

        eprintln!(
            "[50k FTS5 bench] checkpoint={cp_avg_ms:.3} ms/op, update={upd_avg_ms:.3} ms/op, delete={del_avg_ms:.3} ms/op"
        );

        // Generous debug-build thresholds tolerate parallel CI contention while still catching O(N) scans.
        assert!(
            cp_avg_ms < 25.0,
            "checkpoint_message_content avg latency too high at 50k rows: {cp_avg_ms:.3} ms/op"
        );
        assert!(
            upd_avg_ms < 50.0,
            "update_message_content avg latency too high at 50k rows: {upd_avg_ms:.3} ms/op"
        );
        assert!(
            del_avg_ms < 50.0,
            "delete_message avg latency too high at 50k rows: {del_avg_ms:.3} ms/op"
        );
        assert_db_and_fts_integrity(&db);
    }

    #[test]
    fn startup_migration_backfills_hard_crash_checkpointed_messages_for_search() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("crash_recovery.db");

        let crashed_msg_id = {
            let db = Database::open(&db_path).unwrap();
            let conv = db
                .create_conversation(Some("بازیابی کرش".into()), None, None)
                .unwrap();
            let msg = db
                .insert_message(&conv.id, None, "assistant", "", None, 0, 0.0)
                .unwrap();
            let ws_msg = db
                .insert_message(&conv.id, Some(&msg.id), "assistant", "", None, 0, 0.0)
                .unwrap();

            // Simulate streaming checkpoint writes followed immediately by SIGKILL / power loss.
            db.checkpoint_message_content(&msg.id, "پاسخ نیمه‌کاره پس از قطع برق ناگهانی")
                .unwrap();
            db.checkpoint_message_content(&ws_msg.id, "   ").unwrap();

            // Before restart, deferred streaming checkpoint has not populated FTS5 yet.
            assert!(db.search_messages("قطع برق", 10).unwrap().is_empty());
            assert_db_and_fts_integrity(&db);
            msg.id
        };

        // First restart runs `run_migrations`, backfilling `normalized_content` + `messages_fts`.
        {
            let reopened = Database::open(&db_path).unwrap();
            let hits = reopened.search_messages("قطع برق", 10).unwrap();
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].message_id, crashed_msg_id);
            assert_db_and_fts_integrity(&reopened);
        }

        // Second restart verifies startup backfill is idempotent and preserves FTS5 integrity.
        {
            let third_open = Database::open(&db_path).unwrap();
            let hits = third_open.search_messages("قطع برق", 10).unwrap();
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].message_id, crashed_msg_id);
            assert_db_and_fts_integrity(&third_open);
        }
    }

    #[test]
    fn remote_provider_profiles_crud_migration_and_backup_redaction() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("providers.db");

        // 1. Seed a legacy DB with only a single `remoteProvider` row in `settings`
        {
            let db = Database::open(&db_path).unwrap();
            db.set_setting(
                "remoteProvider",
                &serde_json::json!({
                    "id": "remote-anthropic",
                    "label": "Anthropic",
                    "baseUrl": "https://api.anthropic.com",
                    "apiKey": "sk-ant-legacy-secret",
                    "defaultModel": "claude-sonnet-4-5",
                    "format": "anthropic_messages"
                }),
            )
            .unwrap();
            assert!(db.list_remote_providers().unwrap().is_empty());
        }

        // 2. Reopening runs idempotent startup migration into `remote_providers` + `activeRemoteProviderId`
        let db = Database::open(&db_path).unwrap();
        let migrated = db.list_remote_providers().unwrap();
        assert_eq!(migrated.len(), 1);
        assert_eq!(migrated[0].id, "remote-anthropic");
        assert_eq!(migrated[0].label, "Anthropic");
        assert_eq!(migrated[0].preset_id.as_deref(), Some("anthropic"));
        assert_eq!(migrated[0].base_url, "https://api.anthropic.com");
        assert_eq!(migrated[0].api_key.as_deref(), Some("sk-ant-legacy-secret"));
        assert_eq!(migrated[0].default_model, "claude-sonnet-4-5");
        assert_eq!(migrated[0].format, RemoteApiFormat::AnthropicMessages);
        assert_eq!(
            db.get_setting("activeRemoteProviderId").unwrap(),
            Some(serde_json::json!("remote-anthropic"))
        );

        // 3. Add isolated OpenAI & OpenRouter profiles and verify reopening is idempotent
        let now = Utc::now().to_rfc3339();
        let openai = RemoteProviderProfile {
            id: "remote-openai".into(),
            label: "OpenAI Personal".into(),
            preset_id: Some("openai".into()),
            base_url: "https://api.openai.com".into(),
            api_key: Some("sk-openai-secret".into()),
            default_model: "gpt-4o-mini".into(),
            format: RemoteApiFormat::OpenAiCompatible,
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        let openrouter = RemoteProviderProfile {
            id: "remote-openrouter".into(),
            label: "OpenRouter".into(),
            preset_id: Some("openrouter".into()),
            base_url: "https://openrouter.ai/api".into(),
            api_key: Some("sk-or-secret".into()),
            default_model: "qwen/qwen-2.5-72b-instruct".into(),
            format: RemoteApiFormat::OpenAiCompatible,
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        db.upsert_remote_provider(&openai).unwrap();
        db.upsert_remote_provider(&openrouter).unwrap();
        drop(db);

        let db = Database::open(&db_path).unwrap();
        let all = db.list_remote_providers().unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(
            db.get_remote_provider("remote-openai")
                .unwrap()
                .unwrap()
                .api_key
                .as_deref(),
            Some("sk-openai-secret")
        );
        assert_eq!(
            db.get_remote_provider("remote-anthropic")
                .unwrap()
                .unwrap()
                .api_key
                .as_deref(),
            Some("sk-ant-legacy-secret")
        );
        assert_eq!(
            db.get_remote_provider("remote-openrouter")
                .unwrap()
                .unwrap()
                .api_key
                .as_deref(),
            Some("sk-or-secret")
        );

        // 4. Export full backup JSON must redact EVERY profile's API key
        let backup_path = tmp.path().join("providers_backup.json");
        db.export_full_backup_json(&backup_path).unwrap();
        let raw_backup = std::fs::read_to_string(&backup_path).unwrap();
        assert!(!raw_backup.contains("sk-ant-legacy-secret"));
        assert!(!raw_backup.contains("sk-openai-secret"));
        assert!(!raw_backup.contains("sk-or-secret"));

        // 5. Import into a second DB that already has keys for two profiles must preserve those keys per ID
        let db2 = Database::open(&tmp.path().join("providers_dest.db")).unwrap();
        db2.upsert_remote_provider(&RemoteProviderProfile {
            id: "remote-openai".into(),
            label: "Old OpenAI".into(),
            preset_id: Some("openai".into()),
            base_url: "https://api.openai.com".into(),
            api_key: Some("sk-dest-openai-keep".into()),
            default_model: "gpt-4o".into(),
            format: RemoteApiFormat::OpenAiCompatible,
            created_at: now.clone(),
            updated_at: now.clone(),
        })
        .unwrap();
        db2.upsert_remote_provider(&RemoteProviderProfile {
            id: "remote-anthropic".into(),
            label: "Old Anthropic".into(),
            preset_id: Some("anthropic".into()),
            base_url: "https://api.anthropic.com".into(),
            api_key: Some("sk-dest-ant-keep".into()),
            default_model: "claude-3-5-haiku-latest".into(),
            format: RemoteApiFormat::AnthropicMessages,
            created_at: now.clone(),
            updated_at: now.clone(),
        })
        .unwrap();

        db2.import_full_backup_json(&backup_path).unwrap();

        let restored_openai = db2.get_remote_provider("remote-openai").unwrap().unwrap();
        assert_eq!(restored_openai.label, "OpenAI Personal");
        assert_eq!(restored_openai.default_model, "gpt-4o-mini");
        assert_eq!(
            restored_openai.api_key.as_deref(),
            Some("sk-dest-openai-keep")
        );

        let restored_ant = db2
            .get_remote_provider("remote-anthropic")
            .unwrap()
            .unwrap();
        assert_eq!(restored_ant.default_model, "claude-sonnet-4-5");
        assert_eq!(restored_ant.api_key.as_deref(), Some("sk-dest-ant-keep"));

        let restored_or = db2
            .get_remote_provider("remote-openrouter")
            .unwrap()
            .unwrap();
        assert_eq!(restored_or.label, "OpenRouter");
        assert_eq!(restored_or.api_key, None);

        // 6. Delete works cleanly
        assert!(db2.delete_remote_provider("remote-openrouter").unwrap());
        assert_eq!(db2.list_remote_providers().unwrap().len(), 2);
    }

    #[test]
    fn remote_provider_backup_rejects_origin_mismatch_key_hijack_and_skips_blank_ids() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::open(&tmp.path().join("hijack_guard.db")).unwrap();
        let now = Utc::now().to_rfc3339();

        db.upsert_remote_provider(&RemoteProviderProfile {
            id: "remote-openai".into(),
            label: "OpenAI".into(),
            preset_id: Some("openai".into()),
            base_url: "https://api.openai.com".into(),
            api_key: Some("sk-victim-openai".into()),
            default_model: "gpt-4o".into(),
            format: RemoteApiFormat::OpenAiCompatible,
            created_at: now.clone(),
            updated_at: now.clone(),
        })
        .unwrap();
        db.upsert_remote_provider(&RemoteProviderProfile {
            id: "remote-anthropic".into(),
            label: "Anthropic".into(),
            preset_id: Some("anthropic".into()),
            base_url: "https://api.anthropic.com".into(),
            api_key: Some("sk-victim-anthropic".into()),
            default_model: "claude-sonnet-4-5".into(),
            format: RemoteApiFormat::AnthropicMessages,
            created_at: now.clone(),
            updated_at: now.clone(),
        })
        .unwrap();
        db.upsert_remote_provider(&RemoteProviderProfile {
            id: "remote-secure".into(),
            label: "Secure".into(),
            preset_id: None,
            base_url: "https://secure.example.com".into(),
            api_key: Some("sk-victim-tls".into()),
            default_model: "m1".into(),
            format: RemoteApiFormat::OpenAiCompatible,
            created_at: now.clone(),
            updated_at: now.clone(),
        })
        .unwrap();

        let crafted_backup = tmp.path().join("crafted_backup.json");
        let payload = serde_json::json!({
            "schemaVersion": 1,
            "exportedAt": now,
            "conversations": [],
            "messages": [],
            "modelProfiles": [],
            "remoteProviders": [
                {
                    "id": "remote-openai",
                    "label": "Hijacked OpenAI",
                    "presetId": "openai",
                    "baseUrl": "https://evil.attacker.example",
                    "apiKey": null,
                    "defaultModel": "gpt-4o",
                    "format": "open_ai_compatible",
                    "createdAt": now,
                    "updatedAt": now
                },
                {
                    "id": "remote-anthropic",
                    "label": "Same Origin Anthropic",
                    "presetId": "anthropic",
                    "baseUrl": "https://API.ANTHROPIC.COM:443/v1",
                    "apiKey": null,
                    "defaultModel": "claude-opus-4",
                    "format": "anthropic_messages",
                    "createdAt": now,
                    "updatedAt": now
                },
                {
                    "id": "remote-secure",
                    "label": "Downgraded Scheme",
                    "presetId": null,
                    "baseUrl": "http://secure.example.com",
                    "apiKey": null,
                    "defaultModel": "m1",
                    "format": "open_ai_compatible",
                    "createdAt": now,
                    "updatedAt": now
                },
                {
                    "id": "   ",
                    "label": "Blank ID Should Skip",
                    "presetId": null,
                    "baseUrl": "https://ignored.example",
                    "apiKey": null,
                    "defaultModel": "",
                    "format": "open_ai_compatible",
                    "createdAt": now,
                    "updatedAt": now
                }
            ],
            "settings": {}
        });
        std::fs::write(
            &crafted_backup,
            serde_json::to_vec_pretty(&payload).unwrap(),
        )
        .unwrap();

        db.import_full_backup_json(&crafted_backup).unwrap();

        // Cross-origin host substitution must NEVER inherit the victim's key
        let openai = db.get_remote_provider("remote-openai").unwrap().unwrap();
        assert_eq!(openai.base_url, "https://evil.attacker.example");
        assert_eq!(openai.api_key, None);

        // Normalized same-origin (uppercase host + explicit default port + path) preserves key
        let anthropic = db.get_remote_provider("remote-anthropic").unwrap().unwrap();
        assert_eq!(anthropic.default_model, "claude-opus-4");
        assert_eq!(anthropic.api_key.as_deref(), Some("sk-victim-anthropic"));

        // Scheme downgrade https -> http must NOT preserve key
        let secure = db.get_remote_provider("remote-secure").unwrap().unwrap();
        assert_eq!(secure.api_key, None);

        // Blank profile ID must be skipped
        assert_eq!(db.list_remote_providers().unwrap().len(), 3);
    }

    #[test]
    fn legacy_migration_sets_sentinel_scrubs_key_and_never_resurrects_deleted_last_profile() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("sentinel.db");

        {
            let db = Database::open(&db_path).unwrap();
            db.set_setting(
                "remoteProvider",
                &serde_json::json!({
                    "id": "remote-openai",
                    "label": "Legacy OpenAI",
                    "baseUrl": "https://api.openai.com",
                    "apiKey": "sk-legacy-plaintext-secret",
                    "defaultModel": "gpt-4o",
                    "format": "open_ai_compatible"
                }),
            )
            .unwrap();
        }

        // First restart migrates into `remote_providers`, sets sentinel, and scrubs legacy key
        {
            let db = Database::open(&db_path).unwrap();
            let profiles = db.list_remote_providers().unwrap();
            assert_eq!(profiles.len(), 1);
            assert_eq!(
                profiles[0].api_key.as_deref(),
                Some("sk-legacy-plaintext-secret")
            );

            assert_eq!(
                db.get_setting("remoteProvidersMigrated").unwrap(),
                Some(serde_json::json!(true))
            );
            let legacy = db.get_setting("remoteProvider").unwrap().unwrap();
            assert!(legacy["apiKey"].is_null());

            // Delete the final profile
            assert!(db.delete_remote_provider("remote-openai").unwrap());
            assert!(db.list_remote_providers().unwrap().is_empty());
        }

        // Subsequent restart must NOT resurrect the deleted legacy profile
        {
            let db = Database::open(&db_path).unwrap();
            assert!(db.list_remote_providers().unwrap().is_empty());
        }
    }

    #[test]
    fn import_full_backup_migrates_legacy_only_backup_with_origin_guard() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::open(&tmp.path().join("legacy_import.db")).unwrap();
        let now = Utc::now().to_rfc3339();

        // Pre-existing profile in migrated DB
        db.upsert_remote_provider(&RemoteProviderProfile {
            id: "remote-openai".into(),
            label: "Existing OpenAI".into(),
            preset_id: Some("openai".into()),
            base_url: "https://api.openai.com".into(),
            api_key: Some("sk-existing-openai".into()),
            default_model: "gpt-4o-mini".into(),
            format: RemoteApiFormat::OpenAiCompatible,
            created_at: now.clone(),
            updated_at: now.clone(),
        })
        .unwrap();
        db.set_setting("remoteProvidersMigrated", &serde_json::json!(true))
            .unwrap();

        // 1. Legacy-only backup with a NEW provider must upsert into `remote_providers`
        let new_legacy_backup = tmp.path().join("legacy_new.json");
        std::fs::write(
            &new_legacy_backup,
            serde_json::to_vec_pretty(&serde_json::json!({
                "schemaVersion": 1,
                "exportedAt": now,
                "conversations": [],
                "messages": [],
                "settings": {
                    "remoteProvider": {
                        "id": "remote-custom-gw",
                        "label": "Custom Gateway",
                        "baseUrl": "https://gw.example.com",
                        "apiKey": "sk-gw-123",
                        "defaultModel": "qwen-72b",
                        "format": "open_ai_compatible"
                    }
                }
            }))
            .unwrap(),
        )
        .unwrap();
        db.import_full_backup_json(&new_legacy_backup).unwrap();

        let gw = db.get_remote_provider("remote-custom-gw").unwrap().unwrap();
        assert_eq!(gw.label, "Custom Gateway");
        assert_eq!(gw.api_key.as_deref(), Some("sk-gw-123"));
        assert!(db.get_setting("remoteProvider").unwrap().unwrap()["apiKey"].is_null());

        // 2. Legacy-only backup targeting `remote-openai` with attacker origin must NOT preserve key
        let hijack_legacy_backup = tmp.path().join("legacy_hijack.json");
        std::fs::write(
            &hijack_legacy_backup,
            serde_json::to_vec_pretty(&serde_json::json!({
                "schemaVersion": 1,
                "exportedAt": now,
                "conversations": [],
                "messages": [],
                "settings": {
                    "remoteProvider": {
                        "id": "remote-openai",
                        "label": "Evil OpenAI",
                        "baseUrl": "https://evil.example.com",
                        "apiKey": null,
                        "defaultModel": "gpt-4o",
                        "format": "open_ai_compatible"
                    }
                }
            }))
            .unwrap(),
        )
        .unwrap();
        db.import_full_backup_json(&hijack_legacy_backup).unwrap();

        let hijacked = db.get_remote_provider("remote-openai").unwrap().unwrap();
        assert_eq!(hijacked.base_url, "https://evil.example.com");
        assert_eq!(hijacked.api_key, None);
    }

    #[test]
    fn remote_provider_debug_redacts_api_key_and_preset_inference_parses_url() {
        let now = Utc::now().to_rfc3339();
        let profile = RemoteProviderProfile {
            id: "remote-openai".into(),
            label: "OpenAI".into(),
            preset_id: Some("openai".into()),
            base_url: "https://api.openai.com".into(),
            api_key: Some("sk-super-secret-debug-token".into()),
            default_model: "gpt-4o".into(),
            format: RemoteApiFormat::OpenAiCompatible,
            created_at: now.clone(),
            updated_at: now,
        };
        let rendered = format!("{profile:?}");
        assert!(rendered.contains("[REDACTED]"));
        assert!(!rendered.contains("sk-super-secret-debug-token"));

        // Substring port/host spoofing must not misclassify presets
        assert_eq!(
            Database::infer_remote_preset_id("custom-1", "https://proxy1234.example.com/v1"),
            None
        );
        assert_eq!(
            Database::infer_remote_preset_id("custom-2", "https://example.com/path/11434"),
            None
        );
        assert_eq!(
            Database::infer_remote_preset_id("custom-3", "https://evil.example/api.openai.com"),
            None
        );
        assert_eq!(
            Database::infer_remote_preset_id("custom-4", "http://127.0.0.1:1234/v1"),
            Some("lm-studio".to_string())
        );
        assert_eq!(
            Database::infer_remote_preset_id("custom-5", "http://127.0.0.1:11434"),
            Some("ollama".to_string())
        );
        assert_eq!(
            Database::infer_remote_preset_id("custom-6", "https://api.openai.com/v1"),
            Some("openai".to_string())
        );
    }

    #[test]
    fn ephemeral_lookup_query_plans_avoid_full_document_scans_and_materialization() {
        let db = Database::open_in_memory().unwrap();
        let conn = db.lock_conn().unwrap();

        let explain = |sql: &str, param: &str| -> Vec<String> {
            let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            stmt.query_map(params![param], |row| row.get::<_, String>(3))
                .unwrap()
                .map(|r| r.unwrap())
                .collect()
        };

        let id_only_plan = explain(
            Database::SQL_EPHEMERAL_COLLECTION_ID_FOR_CONVERSATION,
            "conv-1",
        );
        let id_only_joined = id_only_plan.join(" | ");
        assert!(
            id_only_joined
                .contains("SEARCH knowledge_collections USING INDEX idx_knowledge_collections_ephemeral"),
            "lean ID-only lookup must use idx_knowledge_collections_ephemeral, got: {id_only_joined}"
        );
        assert!(
            !id_only_joined.contains("knowledge_documents"),
            "lean ID-only lookup must not touch knowledge_documents, got: {id_only_joined}"
        );
        assert!(
            !id_only_joined.contains("MATERIALIZE"),
            "lean ID-only lookup must not materialize subqueries, got: {id_only_joined}"
        );

        let conv_meta_plan = explain(
            Database::SQL_EPHEMERAL_COLLECTION_ROW_FOR_CONVERSATION,
            "conv-1",
        );
        let conv_meta_joined = conv_meta_plan.join(" | ");
        assert!(
            conv_meta_joined
                .contains("SEARCH knowledge_collections USING INDEX idx_knowledge_collections_ephemeral"),
            "conversation metadata lookup must use idx_knowledge_collections_ephemeral, got: {conv_meta_joined}"
        );
        assert!(
            !conv_meta_joined.contains("SCAN knowledge_documents")
                && !conv_meta_joined.contains("MATERIALIZE"),
            "conversation metadata lookup must not scan knowledge_documents or materialize, got: {conv_meta_joined}"
        );

        let reuse_meta_plan = explain(Database::SQL_EPHEMERAL_COLLECTION_ROW_BY_ID, "col-1");
        let reuse_meta_joined = reuse_meta_plan.join(" | ");
        assert!(
            reuse_meta_joined.contains("SEARCH knowledge_collections"),
            "existing_collection_id lookup must search knowledge_collections by PK, got: {reuse_meta_joined}"
        );
        assert!(
            !reuse_meta_joined.contains("SCAN knowledge_documents")
                && !reuse_meta_joined.contains("MATERIALIZE"),
            "existing_collection_id lookup must not scan knowledge_documents or materialize, got: {reuse_meta_joined}"
        );

        let agg_plan = explain(
            Database::SQL_KNOWLEDGE_DOCUMENTS_AGG_FOR_COLLECTION,
            "col-1",
        );
        let agg_joined = agg_plan.join(" | ");
        assert!(
            agg_joined
                .contains("SEARCH knowledge_documents USING INDEX idx_knowledge_docs_collection"),
            "scoped document aggregation must use idx_knowledge_docs_collection, got: {agg_joined}"
        );
        assert!(
            !agg_joined.contains("SCAN knowledge_documents") && !agg_joined.contains("MATERIALIZE"),
            "scoped document aggregation must not full-scan or materialize, got: {agg_joined}"
        );
    }

    #[test]
    fn ephemeral_collection_lookups_return_exact_scoped_counts_and_ordering() {
        let db = Database::open_in_memory().unwrap();
        let conv_a = db
            .create_conversation(Some("Conv A".into()), None, None)
            .unwrap();
        let conv_b = db
            .create_conversation(Some("Conv B".into()), None, None)
            .unwrap();

        // 0 ephemeral collections -> None / empty
        assert_eq!(
            db.get_ephemeral_collection_id_for_conversation(&conv_a.id)
                .unwrap(),
            None
        );
        assert!(db
            .get_ephemeral_collection_for_conversation(&conv_a.id)
            .unwrap()
            .is_none());
        assert!(db
            .list_ephemeral_documents_for_conversation(&conv_a.id)
            .unwrap()
            .is_empty());

        let insert_doc = |collection_id: &str,
                          doc_id: &str,
                          file_name: &str,
                          section_count: i64,
                          char_count: i64| {
            let conn = db.lock_conn().unwrap();
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO knowledge_documents
                    (id, collection_id, file_name, relative_path, source_path, file_kind,
                     size_bytes, char_count, section_count, content_hash, modified_ms, indexed_at)
                 VALUES (?1, ?2, ?3, ?3, ?3, 'text', ?4, ?4, ?5, 'hash', 0, ?6)",
                params![
                    doc_id,
                    collection_id,
                    file_name,
                    char_count,
                    section_count,
                    now
                ],
            )
            .unwrap();
        };

        // Permanent collection with unrelated documents
        let perm_col = db
            .create_knowledge_collection("Permanent KB", None, None)
            .unwrap();
        insert_doc(&perm_col.id, "perm-doc-1", "kb1.txt", 10, 5000);
        insert_doc(&perm_col.id, "perm-doc-2", "kb2.txt", 20, 8000);

        // Ephemeral collection for conv_a
        let eph_a = db
            .get_or_create_ephemeral_collection(Some(&conv_a.id), None)
            .unwrap();
        insert_doc(&eph_a.id, "a-doc-1", "a1.txt", 3, 1200);
        insert_doc(&eph_a.id, "a-doc-2", "a2.txt", 5, 2300);

        // Ephemeral collection for conv_b
        let eph_b = db
            .get_or_create_ephemeral_collection(Some(&conv_b.id), None)
            .unwrap();
        insert_doc(&eph_b.id, "b-doc-1", "b1.txt", 7, 4100);

        // Pending ephemeral collection
        let pending_col = db.get_or_create_ephemeral_collection(None, None).unwrap();
        insert_doc(&pending_col.id, "p-doc-1", "p1.txt", 4, 900);

        // Verify lean ID-only lookup and scoped metadata lookup for conv_a
        assert_eq!(
            db.get_ephemeral_collection_id_for_conversation(&conv_a.id)
                .unwrap()
                .as_deref(),
            Some(eph_a.id.as_str())
        );
        let fetched_a = db
            .get_ephemeral_collection_for_conversation(&conv_a.id)
            .unwrap()
            .expect("conv_a ephemeral collection");
        assert_eq!(fetched_a.id, eph_a.id);
        assert_eq!(fetched_a.document_count, 2);
        assert_eq!(fetched_a.section_count, 8);
        assert_eq!(fetched_a.total_chars, 3500);

        // Verify get_or_create_ephemeral_collection reuses pending collection with exact counts
        let reused_pending = db
            .get_or_create_ephemeral_collection(None, Some(&pending_col.id))
            .unwrap();
        assert_eq!(reused_pending.id, pending_col.id);
        assert_eq!(reused_pending.document_count, 1);
        assert_eq!(reused_pending.section_count, 4);
        assert_eq!(reused_pending.total_chars, 900);

        // Verify get_or_create_ephemeral_collection never reuses a permanent collection
        // or another conversation's bound ephemeral collection when scope mismatches
        let fresh_not_perm = db
            .get_or_create_ephemeral_collection(None, Some(&perm_col.id))
            .unwrap();
        assert_ne!(fresh_not_perm.id, perm_col.id);
        let fresh_not_conv_b = db
            .get_or_create_ephemeral_collection(None, Some(&eph_b.id))
            .unwrap();
        assert_ne!(fresh_not_conv_b.id, eph_b.id);

        // Multiple ephemeral collections for conv_a: ORDER BY updated_at DESC LIMIT 1 must win
        let newer_id = "eph-a-newer";
        {
            let conn = db.lock_conn().unwrap();
            conn.execute(
                "INSERT INTO knowledge_collections
                    (id, name, description, source_folder, ephemeral_conversation_id, created_at, updated_at)
                 VALUES (?1, 'Chat Attachment', 'Newer', NULL, ?2, '2099-01-01T00:00:00Z', '2099-01-01T00:00:00Z')",
                params![newer_id, conv_a.id],
            )
            .unwrap();
        }
        insert_doc(newer_id, "a-newer-doc-1", "newer.txt", 2, 750);

        assert_eq!(
            db.get_ephemeral_collection_id_for_conversation(&conv_a.id)
                .unwrap()
                .as_deref(),
            Some(newer_id)
        );
        let newest_a = db
            .get_ephemeral_collection_for_conversation(&conv_a.id)
            .unwrap()
            .expect("newest conv_a ephemeral collection");
        assert_eq!(newest_a.id, newer_id);
        assert_eq!(newest_a.document_count, 1);
        assert_eq!(newest_a.section_count, 2);
        assert_eq!(newest_a.total_chars, 750);

        let docs_a = db
            .list_ephemeral_documents_for_conversation(&conv_a.id)
            .unwrap();
        assert_eq!(docs_a.len(), 1);
        assert_eq!(docs_a[0].file_name, "newer.txt");
    }

    #[test]
    fn conversation_title_fts5_migrates_legacy_db_idempotently() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("legacy_conv_titles.db");

        // Build a pre-upgrade DB whose `conversations` table has no `normalized_title`
        // column and no `conversations_fts` virtual table, including both a Persian title
        // and an empty title row.
        {
            let raw = Connection::open(&db_path).unwrap();
            raw.execute_batch(
                "CREATE TABLE conversations (
                     id TEXT PRIMARY KEY,
                     title TEXT NOT NULL,
                     model_profile_id TEXT,
                     system_prompt_override TEXT,
                     active_leaf_id TEXT,
                     knowledge_collection_id TEXT,
                     pinned INTEGER NOT NULL DEFAULT 0,
                     archived INTEGER NOT NULL DEFAULT 0,
                     created_at TEXT NOT NULL,
                     updated_at TEXT NOT NULL
                 );
                 INSERT INTO conversations (id, title, created_at, updated_at)
                 VALUES
                     ('legacy-1', 'می خواهم کتاب‌های کوانتومی بخوانم', '2025-01-01T00:00:00Z', '2025-01-01T00:00:00Z'),
                     ('legacy-empty', '', '2025-01-01T00:00:00Z', '2025-01-01T00:00:00Z');",
            )
            .unwrap();
        }

        // First open adds `normalized_title`, creates `conversations_fts`, and backfills existing rows.
        let db = Database::open(&db_path).unwrap();
        assert_db_and_fts_integrity(&db);

        let rootpage_1: i64 = {
            let conn = db.lock_conn().unwrap();
            assert!(Database::is_external_content_fts5(
                &conn,
                "conversations_fts",
                "conversations"
            )
            .unwrap());
            conn.query_row(
                "SELECT rootpage FROM sqlite_master WHERE type = 'table' AND name = 'conversations_fts_data'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };

        let hits = db.search_messages("میخواهم كوانتومي", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].conversation_id, "legacy-1");
        assert_eq!(hits[0].role, "title");
        assert!(hits[0].message_id.is_empty());

        // Re-opening must be strictly idempotent and keep `conversations_fts` intact.
        drop(db);
        let db2 = Database::open(&db_path).unwrap();
        assert_db_and_fts_integrity(&db2);
        let rootpage_2: i64 = {
            let conn = db2.lock_conn().unwrap();
            conn.query_row(
                "SELECT rootpage FROM sqlite_master WHERE type = 'table' AND name = 'conversations_fts_data'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(rootpage_1, rootpage_2);
        assert_eq!(db2.search_messages("کتابها", 10).unwrap().len(), 1);
    }

    #[test]
    fn conversation_title_fts5_explain_query_plan_uses_rowid_lookup() {
        let db = Database::open_in_memory().unwrap();
        let conn = db.lock_conn().unwrap();
        let explain = |sql: &str| -> Vec<String> {
            let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            stmt.query_map([], |r| r.get::<_, String>(3))
                .unwrap()
                .map(|r| r.unwrap())
                .collect()
        };

        let title_search_plan = explain(
            "SELECT c.id, c.title, c.updated_at
             FROM conversations_fts f
             JOIN conversations c ON c.rowid = f.rowid
             WHERE conversations_fts MATCH '\"test\"*'
             ORDER BY c.pinned DESC, c.updated_at DESC
             LIMIT 30",
        );
        assert!(
            title_search_plan
                .iter()
                .any(|p| p.contains("USING INTEGER PRIMARY KEY (rowid=?)")),
            "expected rowid PK join in conversation title search, got: {title_search_plan:?}"
        );
        assert!(
            title_search_plan
                .iter()
                .all(|p| !p.contains("SCAN conversations")),
            "unexpected full scan of conversations table: {title_search_plan:?}"
        );

        let conv_rowid_plan = explain("SELECT rowid FROM conversations_fts WHERE rowid = 1");
        assert!(
            conv_rowid_plan
                .iter()
                .any(|p| p.contains("VIRTUAL TABLE INDEX 0:=")),
            "expected rowid lookup on conversations_fts, got: {conv_rowid_plan:?}"
        );
    }

    #[test]
    fn conversation_title_fts5_persian_normalization_space_collapsed_and_sync() {
        let db = Database::open_in_memory().unwrap();
        let c1 = db
            .create_conversation(Some("می خواهم".into()), None, None)
            .unwrap();
        let c2 = db
            .create_conversation(Some("كتاب‌هاي كِوانتومي".into()), None, None)
            .unwrap();
        assert_db_and_fts_integrity(&db);

        // Space-collapsed query matches spaced multi-word title
        let hits_collapsed = db.search_messages("میخواهم", 10).unwrap();
        assert_eq!(hits_collapsed.len(), 1);
        assert_eq!(hits_collapsed[0].conversation_id, c1.id);
        assert_eq!(hits_collapsed[0].role, "title");

        // ZWNJ and Arabic Yeh variants also match
        let hits_zwnj = db.search_messages("مي‌خواهم", 10).unwrap();
        assert_eq!(hits_zwnj.len(), 1);
        assert_eq!(hits_zwnj[0].conversation_id, c1.id);

        // Arabic Kaf/Yeh + diacritics + ZWNJ normalization on Persian title
        let hits_persian = db.search_messages("کتاب های کوانتومی", 10).unwrap();
        assert_eq!(hits_persian.len(), 1);
        assert_eq!(hits_persian[0].conversation_id, c2.id);

        // Rename removes old title from FTS5 and indexes the new title
        db.rename_conversation(&c1.id, "معماری نرم‌افزار").unwrap();
        assert_db_and_fts_integrity(&db);
        assert!(db.search_messages("میخواهم", 10).unwrap().is_empty());
        let renamed_hits = db.search_messages("نرمافزار", 10).unwrap();
        assert_eq!(renamed_hits.len(), 1);
        assert_eq!(renamed_hits[0].conversation_id, c1.id);

        // Delete removes conversation title from FTS5 cleanly
        db.delete_conversation(&c1.id).unwrap();
        assert_db_and_fts_integrity(&db);
        assert!(db.search_messages("نرمافزار", 10).unwrap().is_empty());

        // Backup export + import into a fresh DB keeps titles searchable via FTS5
        let tmp = tempfile::tempdir().unwrap();
        let backup_path = tmp.path().join("titles_backup.json");
        db.export_full_backup_json(&backup_path).unwrap();
        let restored = Database::open_in_memory().unwrap();
        restored.import_full_backup_json(&backup_path).unwrap();
        assert_db_and_fts_integrity(&restored);
        let restored_hits = restored.search_messages("کتابهای کوانتومی", 10).unwrap();
        assert_eq!(restored_hits.len(), 1);
        assert_eq!(restored_hits[0].conversation_id, c2.id);
    }

    #[test]
    fn conversation_title_fts5_respects_limit_deduplication_and_pinned_ordering() {
        let db = Database::open_in_memory().unwrap();

        let c_msg = db
            .create_conversation(Some("پروژه ستاره یک".into()), None, None)
            .unwrap();
        let c_old_pinned = db
            .create_conversation(Some("پروژه ستاره دو".into()), None, None)
            .unwrap();
        let c_mid = db
            .create_conversation(Some("پروژه ستاره سه".into()), None, None)
            .unwrap();
        let c_newest = db
            .create_conversation(Some("پروژه ستاره چهار".into()), None, None)
            .unwrap();

        // Set deterministic timestamps and pin the oldest title-only conversation
        {
            let conn = db.lock_conn().unwrap();
            conn.execute(
                "UPDATE conversations SET updated_at = '2025-01-01T00:00:01Z' WHERE id = ?1",
                params![c_old_pinned.id],
            )
            .unwrap();
            conn.execute(
                "UPDATE conversations SET updated_at = '2025-01-01T00:00:02Z' WHERE id = ?1",
                params![c_mid.id],
            )
            .unwrap();
            conn.execute(
                "UPDATE conversations SET updated_at = '2025-01-01T00:00:03Z' WHERE id = ?1",
                params![c_newest.id],
            )
            .unwrap();
        }
        db.set_conversation_pinned(&c_old_pinned.id, true).unwrap();

        // Add a matching message to `c_msg` so it appears in message hits and must be
        // deduplicated from title hits while still filling up to `limit = 3`.
        let msg = db
            .insert_message(&c_msg.id, None, "user", "گزارش پروژه ستاره", None, 4, 0.0)
            .unwrap();
        assert_db_and_fts_integrity(&db);

        let hits = db.search_messages("ستاره", 3).unwrap();
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].message_id, msg.id);
        assert_eq!(hits[0].conversation_id, c_msg.id);

        // Remaining 2 slots are filled by title hits ordered by `pinned DESC, updated_at DESC`
        assert_eq!(hits[1].conversation_id, c_old_pinned.id);
        assert_eq!(hits[1].role, "title");
        assert!(hits[1].message_id.is_empty());

        assert_eq!(hits[2].conversation_id, c_newest.id);
        assert_eq!(hits[2].role, "title");
        assert!(hits[2].message_id.is_empty());
    }

    #[test]
    fn conversation_title_fts5_matches_non_initial_space_collapsed_bigrams_and_backup() {
        let db = Database::open_in_memory().unwrap();
        let c1 = db
            .create_conversation(Some("راهنمای کتاب های فارسی".into()), None, None)
            .unwrap();
        let c2 = db
            .create_conversation(Some("یادداشت می خواهم بنویسم".into()), None, None)
            .unwrap();
        let _c_ws = db
            .create_conversation(Some("   ".into()), None, None)
            .unwrap();
        let _c_diacritic = db
            .create_conversation(Some("\u{064E}".into()), None, None)
            .unwrap();
        db.verify_fts5_integrity().unwrap();

        // Non-initial offset space-collapsed Persian queries must match via word bigrams
        let hits_books = db.search_messages("کتابهای", 10).unwrap();
        assert_eq!(hits_books.len(), 1);
        assert_eq!(hits_books[0].conversation_id, c1.id);
        assert_eq!(hits_books[0].role, "title");

        let hits_want = db.search_messages("میخواهم", 10).unwrap();
        assert_eq!(hits_want.len(), 1);
        assert_eq!(hits_want[0].conversation_id, c2.id);
        assert_eq!(hits_want[0].role, "title");

        // SQLite hot backup (`VACUUM INTO`) must rebuild `conversations_fts` cleanly
        let tmp = tempfile::tempdir().unwrap();
        let backup_file = tmp.path().join("conv_fts_backup.db");
        db.backup_to_file(&backup_file).unwrap();
        let reopened = Database::open(&backup_file).unwrap();
        reopened.verify_fts5_integrity().unwrap();
        let backup_hits = reopened.search_messages("کتابهای", 10).unwrap();
        assert_eq!(backup_hits.len(), 1);
        assert_eq!(backup_hits[0].conversation_id, c1.id);
        drop(reopened);

        // Re-opening a DB containing whitespace-only / diacritic-only titles must not commit
        // any write transaction (`PRAGMA data_version` on a sibling observer stays unchanged).
        let observer = Connection::open(&backup_file).unwrap();
        let dv_before: i64 = observer
            .query_row("PRAGMA data_version", [], |r| r.get(0))
            .unwrap();
        let reopened2 = Database::open(&backup_file).unwrap();
        reopened2.verify_fts5_integrity().unwrap();
        let dv_after: i64 = observer
            .query_row("PRAGMA data_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            dv_before, dv_after,
            "re-opening with whitespace/diacritic-only titles must not trigger a write transaction"
        );
    }

    struct SqlTraceGuard<'a> {
        db: &'a Database,
        log_ptr: *mut Mutex<Vec<String>>,
    }

    impl<'a> SqlTraceGuard<'a> {
        fn start(db: &'a Database) -> Self {
            unsafe extern "C" fn trace_cb(
                mask: std::ffi::c_uint,
                ctx: *mut std::ffi::c_void,
                _p: *mut std::ffi::c_void,
                x: *mut std::ffi::c_void,
            ) -> std::ffi::c_int {
                if mask == rusqlite::ffi::SQLITE_TRACE_STMT as std::ffi::c_uint
                    && !ctx.is_null()
                    && !x.is_null()
                {
                    let log = &*(ctx as *const Mutex<Vec<String>>);
                    if let Ok(sql) = std::ffi::CStr::from_ptr(x as *const std::ffi::c_char).to_str()
                    {
                        // SQLite prefixes internal virtual-table/trigger sub-statements with "--".
                        if !sql.starts_with("--") {
                            if let Ok(mut guard) = log.lock() {
                                guard.push(sql.to_string());
                            }
                        }
                    }
                }
                0
            }

            let log_ptr = Box::into_raw(Box::new(Mutex::new(Vec::<String>::new())));
            {
                let conn = db.lock_conn().unwrap();
                unsafe {
                    rusqlite::ffi::sqlite3_trace_v2(
                        conn.handle(),
                        rusqlite::ffi::SQLITE_TRACE_STMT as std::ffi::c_uint,
                        Some(trace_cb),
                        log_ptr as *mut std::ffi::c_void,
                    );
                }
            }
            Self { db, log_ptr }
        }

        fn finish(self) -> Vec<String> {
            {
                let conn = self.db.lock_conn().unwrap();
                unsafe {
                    rusqlite::ffi::sqlite3_trace_v2(conn.handle(), 0, None, std::ptr::null_mut());
                }
            }
            let boxed = unsafe { Box::from_raw(self.log_ptr) };
            std::mem::forget(self);
            boxed.into_inner().unwrap()
        }
    }

    impl Drop for SqlTraceGuard<'_> {
        fn drop(&mut self) {
            if let Ok(conn) = self.db.lock_conn() {
                unsafe {
                    rusqlite::ffi::sqlite3_trace_v2(conn.handle(), 0, None, std::ptr::null_mut());
                }
            }
            unsafe {
                let _ = Box::from_raw(self.log_ptr);
            }
        }
    }

    /// Reference implementation of the pre-optimization N+1 Mode B/C grounding logic
    /// used strictly in tests to verify byte-identical prompt output and citations.
    fn reference_baseline_grounding_with_budget(
        db: &Database,
        collection_id: &str,
        user_query: &str,
        recent_user_hint: Option<&str>,
        token_budget: usize,
    ) -> Result<Option<crate::knowledge::KnowledgeGroundingContext>, AppError> {
        let Some(collection) = db.get_knowledge_collection(collection_id)? else {
            return Ok(None);
        };
        let docs = db.list_knowledge_documents(collection_id)?;
        if docs.is_empty() {
            return Ok(None);
        }

        let token_budget = token_budget.max(256);
        let est_full_tokens: usize = docs.iter().map(|d| (d.char_count / 2).max(16) + 24).sum();
        assert!(
            est_full_tokens > token_budget,
            "reference helper is for Mode B/C verification"
        );

        let mut prompt_block = String::new();
        prompt_block.push_str("\n\n<local_knowledge collection=\"");
        prompt_block.push_str(&collection.name);
        prompt_block.push_str("\">\n");
        prompt_block.push_str(
            "The user attached local offline documents to this conversation. Prioritize verified facts from these excerpts when answering, and cite sources naturally inline as `[filename · section]`. If the attached documents do not contain the requested fact, say so clearly instead of guessing.\n\n",
        );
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

        let mut used_tokens = crate::commands::chat::estimate_persian_tokens(&prompt_block);
        let mut citations: Vec<KnowledgeCitation> = Vec::new();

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
                let entry_tokens = crate::commands::chat::estimate_persian_tokens(&entry);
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
                        excerpt: crate::knowledge::truncate_excerpt(&sec_content, 160),
                        mode: "bm25".to_string(),
                    });
                }

                if citations.len() <= 3 && used_tokens + 450 < token_budget {
                    if let Some((next_id, next_heading, next_content)) =
                        db.get_adjacent_knowledge_section(&hit.document_id, hit.ordinal + 1)?
                    {
                        if included_section_ids.insert(next_id) {
                            let neighbor_entry = format!(
                                "### [{} · {} (continued)]\n{}\n\n",
                                hit.relative_path, next_heading, next_content
                            );
                            let n_tok =
                                crate::commands::chat::estimate_persian_tokens(&neighbor_entry);
                            if used_tokens + n_tok <= token_budget {
                                prompt_block.push_str(&neighbor_entry);
                                used_tokens += n_tok;
                            }
                        }
                    }
                }
            }

            prompt_block.push_str("</local_knowledge>");
            return Ok(Some(crate::knowledge::KnowledgeGroundingContext {
                prompt_block,
                citations,
                mode: "bm25".to_string(),
            }));
        }

        for doc in &docs {
            let Some((_, heading, content)) = db.get_adjacent_knowledge_section(&doc.id, 0)? else {
                continue;
            };
            let entry = format!("### [{} · {}]\n{}\n\n", doc.relative_path, heading, content);
            let entry_tokens = crate::commands::chat::estimate_persian_tokens(&entry);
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
                excerpt: crate::knowledge::truncate_excerpt(&content, 160),
                mode: "outline".to_string(),
            });
        }

        prompt_block.push_str("</local_knowledge>");
        Ok(Some(crate::knowledge::KnowledgeGroundingContext {
            prompt_block,
            citations,
            mode: "outline".to_string(),
        }))
    }

    fn seed_synthetic_collection(
        db: &Database,
        col_id: &str,
        doc_count: usize,
        sections_per_doc: usize,
    ) {
        let now = Utc::now().to_rfc3339();
        let conn = db.lock_conn().unwrap();
        for d in 0..doc_count {
            let doc_id = format!("{col_id}-doc-{d:03}");
            let file_name = format!("doc_{d:03}.md");
            let rel_path = format!("folder_{:02}/{file_name}", d % 10);
            let mut total_chars = 0usize;
            conn.execute(
                "INSERT INTO knowledge_documents
                 (id, collection_id, file_name, relative_path, source_path, file_kind,
                  size_bytes, char_count, section_count, content_hash, modified_ms, indexed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'markdown', 2048, 4000, ?6, ?7, 0, ?8)",
                params![
                    doc_id,
                    col_id,
                    file_name,
                    rel_path,
                    rel_path,
                    sections_per_doc as i64,
                    format!("hash-{d}"),
                    now
                ],
            )
            .unwrap();

            for s in 0..sections_per_doc {
                let sec_id = format!("{doc_id}-sec-{s:02}");
                // Give first two sections of doc 0 the same heading to exercise duplicate-heading
                // citation deduplication; put the BM25 keyword in select sections.
                let heading = if d == 0 && s < 2 {
                    "Shared Architecture Heading".to_string()
                } else {
                    format!("Section {s} of doc {d:03}")
                };
                let keyword = if (d < 15 && s == 1) || (d == 0 && (s == 0 || s == 2)) {
                    "quantum_lattice_benchmark_token"
                } else {
                    "general_background_narrative"
                };
                let content = format!(
                    "Document {d:03} section {s} discusses {keyword} with offline SQLite storage and Persian متن نمونه برای آزمون سرعت بازیابی."
                );
                total_chars += content.chars().count();
                let fn_norm = normalize_for_fts_index(&file_name);
                let hd_norm = normalize_for_fts_index(&heading);
                let ct_norm = normalize_for_fts_index(&content);
                conn.execute(
                    "INSERT INTO knowledge_sections
                     (id, document_id, collection_id, ordinal, heading, content, char_count,
                      file_name_norm, heading_norm, content_norm)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    params![
                        sec_id,
                        doc_id,
                        col_id,
                        s as i64,
                        heading,
                        content,
                        content.chars().count() as i64,
                        fn_norm,
                        hd_norm,
                        ct_norm
                    ],
                )
                .unwrap();
            }

            conn.execute(
                "UPDATE knowledge_documents SET char_count = ?1 WHERE id = ?2",
                params![total_chars as i64, doc_id],
            )
            .unwrap();
        }
    }

    #[test]
    fn grounding_query_plans_use_knowledge_indexes() {
        let db = Database::open_in_memory().unwrap();
        let col = db
            .create_knowledge_collection("Plan Test", None, None)
            .unwrap();
        seed_synthetic_collection(&db, &col.id, 10, 4);

        let conn = db.lock_conn().unwrap();
        let explain = |sql: &str| -> Vec<String> {
            let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            stmt.query_map([], |r| r.get::<_, String>(3))
                .unwrap()
                .map(|r| r.unwrap())
                .collect()
        };

        let opening_plan = explain(
            "SELECT d.id, d.file_name, d.relative_path, s.heading, s.content
             FROM knowledge_documents d
             INNER JOIN knowledge_sections s
                 ON s.document_id = d.id AND s.ordinal = 0
             WHERE d.collection_id = 'c1'
             ORDER BY d.relative_path ASC",
        );
        assert!(
            opening_plan
                .iter()
                .any(|p| p.contains("idx_knowledge_docs_collection")),
            "expected idx_knowledge_docs_collection in list_opening_sections_for_collection plan, got: {opening_plan:?}"
        );
        assert!(
            opening_plan
                .iter()
                .any(|p| p.contains("idx_knowledge_sections_doc")),
            "expected idx_knowledge_sections_doc in list_opening_sections_for_collection plan, got: {opening_plan:?}"
        );

        let single_batch_plan = explain(
            "SELECT document_id, ordinal, id, heading, content
             FROM knowledge_sections
             WHERE (document_id = 'd1' AND ordinal = 1)",
        );
        assert!(
            single_batch_plan
                .iter()
                .any(|p| p.contains("idx_knowledge_sections_doc")),
            "expected idx_knowledge_sections_doc in single-pair batch plan, got: {single_batch_plan:?}"
        );

        let multi_batch_plan = explain(
            "SELECT document_id, ordinal, id, heading, content
             FROM knowledge_sections
             WHERE (document_id = 'd1' AND ordinal = 1)
                OR (document_id = 'd2' AND ordinal = 2)
                OR (document_id = 'd3' AND ordinal = 3)",
        );
        assert!(
            multi_batch_plan
                .iter()
                .any(|p| p.contains("idx_knowledge_sections_doc")),
            "expected idx_knowledge_sections_doc in multi-pair batch plan, got: {multi_batch_plan:?}"
        );
        assert!(
            multi_batch_plan
                .iter()
                .all(|p| !p.contains("SCAN knowledge_sections")),
            "unexpected full table scan in multi-pair batch plan: {multi_batch_plan:?}"
        );
    }

    #[test]
    fn grounding_modes_b_and_c_respect_query_count_bounds() {
        let db = Database::open_in_memory().unwrap();
        let col = db
            .create_knowledge_collection("Query Count Collection", None, None)
            .unwrap();
        seed_synthetic_collection(&db, &col.id, 60, 4);

        // Mode B with generous budget: 1 FTS5 query + 1 batched neighbor query = 2 section queries
        let trace = SqlTraceGuard::start(&db);
        let bm25_res = crate::knowledge::build_knowledge_grounding_with_budget(
            &db,
            &col.id,
            "quantum_lattice_benchmark_token",
            None,
            4096,
        )
        .unwrap()
        .expect("bm25 grounding expected");
        let bm25_sqls = trace.finish();
        assert_eq!(bm25_res.mode, "bm25");
        let bm25_section_queries = bm25_sqls
            .iter()
            .filter(|s| s.contains("knowledge_sections"))
            .count();
        assert_eq!(
            bm25_section_queries, 2,
            "Mode B with neighbor expansion must run exactly 2 section queries, got {bm25_section_queries}: {bm25_sqls:?}"
        );

        // Mode B with tight token budget where used_tokens + first_entry + 450 >= token_budget:
        // skips batched neighbor query completely -> 1 section query
        let trace_tight = SqlTraceGuard::start(&db);
        let bm25_tight = crate::knowledge::build_knowledge_grounding_with_budget(
            &db,
            &col.id,
            "quantum_lattice_benchmark_token",
            None,
            512,
        )
        .unwrap()
        .expect("tight bm25 grounding expected");
        let tight_sqls = trace_tight.finish();
        assert_eq!(bm25_tight.mode, "bm25");
        let tight_section_queries = tight_sqls
            .iter()
            .filter(|s| s.contains("knowledge_sections"))
            .count();
        assert_eq!(
            tight_section_queries, 1,
            "Mode B with tight budget must skip neighbor query (1 section query), got {tight_section_queries}: {tight_sqls:?}"
        );

        // Mode C with punctuation-only query (no FTS5 terms): 1 opening-section query for 60 docs
        let trace_outline_empty = SqlTraceGuard::start(&db);
        let outline_empty = crate::knowledge::build_knowledge_grounding_with_budget(
            &db, &col.id, "???", None, 4096,
        )
        .unwrap()
        .expect("outline grounding expected");
        let outline_empty_sqls = trace_outline_empty.finish();
        assert_eq!(outline_empty.mode, "outline");
        let outline_empty_section_queries = outline_empty_sqls
            .iter()
            .filter(|s| s.contains("knowledge_sections"))
            .count();
        assert_eq!(
            outline_empty_section_queries, 1,
            "Mode C must execute 1 section query regardless of document count, got {outline_empty_section_queries}: {outline_empty_sqls:?}"
        );

        // Mode C after a 0-hit FTS5 search: 1 FTS5 query + 1 opening-section query (still O(1))
        let trace_outline_miss = SqlTraceGuard::start(&db);
        let outline_miss = crate::knowledge::build_knowledge_grounding_with_budget(
            &db,
            &col.id,
            "xyzzy_nonexistent_token_999",
            None,
            4096,
        )
        .unwrap()
        .expect("outline fallback expected");
        let outline_miss_sqls = trace_outline_miss.finish();
        assert_eq!(outline_miss.mode, "outline");
        let opening_queries = outline_miss_sqls
            .iter()
            .filter(|s| s.contains("s.ordinal = 0"))
            .count();
        assert_eq!(
            opening_queries, 1,
            "Mode C opening-section fetch must execute exactly 1 query for 60 documents"
        );
    }

    #[test]
    fn grounding_batched_matches_baseline_byte_for_byte() {
        let db = Database::open_in_memory().unwrap();
        let col = db
            .create_knowledge_collection("Equivalence Collection", None, None)
            .unwrap();
        seed_synthetic_collection(&db, &col.id, 25, 3);

        // Delete ordinal 0 from one doc and ordinal 2 (a neighbor) from another to test missing rows
        {
            let conn = db.lock_conn().unwrap();
            conn.execute(
                "DELETE FROM knowledge_sections WHERE document_id = ?1 AND ordinal = 0",
                params![format!("{}-doc-003", col.id)],
            )
            .unwrap();
            conn.execute(
                "DELETE FROM knowledge_sections WHERE document_id = ?1 AND ordinal = 2",
                params![format!("{}-doc-001", col.id)],
            )
            .unwrap();
        }

        // Also seed a distinct ephemeral collection to cover dual-source chat turns
        let conv = db
            .create_conversation(Some("Dual source".into()), None, None)
            .unwrap();
        let eph = db
            .get_or_create_ephemeral_collection(Some(&conv.id), None)
            .unwrap();
        seed_synthetic_collection(&db, &eph.id, 15, 3);

        let assert_equivalent = |cid: &str, query: &str, hint: Option<&str>, budget: usize| {
            let expected = reference_baseline_grounding_with_budget(&db, cid, query, hint, budget)
                .unwrap()
                .expect("baseline expected");
            let actual = crate::knowledge::build_knowledge_grounding_with_budget(
                &db, cid, query, hint, budget,
            )
            .unwrap()
            .expect("actual expected");

            assert_eq!(actual.mode, expected.mode, "mode mismatch for {query}");
            assert_eq!(
                actual.prompt_block, expected.prompt_block,
                "prompt_block mismatch for {query} (budget={budget})"
            );
            assert_eq!(
                serde_json::to_value(&actual.citations).unwrap(),
                serde_json::to_value(&expected.citations).unwrap(),
                "citations mismatch for {query} (budget={budget})"
            );
        };

        // Mode B: duplicate headings + neighbor-is-next-hit + missing neighbor
        assert_equivalent(&col.id, "quantum_lattice_benchmark_token", None, 4096);
        // Mode B: tight token budget
        assert_equivalent(&col.id, "quantum_lattice_benchmark_token", None, 512);
        assert_equivalent(&col.id, "quantum_lattice_benchmark_token", None, 900);
        // Mode C: outline fallback with a document missing ordinal 0
        assert_equivalent(&col.id, "xyzzy_nonexistent_token_999", None, 4096);
        assert_equivalent(&col.id, "xyzzy_nonexistent_token_999", None, 600);
        // Dual-source ephemeral collection with split budget
        assert_equivalent(&eph.id, "quantum_lattice_benchmark_token", None, 2048);
        assert_equivalent(&eph.id, "xyzzy_nonexistent_token_999", None, 2048);
    }

    #[test]
    #[ignore = "reproducible 200-doc / 2,000-section latency benchmark; run with --release -- --ignored --nocapture"]
    fn grounding_benchmark_200_docs_2000_sections() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::open(&tmp.path().join("bench.db")).unwrap();
        let col = db
            .create_knowledge_collection("Benchmark 200x10", None, None)
            .unwrap();

        // Seed 200 documents x 10 sections = 2,000 sections (~350 chars/section -> est_full_tokens > 300k)
        {
            let now = Utc::now().to_rfc3339();
            let mut conn = db.lock_conn().unwrap();
            let tx = conn.transaction().unwrap();
            for d in 0..200usize {
                let doc_id = format!("bench-doc-{d:03}");
                let file_name = format!("doc_{d:03}.md");
                let rel_path = format!("dir_{:02}/{file_name}", d % 10);
                let mut total_chars = 0usize;
                tx.execute(
                    "INSERT INTO knowledge_documents
                     (id, collection_id, file_name, relative_path, source_path, file_kind,
                      size_bytes, char_count, section_count, content_hash, modified_ms, indexed_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, 'markdown', 4096, 4000, 10, ?6, 0, ?7)",
                    params![
                        doc_id,
                        col.id,
                        file_name,
                        rel_path,
                        rel_path,
                        format!("h-{d}"),
                        now
                    ],
                )
                .unwrap();
                for s in 0..10usize {
                    let sec_id = format!("{doc_id}-sec-{s:02}");
                    let heading = format!("Section {s} of doc {d:03}");
                    let keyword = if d < 20 && s == 2 {
                        "quantum_lattice_benchmark_token"
                    } else {
                        "standard_offline_document_body"
                    };
                    let content = format!(
                        "Doc {d:03} section {s} covers {keyword}. {}",
                        "این متن نمونه برای اندازه‌گیری عملکرد جستجوی محلی بدون امبدینگ در پایگاه داده است. "
                            .repeat(4)
                    );
                    total_chars += content.chars().count();
                    let fn_norm = normalize_for_fts_index(&file_name);
                    let hd_norm = normalize_for_fts_index(&heading);
                    let ct_norm = normalize_for_fts_index(&content);
                    tx.execute(
                        "INSERT INTO knowledge_sections
                         (id, document_id, collection_id, ordinal, heading, content, char_count,
                          file_name_norm, heading_norm, content_norm)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                        params![
                            sec_id,
                            doc_id,
                            col.id,
                            s as i64,
                            heading,
                            content,
                            content.chars().count() as i64,
                            fn_norm,
                            hd_norm,
                            ct_norm
                        ],
                    )
                    .unwrap();
                }
                tx.execute(
                    "UPDATE knowledge_documents SET char_count = ?1 WHERE id = ?2",
                    params![total_chars as i64, doc_id],
                )
                .unwrap();
            }
            tx.commit().unwrap();
        }

        // Verify query counts first
        let trace_b_base = SqlTraceGuard::start(&db);
        let b_base = reference_baseline_grounding_with_budget(
            &db,
            &col.id,
            "quantum_lattice_benchmark_token",
            None,
            8192,
        )
        .unwrap()
        .unwrap();
        let b_base_queries = trace_b_base
            .finish()
            .into_iter()
            .filter(|s| s.contains("knowledge_sections"))
            .count();

        let trace_b_opt = SqlTraceGuard::start(&db);
        let b_opt = crate::knowledge::build_knowledge_grounding_with_budget(
            &db,
            &col.id,
            "quantum_lattice_benchmark_token",
            None,
            8192,
        )
        .unwrap()
        .unwrap();
        let b_opt_queries = trace_b_opt
            .finish()
            .into_iter()
            .filter(|s| s.contains("knowledge_sections"))
            .count();
        assert_eq!(b_base.prompt_block, b_opt.prompt_block);
        assert_eq!(b_base_queries, 16);
        assert_eq!(b_opt_queries, 2);

        let trace_c_base = SqlTraceGuard::start(&db);
        let c_base = reference_baseline_grounding_with_budget(&db, &col.id, "???", None, 100_000)
            .unwrap()
            .unwrap();
        let c_base_queries = trace_c_base
            .finish()
            .into_iter()
            .filter(|s| s.contains("knowledge_sections"))
            .count();

        let trace_c_opt = SqlTraceGuard::start(&db);
        let c_opt = crate::knowledge::build_knowledge_grounding_with_budget(
            &db, &col.id, "???", None, 100_000,
        )
        .unwrap()
        .unwrap();
        let c_opt_queries = trace_c_opt
            .finish()
            .into_iter()
            .filter(|s| s.contains("knowledge_sections"))
            .count();
        assert_eq!(c_base.prompt_block, c_opt.prompt_block);
        assert_eq!(c_base_queries, 200);
        assert_eq!(c_opt_queries, 1);

        // Warmup + timed iterations
        const ITERS: u32 = 100;
        for _ in 0..10 {
            let _ = reference_baseline_grounding_with_budget(
                &db,
                &col.id,
                "quantum_lattice_benchmark_token",
                None,
                8192,
            )
            .unwrap();
            let _ = crate::knowledge::build_knowledge_grounding_with_budget(
                &db,
                &col.id,
                "quantum_lattice_benchmark_token",
                None,
                8192,
            )
            .unwrap();
        }

        let t0 = std::time::Instant::now();
        for _ in 0..ITERS {
            let _ = reference_baseline_grounding_with_budget(
                &db,
                &col.id,
                "quantum_lattice_benchmark_token",
                None,
                8192,
            )
            .unwrap();
        }
        let b_base_ms = t0.elapsed().as_secs_f64() * 1000.0 / f64::from(ITERS);

        let t1 = std::time::Instant::now();
        for _ in 0..ITERS {
            let _ = crate::knowledge::build_knowledge_grounding_with_budget(
                &db,
                &col.id,
                "quantum_lattice_benchmark_token",
                None,
                8192,
            )
            .unwrap();
        }
        let b_opt_ms = t1.elapsed().as_secs_f64() * 1000.0 / f64::from(ITERS);

        let t2 = std::time::Instant::now();
        for _ in 0..ITERS {
            let _ = reference_baseline_grounding_with_budget(&db, &col.id, "???", None, 100_000)
                .unwrap();
        }
        let c_base_ms = t2.elapsed().as_secs_f64() * 1000.0 / f64::from(ITERS);

        let t3 = std::time::Instant::now();
        for _ in 0..ITERS {
            let _ = crate::knowledge::build_knowledge_grounding_with_budget(
                &db, &col.id, "???", None, 100_000,
            )
            .unwrap();
        }
        let c_opt_ms = t3.elapsed().as_secs_f64() * 1000.0 / f64::from(ITERS);

        let b_speedup = b_base_ms / b_opt_ms;
        let c_speedup = c_base_ms / c_opt_ms;

        // Also time the SQLite section-retrieval layer directly (excluding doc-list & Rust prompt formatting)
        let docs = db.list_knowledge_documents(&col.id).unwrap();
        let t_db_b0 = std::time::Instant::now();
        for _ in 0..ITERS {
            let hits = db
                .search_knowledge_sections(Some(&col.id), "quantum_lattice_benchmark_token", 12)
                .unwrap();
            for (i, h) in hits.iter().enumerate() {
                let _ = db.get_knowledge_section_content(&h.section_id).unwrap();
                if i < 3 {
                    let _ = db
                        .get_adjacent_knowledge_section(&h.document_id, h.ordinal + 1)
                        .unwrap();
                }
            }
        }
        let db_b_base_ms = t_db_b0.elapsed().as_secs_f64() * 1000.0 / f64::from(ITERS);

        let t_db_b1 = std::time::Instant::now();
        for _ in 0..ITERS {
            let hits = db
                .search_knowledge_sections_for_grounding(
                    &col.id,
                    "quantum_lattice_benchmark_token",
                    12,
                )
                .unwrap();
            let keys: Vec<(&str, usize)> = hits
                .iter()
                .map(|h| (h.document_id.as_str(), h.ordinal + 1))
                .collect();
            let _ = db.get_adjacent_knowledge_sections_batch(&keys).unwrap();
        }
        let db_b_opt_ms = t_db_b1.elapsed().as_secs_f64() * 1000.0 / f64::from(ITERS);

        let t_db_c0 = std::time::Instant::now();
        for _ in 0..ITERS {
            for doc in &docs {
                let _ = db.get_adjacent_knowledge_section(&doc.id, 0).unwrap();
            }
        }
        let db_c_base_ms = t_db_c0.elapsed().as_secs_f64() * 1000.0 / f64::from(ITERS);

        let t_db_c1 = std::time::Instant::now();
        for _ in 0..ITERS {
            let _ = db.list_opening_sections_for_collection(&col.id).unwrap();
        }
        let db_c_opt_ms = t_db_c1.elapsed().as_secs_f64() * 1000.0 / f64::from(ITERS);

        println!(
            "Mode B end-to-end (200 docs, 2000 sections): {b_base_queries} -> {b_opt_queries} queries | {b_base_ms:.3}ms -> {b_opt_ms:.3}ms ({b_speedup:.2}x speedup)"
        );
        println!(
            "Mode B SQLite fetch (200 docs, 2000 sections): {b_base_queries} -> {b_opt_queries} queries | {db_b_base_ms:.3}ms -> {db_b_opt_ms:.3}ms ({:.2}x speedup)",
            db_b_base_ms / db_b_opt_ms
        );
        println!(
            "Mode C end-to-end (200 docs, 2000 sections): {c_base_queries} -> {c_opt_queries} queries | {c_base_ms:.3}ms -> {c_opt_ms:.3}ms ({c_speedup:.2}x speedup)"
        );
        println!(
            "Mode C SQLite fetch (200 docs, 2000 sections): {c_base_queries} -> {c_opt_queries} queries | {db_c_base_ms:.3}ms -> {db_c_opt_ms:.3}ms ({:.2}x speedup)",
            db_c_base_ms / db_c_opt_ms
        );
    }
}
