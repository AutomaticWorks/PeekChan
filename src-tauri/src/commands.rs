use std::path::PathBuf;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::characters::manifest::CharacterPack;
use crate::characters::CharacterManager;
use crate::chat::history::{ChatHistoryEntry, ChatSearchHit, ChatSessionSummary};
use crate::chat::memory::MemoryEntry;
use crate::computer_use::accessibility::{
    check_os_permissions, open_os_permission_settings as open_os_perm_settings, OsPermissionStatus,
};
use crate::computer_use::{
    ActionAuditEntry, ConfirmationDecision, DesktopObservationTestResult,
};
use crate::config::{
    AppConfig, AppMode, LlmProviderKind, SafetyConfig, SafetyConfirmationTier, TtsEngineKind,
    DEFAULT_SYSTEM_PROMPT,
};
use crate::llm::secrets::{ApiKeyStatus, NamedSecretStatus};
use crate::llm::{create_provider, ConnectionTestResult, ModelInfo};
use crate::stt::model_manager::SttModelCatalogEntry;
use crate::stt::{MicDeviceInfo, ShortcutRegistrationStatus, SttStatusInfo};
use crate::tts::http_tts::{fetch_voicevox_speakers, VoicevoxSpeakerInfo};
use crate::tts::model_manager::TtsModelCatalogEntry;
use crate::tts::sherpa::{list_kokoro_voices as sherpa_kokoro_voices, KokoroVoiceInfo};
use crate::tts::{TtsStatusInfo, TtsTestResult};
use crate::updater::{UpdateCheckResult, UpdateInstallOutcome, UpdaterManager};
use crate::windows::{self, InteractiveRect, OverlayEdgeInfo, OVERLAY_LABEL};
use crate::{lock_unpoisoned, AppState};

// ── Config Commands ──────────────────────────────────────────────────────────

#[tauri::command]
pub fn get_config(state: State<'_, AppState>) -> AppConfig {
    lock_unpoisoned(&state.config).clone()
}

fn confirmation_tier_strictness(tier: SafetyConfirmationTier) -> u8 {
    match tier {
        SafetyConfirmationTier::Autonomous => 0,
        SafetyConfirmationTier::AskOnDestructive => 1,
        SafetyConfirmationTier::AskBeforeEveryAction => 2,
    }
}

pub(crate) fn is_safety_tightened(prev: &SafetyConfig, next: &SafetyConfig) -> bool {
    confirmation_tier_strictness(next.confirmation_tier)
        > confirmation_tier_strictness(prev.confirmation_tier)
        || (prev.allow_shell_command && !next.allow_shell_command)
        || (prev.allow_screen_peek_in_chat_mode && !next.allow_screen_peek_in_chat_mode)
        || next.max_agent_steps < prev.max_agent_steps
        || next.blocked_shell_patterns != prev.blocked_shell_patterns
        || next.allowed_shell_prefixes != prev.allowed_shell_prefixes
}

#[tauri::command]
pub fn update_config(
    app: AppHandle,
    state: State<'_, AppState>,
    new_config: AppConfig,
) -> Result<AppConfig, String> {
    let sanitized = new_config.sanitized();
    let prev = {
        let mut cfg = lock_unpoisoned(&state.config);
        let prev = cfg.clone();
        sanitized
            .save(&state.app_data_dir)
            .map_err(|e| e.to_string())?;
        *cfg = sanitized.clone();
        prev
    };

    let mode_downgraded = prev.mode == AppMode::ComputerUse && sanitized.mode == AppMode::ChatOnly;
    let safety_tightened = is_safety_tightened(&prev.safety, &sanitized.safety);

    if sanitized.mode == AppMode::ChatOnly
        || sanitized.mode != prev.mode
        || sanitized.safety.confirmation_tier != prev.safety.confirmation_tier
        || safety_tightened
    {
        state.computer_use.clear_session_allowlist();
    }

    if mode_downgraded || safety_tightened {
        let aborted = state.chat.abort_active();
        if aborted || state.computer_use.has_active_work() {
            state.computer_use.emergency_stop(&app, false);
        }
    }

    if sanitized.overlay.avatar_size != prev.overlay.avatar_size {
        let _ = windows::sync_overlay_window_size(&app, sanitized.overlay.avatar_size);
    }

    if sanitized.overlay.click_through_empty != prev.overlay.click_through_empty {
        state
            .overlay_hit_test
            .sync_watcher(&app, sanitized.overlay.click_through_empty);
    }

    if sanitized.voice.muted || sanitized.voice.tts_engine == TtsEngineKind::Muted {
        state.tts.stop_and_clear(Some(&app));
    }

    let shortcuts_changed = sanitized.voice.ptt_shortcut != prev.voice.ptt_shortcut
        || sanitized.voice.stt_engine != prev.voice.stt_engine
        || sanitized.safety.kill_switch_shortcut != prev.safety.kill_switch_shortcut
        || sanitized.overlay.quick_chat_shortcut != prev.overlay.quick_chat_shortcut;
    if shortcuts_changed {
        state.stt.sync_global_shortcuts_async(app.clone());
    }

    let vad_params_changed = sanitized.voice.stt_engine != prev.voice.stt_engine
        || sanitized.voice.stt_mode != prev.voice.stt_mode
        || sanitized.voice.vad_enabled != prev.voice.vad_enabled
        || (sanitized.voice.vad_threshold - prev.voice.vad_threshold).abs() > 1e-4
        || sanitized.voice.vad_min_silence_ms != prev.voice.vad_min_silence_ms
        || sanitized.voice.mic_device != prev.voice.mic_device
        || sanitized.voice.stt_model_id != prev.voice.stt_model_id;
    if vad_params_changed {
        if state.stt.is_hands_free_active() {
            state.stt.stop_hands_free_vad(&app);
        }
        state
            .stt
            .sync_hands_free_mode(&app, windows::is_overlay_visible(&app));
    }

    let _ = app.emit("peekchan://config-updated", &sanitized);
    Ok(sanitized)
}

