export type AppMode = "chat_only" | "computer_use";

export type SafetyConfirmationTier =
  | "ask_on_destructive"
  | "ask_before_every_action"
  | "autonomous";

export type LlmProviderKind =
  | "deepseek"
  | "openrouter"
  | "openai"
  | "anthropic"
  | "gemini"
  | "ollama"
  | "lm_studio"
  | "llama_cpp"
  | "custom";

export type TtsEngineKind = "sherpa_onnx" | "voicevox" | "openai_compat" | "muted";

export type SttMode = "push_to_talk" | "hands_free_vad";

export type SttEngineKind = "sherpa_onnx" | "openai_compat" | "disabled";

export interface OverlayConfig {
  avatar_size: number;
  opacity: number;
  flip_horizontal: boolean;
  position_x: number | null;
  position_y: number | null;
  bubble_auto_fade_secs: number;
  idle_settle_secs: number;
  click_through_empty: boolean;
  start_in_overlay: boolean;
  quick_chat_shortcut: string;
}

export interface InteractiveRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface BrainConfig {
  provider: LlmProviderKind;
  base_url: string;
  model: string;
  temperature: number;
  max_tokens: number;
  supports_vision: boolean;
  reasoning_effort: string | null;
}

export interface VoiceConfig {
  tts_engine: TtsEngineKind;
  muted: boolean;
  local_model_id: string;
  voice_id: string;
  ja_voice_id: string;
  zh_voice_id: string;
  local_speaker_id: number | null;
  anime_pitch_semitones: number;
  anime_brightness: boolean;
  speed: number;
  custom_clone_wav_path: string | null;
  http_tts_url: string;
  http_tts_model: string;
  http_tts_voice: string;
  voicevox_url: string;
  voicevox_speaker_id: number;
  stt_engine: SttEngineKind;
  stt_mode: SttMode;
  stt_model_id: string;
  stt_language: string;
  http_stt_url: string;
  http_stt_model: string;
  ptt_shortcut: string;
  vad_threshold: number;
  vad_min_silence_ms: number;
  vad_enabled: boolean;
  mic_device: string | null;
}

export interface PersonaConfig {
  preset_id: string;
  system_prompt: string;
  language_preference: string;
}

export interface SafetyConfig {
  allow_screen_peek_in_chat_mode: boolean;
  confirmation_tier: SafetyConfirmationTier;
  allow_shell_command: boolean;
  allowed_shell_prefixes: string[];
  blocked_shell_patterns: string[];
  max_agent_steps: number;
  kill_switch_shortcut: string;
}

export interface MemoryConfig {
  enabled: boolean;
  auto_remember_tools: boolean;
  max_injected_memories: number;
  episodic_recall_enabled: boolean;
}

export interface AppConfig {
  version: number;
  theme: string;
  mode: AppMode;
  active_character_id: string;
  onboarding_dismissed: boolean;
  overlay: OverlayConfig;
  brain: BrainConfig;
  voice: VoiceConfig;
  persona: PersonaConfig;
  safety: SafetyConfig;
  memory: MemoryConfig;
}

export interface RecommendedVoice {
  engine: string;
  voice_id: string;
  ja_voice_id: string | null;
  pitch_semitones: number;
  speed: number;
}

export interface ResolvedMood {
  id: string;
  file: string;
  file_path: string;
  talking_file: string | null;
  talking_file_path: string | null;
  description: string;
}

export interface CharacterPack {
  id: string;
  name: string;
  version: string;
  author: string;
  default_mood: string;
  recommended_voice: RecommendedVoice;
  moods: ResolvedMood[];
  dir_path: string;
  is_builtin: boolean;
  prompt_preview: string;
}

export interface OverlayEdgeInfo {
  horizontal_side: "left" | "right";
  vertical_side: "above" | "below";
  window_x: number;
  window_y: number;
  window_width: number;
  window_height: number;
  scale_factor: number;
}

export type DashboardTab =
  | "home"
  | "avatar"
  | "brain"
  | "voice"
  | "persona"
  | "safety"
  | "history";

