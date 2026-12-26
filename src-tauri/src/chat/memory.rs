use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::chat::history::ChatHistoryEntry;
use crate::llm::ToolDefinition;

pub const MEMORY_CATEGORIES: &[&str] = &["profile", "preference", "project", "rule", "fact"];
const MAX_COMPACTION_SUMMARY_CHARS: usize = 1100;
const STOP_WORDS: &[&str] = &[
    "the", "and", "for", "that", "this", "with", "from", "have", "what", "when", "where",
    "which", "about", "into", "your", "you", "are", "was", "were", "will", "would", "could",
    "should", "please", "can", "did", "does", "help", "just", "like", "know", "tell", "peekchan",
    "hello", "hey", "thanks", "thank",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryEntry {
    pub id: String,
    /// One of `"profile"`, `"preference"`, `"project"`, `"rule"`, or `"fact"`.
    pub category: String,
    pub content: String,
    pub pinned: bool,
    /// `"manual"`, `"assistant"`, or `"auto"`.
    pub source: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EpisodicSnippet {
    pub session_id: String,
    pub session_title: String,
    pub role: String,
    pub text: String,
    pub timestamp: String,
}

/// Normalizes any user/LLM-supplied category into one of the canonical memory categories.
pub fn normalize_memory_category(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "profile" | "user" | "identity" | "bio" | "personal" => "profile",
        "preference" | "preferences" | "style" | "likes" | "habit" => "preference",
        "project" | "projects" | "work" | "goal" | "goals" | "task" => "project",
        "rule" | "rules" | "instruction" | "constraint" | "standing_rule" => "rule",
        _ => "fact",
    }
}

/// Sanitizes arbitrary natural-language input into a safe SQLite FTS5 `OR` prefix query
/// (`"term1"* OR "term2"*`) so quotes, hyphens, colons, or FTS operators never trigger SQL errors.
pub fn build_fts_or_query(raw: &str) -> Option<String> {
    let mut terms: Vec<String> = Vec::new();
    let mut current = String::new();

    for ch in raw.chars() {
        if ch.is_alphanumeric() || ch == '_' {
            for lc in ch.to_lowercase() {
                current.push(lc);
            }
        } else if !current.is_empty() {
            push_fts_term(&mut terms, std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        push_fts_term(&mut terms, current);
    }

    if terms.is_empty() {
        return None;
    }

    let expr = terms
        .into_iter()
        .take(8)
        .map(|t| {
            let escaped = t.replace('"', "");
            if escaped.chars().count() >= 4 && escaped.is_ascii() {
                format!("\"{}\"*", escaped)
            } else {
                format!("\"{}\"", escaped)
            }
        })
        .collect::<Vec<_>>()
        .join(" OR ");

    Some(expr)
}

fn push_fts_term(terms: &mut Vec<String>, word: String) {
    let char_len = word.chars().count();
    let is_non_ascii = !word.is_ascii();
    if (!is_non_ascii && char_len < 3) || (is_non_ascii && char_len < 2) {
        return;
    }
    if STOP_WORDS.contains(&word.as_str()) {
        return;
    }
    if !terms.iter().any(|t| t == &word) {
        terms.push(word);
    }
}

/// Builds a concise, deterministic local summary of earlier messages in the current session
/// that fall outside the sliding LLM context window, preserving continuity at zero API cost.
pub fn build_rolling_compaction_summary(older_messages: &[ChatHistoryEntry]) -> Option<String> {
    if older_messages.is_empty() {
        return None;
    }

    // Keep the most informative earlier user requests and assistant answers (most recent first,
    // then restored to chronological order) within a strict character budget.
    let mut selected: Vec<String> = Vec::new();
    let mut total_chars = 0usize;

    for entry in older_messages.iter().rev() {
        let cleaned = entry
            .text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if cleaned.is_empty() {
            continue;
        }
        let max_line = if entry.role == "user" { 130 } else { 110 };
        let snippet = truncate_chars(&cleaned, max_line);
        let speaker = if entry.role == "user" { "User" } else { "PeekChan" };
        let line = format!("- {}: {}", speaker, snippet);
        let line_len = line.chars().count() + 1;
        if total_chars + line_len > MAX_COMPACTION_SUMMARY_CHARS {
            break;
        }
        total_chars += line_len;
        selected.push(line);
        if selected.len() >= 10 {
            break;
        }
    }

    if selected.is_empty() {
        return None;
    }

    selected.reverse();
    Some(selected.join("\n"))
}

/// Formats long-term memories, rolling session compaction, and cross-session episodic recall
/// into compact system-prompt sections.
pub fn format_memory_prompt_section(
    memories: &[MemoryEntry],
    rolling_summary: Option<&str>,
    episodic: &[EpisodicSnippet],
    auto_tools_enabled: bool,
) -> String {
    let mut blocks: Vec<String> = Vec::new();

    if !memories.is_empty() {
        let mut s = String::from(
            "[LONG-TERM MEMORY]\nRemembered facts about the user (use naturally without awkwardly announcing you read a memory list):\n",
        );
        for m in memories {
            let pin_tag = if m.pinned { " [pinned]" } else { "" };
            s.push_str(&format!("- [{}]{} {}\n", m.category, pin_tag, m.content));
        }
        blocks.push(s.trim_end().to_string());
    }

    if auto_tools_enabled {
        blocks.push(
            "[MEMORY TOOLS]\nWhen the user shares durable personal facts, preferences, ongoing projects, or standing instructions (or explicitly asks you to remember/forget something), call `remember_memory` or `forget_memory` concisely. Do not save transient one-off questions."
                .to_string(),
        );
    }

    if let Some(summary) = rolling_summary.map(str::trim).filter(|s| !s.is_empty()) {
        blocks.push(format!(
            "[EARLIER IN THIS CONVERSATION]\nCompact recap of older turns from this same chat:\n{}",
            summary
        ));
    }

    if !episodic.is_empty() {
        let mut s = String::from(
            "[RECALLED PAST CONTEXT]\nPotentially relevant snippets from earlier sessions:\n",
        );
        for item in episodic {
            let speaker = if item.role == "user" { "User" } else { "PeekChan" };
            let preview = truncate_chars(
                &item.text.split_whitespace().collect::<Vec<_>>().join(" "),
                150,
            );
            s.push_str(&format!(
                "- ({}) {}: {}\n",
                truncate_chars(&item.session_title, 32),
                speaker,
                preview
            ));
        }
        blocks.push(s.trim_end().to_string());
    }

    blocks.join("\n\n")
}

/// Safe built-in memory tools exposed even in Chat-Only Mode when `memory.enabled && memory.auto_remember_tools`.
pub fn memory_tool_definitions() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition {
            name: "remember_memory".to_string(),
            description: "Save a concise, durable fact about the user (name, preference, active project, or standing rule) to PeekChan's persistent local long-term memory.".to_string(),
            parameters: json!({
                "type": "object",
                "required": ["category", "content"],
                "properties": {
                    "category": {
                        "type": "string",
                        "enum": ["profile", "preference", "project", "rule", "fact"],
                        "description": "Category of the remembered fact."
                    },
                    "content": {
                        "type": "string",
                        "description": "Concise single-sentence fact to remember (e.g. 'User prefers Rust and dark mode')."
                    },
                    "pinned": {
                        "type": "boolean",
                        "description": "Set true for core identity facts or standing instructions that should always be recalled."
                    }
                }
            }),
        },
        ToolDefinition {
            name: "forget_memory".to_string(),
            description: "Delete a saved long-term memory entry when the user asks you to forget something or a remembered fact is outdated.".to_string(),
            parameters: json!({
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Exact memory ID or a distinctive keyword/phrase matching the memory to remove."
                    }
                }
            }),
        },
    ]
}