#[tauri::command]
pub fn set_app_mode(
    app: AppHandle,
    state: State<'_, AppState>,
    mode: AppMode,
) -> Result<AppConfig, String> {
    let (prev_mode, updated) = {
        let mut cfg = lock_unpoisoned(&state.config);
        let prev_mode = cfg.mode;
        cfg.mode = mode;
        cfg.save(&state.app_data_dir).map_err(|e| e.to_string())?;
        (prev_mode, cfg.clone())
    };
    if mode == AppMode::ChatOnly {
        state.computer_use.clear_session_allowlist();
        if prev_mode != AppMode::ChatOnly {
            let aborted = state.chat.abort_active();
            if aborted || state.computer_use.has_active_work() {
                state.computer_use.emergency_stop(&app, false);
            }
        }
    }
    let _ = app.emit("peekchan://config-updated", &updated);
    Ok(updated)
}

#[tauri::command]
pub fn toggle_mute(app: AppHandle, state: State<'_, AppState>) -> Result<AppConfig, String> {
    let updated = {
        let mut cfg = lock_unpoisoned(&state.config);
        cfg.voice.muted = !cfg.voice.muted;
        cfg.save(&state.app_data_dir).map_err(|e| e.to_string())?;
        cfg.clone()
    };
    if updated.voice.muted {
        state.tts.stop_and_clear(Some(&app));
    }
    let _ = app.emit("peekchan://config-updated", &updated);
    Ok(updated)
}

#[tauri::command]
pub fn get_default_system_prompt() -> String {
    DEFAULT_SYSTEM_PROMPT.to_string()
}

// ── Window Lifecycle & Overlay Commands ──────────────────────────────────────

#[tauri::command]
pub fn start_peekchan(app: AppHandle, state: State<'_, AppState>) -> Result<OverlayEdgeInfo, String> {
    let cfg = lock_unpoisoned(&state.config).clone();
    let edge = windows::start_peekchan_overlay(&app, &cfg)?;
    state
        .overlay_hit_test
        .sync_watcher(&app, cfg.overlay.click_through_empty);
    state.stt.sync_hands_free_mode(&app, true);
    Ok(edge)
}

#[tauri::command]
pub fn exit_overlay(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    state.overlay_hit_test.sync_watcher(&app, false);
    state.stt.stop_hands_free_vad(&app);
    windows::exit_overlay_to_dashboard(&app)
}

#[tauri::command]
pub fn show_dashboard_window(app: AppHandle) -> Result<(), String> {
    windows::show_dashboard(&app)
}

#[tauri::command]
pub fn get_overlay_visibility(app: AppHandle) -> bool {
    windows::is_overlay_visible(&app)
}