export interface ApiKeyStatus {
  provider: LlmProviderKind;
  has_key: boolean;
  masked_preview: string | null;
  storage_backend: "keychain" | "fallback_file" | "env" | "none";
  requires_api_key: boolean;
}

export interface ModelInfo {
  id: string;
  name: string;
  supports_vision: boolean;
  supports_tools: boolean;
  supports_reasoning: boolean;
  context_length: number | null;
  owned_by: string | null;
}

export interface ConnectionTestResult {
  ok: boolean;
  message: string;
  latency_ms: number;
  discovered_models: number;
}

export interface ChatHistoryEntry {
  id: string;
  session_id?: string;
  role: "user" | "assistant" | string;
  text: string;
  mood: string | null;
  timestamp: string;
  provider: string | null;
  model: string | null;
}

export interface ChatSessionSummary {
  id: string;
  title: string;
  message_count: number;
  created_at: string;
  updated_at: string;
  last_message_preview: string | null;
  is_active: boolean;
}

export interface ChatSearchHit {
  message: ChatHistoryEntry;
  session_title: string;
}

export type MemoryCategory = "profile" | "preference" | "project" | "rule" | "fact";

export interface MemoryEntry {
  id: string;
  category: MemoryCategory | string;
  content: string;
  pinned: boolean;
  source: "manual" | "assistant" | "auto" | string;
  created_at: string;
  updated_at: string;
}

export interface ChatStartPayload {
  request_id: string;
  user_message: ChatHistoryEntry;
}

export interface ChatDeltaPayload {
  request_id: string;
  delta: string;
  full_text: string;
}

export interface ChatSentencePayload {
  request_id: string;
  sentence: string;
}

export interface ChatDonePayload {
  request_id: string;
  full_text: string;
  mood: string;
  assistant_message: ChatHistoryEntry;
}

export interface ChatErrorPayload {
  request_id: string;
  error: string;
  missing_api_key: boolean;
  error_kind?:
    | "missing_api_key"
    | "auth_failed"
    | "offline"
    | "rate_limited"
    | "permission_denied"
    | "provider_error"
    | string;
  suggested_tab?: DashboardTab | null;
}

export interface ChatCancelledPayload {
  request_id: string;
}

export type TtsModelFamily =
  | "kokoro"
  | "pocket"
  | "supertonic"
  | "kitten"
  | "matcha"
  | "vits"
  | "zipvoice";

export interface TtsModelCatalogEntry {
  id: string;
  name: string;
  family: TtsModelFamily;
  description: string;
  languages: string[];
  size_mb: number;
  license_name: string;
  license_notice: string;
  requires_license_ack: boolean;
  supports_voice_cloning: boolean;
  is_default: boolean;
  is_custom: boolean;
  download_url: string | null;
  expected_sha256: string | null;
  installed: boolean;
  installed_path: string | null;
  verified_sha256: string | null;
  installed_size_bytes: number | null;
}

export interface ModelDownloadProgressPayload {
  model_id: string;
  status: "downloading" | "verifying" | "extracting" | "completed" | "cancelled" | "error";
  downloaded_bytes: number;
  total_bytes: number | null;
  percent: number;
  speed_bps: number;
  message: string;
}

export interface KokoroVoiceInfo {
  sid: number;
  id: string;
  label: string;
  language: string;
  gender: string;
}

export interface VoicevoxSpeakerInfo {
  id: number;
  speaker_name: string;
  style_name: string;
  display_name: string;
}

export interface NamedSecretStatus {
  name: string;
  has_key: boolean;
  masked_preview: string | null;
  storage_backend: "keychain" | "fallback_file" | "none" | string;
}

export interface TtsTestResult {
  engine: string;
  voice_used: string;
  language_detected: string;
  sample_rate: number;
  duration_ms: number;
  synthesis_ms: number;
}

export interface TtsStatusInfo {
  engine: TtsEngineKind;
  muted: boolean;
  ready: boolean;
  active_model_id: string;
  active_model_installed: boolean;
  speaking: boolean;
  detail: string;
}

export type SttModelFamily =
  | "sense_voice"
  | "whisper"
  | "silero_vad"
  | "paraformer"
  | "transducer"
  | "moonshine";

