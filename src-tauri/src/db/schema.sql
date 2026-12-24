PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;
PRAGMA synchronous = NORMAL;
PRAGMA cache_size = -16000;
PRAGMA temp_store = MEMORY;

CREATE TABLE IF NOT EXISTS model_profiles (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    display_name_fa TEXT NOT NULL,
    file_path TEXT NOT NULL,
    catalog_id TEXT,
    size_bytes INTEGER NOT NULL DEFAULT 0,
    quantization TEXT NOT NULL DEFAULT 'Q4_K_M',
    architecture TEXT NOT NULL DEFAULT 'gguf',
    params_b REAL NOT NULL DEFAULT 7.0,
    system_prompt TEXT NOT NULL DEFAULT '',
    chat_template TEXT,
    temperature REAL NOT NULL DEFAULT 0.7,
    top_p REAL NOT NULL DEFAULT 0.9,
    repeat_penalty REAL NOT NULL DEFAULT 1.1,
    ctx_size INTEGER NOT NULL DEFAULT 4096,
    n_gpu_layers INTEGER NOT NULL DEFAULT 999,
    flash_attn INTEGER NOT NULL DEFAULT 1,
    kv_cache_type TEXT NOT NULL DEFAULT 'q8_0',
    mmproj_path TEXT,
    lora_path TEXT,
    lora_scale REAL NOT NULL DEFAULT 1.0,
    is_custom INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS conversations (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    normalized_title TEXT NOT NULL DEFAULT '',
    model_profile_id TEXT,
    system_prompt_override TEXT,
    active_leaf_id TEXT,
    knowledge_collection_id TEXT,
    pinned INTEGER NOT NULL DEFAULT 0,
    archived INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    FOREIGN KEY (model_profile_id) REFERENCES model_profiles(id) ON DELETE SET NULL
);

CREATE TABLE IF NOT EXISTS messages (
    id TEXT PRIMARY KEY,
    conversation_id TEXT NOT NULL,
    parent_id TEXT,
    role TEXT NOT NULL CHECK (role IN ('system', 'user', 'assistant')),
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
    FOREIGN KEY (conversation_id) REFERENCES conversations(id) ON DELETE CASCADE,
    FOREIGN KEY (parent_id) REFERENCES messages(id) ON DELETE SET NULL
);

CREATE INDEX IF NOT EXISTS idx_messages_conversation ON messages(conversation_id, created_at);
CREATE INDEX IF NOT EXISTS idx_messages_parent ON messages(parent_id);
CREATE INDEX IF NOT EXISTS idx_messages_starred ON messages(starred) WHERE starred = 1;
CREATE INDEX IF NOT EXISTS idx_messages_conv_starred ON messages(conversation_id, starred);
CREATE INDEX IF NOT EXISTS idx_conversations_updated ON conversations(updated_at DESC);

-- Full-Text Search (FTS5) external-content table bound to `messages`, indexed with
-- Persian-normalized, diacritic-stripped, ZWNJ-tolerant text via `rowid`.
CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
    normalized_content,
    content='messages',
    content_rowid='rowid',
    tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TRIGGER IF NOT EXISTS messages_ai AFTER INSERT ON messages BEGIN
    INSERT INTO messages_fts(rowid, normalized_content)
    VALUES (new.rowid, new.normalized_content);
END;

CREATE TRIGGER IF NOT EXISTS messages_ad AFTER DELETE ON messages BEGIN
    INSERT INTO messages_fts(messages_fts, rowid, normalized_content)
    VALUES ('delete', old.rowid, old.normalized_content);
END;

CREATE TRIGGER IF NOT EXISTS messages_au AFTER UPDATE OF normalized_content ON messages BEGIN
    INSERT INTO messages_fts(messages_fts, rowid, normalized_content)
    VALUES ('delete', old.rowid, old.normalized_content);
    INSERT INTO messages_fts(rowid, normalized_content)
    VALUES (new.rowid, new.normalized_content);
END;

-- Full-Text Search (FTS5) external-content table bound to `conversations`, indexed with
-- Persian-normalized, diacritic-stripped, ZWNJ- and space-collapsed-tolerant titles via `rowid`.
CREATE VIRTUAL TABLE IF NOT EXISTS conversations_fts USING fts5(
    normalized_title,
    content='conversations',
    content_rowid='rowid',
    tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TRIGGER IF NOT EXISTS conversations_ai AFTER INSERT ON conversations BEGIN
    INSERT INTO conversations_fts(rowid, normalized_title)
    VALUES (new.rowid, new.normalized_title);
END;

CREATE TRIGGER IF NOT EXISTS conversations_ad AFTER DELETE ON conversations BEGIN
    INSERT INTO conversations_fts(conversations_fts, rowid, normalized_title)
    VALUES ('delete', old.rowid, old.normalized_title);
END;

CREATE TRIGGER IF NOT EXISTS conversations_au AFTER UPDATE OF normalized_title ON conversations BEGIN
    INSERT INTO conversations_fts(conversations_fts, rowid, normalized_title)
    VALUES ('delete', old.rowid, old.normalized_title);
    INSERT INTO conversations_fts(rowid, normalized_title)
    VALUES (new.rowid, new.normalized_title);
END;

-- Local RAG embeddings table ready for `sqlite-vec` (`vec0` virtual table upgrade)
-- while supporting pure-Rust cosine search immediately with zero external DLLs.
CREATE TABLE IF NOT EXISTS embeddings (
    id TEXT PRIMARY KEY,
    source_type TEXT NOT NULL,
    source_id TEXT NOT NULL,
    chunk_text TEXT NOT NULL,
    embedding_blob BLOB NOT NULL,
    dim INTEGER NOT NULL,
    model_id TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_embeddings_source ON embeddings(source_type, source_id);

CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY,
    value_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS generated_images (
    id TEXT PRIMARY KEY,
    prompt TEXT NOT NULL,
    enhanced_prompt TEXT,
    negative_prompt TEXT NOT NULL DEFAULT '',
    style_preset TEXT NOT NULL DEFAULT 'none',
    model_id TEXT NOT NULL,
    width INTEGER NOT NULL,
    height INTEGER NOT NULL,
    steps INTEGER NOT NULL,
    cfg_scale REAL NOT NULL,
    seed INTEGER NOT NULL,
    generation_ms INTEGER NOT NULL DEFAULT 0,
    file_path TEXT NOT NULL,
    file_size_bytes INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_generated_images_created ON generated_images(created_at DESC);

CREATE TABLE IF NOT EXISTS message_attachments (
    id TEXT PRIMARY KEY,
    message_id TEXT NOT NULL,
    kind TEXT NOT NULL DEFAULT 'image',
    mime_type TEXT NOT NULL,
    file_name TEXT NOT NULL,
    file_path TEXT NOT NULL,
    size_bytes INTEGER NOT NULL DEFAULT 0,
    width INTEGER,
    height INTEGER,
    created_at TEXT NOT NULL,
    FOREIGN KEY (message_id) REFERENCES messages(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_message_attachments_msg ON message_attachments(message_id, created_at);

CREATE TABLE IF NOT EXISTS knowledge_collections (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    source_folder TEXT,
    ephemeral_conversation_id TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS knowledge_documents (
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

CREATE INDEX IF NOT EXISTS idx_knowledge_docs_collection ON knowledge_documents(collection_id, relative_path);

CREATE TABLE IF NOT EXISTS knowledge_sections (
    id TEXT PRIMARY KEY,
    document_id TEXT NOT NULL,
    collection_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL,
    heading TEXT NOT NULL DEFAULT '',
    content TEXT NOT NULL,
    char_count INTEGER NOT NULL DEFAULT 0,
    file_name_norm TEXT NOT NULL DEFAULT '',
    heading_norm TEXT NOT NULL DEFAULT '',
    content_norm TEXT NOT NULL DEFAULT '',
    FOREIGN KEY (document_id) REFERENCES knowledge_documents(id) ON DELETE CASCADE,
    FOREIGN KEY (collection_id) REFERENCES knowledge_collections(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_knowledge_sections_doc ON knowledge_sections(document_id, ordinal);
CREATE INDEX IF NOT EXISTS idx_knowledge_sections_col ON knowledge_sections(collection_id);

-- Zero-Embedding Agentic Knowledge Search: external-content Persian-normalized FTS5 BM25 index
CREATE VIRTUAL TABLE IF NOT EXISTS knowledge_sections_fts USING fts5(
    file_name_norm,
    heading_norm,
    content_norm,
    content='knowledge_sections',
    content_rowid='rowid',
    tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TRIGGER IF NOT EXISTS knowledge_sections_ai AFTER INSERT ON knowledge_sections BEGIN
    INSERT INTO knowledge_sections_fts(rowid, file_name_norm, heading_norm, content_norm)
    VALUES (new.rowid, new.file_name_norm, new.heading_norm, new.content_norm);
END;

CREATE TRIGGER IF NOT EXISTS knowledge_sections_ad AFTER DELETE ON knowledge_sections BEGIN
    INSERT INTO knowledge_sections_fts(knowledge_sections_fts, rowid, file_name_norm, heading_norm, content_norm)
    VALUES ('delete', old.rowid, old.file_name_norm, old.heading_norm, old.content_norm);
END;

CREATE TRIGGER IF NOT EXISTS knowledge_sections_au AFTER UPDATE OF file_name_norm, heading_norm, content_norm ON knowledge_sections BEGIN
    INSERT INTO knowledge_sections_fts(knowledge_sections_fts, rowid, file_name_norm, heading_norm, content_norm)
    VALUES ('delete', old.rowid, old.file_name_norm, old.heading_norm, old.content_norm);
    INSERT INTO knowledge_sections_fts(rowid, file_name_norm, heading_norm, content_norm)
    VALUES (new.rowid, new.file_name_norm, new.heading_norm, new.content_norm);
END;

-- Model Context Protocol (MCP) configured tool servers (stdio + Streamable HTTP)
CREATE TABLE IF NOT EXISTS mcp_servers (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    transport TEXT NOT NULL CHECK (transport IN ('stdio', 'http')),
    command TEXT,
    args_json TEXT NOT NULL DEFAULT '[]',
    env_json TEXT NOT NULL DEFAULT '{}',
    url TEXT,
    headers_json TEXT NOT NULL DEFAULT '{}',
    enabled INTEGER NOT NULL DEFAULT 1,
    auto_approve_read_only INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

-- Custom Assistants / Personas (bundling system prompt, model, sampling, knowledge & MCP tools)
CREATE TABLE IF NOT EXISTS assistants (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    name_fa TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    description_fa TEXT NOT NULL DEFAULT '',
    icon TEXT NOT NULL DEFAULT 'spark',
    system_prompt TEXT NOT NULL DEFAULT '',
    model_profile_id TEXT,
    temperature REAL,
    top_p REAL,
    knowledge_collection_id TEXT,
    allowed_mcp_servers_json TEXT NOT NULL DEFAULT '[]',
    is_builtin INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

-- Named multi-provider remote API profiles with isolated credentials
CREATE TABLE IF NOT EXISTS remote_providers (
    id TEXT PRIMARY KEY,
    label TEXT NOT NULL,
    preset_id TEXT,
    base_url TEXT NOT NULL,
    api_key TEXT,
    default_model TEXT NOT NULL DEFAULT '',
    format TEXT NOT NULL DEFAULT 'open_ai_compatible' CHECK (format IN ('open_ai_compatible', 'anthropic_messages')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