#[tauri::command]
pub fn save_overlay_position(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<OverlayEdgeInfo, String> {
    let overlay = app
        .get_webview_window(OVERLAY_LABEL)
        .ok_or_else(|| "Overlay window not found".to_string())?;
    let pos = overlay
        .outer_position()
        .map_err(|e| format!("Failed to read overlay position: {}", e))?;

    let updated = {
        let mut cfg = lock_unpoisoned(&state.config);
        cfg.overlay.position_x = Some(pos.x);
        cfg.overlay.position_y = Some(pos.y);
        cfg.save(&state.app_data_dir).map_err(|e| e.to_string())?;
        cfg.clone()
    };

    let edge = windows::compute_overlay_edge_info(&overlay);
    let _ = app.emit("peekchan://overlay-edge", &edge);
    let _ = app.emit("peekchan://config-updated", &updated);
    Ok(edge)
}

#[tauri::command]
pub fn reset_overlay_position(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<OverlayEdgeInfo, String> {
    let updated = {
        let mut cfg = lock_unpoisoned(&state.config);
        cfg.overlay.position_x = None;
        cfg.overlay.position_y = None;
        cfg.save(&state.app_data_dir).map_err(|e| e.to_string())?;
        cfg.clone()
    };

    let _ = app.emit("peekchan://config-updated", &updated);

    let overlay = app
        .get_webview_window(OVERLAY_LABEL)
        .ok_or_else(|| "Overlay window not found".to_string())?;
    windows::position_overlay(&overlay, &updated)
}

#[tauri::command]
pub fn get_overlay_edge_info(app: AppHandle) -> Result<OverlayEdgeInfo, String> {
    let overlay = app
        .get_webview_window(OVERLAY_LABEL)
        .ok_or_else(|| "Overlay window not found".to_string())?;
    Ok(windows::compute_overlay_edge_info(&overlay))
}

#[tauri::command]
pub fn set_overlay_interactive_rects(state: State<'_, AppState>, rects: Vec<InteractiveRect>) {
    state.overlay_hit_test.set_interactive_rects(rects);
}

#[tauri::command]
pub fn set_overlay_pointer_active(app: AppHandle, state: State<'_, AppState>, active: bool) {
    state.overlay_hit_test.set_pointer_active(active, &app);
}

#[tauri::command]
pub fn get_autostart_enabled(app: AppHandle) -> Result<bool, String> {
    use tauri_plugin_autostart::ManagerExt;
    app.autolaunch()
        .is_enabled()
        .map_err(|e| format!("Failed to read autostart status: {}", e))
}

#[tauri::command]
pub fn set_autostart_enabled(app: AppHandle, enabled: bool) -> Result<bool, String> {
    use tauri_plugin_autostart::ManagerExt;
    let manager = app.autolaunch();
    if enabled {
        manager
            .enable()
            .map_err(|e| format!("Failed to enable launch at login: {}", e))?;
    } else {
        manager
            .disable()
            .map_err(|e| format!("Failed to disable launch at login: {}", e))?;
    }
    manager
        .is_enabled()
        .map_err(|e| format!("Failed to verify autostart status: {}", e))
}

#[tauri::command]
pub fn quit_app(app: AppHandle, state: State<'_, AppState>) {
    state.chat.abort_active();
    state.computer_use.emergency_stop(&app, false);
    state.tts.stop_and_clear(None);
    state.stt.stop_all_capture(None);
    state.updater.cancel_download();
    app.exit(0);
}

#[tauri::command]
pub fn emit_preview_mood(app: AppHandle, mood_id: String) -> Result<(), String> {
    app.emit("peekchan://mood", &mood_id)
        .map_err(|e| e.to_string())
}

// ── Character Pack CRUD & .peekpack Commands ─────────────────────────────────

#[tauri::command]
pub async fn list_character_packs(app: AppHandle) -> Result<Vec<CharacterPack>, String> {
    tokio::task::spawn_blocking(move || {
        let state = app.state::<AppState>();
        state.characters.list_packs().map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("List character packs worker failed: {}", e))?
}

#[tauri::command]
pub async fn get_active_character_pack(app: AppHandle) -> Result<CharacterPack, String> {
    tokio::task::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let active_id = lock_unpoisoned(&state.config).active_character_id.clone();
        match state.characters.get_pack(&active_id) {
            Ok(pack) => Ok(pack),
            Err(_) => {
                let packs = state.characters.list_packs().map_err(|e| e.to_string())?;
                packs
                    .into_iter()
                    .next()
                    .ok_or_else(|| "No character packs available".to_string())
            }
        }
    })
    .await
    .map_err(|e| format!("Load active character pack worker failed: {}", e))?
}

#[tauri::command]
pub fn set_active_character_pack(
    app: AppHandle,
    state: State<'_, AppState>,
    pack_id: String,
) -> Result<CharacterPack, String> {
    let pack = state
        .characters
        .get_pack(&pack_id)
        .map_err(|e| e.to_string())?;

    let updated = {
        let mut cfg = lock_unpoisoned(&state.config);
        cfg.active_character_id = pack.id.clone();
        cfg.save(&state.app_data_dir).map_err(|e| e.to_string())?;
        cfg.clone()
    };

    let _ = app.emit("peekchan://config-updated", &updated);
    let _ = app.emit("peekchan://character-updated", &pack);
    let _ = app.emit("peekchan://mood", &pack.default_mood);
    Ok(pack)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn create_character_pack(
    app: AppHandle,
    name: String,
    author: Option<String>,
    initial_mood_id: String,
    filename: String,
    image_base64: String,
    description: Option<String>,
) -> Result<CharacterPack, String> {
    let app_clone = app.clone();
    let pack = tokio::task::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        let bytes =
            CharacterManager::decode_base64_payload(&image_base64).map_err(|e| e.to_string())?;
        state
            .characters
            .create_pack(
                &name,
                author.as_deref(),
                &initial_mood_id,
                &filename,
                &bytes,
                description.as_deref(),
            )
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("Create character pack worker failed: {}", e))??;

    let _ = app.emit("peekchan://character-list-changed", ());
    Ok(pack)
}

#[tauri::command]
pub fn update_character_pack_meta(
    app: AppHandle,
    state: State<'_, AppState>,
    pack_id: String,
    name: Option<String>,
    author: Option<String>,
    default_mood: Option<String>,
) -> Result<CharacterPack, String> {
    let pack = state
        .characters
        .update_pack_meta(&pack_id, name, author, default_mood)
        .map_err(|e| e.to_string())?;

    notify_if_active_character(&app, &state, &pack);
    Ok(pack)
}

#[tauri::command]
pub fn delete_character_pack(
    app: AppHandle,
    state: State<'_, AppState>,
    pack_id: String,
) -> Result<(), String> {
    state
        .characters
        .delete_pack(&pack_id)
        .map_err(|e| e.to_string())?;

    // If the deleted pack was active, fall back to default
    let reset_active = {
        let mut cfg = lock_unpoisoned(&state.config);
        if cfg.active_character_id == pack_id {
            cfg.active_character_id = crate::characters::DEFAULT_CHARACTER_ID.to_string();
            let _ = cfg.save(&state.app_data_dir);
            Some(cfg.clone())
        } else {
            None
        }
    };

    if let Some(cfg) = reset_active {
        let _ = app.emit("peekchan://config-updated", &cfg);
        if let Ok(pack) = state.characters.get_pack(&cfg.active_character_id) {
            let _ = app.emit("peekchan://character-updated", &pack);
        }
    }
    let _ = app.emit("peekchan://character-list-changed", ());
    Ok(())
}

#[tauri::command]
pub async fn add_mood_image_base64(
    app: AppHandle,
    pack_id: String,
    mood_id: String,
    filename: String,
    image_base64: String,
    description: String,
) -> Result<CharacterPack, String> {
    let app_clone = app.clone();
    let pack = tokio::task::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        let bytes =
            CharacterManager::decode_base64_payload(&image_base64).map_err(|e| e.to_string())?;
        state
            .characters
            .add_mood_from_bytes(&pack_id, &mood_id, &filename, &bytes, &description)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("Add mood image worker failed: {}", e))??;

    let state = app.state::<AppState>();
    notify_if_active_character(&app, &state, &pack);
    Ok(pack)
}

