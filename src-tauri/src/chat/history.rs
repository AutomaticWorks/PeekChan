use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::llm::ChatMessage;

const MAX_STORED_ENTRIES: usize = 500;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatHistoryEntry {
    pub id: String,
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
            role: "assistant".to_string(),
            text,
            mood,
            timestamp: Utc::now().to_rfc3339(),
            provider,
            model,
        }
    }
}

pub struct ChatHistoryStore {
    file_path: PathBuf,
    entries: Vec<ChatHistoryEntry>,
}

impl ChatHistoryStore {
    pub fn load_or_empty(app_data_dir: &Path) -> Self {
        let file_path = app_data_dir.join("history.json");
        let entries = if file_path.exists() {
            fs::read_to_string(&file_path)
                .ok()
                .and_then(|raw| serde_json::from_str::<Vec<ChatHistoryEntry>>(&raw).ok())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        Self { file_path, entries }
    }

    pub fn list(&self) -> Vec<ChatHistoryEntry> {
        self.entries.clone()
    }

    pub fn push(&mut self, entry: ChatHistoryEntry) -> ChatHistoryEntry {
        self.entries.push(entry.clone());
        if self.entries.len() > MAX_STORED_ENTRIES {
            let overflow = self.entries.len() - MAX_STORED_ENTRIES;
            self.entries.drain(0..overflow);
        }
        let _ = self.save();
        entry
    }

    pub fn clear(&mut self) -> Result<(), String> {
        self.entries.clear();
        self.save()
    }

    /// Returns the most recent `limit` messages converted into LLM [`ChatMessage`]s.
    pub fn recent_llm_messages(&self, limit: usize) -> Vec<ChatMessage> {
        let start = self.entries.len().saturating_sub(limit);
        self.entries[start..]
            .iter()
            .filter_map(|e| match e.role.as_str() {
                "user" => Some(ChatMessage::user(e.text.clone())),
                "assistant" => Some(ChatMessage::assistant(e.text.clone())),
                _ => None,
            })
            .collect()
    }

    pub fn export_to_path(&self, dest: &Path) -> Result<(), String> {
        let ext = dest
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("json")
            .to_ascii_lowercase();

        let content = if ext == "md" || ext == "markdown" || ext == "txt" {
            let mut md = String::from("# PeekChan Conversation History\n\n");
            for entry in &self.entries {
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
            serde_json::to_string_pretty(&self.entries)
                .map_err(|e| format!("Failed to serialize history JSON: {}", e))?
        };

        fs::write(dest, content).map_err(|e| format!("Failed to write export file: {}", e))
    }

    fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.file_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create history directory: {}", e))?;
        }
        let tmp = self.file_path.with_extension("json.tmp");
        {
            let file = File::create(&tmp)
                .map_err(|e| format!("Failed to create history temp: {}", e))?;
            let mut writer = BufWriter::new(file);
            serde_json::to_writer(&mut writer, &self.entries)
                .map_err(|e| format!("Failed to serialize history: {}", e))?;
            writer
                .flush()
                .map_err(|e| format!("Failed to flush history temp: {}", e))?;
        }
        fs::rename(&tmp, &self.file_path)
            .map_err(|e| format!("Failed to replace history file: {}", e))?;
        Ok(())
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

        let md_path = dir.path().join("chat.md");
        reloaded.export_to_path(&md_path).unwrap();
        let md = fs::read_to_string(&md_path).unwrap();
        assert!(md.contains("PeekChan"));
        assert!(md.contains("[mood:happy]"));
    }
}
