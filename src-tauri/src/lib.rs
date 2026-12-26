pub mod characters;
pub mod chat;
pub mod commands;
pub mod computer_use;
pub mod config;
pub mod llm;
pub mod stt;
pub mod tts;
pub mod updater;
pub mod windows;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, WindowEvent};
use tauri_plugin_autostart::MacosLauncher;

use crate::characters::CharacterManager;
use crate::chat::ChatOrchestrator;
use crate::computer_use::ComputerUseManager;
use crate::config::AppConfig;
use crate::llm::secrets::SecretStore;
use crate::stt::SttManager;
use crate::tts::TtsManager;
use crate::updater::UpdaterManager;
use crate::windows::{OverlayClickThroughController, DASHBOARD_LABEL, OVERLAY_LABEL};

pub(crate) fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| {
        tracing::warn!("Recovered from poisoned mutex");
        poisoned.into_inner()
    })
}

/// Process-wide pooled HTTP client so LLM, TTS, and STT requests reuse TLS sessions
/// and HTTP keep-alive connections instead of rebuilding a fresh `reqwest::Client` per call.
pub(crate) fn shared_http_client() -> reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(15))
                .pool_idle_timeout(Duration::from_secs(90))
                .pool_max_idle_per_host(6)
                .tcp_nodelay(true)
                .build()
                .unwrap_or_else(|_| reqwest::Client::new())
        })
        .clone()
}