#[tauri::command]
pub async fn add_mood_image_from_path(
    app: AppHandle,
    pack_id: String,
    mood_id: String,
    source_path: String,
    description: String,
) -> Result<CharacterPack, String> {
    let app_clone = app.clone();
    let pack = tokio::task::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        state
            .characters
            .add_mood_from_path(&pack_id, &mood_id, &PathBuf::from(source_path), &description)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("Add mood path worker failed: {}", e))??;

    let state = app.state::<AppState>();
    notify_if_active_character(&app, &state, &pack);
    Ok(pack)
}

#[tauri::command]
pub fn update_mood_meta(
    app: AppHandle,
    state: State<'_, AppState>,
    pack_id: String,
    mood_id: String,
    new_id: Option<String>,
    description: Option<String>,
) -> Result<CharacterPack, String> {
    let pack = state
        .characters
        .update_mood(&pack_id, &mood_id, new_id, description)
        .map_err(|e| e.to_string())?;

    notify_if_active_character(&app, &state, &pack);
    Ok(pack)
}

#[tauri::command]
pub async fn set_mood_talking_image(
    app: AppHandle,
    pack_id: String,
    mood_id: String,
    filename: Option<String>,
    image_base64: Option<String>,
) -> Result<CharacterPack, String> {
    let app_clone = app.clone();
    let pack = tokio::task::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        let bytes = match image_base64 {
            Some(ref b64) => Some(
                CharacterManager::decode_base64_payload(b64).map_err(|e| e.to_string())?,
            ),
            None => None,
        };
        state
            .characters
            .set_mood_talking_file(&pack_id, &mood_id, filename.as_deref(), bytes.as_deref())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("Set mood talking image worker failed: {}", e))??;

    let state = app.state::<AppState>();
    notify_if_active_character(&app, &state, &pack);
    Ok(pack)
}

#[tauri::command]
pub fn remove_mood(
    app: AppHandle,
    state: State<'_, AppState>,
    pack_id: String,
    mood_id: String,
) -> Result<CharacterPack, String> {
    let pack = state
        .characters
        .remove_mood(&pack_id, &mood_id)
        .map_err(|e| e.to_string())?;

    notify_if_active_character(&app, &state, &pack);
    Ok(pack)
}

#[tauri::command]
pub async fn export_peekpack(
    app: AppHandle,
    pack_id: String,
    dest_path: String,
) -> Result<(), String> {
    let dest = PathBuf::from(dest_path);
    tokio::task::spawn_blocking(move || {
        let state = app.state::<AppState>();
        state
            .characters
            .export_peekpack(&pack_id, &dest)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("Export worker failed: {}", e))?
}

#[tauri::command]
pub async fn import_peekpack(
    app: AppHandle,
    zip_path: String,
) -> Result<CharacterPack, String> {
    let app_clone = app.clone();
    let zip = PathBuf::from(zip_path);
    let pack = tokio::task::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        state
            .characters
            .import_peekpack(&zip)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("Import worker failed: {}", e))??;

    let _ = app.emit("peekchan://character-list-changed", ());
    Ok(pack)
}

fn notify_if_active_character(app: &AppHandle, state: &State<'_, AppState>, pack: &CharacterPack) {
    let active_id = lock_unpoisoned(&state.config).active_character_id.clone();
    if active_id == pack.id {
        let _ = app.emit("peekchan://character-updated", pack);
    }
    let _ = app.emit("peekchan://character-list-changed", ());
}

// ── Brain (LLM), Keychain Secrets & Streaming Chat Commands ──────────────────

#[tauri::command]
pub fn set_provider_api_key(
    app: AppHandle,
    state: State<'_, AppState>,
    provider: LlmProviderKind,
    api_key: String,
) -> Result<ApiKeyStatus, String> {
    let status = state.secrets.set_api_key(provider, &api_key)?;
    let _ = app.emit("peekchan://api-key-updated", &status);
    Ok(status)
}

#[tauri::command]
pub fn get_provider_api_key_status(
    state: State<'_, AppState>,
    provider: LlmProviderKind,
) -> ApiKeyStatus {
    state.secrets.get_status(provider)
}

#[tauri::command]
pub fn delete_provider_api_key(
    app: AppHandle,
    state: State<'_, AppState>,
    provider: LlmProviderKind,
) -> Result<ApiKeyStatus, String> {
    let status = state.secrets.delete_api_key(provider)?;
    let _ = app.emit("peekchan://api-key-updated", &status);
    Ok(status)
}

