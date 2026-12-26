use std::collections::HashSet;
use std::fs;
use std::path::Path;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::chat::memory::{
    build_fts_or_query, build_rolling_compaction_summary, normalize_memory_category,
    truncate_chars, EpisodicSnippet, MemoryEntry,
};
use crate::llm::{ChatMessage, ChatRole};

const MAX_MEMORIES: usize = 200;
const DEFAULT_SESSION_TITLE: &str = "New Chat";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatHistoryEntry {
    pub id: String,
    #[serde(default)]
    pub session_id: String,
    /// `"user"` or `"assistant"`
    pub role: String,
    pub text: String,
    #[serde(default)]
    pub mood: Option<String>,
    pub timestamp: String,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
}

impl ChatHistoryEntry {
    pub fn user(text: String) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            session_id: String::new(),
            role: "user".to_string(),
            text,
            mood: None,
            timestamp: Utc::now().to_rfc3339(),
            provider: None,
            model: None,
        }
    }

    pub fn assistant(
        text: String,
        mood: Option<String>,
        provider: Option<String>,
        model: Option<String>,
    ) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            session_id: String::new(),
            role: "assistant".to_string(),
            text,
            mood,
            timestamp: Utc::now().to_rfc3339(),
            provider,
            model,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatSessionSummary {
    pub id: String,
    pub title: String,
    pub message_count: usize,
    pub created_at: String,
    pub updated_at: String,
    pub last_message_preview: Option<String>,
    pub is_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatSearchHit {
    pub message: ChatHistoryEntry,
    pub session_title: String,
}

/// Embedded SQLite + FTS5 store managing multi-session conversation history,
/// rolling context compaction, cross-session episodic recall, and persistent long-term memory.
pub struct ChatHistoryStore {
    conn: Connection,
    active_session_id: String,
}

impl ChatHistoryStore {
    pub fn load_or_empty(app_data_dir: &Path) -> Self {
        let _ = fs::create_dir_all(app_data_dir);
        let db_path = app_data_dir.join("peekchan.db");
        let conn = Connection::open(&db_path).unwrap_or_else(|err| {
            tracing::error!(
                "Failed to open SQLite DB at {:?} ({}); falling back to in-memory DB",
                db_path,
                err
            );
            Connection::open_in_memory().expect("Failed to open in-memory SQLite DB")
        });

        let _ = conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             PRAGMA synchronous = NORMAL;",
        );

        let mut store = Self {
            conn,
            active_session_id: String::new(),
        };
        if let Err(err) = store.init_schema() {
            tracing::error!("Failed to initialize SQLite schema: {}", err);
        }
        store.migrate_legacy_json_if_needed(app_data_dir);
        store.ensure_active_session();
        store
    }

    fn init_schema(&self) -> Result<(), rusqlite::Error> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS app_meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS sessions (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS messages (
                id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
                role TEXT NOT NULL,
                text TEXT NOT NULL,
                mood TEXT,
                provider TEXT,
                model TEXT,
                timestamp TEXT NOT NULL,
                seq INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_messages_session_seq
                ON messages(session_id, seq);

            CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
                message_id UNINDEXED,
                session_id UNINDEXED,
                text
            );

            CREATE TABLE IF NOT EXISTS memories (
                id TEXT PRIMARY KEY,
                category TEXT NOT NULL,
                content TEXT NOT NULL,
                pinned INTEGER NOT NULL DEFAULT 0,
                source TEXT NOT NULL DEFAULT 'manual',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_memories_pinned_updated
                ON memories(pinned DESC, updated_at DESC);

            CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(
                memory_id UNINDEXED,
                category UNINDEXED,
                content
            );",
        )
    }

    fn migrate_legacy_json_if_needed(&mut self, app_data_dir: &Path) {
        let session_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))
            .unwrap_or(0);
        if session_count > 0 {
            return;
        }

        let legacy_path = app_data_dir.join("history.json");
        if !legacy_path.exists() {
            return;
        }

        let Ok(raw) = fs::read_to_string(&legacy_path) else {
            return;
        };
        let Ok(legacy_entries) = serde_json::from_str::<Vec<ChatHistoryEntry>>(&raw) else {
            return;
        };
        if legacy_entries.is_empty() {
            return;
        }

        let title = legacy_entries
            .iter()
            .find(|e| e.role == "user" && !e.text.trim().is_empty())
            .map(|e| derive_session_title(&e.text))
            .unwrap_or_else(|| "Previous Conversation".to_string());

        let created_at = legacy_entries
            .first()
            .map(|e| e.timestamp.clone())
            .unwrap_or_else(|| Utc::now().to_rfc3339());
        let updated_at = legacy_entries
            .last()
            .map(|e| e.timestamp.clone())
            .unwrap_or_else(|| created_at.clone());
        let sid = uuid::Uuid::new_v4().to_string();

        if let Ok(tx) = self.conn.transaction() {
            let insert_ok = tx
                .execute(
                    "INSERT INTO sessions (id, title, created_at, updated_at) VALUES (?1, ?2, ?3, ?4)",
                    params![&sid, &title, &created_at, &updated_at],
                )
                .and_then(|_| {
                    for (idx, e) in legacy_entries.iter().enumerate() {
                        let msg_id = if e.id.trim().is_empty() {
                            uuid::Uuid::new_v4().to_string()
                        } else {
                            e.id.clone()
                        };
                        tx.execute(
                            "INSERT OR IGNORE INTO messages
                             (id, session_id, role, text, mood, provider, model, timestamp, seq)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                            params![
                                &msg_id,
                                &sid,
                                &e.role,
                                &e.text,
                                &e.mood,
                                &e.provider,
                                &e.model,
                                &e.timestamp,
                                (idx + 1) as i64
                            ],
                        )?;
                        tx.execute(
                            "INSERT INTO messages_fts (message_id, session_id, text) VALUES (?1, ?2, ?3)",
                            params![&msg_id, &sid, &e.text],
                        )?;
                    }
                    tx.execute(
                        "INSERT OR REPLACE INTO app_meta (key, value) VALUES ('active_session_id', ?1)",
                        params![&sid],
                    )?;
                    Ok(())
                });

            if insert_ok.is_ok() && tx.commit().is_ok() {
                self.active_session_id = sid;
                let backup = app_data_dir.join("history.json.migrated");
                let _ = fs::rename(&legacy_path, &backup);
                tracing::info!(
                    "Migrated {} legacy messages from history.json into SQLite",
                    legacy_entries.len()
                );
            }
        }
    }

    fn ensure_active_session(&mut self) {
        if !self.active_session_id.is_empty() && self.session_exists(&self.active_session_id) {
            return;
        }

        let stored: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM app_meta WHERE key = 'active_session_id'",
                [],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();

        if let Some(sid) = stored {
            if self.session_exists(&sid) {
                self.active_session_id = sid;
                return;
            }
        }

        let latest: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM sessions ORDER BY updated_at DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();

        if let Some(sid) = latest {
            self.active_session_id = sid.clone();
            let _ = self.save_active_session_meta(&sid);
            return;
        }

        if let Ok(summary) = self.create_session(None) {
            self.active_session_id = summary.id;
        }
    }

    fn session_exists(&self, session_id: &str) -> bool {
        self.conn
            .query_row(
                "SELECT 1 FROM sessions WHERE id = ?1",
                params![session_id],
                |_| Ok(()),
            )
            .optional()
            .ok()
            .flatten()
            .is_some()
    }

    fn save_active_session_meta(&self, session_id: &str) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO app_meta (key, value) VALUES ('active_session_id', ?1)",
                params![session_id],
            )
            .map(|_| ())
            .map_err(|e| format!("Failed to persist active session: {}", e))
    }

    pub fn active_session_id(&self) -> String {
        self.active_session_id.clone()
    }

    // ── Session Management ───────────────────────────────────────────────────

    pub fn list_sessions(&self) -> Vec<ChatSessionSummary> {
        let mut stmt = match self.conn.prepare(
            "SELECT s.id, s.title, s.created_at, s.updated_at,
                    (SELECT COUNT(*) FROM messages m WHERE m.session_id = s.id) AS msg_count,
                    (SELECT m.text FROM messages m WHERE m.session_id = s.id ORDER BY m.seq DESC LIMIT 1) AS last_text
             FROM sessions s
             ORDER BY s.updated_at DESC",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };

        let active = self.active_session_id.as_str();
        let rows = match stmt.query_map([], |row| {
            let id: String = row.get(0)?;
            let last_raw: Option<String> = row.get(5)?;
            let preview = last_raw.map(|t| {
                let compact = t.split_whitespace().collect::<Vec<_>>().join(" ");
                truncate_chars(&compact, 80)
            });
            Ok(ChatSessionSummary {
                is_active: id == active,
                id,
                title: row.get(1)?,
                created_at: row.get(2)?,
                updated_at: row.get(3)?,
                message_count: row.get::<_, i64>(4)?.max(0) as usize,
                last_message_preview: preview,
            })
        }) {
            Ok(r) => r,
            Err(_) => return Vec::new(),
        };

        rows.filter_map(Result::ok).collect()
    }

    pub fn create_session(&mut self, title: Option<&str>) -> Result<ChatSessionSummary, String> {
        let now = Utc::now().to_rfc3339();
        let id = uuid::Uuid::new_v4().to_string();
        let clean_title = title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| truncate_chars(s, 64))
            .unwrap_or_else(|| DEFAULT_SESSION_TITLE.to_string());

        self.conn
            .execute(
                "INSERT INTO sessions (id, title, created_at, updated_at) VALUES (?1, ?2, ?3, ?4)",
                params![&id, &clean_title, &now, &now],
            )
            .map_err(|e| format!("Failed to create chat session: {}", e))?;

        self.active_session_id = id.clone();
        self.save_active_session_meta(&id)?;

        Ok(ChatSessionSummary {
            id,
            title: clean_title,
            message_count: 0,
            created_at: now.clone(),
            updated_at: now,
            last_message_preview: None,
            is_active: true,
        })
    }

    pub fn switch_session(&mut self, session_id: &str) -> Result<ChatSessionSummary, String> {
        if !self.session_exists(session_id) {
            return Err(format!("Session '{}' not found", session_id));
        }
        self.active_session_id = session_id.to_string();
        self.save_active_session_meta(session_id)?;
        self.list_sessions()
            .into_iter()
            .find(|s| s.id == session_id)
            .ok_or_else(|| format!("Session '{}' not found", session_id))
    }

    pub fn rename_session(
        &mut self,
        session_id: &str,
        new_title: &str,
    ) -> Result<ChatSessionSummary, String> {
        let trimmed = new_title.trim();
        if trimmed.is_empty() {
            return Err("Session title cannot be empty".to_string());
        }
        let clean = truncate_chars(trimmed, 64);
        let updated = self
            .conn
            .execute(
                "UPDATE sessions SET title = ?1 WHERE id = ?2",
                params![&clean, session_id],
            )
            .map_err(|e| format!("Failed to rename session: {}", e))?;
        if updated == 0 {
            return Err(format!("Session '{}' not found", session_id));
        }
        self.list_sessions()
            .into_iter()
            .find(|s| s.id == session_id)
            .ok_or_else(|| format!("Session '{}' not found", session_id))
    }

    pub fn delete_session(&mut self, session_id: &str) -> Result<String, String> {
        let tx = self
            .conn
            .transaction()
            .map_err(|e| format!("Failed to start delete transaction: {}", e))?;
        tx.execute(
            "DELETE FROM messages_fts WHERE session_id = ?1",
            params![session_id],
        )
        .map_err(|e| format!("Failed to delete session FTS rows: {}", e))?;
        tx.execute("DELETE FROM sessions WHERE id = ?1", params![session_id])
            .map_err(|e| format!("Failed to delete session: {}", e))?;
        tx.commit()
            .map_err(|e| format!("Failed to commit session deletion: {}", e))?;

        if self.active_session_id == session_id {
            self.active_session_id.clear();
            self.ensure_active_session();
        }
        Ok(self.active_session_id.clone())
    }

    // ── Messages & Context Window ────────────────────────────────────────────

    pub fn list(&self) -> Vec<ChatHistoryEntry> {
        self.list_for_session(&self.active_session_id)
    }

    pub fn list_for_session(&self, session_id: &str) -> Vec<ChatHistoryEntry> {
        let mut stmt = match self.conn.prepare(
            "SELECT id, session_id, role, text, mood, timestamp, provider, model
             FROM messages
             WHERE session_id = ?1
             ORDER BY seq ASC",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };

        let rows = match stmt.query_map(params![session_id], |row| {
            Ok(ChatHistoryEntry {
                id: row.get(0)?,
                session_id: row.get(1)?,
                role: row.get(2)?,
                text: row.get(3)?,
                mood: row.get(4)?,
                timestamp: row.get(5)?,
                provider: row.get(6)?,
                model: row.get(7)?,
            })
        }) {
            Ok(r) => r,
            Err(_) => return Vec::new(),
        };

        rows.filter_map(Result::ok).collect()
    }

    pub fn push(&mut self, entry: ChatHistoryEntry) -> ChatHistoryEntry {
        let sid = self.active_session_id.clone();
        self.push_to_session(&sid, entry)
    }

    pub fn push_to_session(
        &mut self,
        session_id: &str,
        mut entry: ChatHistoryEntry,
    ) -> ChatHistoryEntry {
        if !self.session_exists(session_id) {
            self.ensure_active_session();
        }
        let target_sid = if self.session_exists(session_id) {
            session_id.to_string()
        } else {
            self.active_session_id.clone()
        };

        entry.session_id = target_sid.clone();

        let next_seq: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(MAX(seq), 0) + 1 FROM messages WHERE session_id = ?1",
                params![&target_sid],
                |r| r.get(0),
            )
            .unwrap_or(1);

        if let Ok(tx) = self.conn.transaction() {
            let _ = tx.execute(
                "INSERT INTO messages (id, session_id, role, text, mood, provider, model, timestamp, seq)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    &entry.id,
                    &entry.session_id,
                    &entry.role,
                    &entry.text,
                    &entry.mood,
                    &entry.provider,
                    &entry.model,
                    &entry.timestamp,
                    next_seq
                ],
            );
            let _ = tx.execute(
                "INSERT INTO messages_fts (message_id, session_id, text) VALUES (?1, ?2, ?3)",
                params![&entry.id, &entry.session_id, &entry.text],
            );

            // Auto-title untitled sessions from the first user prompt
            if entry.role == "user" && !entry.text.trim().is_empty() {
                let current_title: Option<String> = tx
                    .query_row(
                        "SELECT title FROM sessions WHERE id = ?1",
                        params![&target_sid],
                        |r| r.get(0),
                    )
                    .optional()
                    .ok()
                    .flatten();
                if current_title.as_deref() == Some(DEFAULT_SESSION_TITLE) {
                    let auto_title = derive_session_title(&entry.text);
                    let _ = tx.execute(
                        "UPDATE sessions SET title = ?1, updated_at = ?2 WHERE id = ?3",
                        params![&auto_title, &entry.timestamp, &target_sid],
                    );
                } else {
                    let _ = tx.execute(
                        "UPDATE sessions SET updated_at = ?1 WHERE id = ?2",
                        params![&entry.timestamp, &target_sid],
                    );
                }
            } else {
                let _ = tx.execute(
                    "UPDATE sessions SET updated_at = ?1 WHERE id = ?2",
                    params![&entry.timestamp, &target_sid],
                );
            }

            let _ = tx.commit();
        }

        entry
    }

    pub fn clear(&mut self) -> Result<(), String> {
        let sid = self.active_session_id.clone();
        self.clear_session(&sid)
    }

    pub fn clear_session(&mut self, session_id: &str) -> Result<(), String> {
        let tx = self
            .conn
            .transaction()
            .map_err(|e| format!("Failed to start clear transaction: {}", e))?;
        tx.execute(
            "DELETE FROM messages_fts WHERE session_id = ?1",
            params![session_id],
        )
        .map_err(|e| format!("Failed to clear FTS messages: {}", e))?;
        tx.execute(
            "DELETE FROM messages WHERE session_id = ?1",
            params![session_id],
        )
        .map_err(|e| format!("Failed to clear session messages: {}", e))?;
        tx.execute(
            "UPDATE sessions SET title = ?1, updated_at = ?2 WHERE id = ?3",
            params![DEFAULT_SESSION_TITLE, Utc::now().to_rfc3339(), session_id],
        )
        .map_err(|e| format!("Failed to reset session title: {}", e))?;
        tx.commit()
            .map_err(|e| format!("Failed to commit clear: {}", e))
    }

    /// Returns up to the most recent `limit` messages for the active session converted into LLM
    /// [`ChatMessage`]s, plus an optional rolling compaction recap of any older messages outside
    /// the window.
    ///
    /// Drops any leading `assistant` messages produced when slicing the rolling window mid-exchange
    /// so providers with strict role-ordering contracts (such as Anthropic's Messages API and
    /// Jinja-templated local models) never receive an orphaned assistant reply first.
    pub fn recent_llm_messages_with_compaction(
        &self,
        session_id: &str,
        limit: usize,
    ) -> (Vec<ChatMessage>, Option<String>) {
        if limit == 0 {
            return (Vec::new(), None);
        }
        let entries = self.list_for_session(session_id);
        let split_at = entries.len().saturating_sub(limit);
        let rolling_summary = if split_at > 0 {
            build_rolling_compaction_summary(&entries[..split_at])
        } else {
            None
        };

        let messages = entries[split_at..]
            .iter()
            .filter_map(|e| match e.role.as_str() {
                "user" => Some(ChatMessage::user(e.text.clone())),
                "assistant" => Some(ChatMessage::assistant(e.text.clone())),
                _ => None,
            })
            .skip_while(|msg| msg.role != ChatRole::User)
            .collect();

        (messages, rolling_summary)
    }

    pub fn recent_llm_messages(&self, limit: usize) -> Vec<ChatMessage> {
        self.recent_llm_messages_with_compaction(&self.active_session_id, limit)
            .0
    }

    /// Full-text search across all conversation sessions using SQLite FTS5.
    pub fn search_messages(&self, raw_query: &str, limit: usize) -> Vec<ChatSearchHit> {
        let Some(fts_query) = build_fts_or_query(raw_query) else {
            return Vec::new();
        };
        let cap = limit.clamp(1, 100) as i64;
        let mut stmt = match self.conn.prepare(
            "SELECT m.id, m.session_id, m.role, m.text, m.mood, m.timestamp, m.provider, m.model, s.title
             FROM messages_fts f
             JOIN messages m ON m.id = f.message_id
             JOIN sessions s ON s.id = m.session_id
             WHERE messages_fts MATCH ?1
             ORDER BY bm25(messages_fts), m.timestamp DESC
             LIMIT ?2",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };

        let rows = match stmt.query_map(params![&fts_query, cap], |row| {
            Ok(ChatSearchHit {
                message: ChatHistoryEntry {
                    id: row.get(0)?,
                    session_id: row.get(1)?,
                    role: row.get(2)?,
                    text: row.get(3)?,
                    mood: row.get(4)?,
                    timestamp: row.get(5)?,
                    provider: row.get(6)?,
                    model: row.get(7)?,
                },
                session_title: row.get(8)?,
            })
        }) {
            Ok(r) => r,
            Err(_) => return Vec::new(),
        };

        rows.filter_map(Result::ok).collect()
    }

    /// Retrieves up to `limit` relevant episodic snippets from *other* sessions via FTS5.
    pub fn recall_episodic_snippets(
        &self,
        raw_query: &str,
        exclude_session_id: &str,
        limit: usize,
    ) -> Vec<EpisodicSnippet> {
        let Some(fts_query) = build_fts_or_query(raw_query) else {
            return Vec::new();
        };
        let cap = limit.clamp(1, 8) as i64;
        let mut stmt = match self.conn.prepare(
            "SELECT m.session_id, s.title, m.role, m.text, m.timestamp
             FROM messages_fts f
             JOIN messages m ON m.id = f.message_id
             JOIN sessions s ON s.id = m.session_id
             WHERE messages_fts MATCH ?1 AND m.session_id != ?2
             ORDER BY bm25(messages_fts), m.timestamp DESC
             LIMIT ?3",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };

        let rows = match stmt.query_map(params![&fts_query, exclude_session_id, cap], |row| {
            Ok(EpisodicSnippet {
                session_id: row.get(0)?,
                session_title: row.get(1)?,
                role: row.get(2)?,
                text: row.get(3)?,
                timestamp: row.get(4)?,
            })
        }) {
            Ok(r) => r,
            Err(_) => return Vec::new(),
        };

        rows.filter_map(Result::ok).collect()
    }

    pub fn export_to_path(&self, dest: &Path) -> Result<(), String> {
        self.export_session_to_path(&self.active_session_id, dest)
    }

    pub fn export_session_to_path(&self, session_id: &str, dest: &Path) -> Result<(), String> {
        let entries = self.list_for_session(session_id);
        let session_title: String = self
            .conn
            .query_row(
                "SELECT title FROM sessions WHERE id = ?1",
                params![session_id],
                |r| r.get(0),
            )
            .unwrap_or_else(|_| "PeekChan Conversation".to_string());

        let ext = dest
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("json")
            .to_ascii_lowercase();

        let content = if ext == "md" || ext == "markdown" || ext == "txt" {
            let mut md = format!("# PeekChan Conversation — {}\n\n", session_title);
            for entry in &entries {
                let speaker = if entry.role == "user" {
                    "You"
                } else {
                    "PeekChan"
                };
                let mood_tag = entry
                    .mood
                    .as_deref()
                    .map(|m| format!(" `[mood:{}]`", m))
                    .unwrap_or_default();
                md.push_str(&format!(
                    "### {}{} — {}\n\n{}\n\n",
                    speaker, mood_tag, entry.timestamp, entry.text
                ));
            }
            md
        } else {
            serde_json::to_string_pretty(&entries)
                .map_err(|e| format!("Failed to serialize history JSON: {}", e))?
        };

        fs::write(dest, content).map_err(|e| format!("Failed to write export file: {}", e))
    }

    // ── Persistent Long-Term Memory CRUD & Recall ────────────────────────────

    pub fn list_memories(&self) -> Vec<MemoryEntry> {
        let mut stmt = match self.conn.prepare(
            "SELECT id, category, content, pinned, source, created_at, updated_at
             FROM memories
             ORDER BY pinned DESC, updated_at DESC",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };

        let rows = match stmt.query_map([], |row| {
            Ok(MemoryEntry {
                id: row.get(0)?,
                category: row.get(1)?,
                content: row.get(2)?,
                pinned: row.get::<_, i64>(3)? != 0,
                source: row.get(4)?,
                created_at: row.get(5)?,
                updated_at: row.get(6)?,
            })
        }) {
            Ok(r) => r,
            Err(_) => return Vec::new(),
        };

        rows.filter_map(Result::ok).collect()
    }

    pub fn add_memory(
        &mut self,
        category: &str,
        raw_content: &str,
        pinned: bool,
        source: &str,
    ) -> Result<MemoryEntry, String> {
        let content = raw_content.split_whitespace().collect::<Vec<_>>().join(" ");
        if content.is_empty() {
            return Err("Memory content cannot be empty".to_string());
        }
        let content = truncate_chars(&content, 360);
        let norm_cat = normalize_memory_category(category).to_string();
        let now = Utc::now().to_rfc3339();

        // Deduplicate case-insensitively on content
        let existing: Option<(String, bool, String, String)> = self
            .conn
            .query_row(
                "SELECT id, pinned, source, created_at FROM memories WHERE LOWER(content) = LOWER(?1) LIMIT 1",
                params![&content],
                |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(|e| format!("Failed to check existing memories: {}", e))?;

        if let Some((existing_id, prev_pinned, prev_source, created_at)) = existing {
            let final_pinned = prev_pinned || pinned;
            let tx = self
                .conn
                .transaction()
                .map_err(|e| format!("Failed to update memory transaction: {}", e))?;
            tx.execute(
                "UPDATE memories SET category = ?1, content = ?2, pinned = ?3, updated_at = ?4 WHERE id = ?5",
                params![&norm_cat, &content, i64::from(final_pinned), &now, &existing_id],
            )
            .map_err(|e| format!("Failed to update existing memory: {}", e))?;
            tx.execute(
                "DELETE FROM memories_fts WHERE memory_id = ?1",
                params![&existing_id],
            )
            .map_err(|e| format!("Failed to refresh memory FTS: {}", e))?;
            tx.execute(
                "INSERT INTO memories_fts (memory_id, category, content) VALUES (?1, ?2, ?3)",
                params![&existing_id, &norm_cat, &content],
            )
            .map_err(|e| format!("Failed to index memory FTS: {}", e))?;
            tx.commit()
                .map_err(|e| format!("Failed to commit memory update: {}", e))?;

            return Ok(MemoryEntry {
                id: existing_id,
                category: norm_cat,
                content,
                pinned: final_pinned,
                source: prev_source,
                created_at,
                updated_at: now,
            });
        }

        let id = uuid::Uuid::new_v4().to_string();
        let clean_source = if source.trim().is_empty() {
            "manual".to_string()
        } else {
            source.trim().to_string()
        };

        let tx = self
            .conn
            .transaction()
            .map_err(|e| format!("Failed to start memory insert transaction: {}", e))?;
        tx.execute(
            "INSERT INTO memories (id, category, content, pinned, source, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                &id,
                &norm_cat,
                &content,
                i64::from(pinned),
                &clean_source,
                &now,
                &now
            ],
        )
        .map_err(|e| format!("Failed to insert memory: {}", e))?;
        tx.execute(
            "INSERT INTO memories_fts (memory_id, category, content) VALUES (?1, ?2, ?3)",
            params![&id, &norm_cat, &content],
        )
        .map_err(|e| format!("Failed to index memory FTS: {}", e))?;

        // Enforce soft memory cap by pruning oldest unpinned memories
        let count: i64 = tx
            .query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0))
            .unwrap_or(0);
        if count as usize > MAX_MEMORIES {
            let overflow = (count as usize - MAX_MEMORIES) as i64;
            let mut evict_stmt = tx
                .prepare(
                    "SELECT id FROM memories WHERE pinned = 0 ORDER BY updated_at ASC LIMIT ?1",
                )
                .map_err(|e| format!("Failed to prepare eviction query: {}", e))?;
            let evict_ids: Vec<String> = evict_stmt
                .query_map(params![overflow], |r| r.get(0))
                .map_err(|e| format!("Failed to query evictions: {}", e))?
                .filter_map(Result::ok)
                .collect();
            drop(evict_stmt);
            for eid in evict_ids {
                let _ = tx.execute("DELETE FROM memories_fts WHERE memory_id = ?1", params![&eid]);
                let _ = tx.execute("DELETE FROM memories WHERE id = ?1", params![&eid]);
            }
        }

        tx.commit()
            .map_err(|e| format!("Failed to commit memory insert: {}", e))?;

        Ok(MemoryEntry {
            id,
            category: norm_cat,
            content,
            pinned,
            source: clean_source,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn update_memory(
        &mut self,
        id: &str,
        category: Option<&str>,
        content: Option<&str>,
        pinned: Option<bool>,
    ) -> Result<MemoryEntry, String> {
        let mut current: MemoryEntry = self
            .conn
            .query_row(
                "SELECT id, category, content, pinned, source, created_at, updated_at
                 FROM memories WHERE id = ?1",
                params![id],
                |row| {
                    Ok(MemoryEntry {
                        id: row.get(0)?,
                        category: row.get(1)?,
                        content: row.get(2)?,
                        pinned: row.get::<_, i64>(3)? != 0,
                        source: row.get(4)?,
                        created_at: row.get(5)?,
                        updated_at: row.get(6)?,
                    })
                },
            )
            .optional()
            .map_err(|e| format!("Failed to read memory: {}", e))?
            .ok_or_else(|| format!("Memory '{}' not found", id))?;

        if let Some(cat) = category {
            current.category = normalize_memory_category(cat).to_string();
        }
        if let Some(raw_text) = content {
            let cleaned = raw_text.split_whitespace().collect::<Vec<_>>().join(" ");
            if cleaned.is_empty() {
                return Err("Memory content cannot be empty".to_string());
            }
            current.content = truncate_chars(&cleaned, 360);
        }
        if let Some(p) = pinned {
            current.pinned = p;
        }
        current.updated_at = Utc::now().to_rfc3339();

        let tx = self
            .conn
            .transaction()
            .map_err(|e| format!("Failed to start memory update transaction: {}", e))?;
        tx.execute(
            "UPDATE memories SET category = ?1, content = ?2, pinned = ?3, updated_at = ?4 WHERE id = ?5",
            params![
                &current.category,
                &current.content,
                i64::from(current.pinned),
                &current.updated_at,
                &current.id
            ],
        )
        .map_err(|e| format!("Failed to update memory: {}", e))?;
        tx.execute(
            "DELETE FROM memories_fts WHERE memory_id = ?1",
            params![&current.id],
        )
        .map_err(|e| format!("Failed to delete old memory FTS: {}", e))?;
        tx.execute(
            "INSERT INTO memories_fts (memory_id, category, content) VALUES (?1, ?2, ?3)",
            params![&current.id, &current.category, &current.content],
        )
        .map_err(|e| format!("Failed to insert updated memory FTS: {}", e))?;
        tx.commit()
            .map_err(|e| format!("Failed to commit memory update: {}", e))?;

        Ok(current)
    }

    pub fn delete_memory(&mut self, id: &str) -> Result<bool, String> {
        let tx = self
            .conn
            .transaction()
            .map_err(|e| format!("Failed to start memory delete transaction: {}", e))?;
        tx.execute("DELETE FROM memories_fts WHERE memory_id = ?1", params![id])
            .map_err(|e| format!("Failed to delete memory FTS: {}", e))?;
        let deleted = tx
            .execute("DELETE FROM memories WHERE id = ?1", params![id])
            .map_err(|e| format!("Failed to delete memory: {}", e))?;
        tx.commit()
            .map_err(|e| format!("Failed to commit memory delete: {}", e))?;
        Ok(deleted > 0)
    }

    /// Removes memory matching an exact ID or the closest matching phrase (for LLM `forget_memory`).
    pub fn forget_memory_by_query(&mut self, raw_query: &str) -> Result<Option<MemoryEntry>, String> {
        let trimmed = raw_query.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }

        // 1. Try exact ID match
        let all = self.list_memories();
        if let Some(found) = all.iter().find(|m| m.id == trimmed).cloned() {
            self.delete_memory(&found.id)?;
            return Ok(Some(found));
        }

        // 2. Try case-insensitive substring match
        let lower = trimmed.to_ascii_lowercase();
        if let Some(found) = all
            .iter()
            .find(|m| m.content.to_ascii_lowercase().contains(&lower))
            .cloned()
        {
            self.delete_memory(&found.id)?;
            return Ok(Some(found));
        }

        // 3. Try FTS5 best match
        if let Some(fts_query) = build_fts_or_query(trimmed) {
            let best_id: Option<String> = self
                .conn
                .query_row(
                    "SELECT memory_id FROM memories_fts WHERE memories_fts MATCH ?1 ORDER BY bm25(memories_fts) LIMIT 1",
                    params![&fts_query],
                    |r| r.get(0),
                )
                .optional()
                .ok()
                .flatten();
            if let Some(mid) = best_id {
                if let Some(found) = all.into_iter().find(|m| m.id == mid) {
                    self.delete_memory(&found.id)?;
                    return Ok(Some(found));
                }
            }
        }

        Ok(None)
    }

    pub fn clear_memories(&mut self) -> Result<(), String> {
        let tx = self
            .conn
            .transaction()
            .map_err(|e| format!("Failed to start clear memories transaction: {}", e))?;
        tx.execute("DELETE FROM memories_fts", [])
            .map_err(|e| format!("Failed to clear memory FTS: {}", e))?;
        tx.execute("DELETE FROM memories", [])
            .map_err(|e| format!("Failed to clear memories: {}", e))?;
        tx.commit()
            .map_err(|e| format!("Failed to commit clear memories: {}", e))
    }

    /// Selects up to `limit` memories for prompt injection:
    /// 1. All pinned memories first (most recently updated first)
    /// 2. Query-relevant unpinned memories via FTS5
    /// 3. Most recently updated unpinned memories to fill remaining slots
    pub fn select_memories_for_prompt(&self, query: &str, limit: usize) -> Vec<MemoryEntry> {
        if limit == 0 {
            return Vec::new();
        }
        let all = self.list_memories();
        if all.is_empty() {
            return Vec::new();
        }

        let mut selected: Vec<MemoryEntry> = Vec::with_capacity(limit.min(all.len()));
        let mut seen: HashSet<String> = HashSet::new();

        // 1. Pinned memories always go in first
        for m in all.iter().filter(|m| m.pinned) {
            if selected.len() >= limit {
                return selected;
            }
            seen.insert(m.id.clone());
            selected.push(m.clone());
        }

        // 2. Query-matched unpinned memories via FTS5
        if selected.len() < limit {
            if let Some(fts_query) = build_fts_or_query(query) {
                let remaining = (limit - selected.len()) as i64;
                if let Ok(mut stmt) = self.conn.prepare(
                    "SELECT m.id, m.category, m.content, m.pinned, m.source, m.created_at, m.updated_at
                     FROM memories_fts f
                     JOIN memories m ON m.id = f.memory_id
                     WHERE memories_fts MATCH ?1 AND m.pinned = 0
                     ORDER BY bm25(memories_fts), m.updated_at DESC
                     LIMIT ?2",
                ) {
                    if let Ok(rows) = stmt.query_map(params![&fts_query, remaining], |row| {
                        Ok(MemoryEntry {
                            id: row.get(0)?,
                            category: row.get(1)?,
                            content: row.get(2)?,
                            pinned: row.get::<_, i64>(3)? != 0,
                            source: row.get(4)?,
                            created_at: row.get(5)?,
                            updated_at: row.get(6)?,
                        })
                    }) {
                        for m in rows.filter_map(Result::ok) {
                            if selected.len() >= limit {
                                break;
                            }
                            if seen.insert(m.id.clone()) {
                                selected.push(m);
                            }
                        }
                    }
                }
            }
        }

        // 3. Fill any remaining slots with most recently updated unpinned memories
        for m in all.into_iter().filter(|m| !m.pinned) {
            if selected.len() >= limit {
                break;
            }
            if seen.insert(m.id.clone()) {
                selected.push(m);
            }
        }

        selected
    }

    pub fn export_memories_to_path(&self, dest: &Path) -> Result<(), String> {
        let memories = self.list_memories();
        let ext = dest
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("md")
            .to_ascii_lowercase();

        let content = if ext == "md" || ext == "markdown" || ext == "txt" {
            let mut md = String::from("# PeekChan Long-Term Memory\n\n");
            for m in &memories {
                let pin = if m.pinned { " *(pinned)*" } else { "" };
                md.push_str(&format!(
                    "- **[{}]**{} {} _(source: {}, updated: {})_\n",
                    m.category, pin, m.content, m.source, m.updated_at
                ));
            }
            md
        } else {
            serde_json::to_string_pretty(&memories)
                .map_err(|e| format!("Failed to serialize memories JSON: {}", e))?
        };

        fs::write(dest, content).map_err(|e| format!("Failed to write memory export: {}", e))
    }
}

fn derive_session_title(first_user_msg: &str) -> String {
    let cleaned = first_user_msg
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.is_empty() {
        DEFAULT_SESSION_TITLE.to_string()
    } else {
        truncate_chars(&cleaned, 48)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_and_exports_chat_history() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = ChatHistoryStore::load_or_empty(dir.path());
        store.push(ChatHistoryEntry::user("Hi PeekChan!".into()));
        store.push(ChatHistoryEntry::assistant(
            "Hey there! Ready to help!".into(),
            Some("happy".into()),
            Some("deepseek".into()),
            Some("deepseek-flash".into()),
        ));

        let reloaded = ChatHistoryStore::load_or_empty(dir.path());
        assert_eq!(reloaded.list().len(), 2);
        assert_eq!(reloaded.recent_llm_messages(10).len(), 2);

        // Session was auto-titled from first user prompt
        let sessions = reloaded.list_sessions();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].title, "Hi PeekChan!");

        let md_path = dir.path().join("chat.md");
        reloaded.export_to_path(&md_path).unwrap();
        let md = fs::read_to_string(&md_path).unwrap();
        assert!(md.contains("PeekChan"));
        assert!(md.contains("[mood:happy]"));
    }

    #[test]
    fn migrates_legacy_history_json_automatically() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = vec![
            ChatHistoryEntry::user("Legacy question about Rust".into()),
            ChatHistoryEntry::assistant("Legacy answer!".into(), Some("happy".into()), None, None),
        ];
        fs::write(
            dir.path().join("history.json"),
            serde_json::to_string_pretty(&legacy).unwrap(),
        )
        .unwrap();

        let store = ChatHistoryStore::load_or_empty(dir.path());
        assert_eq!(store.list().len(), 2);
        assert_eq!(store.list()[0].text, "Legacy question about Rust");
        assert!(dir.path().join("history.json.migrated").exists());
        assert!(!dir.path().join("history.json").exists());
    }

    #[test]
    fn supports_multi_session_switching_fts_search_and_episodic_recall() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = ChatHistoryStore::load_or_empty(dir.path());
        let s1 = store.active_session_id();
        store.push(ChatHistoryEntry::user("We configured OAuth PKCE refresh tokens today".into()));
        store.push(ChatHistoryEntry::assistant("Got it! OAuth PKCE is set up.".into(), None, None, None));

        let s2 = store.create_session(Some("Gaming Chat")).unwrap().id;
        store.push(ChatHistoryEntry::user("Let's talk about Elden Ring builds".into()));

        assert_eq!(store.list_sessions().len(), 2);
        assert_eq!(store.list().len(), 1);

        // Cross-session FTS5 search finds the OAuth message in session 1
        let hits = store.search_messages("OAuth PKCE", 10);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].message.session_id, s1);

        // Episodic recall from session 2 finds session 1's OAuth context
        let recalled = store.recall_episodic_snippets("how did we configure OAuth?", &s2, 3);
        assert!(!recalled.is_empty());
        assert_eq!(recalled[0].session_id, s1);

        // Deleting active session falls back cleanly to remaining session
        let next_active = store.delete_session(&s2).unwrap();
        assert_eq!(next_active, s1);
        assert_eq!(store.list().len(), 2);
    }

    #[test]
    fn memory_crud_dedup_pinning_and_fts_selection_work() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = ChatHistoryStore::load_or_empty(dir.path());

        let m1 = store
            .add_memory("profile", "User's name is Khang", true, "manual")
            .unwrap();
        let m1_dup = store
            .add_memory("profile", "user's name is khang", false, "assistant")
            .unwrap();
        assert_eq!(m1.id, m1_dup.id);
        assert!(m1_dup.pinned); // preserves pin on dedup

        store
            .add_memory("project", "Building PeekChan in Rust and Tauri v2", false, "assistant")
            .unwrap();
        store
            .add_memory("preference", "Prefers concise replies in English", false, "manual")
            .unwrap();

        let selected = store.select_memories_for_prompt("Help me with Tauri Rust", 2);
        assert_eq!(selected.len(), 2);
        assert_eq!(selected[0].id, m1.id); // pinned always first
        assert!(selected[1].content.contains("Tauri")); // FTS5-matched second

        let forgotten = store.forget_memory_by_query("concise replies").unwrap();
        assert!(forgotten.is_some());
        assert_eq!(store.list_memories().len(), 2);
    }

    #[test]
    fn recent_llm_messages_drops_orphaned_leading_assistant_and_compacts_older_turns() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = ChatHistoryStore::load_or_empty(dir.path());

        for i in 1..=12 {
            store.push(ChatHistoryEntry::user(format!("U{}", i)));
            store.push(ChatHistoryEntry::assistant(
                format!("A{}", i),
                None,
                None,
                None,
            ));
        }
        store.push(ChatHistoryEntry::user("U13".into()));

        let sid = store.active_session_id();
        let (recent, compaction) = store.recent_llm_messages_with_compaction(&sid, 24);
        assert_eq!(recent.len(), 23);
        assert_eq!(recent[0].role, ChatRole::User);
        assert_eq!(recent[0].content.as_plain_text(), "U2");
        assert_eq!(recent.last().unwrap().role, ChatRole::User);
        assert_eq!(recent.last().unwrap().content.as_plain_text(), "U13");

        // The evicted U1 turn is captured in the rolling compaction summary!
        let recap = compaction.expect("Expected compaction recap for older turn U1");
        assert!(recap.contains("U1"));
    }

    #[test]
    fn recent_llm_messages_handles_empty_limit_and_multiple_leading_assistants() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = ChatHistoryStore::load_or_empty(dir.path());
        store.push(ChatHistoryEntry::assistant("orphan 1".into(), None, None, None));
        store.push(ChatHistoryEntry::assistant("orphan 2".into(), None, None, None));
        store.push(ChatHistoryEntry::user("first real user".into()));
        store.push(ChatHistoryEntry::assistant("reply".into(), None, None, None));

        assert!(store.recent_llm_messages(0).is_empty());

        let recent = store.recent_llm_messages(10);
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].role, ChatRole::User);
        assert_eq!(recent[0].content.as_plain_text(), "first real user");
        assert_eq!(recent[1].role, ChatRole::Assistant);
    }
}
