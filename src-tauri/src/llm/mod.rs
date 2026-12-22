pub mod anthropic;
pub mod openai_compat;
pub mod secrets;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::characters::manifest::CharacterPack;
use crate::config::{AppMode, BrainConfig, LlmProviderKind, PersonaConfig};

#[derive(Debug, Error)]
pub enum LlmError {
    #[error("API key is not configured for {0}. Open Brain Settings to add your key or switch to a local provider like Ollama.")]
    MissingApiKey(String),
    #[error("Request cancelled")]
    Cancelled,
    #[error("HTTP {status}: {message}")]
    HttpStatus { status: u16, message: String },
    #[error("Connection failed: {0}")]
    Network(String),
    #[error("Failed to parse provider response: {0}")]
    Parse(String),
    #[error("{0}")]
    Provider(String),
}

impl LlmError {
    /// Returns a stable error category string for frontend toasts & inline speech-bubble recovery.
    pub fn error_kind(&self) -> &'static str {
        match self {
            Self::MissingApiKey(_) => "missing_api_key",
            Self::Cancelled => "cancelled",
            Self::HttpStatus { status: 401 | 403, .. } => "auth_failed",
            Self::HttpStatus { status: 429, .. } => "rate_limited",
            Self::HttpStatus { .. } => "provider_error",
            Self::Network(_) => "offline",
            Self::Parse(_) | Self::Provider(_) => "provider_error",
        }
    }

    /// Suggests the most relevant Dashboard tab to fix this error, if actionable.
    pub fn suggested_tab(&self) -> Option<&'static str> {
        match self {
            Self::MissingApiKey(_)
            | Self::HttpStatus { status: 401 | 403 | 404, .. }
            | Self::Network(_) => Some("brain"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatRole {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentPart {
    Text { text: String },
    ImageBase64 { media_type: String, data: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MessageContent {
    Text(String),
    Parts(Vec<ContentPart>),
}

impl MessageContent {
    pub fn text(s: impl Into<String>) -> Self {
        Self::Text(s.into())
    }

    pub fn as_plain_text(&self) -> String {
        match self {
            Self::Text(s) => s.clone(),
            Self::Parts(parts) => parts
                .iter()
                .filter_map(|p| match p {
                    ContentPart::Text { text } => Some(text.as_str()),
                    ContentPart::ImageBase64 { .. } => None,
                })
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub content: MessageContent,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl ChatMessage {
    pub fn system(text: impl Into<String>) -> Self {
        Self {
            role: ChatRole::System,
            content: MessageContent::text(text),
            tool_calls: Vec::new(),
            tool_call_id: None,
            name: None,
        }
    }

    pub fn user(text: impl Into<String>) -> Self {
        Self {
            role: ChatRole::User,
            content: MessageContent::text(text),
            tool_calls: Vec::new(),
            tool_call_id: None,
            name: None,
        }
    }

    pub fn assistant(text: impl Into<String>) -> Self {
        Self {
            role: ChatRole::Assistant,
            content: MessageContent::text(text),
            tool_calls: Vec::new(),
            tool_call_id: None,
            name: None,
        }
    }

    pub fn assistant_with_tools(text: impl Into<String>, tool_calls: Vec<ToolCall>) -> Self {
        Self {
            role: ChatRole::Assistant,
            content: MessageContent::text(text),
            tool_calls,
            tool_call_id: None,
            name: None,
        }
    }

    pub fn user_parts(parts: Vec<ContentPart>) -> Self {
        Self {
            role: ChatRole::User,
            content: MessageContent::Parts(parts),
            tool_calls: Vec::new(),
            tool_call_id: None,
            name: None,
        }
    }

    pub fn tool_result(
        tool_call_id: impl Into<String>,
        tool_name: impl Into<String>,
        content: MessageContent,
    ) -> Self {
        Self {
            role: ChatRole::Tool,
            content,
            tool_calls: Vec::new(),
            tool_call_id: Some(tool_call_id.into()),
            name: Some(tool_name.into()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChatCompletionRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub temperature: f32,
    pub max_tokens: u32,
    pub reasoning_effort: Option<String>,
    pub tools: Vec<ToolDefinition>,
}

#[derive(Debug, Clone)]
pub enum LlmStreamEvent {
    TextDelta(String),
    ReasoningDelta(String),
    ToolCallDelta {
        index: usize,
        id: Option<String>,
        name: Option<String>,
        arguments_delta: String,
    },
    Usage {
        prompt_tokens: u32,
        completion_tokens: u32,
    },
    Done {
        finish_reason: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub supports_vision: bool,
    pub supports_tools: bool,
    pub supports_reasoning: bool,
    pub context_length: Option<u32>,
    pub owned_by: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionTestResult {
    pub ok: bool,
    pub message: String,
    pub latency_ms: u64,
    pub discovered_models: usize,
}

#[async_trait]
pub trait LlmProvider: Send + Sync {
    async fn stream_chat(
        &self,
        request: ChatCompletionRequest,
        tx: mpsc::Sender<LlmStreamEvent>,
        cancel: CancellationToken,
    ) -> Result<(), LlmError>;

    async fn list_models(&self) -> Result<Vec<ModelInfo>, LlmError>;

    async fn test_connection(&self) -> Result<ConnectionTestResult, LlmError>;
}

pub fn create_provider(brain: &BrainConfig, api_key: Option<String>) -> Box<dyn LlmProvider> {
    match brain.provider {
        LlmProviderKind::Anthropic => Box::new(anthropic::AnthropicProvider::new(
            brain.base_url.clone(),
            api_key,
            brain.model.clone(),
        )),
        _ => Box::new(openai_compat::OpenAiCompatProvider::new(
            brain.provider,
            brain.base_url.clone(),
            api_key,
            brain.model.clone(),
        )),
    }
}

/// Builds the full runtime system prompt dynamically from:
/// 1. User's editable anime persona prompt
/// 2. Optional explicit language preference
/// 3. Active character pack's dynamic `[EXPRESSION CONTROL]` block (omitted automatically when `moods.len() <= 1`)
/// 4. Active interaction mode note (Chat-Only vs Computer-Use)
pub fn build_system_prompt(
    persona: &PersonaConfig,
    pack: Option<&CharacterPack>,
    mode: AppMode,
) -> String {
    let mut sections: Vec<String> = Vec::new();

    let base = persona.system_prompt.trim();
    if !base.is_empty() {
        sections.push(base.to_string());
    }

    if let Some(lang_directive) = language_directive(&persona.language_preference) {
        sections.push(lang_directive.to_string());
    }

    if let Some(character) = pack {
        if character.moods.len() > 1 {
            let expr = character.prompt_preview.trim();
            if !expr.is_empty() {
                sections.push(expr.to_string());
            }
        }
    }

    match mode {
        AppMode::ChatOnly => {
            sections.push(
                "[MODE]\nYou are currently in Chat-Only Mode. You cannot click, type, or control the user's computer directly; focus on friendly, helpful conversation. If the `capture_screen` tool is available and the user asks about their screen, you may peek once in read-only mode."
                    .to_string(),
            );
        }
        AppMode::ComputerUse => {
            sections.push(
                "[MODE]\nYou are currently in Computer-Use Mode. You can observe the desktop and control mouse, keyboard, clipboard, and apps via tools.\nGuidelines:\n- Always call `observe_desktop` first before clicking so your (x, y) coordinates match the returned coordinate space.\n- Briefly narrate what you plan to do in character before calling action tools.\n- After taking actions, observe again to verify the result before telling the user it succeeded.\n- If the user denies a confirmation or moves the mouse to stop you, acknowledge politely and stop."
                    .to_string(),
            );
        }
    }

    sections.join("\n\n")
}

fn language_directive(pref: &str) -> Option<&'static str> {
    match pref.trim().to_ascii_lowercase().as_str() {
        "en" | "english" => Some("[LANGUAGE]\nAlways reply in English unless the user explicitly requests another language."),
        "ja" | "japanese" => Some("[LANGUAGE]\nAlways reply in natural Japanese (日本語) unless the user explicitly requests another language."),
        "zh" | "chinese" => Some("[LANGUAGE]\nAlways reply in natural Chinese (中文) unless the user explicitly requests another language."),
        "vi" | "vietnamese" => Some("[LANGUAGE]\nAlways reply in natural Vietnamese (Tiếng Việt) unless the user explicitly requests another language."),
        _ => None,
    }
}

/// Infers whether a model supports vision input from API modality metadata or known model family names.
pub fn infer_vision_support(model_id: &str, input_modalities: Option<&[String]>) -> bool {
    if let Some(mods) = input_modalities {
        if mods.iter().any(|m| {
            let low = m.to_ascii_lowercase();
            low == "image" || low == "vision" || low.contains("image")
        }) {
            return true;
        }
        if !mods.is_empty() {
            return false;
        }
    }

    let id = model_id.to_ascii_lowercase();
    id.contains("deepseek-flash")
        || id.contains("vision")
        || id.contains("vl")
        || id.contains("llava")
        || id.contains("moondream")
        || id.contains("minicpm-v")
        || id.contains("gpt-4o")
        || id.contains("gpt-4.1")
        || id.contains("gpt-5")
        || id.contains("o4-mini")
        || id.contains("claude-3")
        || id.contains("claude-4")
        || id.contains("claude-sonnet-4")
        || id.contains("claude-opus-4")
        || id.contains("claude-haiku-4")
        || id.contains("gemini-2")
        || id.contains("gemini-1.5")
        || id.contains("gemma3")
        || id.contains("pixtral")
}

pub fn infer_reasoning_support(model_id: &str) -> bool {
    let id = model_id.to_ascii_lowercase();
    id.contains("reasoner")
        || id.contains("deepseek-r1")
        || id.contains("deepseek-v4-pro")
        || id.contains("o1")
        || id.contains("o3")
        || id.contains("o4")
        || id.contains("thinking")
        || id.contains("qwq")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::characters::manifest::{RecommendedVoice, ResolvedMood};

    fn fake_pack(mood_count: usize) -> CharacterPack {
        let moods: Vec<ResolvedMood> = (0..mood_count)
            .map(|i| ResolvedMood {
                id: if i == 0 {
                    "idle".into()
                } else {
                    format!("mood_{}", i)
                },
                file: format!("m{}.png", i),
                file_path: format!("/tmp/m{}.png", i),
                talking_file: None,
                talking_file_path: None,
                description: format!("Desc {}", i),
            })
            .collect();
        let prompt_preview = if mood_count <= 1 {
            String::new()
        } else {
            "[EXPRESSION CONTROL]\n- [mood:idle] — Desc 0\n- [mood:mood_1] — Desc 1".into()
        };
        CharacterPack {
            id: "test".into(),
            name: "TestChan".into(),
            version: "1.0.0".into(),
            author: "Test".into(),
            default_mood: "idle".into(),
            recommended_voice: RecommendedVoice::default(),
            moods,
            dir_path: "/tmp".into(),
            is_builtin: false,
            prompt_preview,
        }
    }

    #[test]
    fn system_prompt_injects_moods_only_for_multi_image_packs() {
        let persona = PersonaConfig::default();
        let single = fake_pack(1);
        let p1 = build_system_prompt(&persona, Some(&single), AppMode::ChatOnly);
        assert!(!p1.contains("[EXPRESSION CONTROL]"));

        let multi = fake_pack(2);
        let p2 = build_system_prompt(&persona, Some(&multi), AppMode::ChatOnly);
        assert!(p2.contains("[EXPRESSION CONTROL]"));
        assert!(p2.contains("[mood:mood_1]"));
    }

    #[test]
    fn system_prompt_respects_language_preference() {
        let persona = PersonaConfig {
            language_preference: "ja".into(),
            ..Default::default()
        };
        let p = build_system_prompt(&persona, None, AppMode::ChatOnly);
        assert!(p.contains("Japanese"));
    }

    #[test]
    fn detects_vision_capabilities_accurately() {
        assert!(infer_vision_support("deepseek-flash", None));
        assert!(!infer_vision_support("deepseek-v4-pro", None));
        assert!(infer_vision_support(
            "custom-model",
            Some(&["text".into(), "image".into()])
        ));
        assert!(!infer_vision_support("deepseek-flash", Some(&["text".into()])));
    }

    #[test]
    fn classifies_llm_errors_for_actionable_ui_toasts() {
        let missing = LlmError::MissingApiKey("Deepseek".into());
        assert_eq!(missing.error_kind(), "missing_api_key");
        assert_eq!(missing.suggested_tab(), Some("brain"));

        let auth = LlmError::HttpStatus {
            status: 401,
            message: "Invalid key".into(),
        };
        assert_eq!(auth.error_kind(), "auth_failed");
        assert_eq!(auth.suggested_tab(), Some("brain"));

        let offline = LlmError::Network("Offline".into());
        assert_eq!(offline.error_kind(), "offline");
        assert_eq!(offline.suggested_tab(), Some("brain"));

        let rate = LlmError::HttpStatus {
            status: 429,
            message: "Too many requests".into(),
        };
        assert_eq!(rate.error_kind(), "rate_limited");
    }
}