#[tauri::command]
pub async fn list_llm_models(
    state: State<'_, AppState>,
    provider_override: Option<LlmProviderKind>,
    base_url_override: Option<String>,
) -> Result<Vec<ModelInfo>, String> {
    let mut brain = lock_unpoisoned(&state.config).brain.clone();
    if let Some(p) = provider_override {
        brain.provider = p;
    }
    if let Some(url) = base_url_override {
        if !url.trim().is_empty() {
            brain.base_url = url;
        }
    }
    let api_key = state.secrets.get_api_key(brain.provider).map(|(k, _)| k);
    let provider = create_provider(&brain, api_key);
    provider.list_models().await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn test_llm_connection(
    state: State<'_, AppState>,
    provider_override: Option<LlmProviderKind>,
    base_url_override: Option<String>,
    model_override: Option<String>,
) -> Result<ConnectionTestResult, String> {
    let mut brain = lock_unpoisoned(&state.config).brain.clone();
    if let Some(p) = provider_override {
        brain.provider = p;
    }
    if let Some(url) = base_url_override {
        if !url.trim().is_empty() {
            brain.base_url = url;
        }
    }
    if let Some(m) = model_override {
        if !m.trim().is_empty() {
            brain.model = m;
        }
    }
    let api_key = state.secrets.get_api_key(brain.provider).map(|(k, _)| k);
    let provider = create_provider(&brain, api_key);
    provider.test_connection().await.map_err(|e| e.to_string())
}

#[tauri::command]
pub fn send_chat_message(
    app: AppHandle,
    state: State<'_, AppState>,
    user_text: String,
) -> Result<String, String> {
    let cfg = lock_unpoisoned(&state.config).clone();
    let active_pack = state
        .characters
        .get_pack(&cfg.active_character_id)
        .ok()
        .or_else(|| {
            state
                .characters
                .list_packs()
                .ok()
                .and_then(|packs| packs.into_iter().next())
        });

    state.chat.send_user_message(
        app,
        cfg,
        active_pack,
        &state.secrets,
        std::sync::Arc::clone(&state.tts),
        std::sync::Arc::clone(&state.computer_use),
        user_text,
    )
}

#[tauri::command]
pub fn abort_chat(app: AppHandle, state: State<'_, AppState>) {
    state.chat.abort_active();
    state.computer_use.emergency_stop(&app, false);
    state.tts.stop_and_clear(Some(&app));
    if state.stt.is_recording_ptt() {
        state.stt.stop_all_capture(Some(&app));
    }
    let _ = app.emit("peekchan://status", Option::<String>::None);
}

#[tauri::command]
pub fn get_chat_history(
    state: State<'_, AppState>,
    session_id: Option<String>,
) -> Vec<ChatHistoryEntry> {
    state.chat.list_history(session_id.as_deref())
}

#[tauri::command]
pub fn clear_chat_history(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: Option<String>,
) -> Result<(), String> {
    state.chat.clear_history(session_id.as_deref())?;
    let _ = app.emit("peekchan://history-updated", ());
    Ok(())
}

#[tauri::command]
pub async fn export_chat_history(
    app: AppHandle,
    dest_path: String,
    session_id: Option<String>,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let state = app.state::<AppState>();
        state
            .chat
            .export_history(session_id.as_deref(), &PathBuf::from(dest_path))
    })
    .await
    .map_err(|e| format!("Export chat history worker failed: {}", e))?
}

#[tauri::command]
pub fn list_chat_sessions(state: State<'_, AppState>) -> Vec<ChatSessionSummary> {
    state.chat.list_sessions()
}

#[tauri::command]
pub fn get_active_session_id(state: State<'_, AppState>) -> String {
    state.chat.active_session_id()
}

#[tauri::command]
pub fn create_chat_session(
    app: AppHandle,
    state: State<'_, AppState>,
    title: Option<String>,
) -> Result<ChatSessionSummary, String> {
    if state.chat.abort_active() || state.computer_use.has_active_work() {
        state.computer_use.emergency_stop(&app, false);
    }
    state.tts.stop_and_clear(Some(&app));
    let session = state.chat.create_session(title.as_deref())?;
    let _ = app.emit("peekchan://history-updated", ());
    Ok(session)
}

#[tauri::command]
pub fn switch_chat_session(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
) -> Result<ChatSessionSummary, String> {
    if state.chat.abort_active() || state.computer_use.has_active_work() {
        state.computer_use.emergency_stop(&app, false);
    }
    state.tts.stop_and_clear(Some(&app));
    let session = state.chat.switch_session(&session_id)?;
    let _ = app.emit("peekchan://history-updated", ());
    Ok(session)
}

#[tauri::command]
pub fn rename_chat_session(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    title: String,
) -> Result<ChatSessionSummary, String> {
    let session = state.chat.rename_session(&session_id, &title)?;
    let _ = app.emit("peekchan://history-updated", ());
    Ok(session)
}

#[tauri::command]
pub fn delete_chat_session(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
) -> Result<String, String> {
    let next_active = state.chat.delete_session(&session_id)?;
    let _ = app.emit("peekchan://history-updated", ());
    Ok(next_active)
}

#[tauri::command]
pub fn search_chat_messages(
    state: State<'_, AppState>,
    query: String,
    limit: Option<usize>,
) -> Vec<ChatSearchHit> {
    state.chat.search_messages(&query, limit.unwrap_or(50))
}

// ── Persistent Long-Term Memory Commands ─────────────────────────────────────

#[tauri::command]
pub fn list_memories(state: State<'_, AppState>) -> Vec<MemoryEntry> {
    state.chat.list_memories()
}

#[tauri::command]
pub fn add_memory(
    app: AppHandle,
    state: State<'_, AppState>,
    category: String,
    content: String,
    pinned: Option<bool>,
) -> Result<MemoryEntry, String> {
    let entry = state
        .chat
        .add_memory(&category, &content, pinned.unwrap_or(false), "manual")?;
    let _ = app.emit("peekchan://memory-updated", ());
    Ok(entry)
}