pub struct AppState {
    pub app_data_dir: PathBuf,
    pub config: Mutex<AppConfig>,
    pub characters: CharacterManager,
    pub secrets: SecretStore,
    pub chat: ChatOrchestrator,
    pub tts: Arc<TtsManager>,
    pub stt: Arc<SttManager>,
    pub computer_use: Arc<ComputerUseManager>,
    pub updater: Arc<UpdaterManager>,
    pub overlay_hit_test: Arc<OverlayClickThroughController>,
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "peekchan=info".into()),
        )
        .init();

    tauri::Builder::default()
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--autostart"]),
        ))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_store::Builder::new().build())
        .setup(|app| {
            let app_data_dir = app
                .path()
                .app_data_dir()
                .expect("Failed to resolve OS app_data_dir");
            std::fs::create_dir_all(&app_data_dir)?;

            let resource_default_dir = app
                .path()
                .resource_dir()
                .ok()
                .map(|r| r.join("resources").join("characters").join("default"));

            let characters = CharacterManager::new(&app_data_dir);
            if let Err(err) = characters.ensure_default_seeded(resource_default_dir.as_deref()) {
                tracing::error!("Failed to seed default character pack: {}", err);
            }

            let config = AppConfig::load_or_default(&app_data_dir);
            let secrets = SecretStore::new(&app_data_dir);
            let chat = ChatOrchestrator::new(&app_data_dir);
            let tts = Arc::new(TtsManager::new(&app_data_dir));
            let stt = Arc::new(SttManager::new(&app_data_dir, Arc::clone(&tts)));
            let computer_use = Arc::new(ComputerUseManager::new(&app_data_dir));
            let updater = Arc::new(UpdaterManager::new(&app_data_dir));
            let overlay_hit_test = Arc::new(OverlayClickThroughController::new());

            app.manage(AppState {
                app_data_dir,
                config: Mutex::new(config.clone()),
                characters,
                secrets,
                chat,
                tts,
                stt: Arc::clone(&stt),
                computer_use,
                updater,
                overlay_hit_test: Arc::clone(&overlay_hit_test),
            });

            // Register global Push-to-Talk, Quick-Chat & Emergency Kill-Switch shortcuts asynchronously
            stt.sync_global_shortcuts_async(app.handle().clone());

            // Prepare overlay window flags on startup
            if let Some(overlay) = app.get_webview_window(OVERLAY_LABEL) {
                windows::apply_overlay_platform_flags(&overlay);
                let _ = windows::sync_overlay_window_size(app.handle(), config.overlay.avatar_size);
            }

            setup_system_tray(app.handle())?;

            // Optionally launch straight into the floating companion overlay on startup
            if config.overlay.start_in_overlay
                && windows::start_peekchan_overlay(app.handle(), &config).is_ok()
            {
                overlay_hit_test.sync_watcher(app.handle(), config.overlay.click_through_empty);
                stt.sync_hands_free_mode(app.handle(), true);
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            // If user clicks X on dashboard while overlay is visible, hide dashboard to tray instead of killing PeekChan
            if window.label() == DASHBOARD_LABEL {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    if windows::is_overlay_visible(window.app_handle()) {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_config,
            commands::update_config,
            commands::set_app_mode,
            commands::toggle_mute,
            commands::get_default_system_prompt,
            commands::start_peekchan,
            commands::exit_overlay,
            commands::show_dashboard_window,
            commands::get_overlay_visibility,
            commands::save_overlay_position,
            commands::reset_overlay_position,
            commands::get_overlay_edge_info,
            commands::set_overlay_interactive_rects,
            commands::set_overlay_pointer_active,
            commands::get_autostart_enabled,
            commands::set_autostart_enabled,
            commands::quit_app,
            commands::emit_preview_mood,
            commands::list_character_packs,
            commands::get_active_character_pack,
            commands::set_active_character_pack,
            commands::create_character_pack,
            commands::update_character_pack_meta,
            commands::delete_character_pack,
            commands::add_mood_image_base64,
            commands::add_mood_image_from_path,
            commands::update_mood_meta,
            commands::set_mood_talking_image,
            commands::remove_mood,
            commands::export_peekpack,
            commands::import_peekpack,
            commands::set_provider_api_key,
            commands::get_provider_api_key_status,
            commands::delete_provider_api_key,
            commands::list_llm_models,
            commands::test_llm_connection,
            commands::send_chat_message,
            commands::abort_chat,
            commands::get_chat_history,
            commands::clear_chat_history,
            commands::export_chat_history,
            commands::list_chat_sessions,
            commands::get_active_session_id,
            commands::create_chat_session,
            commands::switch_chat_session,
            commands::rename_chat_session,
            commands::delete_chat_session,
            commands::search_chat_messages,
            commands::list_memories,
            commands::add_memory,
            commands::update_memory,
            commands::delete_memory,
            commands::clear_memories,
            commands::export_memories,
            commands::get_tts_status,
            commands::list_tts_models,
            commands::download_tts_model,
            commands::cancel_tts_model_download,
            commands::delete_tts_model,
            commands::import_custom_tts_model,
            commands::import_custom_clone_wav,
            commands::clear_custom_clone_wav,
            commands::list_kokoro_voices,
            commands::list_voicevox_speakers,
            commands::set_http_tts_api_key,
            commands::get_http_tts_api_key_status,
            commands::delete_http_tts_api_key,
            commands::test_tts_voice,
            commands::stop_tts_playback,
            commands::get_stt_status,
            commands::list_stt_models,
            commands::download_stt_model,
            commands::cancel_stt_model_download,
            commands::delete_stt_model,
            commands::import_custom_stt_model,
            commands::list_mic_devices,
            commands::start_voice_input,
            commands::stop_voice_input,
            commands::cancel_voice_input,
            commands::toggle_hands_free_vad,
            commands::start_mic_test,
            commands::stop_mic_test,
            commands::set_http_stt_api_key,
            commands::get_http_stt_api_key_status,
            commands::delete_http_stt_api_key,
            commands::get_shortcut_status,
            commands::reregister_global_shortcuts,
            commands::respond_action_confirmation,
            commands::get_action_audit_log,
            commands::clear_action_audit_log,
            commands::export_action_audit_log,
            commands::get_os_permissions,
            commands::open_os_permission_settings,
            commands::test_desktop_observation,
            commands::trigger_emergency_stop,
            commands::get_app_version,
            commands::check_for_updates,
            commands::install_update,
            commands::cancel_update_download,
            commands::open_update_release_url,
        ])
        .run(tauri::generate_context!())
        .expect("error while running PeekChan");
}

fn setup_system_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    let open_config = MenuItem::with_id(app, "open_config", "Open Configuration", true, None::<&str>)?;
    let toggle_overlay =
        MenuItem::with_id(app, "toggle_overlay", "Toggle Avatar Overlay", true, None::<&str>)?;
    let emergency_stop = MenuItem::with_id(
        app,
        "emergency_stop",
        "Emergency Stop Agent",
        true,
        None::<&str>,
    )?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Quit PeekChan", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[&open_config, &toggle_overlay, &emergency_stop, &sep, &quit],
    )?;

    let mut builder = TrayIconBuilder::with_id("peekchan-tray")
        .menu(&menu)
        .tooltip("PeekChan — Anime Desktop Companion")
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open_config" => {
                let _ = windows::show_dashboard(app);
            }
            "toggle_overlay" => {
                let state = app.state::<AppState>();
                if windows::is_overlay_visible(app) {
                    state.overlay_hit_test.sync_watcher(app, false);
                    state.stt.stop_hands_free_vad(app);
                    let _ = windows::exit_overlay_to_dashboard(app);
                } else {
                    let cfg = lock_unpoisoned(&state.config).clone();
                    if windows::start_peekchan_overlay(app, &cfg).is_ok() {
                        state
                            .overlay_hit_test
                            .sync_watcher(app, cfg.overlay.click_through_empty);
                        state.stt.sync_hands_free_mode(app, true);
                    }
                }
            }
            "emergency_stop" => {
                let state = app.state::<AppState>();
                state.chat.abort_active();
                state.computer_use.emergency_stop(app, true);
                state.tts.stop_and_clear(Some(app));
                state.stt.stop_all_capture(Some(app));
                let _ = app.emit("peekchan://emergency-stop", "Stopped! Hands off the keyboard!");
            }
            "quit" => {
                let state = app.state::<AppState>();
                state.chat.abort_active();
                state.computer_use.emergency_stop(app, false);
                state.tts.stop_and_clear(None);
                state.stt.stop_all_capture(None);
                state.updater.cancel_download();
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if windows::is_overlay_visible(app) {
                    if let Some(overlay) = app.get_webview_window(OVERLAY_LABEL) {
                        let _ = overlay.set_focus();
                    }
                } else {
                    let _ = windows::show_dashboard(app);
                }
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    builder.build(app)?;
    Ok(())
}