pub fn is_memory_tool(tool_name: &str) -> bool {
    matches!(tool_name, "remember_memory" | "forget_memory")
}

pub fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        format!(
            "{}...",
            text.chars()
                .take(max_chars.saturating_sub(3))
                .collect::<String>()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_fts_queries_against_punctuation_and_operators() {
        assert_eq!(
            build_fts_or_query("What did we decide about OAuth-2.0 \"refresh\" NOT (tokens)?"),
            Some("\"decide\"* OR \"oauth\"* OR \"refresh\"* OR \"not\" OR \"tokens\"*".to_string())
        );
        assert_eq!(build_fts_or_query("!!! --- ???"), None);
        assert_eq!(build_fts_or_query("a to of"), None);
        assert!(build_fts_or_query("日本語のテスト").is_some());
    }

    #[test]
    fn normalizes_memory_categories() {
        assert_eq!(normalize_memory_category("PROFILE"), "profile");
        assert_eq!(normalize_memory_category("style"), "preference");
        assert_eq!(normalize_memory_category("work"), "project");
        assert_eq!(normalize_memory_category("instruction"), "rule");
        assert_eq!(normalize_memory_category("random"), "fact");
    }

    #[test]
    fn formats_memory_and_compaction_prompt_sections() {
        let mem = MemoryEntry {
            id: "m1".into(),
            category: "profile".into(),
            content: "User's name is Khang".into(),
            pinned: true,
            source: "manual".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
        };
        let snippet = EpisodicSnippet {
            session_id: "s1".into(),
            session_title: "Tauri Debugging".into(),
            role: "user".into(),
            text: "We fixed the overlay click-through bug on Windows.".into(),
            timestamp: "2026-01-01T00:00:00Z".into(),
        };

        let prompt = format_memory_prompt_section(
            &[mem],
            Some("- User: Earlier message"),
            &[snippet],
            true,
        );
        assert!(prompt.contains("[LONG-TERM MEMORY]"));
        assert!(prompt.contains("[profile] [pinned] User's name is Khang"));
        assert!(prompt.contains("[MEMORY TOOLS]"));
        assert!(prompt.contains("[EARLIER IN THIS CONVERSATION]"));
        assert!(prompt.contains("[RECALLED PAST CONTEXT]"));
        assert!(prompt.contains("Tauri Debugging"));
    }
}