#[tauri::command]
pub fn update_memory(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    category: Option<String>,
    content: Option<String>,
    pinned: Option<bool>,
) -> Result<MemoryEntry, String> {
    let entry =
        state
            .chat
            .update_memory(&id, category.as_deref(), content.as_deref(), pinned)?;
    let _ = app.emit("peekchan://memory-updated", ());
    Ok(entry)
}

#[tauri::command]
pub fn delete_memory(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<bool, String> {
    let deleted = state.chat.delete_memory(&id)?;
    if deleted {
        let _ = app.emit("peekchan://memory-updated", ());
    }
    Ok(deleted)
}

#[tauri::command]
pub fn clear_memories(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    state.chat.clear_memories()?;
    let _ = app.emit("peekchan://memory-updated", ());
    Ok(())
}

#[tauri::command]
pub async fn export_memories(app: AppHandle, dest_path: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let state = app.state::<AppState>();
        state.chat.export_memories(&PathBuf::from(dest_path))
    })
    .await
    .map_err(|e| format!("Export memories worker failed: {}", e))?
}

// ── Voice (TTS), Model Manager, VOICEVOX & Voice Cloning Commands ────────────

#[tauri::command]
pub async fn get_tts_status(app: AppHandle) -> Result<TtsStatusInfo, String> {
    tokio::task::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let voice_cfg = lock_unpoisoned(&state.config).voice.clone();
        state.tts.get_status(&voice_cfg)
    })
    .await
    .map_err(|e| format!("Get TTS status worker failed: {}", e))
}

#[tauri::command]
pub async fn list_tts_models(app: AppHandle) -> Result<Vec<TtsModelCatalogEntry>, String> {
    tokio::task::spawn_blocking(move || {
        let state = app.state::<AppState>();
        state.tts.list_models()
    })
    .await
    .map_err(|e| format!("List TTS models worker failed: {}", e))
}

#[tauri::command]
pub fn download_tts_model(
    app: AppHandle,
    state: State<'_, AppState>,
    model_id: String,
) -> Result<(), String> {
    state.tts.models.start_download(app, model_id)
}

#[tauri::command]
pub fn cancel_tts_model_download(state: State<'_, AppState>, model_id: String) -> bool {
    state.tts.models.cancel_download(&model_id)
}

#[tauri::command]
pub async fn delete_tts_model(
    app: AppHandle,
    model_id: String,
) -> Result<(), String> {
    let app_clone = app.clone();
    tokio::task::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        state.tts.invalidate_model_cache(&model_id);
        state.tts.models.delete_model(&model_id)
    })
    .await
    .map_err(|e| format!("Delete TTS model worker failed: {}", e))??;
    let _ = app.emit("peekchan://tts-models-updated", ());
    Ok(())
}

#[tauri::command]
pub async fn import_custom_tts_model(
    app: AppHandle,
    folder_path: String,
    display_name: Option<String>,
) -> Result<TtsModelCatalogEntry, String> {
    let app_clone = app.clone();
    let folder = PathBuf::from(folder_path);
    let entry = tokio::task::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        state
            .tts
            .models
            .import_custom_model_folder(&folder, display_name.as_deref())
    })
    .await
    .map_err(|e| format!("Import TTS model worker failed: {}", e))??;
    let _ = app.emit("peekchan://tts-models-updated", ());
    Ok(entry)
}

#[tauri::command]
pub async fn import_custom_clone_wav(
    app: AppHandle,
    wav_path: String,
) -> Result<AppConfig, String> {
    let app_clone = app.clone();
    let wav = PathBuf::from(wav_path);
    let updated = tokio::task::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        let saved_path = state.tts.models.import_clone_wav(&wav)?;
        let mut cfg = lock_unpoisoned(&state.config);
        cfg.voice.custom_clone_wav_path = Some(saved_path);
        cfg.save(&state.app_data_dir).map_err(|e| e.to_string())?;
        Ok::<AppConfig, String>(cfg.clone())
    })
    .await
    .map_err(|e| format!("Import clone WAV worker failed: {}", e))??;
    let _ = app.emit("peekchan://config-updated", &updated);
    Ok(updated)
}

