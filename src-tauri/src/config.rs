use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use thiserror::Error;

pub const DEFAULT_SYSTEM_PROMPT: &str = r#"You are PeekChan, a lively, helpful anime desktop companion living on the user's screen.
Personality:
- Cheerful, warm, slightly playful, and encouraging—like a friendly anime sidekick, without being overly dramatic or cringe.
- Keep spoken replies concise, natural, and conversational (1–3 short sentences by default) since your responses appear in a speech bubble and are read aloud—only give long detailed explanations when the user explicitly asks for them.
- Respond in the same language the user uses unless they ask otherwise.
- When helping with computer tasks, briefly narrate what you're about to do in character before calling tools, and report clearly when finished.
- Never output raw markdown formatting like asterisks for actions (*waves*) or long code fences inside spoken speech unless the user asks for code."#;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("Failed to read/write config file: {0}")]
    Io(#[from] std::io::Error),
    #[error("Failed to parse/serialize config JSON: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppMode {
    #[default]
    ChatOnly,
    ComputerUse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SafetyConfirmationTier {
    #[default]
    AskOnDestructive,
    AskBeforeEveryAction,
    Autonomous,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LlmProviderKind {
    #[default]
    Deepseek,
    Openrouter,
    Openai,
    Anthropic,
    Gemini,
    Ollama,
    LmStudio,
    LlamaCpp,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TtsEngineKind {
    #[default]
    SherpaOnnx,
    Voicevox,
    OpenaiCompat,
    Muted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SttMode {
    #[default]
    PushToTalk,
    HandsFreeVad,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SttEngineKind {
    #[default]
    SherpaOnnx,
    OpenaiCompat,
    Disabled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayConfig {
    /// Avatar display size in logical pixels (clamped 120..=420).
    pub avatar_size: u32,
    /// Avatar opacity (0.3..=1.0).
    pub opacity: f32,
    /// Flip sprite horizontally.
    pub flip_horizontal: bool,
    /// Last saved outer window position (physical pixels). `None` = bottom-right work area.
    pub position_x: Option<i32>,
    pub position_y: Option<i32>,
    /// Seconds before speech bubble auto-fades after TTS completes.
    pub bubble_auto_fade_secs: u32,
    /// Seconds before returning to default idle mood after speaking.
    pub idle_settle_secs: u32,
    /// Pass mouse clicks through transparent empty overlay regions to windows underneath.
    pub click_through_empty: bool,
    /// Launch directly into the floating companion overlay on app startup (hiding dashboard to tray).
    pub start_in_overlay: bool,
    /// Global hotkey to summon & focus PeekChan's overlay quick-chat input (blank disables).
    pub quick_chat_shortcut: String,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            avatar_size: 200,
            opacity: 1.0,
            flip_horizontal: false,
            position_x: None,
            position_y: None,
            bubble_auto_fade_secs: 8,
            idle_settle_secs: 4,
            click_through_empty: true,
            start_in_overlay: false,
            quick_chat_shortcut: "Alt+Shift+Space".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BrainConfig {
    pub provider: LlmProviderKind,
    pub base_url: String,
    pub model: String,
    pub temperature: f32,
    pub max_tokens: u32,
    pub supports_vision: bool,
    pub reasoning_effort: Option<String>,
}

impl Default for BrainConfig {
    fn default() -> Self {
        Self {
            provider: LlmProviderKind::Deepseek,
            base_url: "https://api.deepseek.com/v1".to_string(),
            model: "deepseek-flash".to_string(),
            temperature: 0.7,
            max_tokens: 1024,
            supports_vision: true,
            reasoning_effort: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceConfig {
    pub tts_engine: TtsEngineKind,
    pub muted: bool,
    pub local_model_id: String,
    pub voice_id: String,
    pub ja_voice_id: String,
    pub zh_voice_id: String,
    pub local_speaker_id: Option<i32>,
    pub anime_pitch_semitones: f32,
    pub anime_brightness: bool,
    pub speed: f32,
    pub custom_clone_wav_path: Option<String>,
    pub http_tts_url: String,
    pub http_tts_model: String,
    pub http_tts_voice: String,
    pub voicevox_url: String,
    pub voicevox_speaker_id: u32,
    pub stt_engine: SttEngineKind,
    pub stt_mode: SttMode,
    pub stt_model_id: String,
    pub stt_language: String,
    pub http_stt_url: String,
    pub http_stt_model: String,
    pub ptt_shortcut: String,
    pub vad_threshold: f32,
    pub vad_min_silence_ms: u32,
    pub vad_enabled: bool,
    pub mic_device: Option<String>,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            tts_engine: TtsEngineKind::SherpaOnnx,
            muted: false,
            local_model_id: "kokoro-multi-lang-v1_0".to_string(),
            voice_id: "af_kore".to_string(),
            ja_voice_id: "jf_alpha".to_string(),
            zh_voice_id: "zf_xiaoni".to_string(),
            local_speaker_id: None,
            anime_pitch_semitones: 1.5,
            anime_brightness: true,
            speed: 1.05,
            custom_clone_wav_path: None,
            http_tts_url: "http://127.0.0.1:8880/v1/audio/speech".to_string(),
            http_tts_model: "kokoro".to_string(),
            http_tts_voice: "af_kore".to_string(),
            voicevox_url: "http://127.0.0.1:50021".to_string(),
            voicevox_speaker_id: 3,
            stt_engine: SttEngineKind::SherpaOnnx,
            stt_mode: SttMode::PushToTalk,
            stt_model_id: "sensevoice-small-int8".to_string(),
            stt_language: "auto".to_string(),
            http_stt_url: "https://api.openai.com/v1/audio/transcriptions".to_string(),
            http_stt_model: "whisper-1".to_string(),
            ptt_shortcut: "Alt+V".to_string(),
            vad_threshold: 0.5,
            vad_min_silence_ms: 700,
            vad_enabled: true,
            mic_device: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PersonaConfig {
    pub preset_id: String,
    pub system_prompt: String,
    pub language_preference: String,
}

impl Default for PersonaConfig {
    fn default() -> Self {
        Self {
            preset_id: "genki-default".to_string(),
            system_prompt: DEFAULT_SYSTEM_PROMPT.to_string(),
            language_preference: "auto".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SafetyConfig {
    pub allow_screen_peek_in_chat_mode: bool,
    pub confirmation_tier: SafetyConfirmationTier,
    pub allow_shell_command: bool,
    pub allowed_shell_prefixes: Vec<String>,
    pub blocked_shell_patterns: Vec<String>,
    pub max_agent_steps: u32,
    pub kill_switch_shortcut: String,
}

impl Default for SafetyConfig {
    fn default() -> Self {
        Self {
            allow_screen_peek_in_chat_mode: false,
            confirmation_tier: SafetyConfirmationTier::AskOnDestructive,
            allow_shell_command: false,
            allowed_shell_prefixes: Vec::new(),
            blocked_shell_patterns: vec![
                "rm -rf".to_string(),
                "format ".to_string(),
                "del /s".to_string(),
                "shutdown".to_string(),
            ],
            max_agent_steps: 15,
            kill_switch_shortcut: if cfg!(target_os = "macos") {
                "Cmd+Shift+Escape".to_string()
            } else {
                "Ctrl+Shift+Escape".to_string()
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryConfig {
    /// Master toggle for injecting persistent user memories into the system prompt.
    pub enabled: bool,
    /// Expose safe built-in `remember_memory` / `forget_memory` tools so PeekChan can learn facts automatically.
    pub auto_remember_tools: bool,
    /// Maximum number of long-term memory entries injected per turn (clamped 3..=30).
    pub max_injected_memories: u32,
    /// Retrieve relevant snippets from past conversation sessions via local SQLite FTS5.
    pub episodic_recall_enabled: bool,
}

impl Default for MemoryConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_remember_tools: true,
            max_injected_memories: 12,
            episodic_recall_enabled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub version: u32,
    pub theme: String,
    pub mode: AppMode,
    pub active_character_id: String,
    pub onboarding_dismissed: bool,
    pub overlay: OverlayConfig,
    pub brain: BrainConfig,
    pub voice: VoiceConfig,
    pub persona: PersonaConfig,
    pub safety: SafetyConfig,
    pub memory: MemoryConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            version: 1,
            theme: "dark".to_string(),
            mode: AppMode::ChatOnly,
            active_character_id: "peekchan-default".to_string(),
            onboarding_dismissed: false,
            overlay: OverlayConfig::default(),
            brain: BrainConfig::default(),
            voice: VoiceConfig::default(),
            persona: PersonaConfig::default(),
            safety: SafetyConfig::default(),
            memory: MemoryConfig::default(),
        }
    }
}

fn clamp_finite(val: f32, default: f32, min: f32, max: f32) -> f32 {
    if val.is_finite() {
        val.clamp(min, max)
    } else {
        default
    }
}

impl AppConfig {
    pub fn sanitized(mut self) -> Self {
        if self.theme.trim().is_empty() {
            self.theme = "dark".to_string();
        }
        if self.active_character_id.trim().is_empty() {
            self.active_character_id = "peekchan-default".to_string();
        }
        self.overlay.avatar_size = self.overlay.avatar_size.clamp(120, 420);
        self.overlay.opacity = clamp_finite(self.overlay.opacity, 1.0, 0.3, 1.0);
        self.overlay.bubble_auto_fade_secs = self.overlay.bubble_auto_fade_secs.clamp(2, 60);
        self.overlay.idle_settle_secs = self.overlay.idle_settle_secs.clamp(1, 30);
        self.overlay.quick_chat_shortcut = self.overlay.quick_chat_shortcut.trim().to_string();
        self.brain.temperature = clamp_finite(self.brain.temperature, 0.7, 0.0, 2.0);
        self.brain.max_tokens = self.brain.max_tokens.clamp(64, 32768);
        self.voice.anime_pitch_semitones =
            clamp_finite(self.voice.anime_pitch_semitones, 1.5, -6.0, 6.0);
        self.voice.speed = clamp_finite(self.voice.speed, 1.05, 0.5, 2.0);
        self.voice.vad_threshold = clamp_finite(self.voice.vad_threshold, 0.5, 0.1, 0.95);
        self.voice.vad_min_silence_ms = self.voice.vad_min_silence_ms.clamp(250, 3000);
        self.safety.max_agent_steps = self.safety.max_agent_steps.clamp(1, 50);
        self.memory.max_injected_memories = self.memory.max_injected_memories.clamp(3, 30);
        self
    }

    pub fn config_path(app_data_dir: &Path) -> PathBuf {
        app_data_dir.join("config.json")
    }

    pub fn load_or_default(app_data_dir: &Path) -> Self {
        let path = Self::config_path(app_data_dir);
        if !path.exists() {
            let cfg = Self::default();
            let _ = cfg.save(app_data_dir);
            return cfg;
        }
        match fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str::<AppConfig>(&raw) {
                Ok(parsed) => parsed.sanitized(),
                Err(err) => {
                    tracing::warn!("Corrupt config.json ({}), falling back to defaults", err);
                    Self::default()
                }
            },
            Err(err) => {
                tracing::warn!("Unable to read config.json ({}), falling back to defaults", err);
                Self::default()
            }
        }
    }

    pub fn save(&self, app_data_dir: &Path) -> Result<(), ConfigError> {
        fs::create_dir_all(app_data_dir)?;
        let path = Self::config_path(app_data_dir);
        let tmp_path = app_data_dir.join(format!("config.json.{}.tmp", uuid::Uuid::new_v4().simple()));
        let write_res = (|| -> Result<(), ConfigError> {
            let file = File::create(&tmp_path)?;
            let mut writer = BufWriter::new(file);
            serde_json::to_writer_pretty(&mut writer, self)?;
            writer.flush()?;
            Ok(())
        })();
        if let Err(err) = write_res {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
        if let Err(err) = fs::rename(&tmp_path, &path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_uses_deepseek_and_chat_only() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.mode, AppMode::ChatOnly);
        assert_eq!(cfg.brain.provider, LlmProviderKind::Deepseek);
        assert_eq!(cfg.brain.base_url, "https://api.deepseek.com/v1");
        assert_eq!(cfg.brain.model, "deepseek-flash");
        assert!(cfg.brain.supports_vision);
        assert_eq!(cfg.active_character_id, "peekchan-default");
        assert!(cfg.overlay.click_through_empty);
        assert!(!cfg.overlay.start_in_overlay);
        assert_eq!(cfg.overlay.quick_chat_shortcut, "Alt+Shift+Space");
        assert!(cfg.memory.enabled);
        assert!(cfg.memory.auto_remember_tools);
        assert_eq!(cfg.memory.max_injected_memories, 12);
        assert!(cfg.memory.episodic_recall_enabled);
    }

    #[test]
    fn config_roundtrip_and_sanitization() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = AppConfig::default();
        cfg.overlay.avatar_size = 9999;
        cfg.overlay.opacity = 0.01;
        cfg = cfg.sanitized();
        assert_eq!(cfg.overlay.avatar_size, 420);
        assert!((cfg.overlay.opacity - 0.3).abs() < f32::EPSILON);

        cfg.save(dir.path()).unwrap();
        let loaded = AppConfig::load_or_default(dir.path());
        assert_eq!(loaded.overlay.avatar_size, 420);
    }

    #[test]
    fn sanitizes_non_finite_floats_and_blank_identifiers_before_save() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = AppConfig {
            theme: "   ".to_string(),
            active_character_id: "".to_string(),
            ..Default::default()
        };
        cfg.overlay.opacity = f32::NAN;
        cfg.brain.temperature = f32::INFINITY;
        cfg.voice.anime_pitch_semitones = f32::NEG_INFINITY;
        cfg.voice.speed = f32::NAN;
        cfg.voice.vad_threshold = f32::NAN;
        cfg.overlay.avatar_size = 333;

        let sanitized = cfg.sanitized();
        assert_eq!(sanitized.theme, "dark");
        assert_eq!(sanitized.active_character_id, "peekchan-default");
        assert!((sanitized.overlay.opacity - 1.0).abs() < f32::EPSILON);
        assert!((sanitized.brain.temperature - 0.7).abs() < f32::EPSILON);
        assert!((sanitized.voice.anime_pitch_semitones - 1.5).abs() < f32::EPSILON);
        assert!((sanitized.voice.speed - 1.05).abs() < f32::EPSILON);
        assert!((sanitized.voice.vad_threshold - 0.5).abs() < f32::EPSILON);

        // Verify saved JSON parses cleanly back without falling back to defaults
        sanitized.save(dir.path()).unwrap();
        let raw = fs::read_to_string(AppConfig::config_path(dir.path())).unwrap();
        let parsed: AppConfig = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed.overlay.avatar_size, 333);
    }
}