export interface SttModelCatalogEntry {
  id: string;
  name: string;
  family: SttModelFamily;
  is_vad: boolean;
  description: string;
  languages: string[];
  size_mb: number;
  license_name: string;
  license_notice: string;
  requires_license_ack: boolean;
  is_default: boolean;
  is_custom: boolean;
  download_url: string | null;
  expected_sha256: string | null;
  installed: boolean;
  installed_path: string | null;
  verified_sha256: string | null;
  installed_size_bytes: number | null;
}

export interface MicDeviceInfo {
  name: string;
  is_default: boolean;
}

export interface SttStatusInfo {
  engine: SttEngineKind;
  mode: SttMode;
  state: string;
  ready: boolean;
  mic_available: boolean;
  mic_count: number;
  active_model_id: string;
  active_model_installed: boolean;
  vad_installed: boolean;
  hands_free_active: boolean;
  ptt_shortcut: string;
  ptt_shortcut_registered: boolean;
  detail: string;
}

export interface SttStatePayload {
  state:
    | "idle"
    | "recording_ptt"
    | "vad_listening"
    | "vad_speech"
    | "paused_echo"
    | "transcribing"
    | "mic_testing"
    | string;
  mode: SttMode;
  detail: string | null;
}

export interface SttTranscriptPayload {
  text: string;
  language: string | null;
  engine: string;
  duration_ms: number;
  processing_ms: number;
  auto_sent: boolean;
}

export interface ShortcutRegistrationStatus {
  ptt_shortcut: string;
  ptt_registered: boolean;
  ptt_error: string | null;
  kill_switch_shortcut: string;
  kill_switch_registered: boolean;
  kill_switch_error: string | null;
  quick_chat_shortcut: string;
  quick_chat_registered: boolean;
  quick_chat_error: string | null;
}

export type ActionRiskLevel = "read_only" | "low" | "destructive" | "critical";

export type ConfirmationDecision = "allow_once" | "allow_session" | "deny";

export interface ActionConfirmationPayload {
  id: string;
  request_id: string;
  tool_name: string;
  title: string;
  description: string;
  detail: string;
  risk_level: ActionRiskLevel;
  allow_session_scope: boolean;
  is_mouse_grab: boolean;
}

export interface ClickIndicatorPayload {
  action: string;
  x: number;
  y: number;
  screen_x: number;
  screen_y: number;
}

export interface ActionAuditEntry {
  id: string;
  timestamp: string;
  request_id: string;
  step: number;
  tool_name: string;
  summary: string;
  arguments_json: string;
  risk_level: ActionRiskLevel;
  confirmation: string;
  status: "executed" | "denied" | "blocked" | "aborted" | "error" | string;
  result_preview: string;
  duration_ms: number;
}

export interface OsPermissionStatus {
  platform: string;
  screen_capture_ok: boolean;
  screen_capture_note: string;
  accessibility_ok: boolean;
  accessibility_note: string;
  input_control_ok: boolean;
  input_control_note: string;
  self_exclusion_mode: string;
  is_wayland: boolean;
  needs_user_action: boolean;
}

export interface DesktopObservationTestResult {
  monitor_name: string;
  screen_width: number;
  screen_height: number;
  image_width: number;
  image_height: number;
  scale_factor: number;
  jpeg_kb: number;
  window_title: string;
  ui_element_count: number;
  sample_elements: string[];
  accessibility_available: boolean;
  accessibility_note: string | null;
  duration_ms: number;
}

export interface UpdateCheckResult {
  current_version: string;
  latest_version: string;
  update_available: boolean;
  release_name: string;
  release_notes: string;
  release_url: string;
  published_at: string | null;
  asset_name: string | null;
  asset_size_bytes: number | null;
  can_auto_install: boolean;
}

export interface UpdateDownloadProgressPayload {
  status: "downloading" | "verifying" | "launching" | "completed" | "cancelled" | "error" | string;
  downloaded_bytes: number;
  total_bytes: number | null;
  percent: number;
  speed_bps: number;
  message: string;
}

export interface UpdateInstallOutcome {
  action: "installer_launched" | "opened_release_page" | "downloaded_to_disk" | string;
  message: string;
  installer_path: string | null;
  will_exit: boolean;
}