#[tauri::command]
pub fn clear_custom_clone_wav(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AppConfig, String> {
    let updated = {
        let mut cfg = lock_unpoisoned(&state.config);
        cfg.voice.custom_clone_wav_path = None;
        cfg.save(&state.app_data_dir).map_err(|e| e.to_string())?;
        cfg.clone()
    };
    let _ = app.emit("peekchan://config-updated", &updated);
    Ok(updated)
}

#[tauri::command]
pub fn list_kokoro_voices() -> Vec<KokoroVoiceInfo> {
    sherpa_kokoro_voices()
}

#[tauri::command]
pub async fn list_voicevox_speakers(
    state: State<'_, AppState>,
    voicevox_url_override: Option<String>,
) -> Result<Vec<VoicevoxSpeakerInfo>, String> {
    let url = voicevox_url_override
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| lock_unpoisoned(&state.config).voice.voicevox_url.clone());
    fetch_voicevox_speakers(&url)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_http_tts_api_key(
    state: State<'_, AppState>,
    api_key: String,
) -> Result<NamedSecretStatus, String> {
    state.secrets.set_http_tts_api_key(&api_key)
}

#[tauri::command]
pub fn get_http_tts_api_key_status(state: State<'_, AppState>) -> NamedSecretStatus {
    state.secrets.get_http_tts_api_key_status()
}

#[tauri::command]
pub fn delete_http_tts_api_key(state: State<'_, AppState>) -> Result<NamedSecretStatus, String> {
    state.secrets.delete_http_tts_api_key()
}

#[tauri::command]
pub async fn test_tts_voice(
    app: AppHandle,
    state: State<'_, AppState>,
    sample_text: String,
) -> Result<TtsTestResult, String> {
    let voice_cfg = lock_unpoisoned(&state.config).voice.clone();
    let http_api_key = state.secrets.get_http_tts_api_key().map(|(k, _)| k);
    state
        .tts
        .test_voice(app, voice_cfg, http_api_key, sample_text)
        .await
}

#[tauri::command]
pub fn stop_tts_playback(app: AppHandle, state: State<'_, AppState>) {
    state.tts.stop_and_clear(Some(&app));
}

// ── Voice Input (STT), Silero VAD, Microphone & Global Shortcut Commands ─────

#[tauri::command]
pub async fn get_stt_status(app: AppHandle) -> Result<SttStatusInfo, String> {
    tokio::task::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let voice_cfg = lock_unpoisoned(&state.config).voice.clone();
        state.stt.get_status(&voice_cfg)
    })
    .await
    .map_err(|e| format!("Get STT status worker failed: {}", e))
}

#[tauri::command]
pub async fn list_stt_models(app: AppHandle) -> Result<Vec<SttModelCatalogEntry>, String> {
    tokio::task::spawn_blocking(move || {
        let state = app.state::<AppState>();
        state.stt.list_models()
    })
    .await
    .map_err(|e| format!("List STT models worker failed: {}", e))
}

#[tauri::command]
pub fn download_stt_model(
    app: AppHandle,
    state: State<'_, AppState>,
    model_id: String,
) -> Result<(), String> {
    state.stt.models.start_download(app, model_id)
}

#[tauri::command]
pub fn cancel_stt_model_download(state: State<'_, AppState>, model_id: String) -> bool {
    state.stt.models.cancel_download(&model_id)
}

#[tauri::command]
pub async fn delete_stt_model(
    app: AppHandle,
    model_id: String,
) -> Result<(), String> {
    let app_clone = app.clone();
    tokio::task::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        state.stt.invalidate_model_cache(&model_id);
        if model_id == crate::stt::model_manager::SILERO_VAD_MODEL_ID {
            state.stt.stop_hands_free_vad(&app_clone);
        }
        state.stt.models.delete_model(&model_id)
    })
    .await
    .map_err(|e| format!("Delete STT model worker failed: {}", e))??;
    let _ = app.emit("peekchan://stt-models-updated", ());
    Ok(())
}

#[tauri::command]
pub async fn import_custom_stt_model(
    app: AppHandle,
    folder_path: String,
    display_name: Option<String>,
) -> Result<SttModelCatalogEntry, String> {
    let app_clone = app.clone();
    let folder = PathBuf::from(folder_path);
    let entry = tokio::task::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        state
            .stt
            .models
            .import_custom_model_folder(&folder, display_name.as_deref())
    })
    .await
    .map_err(|e| format!("Import STT model worker failed: {}", e))??;
    let _ = app.emit("peekchan://stt-models-updated", ());
    Ok(entry)
}

#[tauri::command]
pub async fn list_mic_devices(app: AppHandle) -> Vec<MicDeviceInfo> {
    tokio::task::spawn_blocking(move || {
        let state = app.state::<AppState>();
        state.stt.list_mic_devices()
    })
    .await
    .unwrap_or_default()
}

#[tauri::command]
pub fn start_voice_input(
    app: AppHandle,
    state: State<'_, AppState>,
    auto_send: Option<bool>,
) -> Result<(), String> {
    state.stt.start_ptt(&app, auto_send.unwrap_or(true))
}

#[tauri::command]
pub fn stop_voice_input(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    state.stt.stop_ptt(&app)
}

#[tauri::command]
pub fn cancel_voice_input(app: AppHandle, state: State<'_, AppState>) {
    state.stt.stop_all_capture(Some(&app));
}

#[tauri::command]
pub fn toggle_hands_free_vad(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<bool, String> {
    if enabled {
        state.stt.start_hands_free_vad(&app)?;
        Ok(true)
    } else {
        state.stt.stop_hands_free_vad(&app);
        Ok(false)
    }
}

#[tauri::command]
pub fn start_mic_test(
    app: AppHandle,
    state: State<'_, AppState>,
    device_name: Option<String>,
) -> Result<(), String> {
    state.stt.start_mic_test(&app, device_name)
}

#[tauri::command]
pub fn stop_mic_test(app: AppHandle, state: State<'_, AppState>) {
    state.stt.stop_mic_test(&app);
}

#[tauri::command]
pub fn set_http_stt_api_key(
    state: State<'_, AppState>,
    api_key: String,
) -> Result<NamedSecretStatus, String> {
    state.secrets.set_http_stt_api_key(&api_key)
}

#[tauri::command]
pub fn get_http_stt_api_key_status(state: State<'_, AppState>) -> NamedSecretStatus {
    state.secrets.get_http_stt_api_key_status()
}

#[tauri::command]
pub fn delete_http_stt_api_key(state: State<'_, AppState>) -> Result<NamedSecretStatus, String> {
    state.secrets.delete_http_stt_api_key()
}

#[tauri::command]
pub fn get_shortcut_status(state: State<'_, AppState>) -> ShortcutRegistrationStatus {
    state.stt.get_shortcut_status()
}

#[tauri::command]
pub async fn reregister_global_shortcuts(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ShortcutRegistrationStatus, String> {
    let app_clone = app.clone();
    let _ = state;
    tokio::task::spawn_blocking(move || {
        let st = app_clone.state::<AppState>();
        st.stt.apply_global_shortcuts_blocking(&app_clone)
    })
    .await
    .map_err(|e| format!("Failed to re-register shortcuts: {}", e))
}

// ── Computer-Use Safety, Confirmations, Audit Log & OS Permissions ───────────

#[tauri::command]
pub fn respond_action_confirmation(
    app: AppHandle,
    state: State<'_, AppState>,
    confirmation_id: String,
    decision: ConfirmationDecision,
) -> bool {
    state
        .computer_use
        .resolve_confirmation(&app, &confirmation_id, decision)
}

#[tauri::command]
pub fn get_action_audit_log(state: State<'_, AppState>) -> Vec<ActionAuditEntry> {
    state.computer_use.list_audit_log()
}

#[tauri::command]
pub fn clear_action_audit_log(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    state.computer_use.clear_audit_log(&app)
}

#[tauri::command]
pub async fn export_action_audit_log(app: AppHandle, dest_path: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let state = app.state::<AppState>();
        state.computer_use.export_audit_log(&PathBuf::from(dest_path))
    })
    .await
    .map_err(|e| format!("Export audit log worker failed: {}", e))?
}

#[tauri::command]
pub async fn get_os_permissions() -> OsPermissionStatus {
    tokio::task::spawn_blocking(check_os_permissions)
        .await
        .unwrap_or_else(|_| check_os_permissions())
}

#[tauri::command]
pub fn open_os_permission_settings(app: AppHandle, kind: String) -> Result<String, String> {
    open_os_perm_settings(&app, &kind)
}

#[tauri::command]
pub async fn test_desktop_observation(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<DesktopObservationTestResult, String> {
    state.computer_use.run_observation_test(app).await
}

#[tauri::command]
pub fn trigger_emergency_stop(app: AppHandle, state: State<'_, AppState>) {
    state.chat.abort_active();
    state.computer_use.emergency_stop(&app, true);
    state.tts.stop_and_clear(Some(&app));
    state.stt.stop_all_capture(Some(&app));
    let _ = app.emit("peekchan://emergency-stop", "Stopped! Hands off the keyboard!");
}

// ── App Updates ──────────────────────────────────────────────────────────────

#[tauri::command]
pub fn get_app_version() -> String {
    UpdaterManager::current_version()
}

#[tauri::command]
pub async fn check_for_updates(
    state: State<'_, AppState>,
) -> Result<UpdateCheckResult, String> {
    state.updater.check_for_updates().await
}

#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<UpdateInstallOutcome, String> {
    let outcome = state.updater.install_update(app.clone()).await?;
    if outcome.will_exit {
        state.chat.abort_active();
        state.computer_use.emergency_stop(&app, false);
        state.tts.stop_and_clear(None);
        state.stt.stop_all_capture(None);
        let app_handle = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(350)).await;
            app_handle.exit(0);
        });
    }
    Ok(outcome)
}

#[tauri::command]
pub fn cancel_update_download(state: State<'_, AppState>) -> bool {
    state.updater.cancel_download()
}

#[tauri::command]
pub fn open_update_release_url(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state.updater.open_release_page(&app)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_when_safety_config_is_tightened() {
        let base = SafetyConfig {
            allow_screen_peek_in_chat_mode: true,
            confirmation_tier: SafetyConfirmationTier::Autonomous,
            allow_shell_command: true,
            allowed_shell_prefixes: vec!["git status".into()],
            blocked_shell_patterns: vec!["rm -rf".into()],
            max_agent_steps: 15,
            kill_switch_shortcut: "Ctrl+Shift+Escape".into(),
        };

        // Identical config is not tightened
        assert!(!is_safety_tightened(&base, &base));

        // Stricter confirmation tier
        let mut stricter_tier = base.clone();
        stricter_tier.confirmation_tier = SafetyConfirmationTier::AskOnDestructive;
        assert!(is_safety_tightened(&base, &stricter_tier));

        let mut strictest_tier = stricter_tier.clone();
        strictest_tier.confirmation_tier = SafetyConfirmationTier::AskBeforeEveryAction;
        assert!(is_safety_tightened(&stricter_tier, &strictest_tier));

        // Relaxing tier is not tightening
        assert!(!is_safety_tightened(&strictest_tier, &stricter_tier));

        // Disabling shell commands or screen peek
        let mut no_shell = base.clone();
        no_shell.allow_shell_command = false;
        assert!(is_safety_tightened(&base, &no_shell));

        let mut no_peek = base.clone();
        no_peek.allow_screen_peek_in_chat_mode = false;
        assert!(is_safety_tightened(&base, &no_peek));

        // Lowering max_agent_steps
        let mut lower_steps = base.clone();
        lower_steps.max_agent_steps = 5;
        assert!(is_safety_tightened(&base, &lower_steps));

        // Updating blocked patterns or allowed prefixes
        let mut more_blocked = base.clone();
        more_blocked.blocked_shell_patterns.push("curl".into());
        assert!(is_safety_tightened(&base, &more_blocked));

        let mut fewer_prefixes = base.clone();
        fewer_prefixes.allowed_shell_prefixes.clear();
        assert!(is_safety_tightened(&base, &fewer_prefixes));
    }
}
