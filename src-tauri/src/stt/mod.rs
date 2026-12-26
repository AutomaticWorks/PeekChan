pub mod model_manager;
pub mod sherpa_asr;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc as std_mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use serde::Serialize;
use sherpa_onnx::LinearResampler;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use crate::config::{SttEngineKind, SttMode, VoiceConfig};
use crate::stt::model_manager::{SttModelCatalogEntry, SttModelManager};
use crate::stt::sherpa_asr::{
    transcribe_openai_compat, trim_ptt_silence, SherpaAsrEngine, SileroVadSession, SttError,
    TranscriptionResult, STT_SAMPLE_RATE,
};
use crate::tts::TtsManager;
use crate::AppState;

/// Hard safety cap on a single Push-to-Talk capture (45 seconds at 16 kHz).
const MAX_PTT_SAMPLES: usize = (STT_SAMPLE_RATE as usize) * 45;
/// Tail cooldown after TTS stops speaking so room reverb does not re-trigger Hands-Free VAD.
const ECHO_COOLDOWN_MS: u64 = 380;

#[derive(Debug, Clone, Serialize)]
pub struct MicDeviceInfo {
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SttStatusInfo {
    pub engine: SttEngineKind,
    pub mode: SttMode,
    pub state: String,
    pub ready: bool,
    pub mic_available: bool,
    pub mic_count: usize,
    pub active_model_id: String,
    pub active_model_installed: bool,
    pub vad_installed: bool,
    pub hands_free_active: bool,
    pub ptt_shortcut: String,
    pub ptt_shortcut_registered: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SttStatePayload {
    /// One of `"idle"`, `"recording_ptt"`, `"vad_listening"`, `"vad_speech"`,
    /// `"paused_echo"`, `"transcribing"`, `"mic_testing"`.
    pub state: String,
    pub mode: SttMode,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SttTranscriptPayload {
    pub text: String,
    pub language: Option<String>,
    pub engine: String,
    pub duration_ms: u64,
    pub processing_ms: u64,
    pub auto_sent: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ShortcutRegistrationStatus {
    pub ptt_shortcut: String,
    pub ptt_registered: bool,
    pub ptt_error: Option<String>,
    pub kill_switch_shortcut: String,
    pub kill_switch_registered: bool,
    pub kill_switch_error: Option<String>,
    pub quick_chat_shortcut: String,
    pub quick_chat_registered: bool,
    pub quick_chat_error: Option<String>,
}

enum CaptureMode {
    Ptt,
    HandsFreeVad {
        silero_path: std::path::PathBuf,
        threshold: f32,
        min_silence_ms: u32,
    },
    MicTest,
}

struct ActiveCapture {
    stop_flag: Arc<AtomicBool>,
    join_handle: Option<std::thread::JoinHandle<()>>,
    recorded_samples: Arc<Mutex<Vec<f32>>>,
    auto_send: bool,
    is_vad: bool,
    is_mic_test: bool,
}

/// Manages microphone enumeration (`cpal`), 16 kHz mono resampling, Push-to-Talk,
/// Hands-Free Silero VAD with TTS echo suppression, local `sherpa-onnx` ASR caching,
/// OpenAI-compatible HTTP STT fallback, and global shortcut registration.
pub struct SttManager {
    pub models: SttModelManager,
    cached_asr: Arc<Mutex<Option<Arc<SherpaAsrEngine>>>>,
    active_capture: Mutex<Option<ActiveCapture>>,
    current_state: Arc<Mutex<String>>,
    tts: Arc<TtsManager>,
    shortcut_status: Mutex<ShortcutRegistrationStatus>,
}

impl SttManager {
    pub fn new(app_data_dir: &Path, tts: Arc<TtsManager>) -> Self {
        Self {
            models: SttModelManager::new(app_data_dir),
            cached_asr: Arc::new(Mutex::new(None)),
            active_capture: Mutex::new(None),
            current_state: Arc::new(Mutex::new("idle".to_string())),
            tts,
            shortcut_status: Mutex::new(ShortcutRegistrationStatus {
                ptt_shortcut: "Alt+V".to_string(),
                ptt_registered: false,
                ptt_error: None,
                kill_switch_shortcut: if cfg!(target_os = "macos") {
                    "Cmd+Shift+Escape".to_string()
                } else {
                    "Ctrl+Shift+Escape".to_string()
                },
                kill_switch_registered: false,
                kill_switch_error: None,
                quick_chat_shortcut: "Alt+Shift+Space".to_string(),
                quick_chat_registered: false,
                quick_chat_error: None,
            }),
        }
    }

    pub fn list_models(&self) -> Vec<SttModelCatalogEntry> {
        self.models.list_models()
    }

    pub fn invalidate_model_cache(&self, model_id: &str) {
        let mut guard = self.cached_asr.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ref engine) = *guard {
            if engine.model_id == model_id {
                *guard = None;
            }
        }
    }

    pub fn list_mic_devices(&self) -> Vec<MicDeviceInfo> {
        enumerate_mic_devices()
    }

    pub fn is_recording_ptt(&self) -> bool {
        let guard = self.active_capture.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .as_ref()
            .map(|c| !c.is_vad && !c.is_mic_test)
            .unwrap_or(false)
    }

    pub fn is_hands_free_active(&self) -> bool {
        let guard = self.active_capture.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().map(|c| c.is_vad).unwrap_or(false)
    }

    pub fn get_shortcut_status(&self) -> ShortcutRegistrationStatus {
        self.shortcut_status.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn get_status(&self, voice_cfg: &VoiceConfig) -> SttStatusInfo {
        let mics = enumerate_mic_devices();
        let mic_available = !mics.is_empty();
        let active_model_installed = self.models.is_model_installed(&voice_cfg.stt_model_id);
        let vad_installed = self.models.is_vad_installed();
        let state = self.current_state.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let hands_free_active = self.is_hands_free_active();
        let shortcut_st = self.shortcut_status.lock().unwrap_or_else(|e| e.into_inner()).clone();

        let (ready, detail) = if voice_cfg.stt_engine == SttEngineKind::Disabled {
            (false, "Voice input disabled".to_string())
        } else if !mic_available {
            (false, "No microphone detected".to_string())
        } else {
            match voice_cfg.stt_engine {
                SttEngineKind::SherpaOnnx => {
                    if !active_model_installed {
                        (
                            false,
                            format!("Download {} in Voice Settings", voice_cfg.stt_model_id),
                        )
                    } else if voice_cfg.stt_mode == SttMode::HandsFreeVad && !vad_installed {
                        (false, "Download Silero VAD for Hands-Free".to_string())
                    } else {
                        let mode_tag = match voice_cfg.stt_mode {
                            SttMode::PushToTalk => format!("PTT ({})", voice_cfg.ptt_shortcut),
                            SttMode::HandsFreeVad => "Hands-Free VAD".to_string(),
                        };
                        (true, format!("{} • {}", mode_tag, voice_cfg.stt_model_id))
                    }
                }
                SttEngineKind::OpenaiCompat => {
                    if voice_cfg.http_stt_url.trim().is_empty() {
                        (false, "Set HTTP STT URL".to_string())
                    } else if voice_cfg.stt_mode == SttMode::HandsFreeVad && !vad_installed {
                        (false, "Download Silero VAD for Hands-Free".to_string())
                    } else {
                        (true, format!("HTTP STT • {}", voice_cfg.http_stt_model))
                    }
                }
                SttEngineKind::Disabled => (false, "Disabled".to_string()),
            }
        };

        SttStatusInfo {
            engine: voice_cfg.stt_engine,
            mode: voice_cfg.stt_mode,
            state,
            ready,
            mic_available,
            mic_count: mics.len(),
            active_model_id: voice_cfg.stt_model_id.clone(),
            active_model_installed,
            vad_installed,
            hands_free_active,
            ptt_shortcut: voice_cfg.ptt_shortcut.clone(),
            ptt_shortcut_registered: shortcut_st.ptt_registered,
            detail,
        }
    }

    /// Starts Push-to-Talk microphone capture. Idempotent if already recording PTT.
    pub fn start_ptt(&self, app: &AppHandle, auto_send: bool) -> Result<(), String> {
        if self.is_recording_ptt() {
            return Ok(());
        }

        let voice_cfg = {
            let state = app.state::<AppState>();
            let cfg = state.config.lock().unwrap_or_else(|e| e.into_inner()).voice.clone();
            cfg
        };

        if voice_cfg.stt_engine == SttEngineKind::Disabled {
            return Err(
                "Voice input is disabled. Enable Local sherpa-onnx or OpenAI-Compatible STT in Voice Settings."
                    .to_string(),
            );
        }

        if voice_cfg.stt_engine == SttEngineKind::SherpaOnnx
            && !self.models.is_model_installed(&voice_cfg.stt_model_id)
        {
            return Err(format!(
                "STT model '{}' is not downloaded yet. Open Voice Settings -> Voice Input to download it.",
                voice_cfg.stt_model_id
            ));
        }

        // Stop any existing VAD or mic test capture cleanly
        self.stop_active_capture_inner(false);

        // Barge-in: immediately interrupt PeekChan's speech/generation when user starts talking
        if auto_send {
            let state = app.state::<AppState>();
            state.chat.abort_active();
            state.tts.stop_and_clear(Some(app));
        }

        let recorded_samples = Arc::new(Mutex::new(Vec::<f32>::with_capacity(
            STT_SAMPLE_RATE as usize * 8,
        )));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let handle = spawn_capture_thread(
            app.clone(),
            voice_cfg.mic_device.clone(),
            CaptureMode::Ptt,
            Arc::clone(&stop_flag),
            Arc::clone(&recorded_samples),
            Arc::clone(&self.tts),
            Arc::clone(&self.current_state),
        )?;

        *self.active_capture.lock().unwrap_or_else(|e| e.into_inner()) = Some(ActiveCapture {
            stop_flag,
            join_handle: Some(handle),
            recorded_samples,
            auto_send,
            is_vad: false,
            is_mic_test: false,
        });

        set_state_and_emit(
            app,
            &self.current_state,
            "recording_ptt",
            voice_cfg.stt_mode,
            Some("Listening...".to_string()),
        );
        if auto_send {
            let _ = app.emit("peekchan://status", Some("Listening...".to_string()));
        }

        Ok(())
    }

    /// Stops Push-to-Talk capture, trims silence, transcribes asynchronously, and optionally
    /// submits the recognized text directly to the chat orchestrator.
    pub fn stop_ptt(&self, app: &AppHandle) -> Result<(), String> {
        let capture = {
            let mut guard = self.active_capture.lock().unwrap_or_else(|e| e.into_inner());
            match guard.as_ref() {
                Some(c) if !c.is_vad && !c.is_mic_test => guard.take(),
                _ => return Ok(()),
            }
        };

        let Some(mut cap) = capture else {
            return Ok(());
        };

        cap.stop_flag.store(true, Ordering::SeqCst);
        if let Some(join) = cap.join_handle.take() {
            let _ = join.join();
        }
        let _ = app.emit("peekchan://mic-level", 0.0_f32);

        let raw_samples = {
            let mut buf = cap.recorded_samples.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *buf)
        };

        let voice_cfg = {
            let state = app.state::<AppState>();
            let cfg = state.config.lock().unwrap_or_else(|e| e.into_inner()).voice.clone();
            cfg
        };

        let auto_send = cap.auto_send;
        let app_clone = app.clone();
        let state_arc = Arc::clone(&self.current_state);
        let cached_asr = Arc::clone(&self.cached_asr);
        let app_data_dir = {
            let state = app.state::<AppState>();
            state.app_data_dir.clone()
        };

        set_state_and_emit(
            app,
            &self.current_state,
            "transcribing",
            voice_cfg.stt_mode,
            Some("Transcribing speech...".to_string()),
        );
        if auto_send {
            let _ = app.emit("peekchan://status", Some("Transcribing...".to_string()));
        }

        tauri::async_runtime::spawn(async move {
            let models = SttModelManager::new(&app_data_dir);
            let silero_path = models.resolve_silero_vad_onnx();
            let threshold = voice_cfg.vad_threshold;

            let trimmed = tokio::task::spawn_blocking(move || {
                trim_ptt_silence(&raw_samples, silero_path.as_deref(), threshold)
            })
            .await
            .unwrap_or_default();

            let http_api_key = {
                let state = app_clone.state::<AppState>();
                state.secrets.get_http_stt_api_key().map(|(k, _)| k)
            };

            let result = transcribe_audio_with_config(
                &models,
                &cached_asr,
                &voice_cfg,
                http_api_key,
                trimmed,
            )
            .await;

            handle_transcription_outcome(&app_clone, &state_arc, &voice_cfg, result, auto_send);

            // Resume Hands-Free VAD if user is in Hands-Free mode and overlay is visible
            let overlay_vis = crate::windows::is_overlay_visible(&app_clone);
            let st = app_clone.state::<AppState>();
            st.stt.sync_hands_free_mode(&app_clone, overlay_vis);
        });

        Ok(())
    }

    /// Starts continuous Hands-Free Silero VAD listening with automatic TTS echo suppression.
    pub fn start_hands_free_vad(&self, app: &AppHandle) -> Result<(), String> {
        if self.is_hands_free_active() {
            return Ok(());
        }

        let voice_cfg = {
            let state = app.state::<AppState>();
            let cfg = state.config.lock().unwrap_or_else(|e| e.into_inner()).voice.clone();
            cfg
        };

        if voice_cfg.stt_engine == SttEngineKind::Disabled {
            return Err("Voice input is disabled.".to_string());
        }
        if voice_cfg.stt_engine == SttEngineKind::SherpaOnnx
            && !self.models.is_model_installed(&voice_cfg.stt_model_id)
        {
            return Err(format!(
                "Download STT model '{}' in Voice Settings before enabling Hands-Free VAD.",
                voice_cfg.stt_model_id
            ));
        }

        let silero_path = self.models.resolve_silero_vad_onnx().ok_or_else(|| {
            "Silero VAD model is not downloaded yet. Download 'Silero VAD' (~2 MB) in Voice Settings."
                .to_string()
        })?;

        self.stop_active_capture_inner(false);

        let recorded_samples = Arc::new(Mutex::new(Vec::new()));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let handle = spawn_capture_thread(
            app.clone(),
            voice_cfg.mic_device.clone(),
            CaptureMode::HandsFreeVad {
                silero_path,
                threshold: voice_cfg.vad_threshold,
                min_silence_ms: voice_cfg.vad_min_silence_ms,
            },
            Arc::clone(&stop_flag),
            Arc::clone(&recorded_samples),
            Arc::clone(&self.tts),
            Arc::clone(&self.current_state),
        )?;

        *self.active_capture.lock().unwrap_or_else(|e| e.into_inner()) = Some(ActiveCapture {
            stop_flag,
            join_handle: Some(handle),
            recorded_samples,
            auto_send: true,
            is_vad: true,
            is_mic_test: false,
        });

        set_state_and_emit(
            app,
            &self.current_state,
            "vad_listening",
            SttMode::HandsFreeVad,
            Some("Hands-Free VAD active".to_string()),
        );
        Ok(())
    }

    pub fn stop_hands_free_vad(&self, app: &AppHandle) {
        let should_stop = {
            let guard = self.active_capture.lock().unwrap_or_else(|e| e.into_inner());
            guard.as_ref().map(|c| c.is_vad).unwrap_or(false)
        };
        if should_stop {
            self.stop_active_capture_inner(false);
            let mode = app.state::<AppState>().config.lock().unwrap_or_else(|e| e.into_inner()).voice.stt_mode;
            let _ = app.emit("peekchan://mic-level", 0.0_f32);
            set_state_and_emit(app, &self.current_state, "idle", mode, None);
        }
    }

    /// Starts a live microphone RMS meter test in Voice Settings (no transcription).
    pub fn start_mic_test(
        &self,
        app: &AppHandle,
        device_override: Option<String>,
    ) -> Result<(), String> {
        self.stop_active_capture_inner(false);
        let device = device_override.or_else(|| {
            crate::lock_unpoisoned(&app.state::<AppState>().config)
                .voice
                .mic_device
                .clone()
        });
        let recorded_samples = Arc::new(Mutex::new(Vec::new()));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let handle = spawn_capture_thread(
            app.clone(),
            device,
            CaptureMode::MicTest,
            Arc::clone(&stop_flag),
            Arc::clone(&recorded_samples),
            Arc::clone(&self.tts),
            Arc::clone(&self.current_state),
        )?;

        *self.active_capture.lock().unwrap_or_else(|e| e.into_inner()) = Some(ActiveCapture {
            stop_flag,
            join_handle: Some(handle),
            recorded_samples,
            auto_send: false,
            is_vad: false,
            is_mic_test: true,
        });

        let mode = app.state::<AppState>().config.lock().unwrap_or_else(|e| e.into_inner()).voice.stt_mode;
        set_state_and_emit(
            app,
            &self.current_state,
            "mic_testing",
            mode,
            Some("Testing microphone level...".to_string()),
        );
        Ok(())
    }

    pub fn stop_mic_test(&self, app: &AppHandle) {
        let is_test = {
            let guard = self.active_capture.lock().unwrap_or_else(|e| e.into_inner());
            guard.as_ref().map(|c| c.is_mic_test).unwrap_or(false)
        };
        if is_test {
            self.stop_active_capture_inner(false);
            let mode = app.state::<AppState>().config.lock().unwrap_or_else(|e| e.into_inner()).voice.stt_mode;
            let _ = app.emit("peekchan://mic-level", 0.0_f32);
            set_state_and_emit(app, &self.current_state, "idle", mode, None);
        }
    }

    /// Cancels any active PTT, VAD, or mic test capture immediately without transcribing.
    pub fn stop_all_capture(&self, app: Option<&AppHandle>) {
        self.stop_active_capture_inner(false);
        if let Some(a) = app {
            let mode = a.state::<AppState>().config.lock().unwrap_or_else(|e| e.into_inner()).voice.stt_mode;
            let _ = a.emit("peekchan://mic-level", 0.0_f32);
            set_state_and_emit(a, &self.current_state, "idle", mode, None);
        } else {
            *self.current_state.lock().unwrap_or_else(|e| e.into_inner()) = "idle".to_string();
        }
    }

    /// Reconciles Hands-Free VAD state with current config and overlay visibility.
    pub fn sync_hands_free_mode(&self, app: &AppHandle, overlay_visible: bool) {
        if self.is_recording_ptt() {
            return;
        }
        let voice_cfg = {
            let state = app.state::<AppState>();
            let cfg = state.config.lock().unwrap_or_else(|e| e.into_inner()).voice.clone();
            cfg
        };

        let should_run = overlay_visible
            && voice_cfg.stt_engine != SttEngineKind::Disabled
            && voice_cfg.stt_mode == SttMode::HandsFreeVad
            && voice_cfg.vad_enabled
            && self.models.is_vad_installed()
            && (voice_cfg.stt_engine == SttEngineKind::OpenaiCompat
                || self.models.is_model_installed(&voice_cfg.stt_model_id));

        if should_run {
            if !self.is_hands_free_active() {
                if let Err(err) = self.start_hands_free_vad(app) {
                    tracing::warn!("Could not auto-start Hands-Free VAD: {}", err);
                }
            }
        } else if self.is_hands_free_active() {
            self.stop_hands_free_vad(app);
        }
    }

    /// Re-registers global shortcuts (Push-to-Talk & Emergency Kill-Switch) asynchronously
    /// so we never block the Tauri main thread.
    pub fn sync_global_shortcuts_async(&self, app: AppHandle) {
        tauri::async_runtime::spawn(async move {
            let _ = tokio::task::spawn_blocking(move || {
                let state = app.state::<AppState>();
                state.stt.apply_global_shortcuts_blocking(&app);
            })
            .await;
        });
    }

    pub fn apply_global_shortcuts_blocking(&self, app: &AppHandle) -> ShortcutRegistrationStatus {
        let (ptt_raw, kill_raw, quick_chat_raw, stt_engine) = {
            let state = app.state::<AppState>();
            let cfg = state.config.lock().unwrap_or_else(|e| e.into_inner());
            (
                cfg.voice.ptt_shortcut.clone(),
                cfg.safety.kill_switch_shortcut.clone(),
                cfg.overlay.quick_chat_shortcut.clone(),
                cfg.voice.stt_engine,
            )
        };

        let gs = app.global_shortcut();
        let _ = gs.unregister_all();

        let mut status = ShortcutRegistrationStatus {
            ptt_shortcut: ptt_raw.clone(),
            ptt_registered: false,
            ptt_error: None,
            kill_switch_shortcut: kill_raw.clone(),
            kill_switch_registered: false,
            kill_switch_error: None,
            quick_chat_shortcut: quick_chat_raw.clone(),
            quick_chat_registered: false,
            quick_chat_error: None,
        };

        let ptt_active = stt_engine != SttEngineKind::Disabled && !ptt_raw.trim().is_empty();
        let normalized_ptt = if ptt_active {
            Some(normalize_shortcut_accelerator(&ptt_raw))
        } else {
            None
        };

        // 1. Register Push-to-Talk global shortcut (Hold to talk, release to transcribe & send)
        if let Some(ref normalized) = normalized_ptt {
            match gs.on_shortcut(normalized.as_str(), |app_handle, _shortcut, event| {
                let st = app_handle.state::<AppState>();
                match event.state {
                    ShortcutState::Pressed => {
                        if let Err(err) = st.stt.start_ptt(app_handle, true) {
                            tracing::warn!("PTT shortcut start failed: {}", err);
                            let _ = app_handle.emit("peekchan://stt-error", err);
                        }
                    }
                    ShortcutState::Released => {
                        if let Err(err) = st.stt.stop_ptt(app_handle) {
                            tracing::warn!("PTT shortcut stop failed: {}", err);
                            let _ = app_handle.emit("peekchan://stt-error", err);
                        }
                    }
                }
            }) {
                Ok(()) => {
                    status.ptt_registered = true;
                    tracing::info!("Registered global PTT shortcut: {}", normalized);
                }
                Err(err) => {
                    let msg = format!("Failed to register '{}': {}", ptt_raw, err);
                    tracing::warn!("{}", msg);
                    status.ptt_error = Some(msg);
                }
            }
        }

        // 2. Register Emergency Kill-Switch global shortcut
        let normalized_kill = if !kill_raw.trim().is_empty() {
            Some(normalize_shortcut_accelerator(&kill_raw))
        } else {
            None
        };
        if let Some(ref norm_kill) = normalized_kill {
            if normalized_ptt
                .as_deref()
                .is_some_and(|p| norm_kill.eq_ignore_ascii_case(p))
            {
                status.kill_switch_error =
                    Some("Kill-switch shortcut conflicts with Push-to-Talk shortcut".to_string());
            } else {
                match gs.on_shortcut(norm_kill.as_str(), |app_handle, _shortcut, event| {
                    if event.state == ShortcutState::Pressed {
                        let st = app_handle.state::<AppState>();
                        st.chat.abort_active();
                        st.computer_use.emergency_stop(app_handle, true);
                        st.tts.stop_and_clear(Some(app_handle));
                        st.stt.stop_all_capture(Some(app_handle));
                        let _ = app_handle.emit(
                            "peekchan://emergency-stop",
                            "Stopped! Hands off the keyboard!",
                        );
                    }
                }) {
                    Ok(()) => {
                        status.kill_switch_registered = true;
                        tracing::info!(
                            "Registered global Emergency Kill-Switch shortcut: {}",
                            norm_kill
                        );
                    }
                    Err(err) => {
                        let msg = format!("Failed to register '{}': {}", kill_raw, err);
                        tracing::warn!("{}", msg);
                        status.kill_switch_error = Some(msg);
                    }
                }
            }
        }

        // 3. Register Quick-Chat global summon shortcut (summons overlay + focuses MiniChatInput)
        if !quick_chat_raw.trim().is_empty() {
            let norm_qc = normalize_shortcut_accelerator(&quick_chat_raw);
            if normalized_ptt
                .as_deref()
                .is_some_and(|p| norm_qc.eq_ignore_ascii_case(p))
            {
                status.quick_chat_error =
                    Some("Quick-Chat shortcut conflicts with Push-to-Talk shortcut".to_string());
            } else if normalized_kill
                .as_deref()
                .is_some_and(|k| norm_qc.eq_ignore_ascii_case(k))
            {
                status.quick_chat_error =
                    Some("Quick-Chat shortcut conflicts with Kill-Switch shortcut".to_string());
            } else {
                match gs.on_shortcut(norm_qc.as_str(), |app_handle, _shortcut, event| {
                    if event.state == ShortcutState::Pressed {
                        let st = app_handle.state::<AppState>();
                        let cfg = crate::lock_unpoisoned(&st.config).clone();
                        match crate::windows::summon_quick_chat_overlay(
                            app_handle,
                            &cfg,
                            &st.overlay_hit_test,
                        ) {
                            Ok(was_hidden) => {
                                if was_hidden {
                                    st.stt.sync_hands_free_mode(app_handle, true);
                                }
                            }
                            Err(err) => {
                                tracing::warn!("Quick-Chat summon failed: {}", err);
                            }
                        }
                    }
                }) {
                    Ok(()) => {
                        status.quick_chat_registered = true;
                        tracing::info!("Registered global Quick-Chat shortcut: {}", norm_qc);
                    }
                    Err(err) => {
                        let msg = format!("Failed to register '{}': {}", quick_chat_raw, err);
                        tracing::warn!("{}", msg);
                        status.quick_chat_error = Some(msg);
                    }
                }
            }
        }

        *self.shortcut_status.lock().unwrap_or_else(|e| e.into_inner()) = status.clone();
        let _ = app.emit("peekchan://shortcuts-updated", &status);
        status
    }

    fn stop_active_capture_inner(&self, _unused: bool) {
        let existing = self.active_capture.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(mut cap) = existing {
            cap.stop_flag.store(true, Ordering::SeqCst);
            if let Some(join) = cap.join_handle.take() {
                let _ = join.join();
            }
        }
    }

    /// Internal helper invoked when Silero VAD completes a speech segment in Hands-Free mode.
    fn submit_vad_segment(&self, app: AppHandle, segment_16k: Vec<f32>) {
        let voice_cfg = {
            let state = app.state::<AppState>();
            let cfg = state.config.lock().unwrap_or_else(|e| e.into_inner()).voice.clone();
            cfg
        };
        let app_data_dir = {
            let state = app.state::<AppState>();
            state.app_data_dir.clone()
        };
        let cached_asr = Arc::clone(&self.cached_asr);
        let state_arc = Arc::clone(&self.current_state);

        set_state_and_emit(
            &app,
            &state_arc,
            "transcribing",
            SttMode::HandsFreeVad,
            Some("Transcribing...".to_string()),
        );
        let _ = app.emit("peekchan://status", Some("Transcribing...".to_string()));

        tauri::async_runtime::spawn(async move {
            let models = SttModelManager::new(&app_data_dir);
            let http_api_key = {
                let state = app.state::<AppState>();
                state.secrets.get_http_stt_api_key().map(|(k, _)| k)
            };
            let result = transcribe_audio_with_config(
                &models,
                &cached_asr,
                &voice_cfg,
                http_api_key,
                segment_16k,
            )
            .await;

            handle_transcription_outcome(&app, &state_arc, &voice_cfg, result, true);

            // Restore VAD listening state indicator if still active
            let still_vad = app.state::<AppState>().stt.is_hands_free_active();
            if still_vad {
                set_state_and_emit(
                    &app,
                    &state_arc,
                    "vad_listening",
                    SttMode::HandsFreeVad,
                    Some("Hands-Free VAD active".to_string()),
                );
            }
        });
    }
}

async fn transcribe_audio_with_config(
    models: &SttModelManager,
    cached_asr: &Arc<Mutex<Option<Arc<SherpaAsrEngine>>>>,
    voice_cfg: &VoiceConfig,
    http_api_key: Option<String>,
    samples_16k: Vec<f32>,
) -> Result<TranscriptionResult, SttError> {
    if samples_16k.len() < (STT_SAMPLE_RATE as usize / 6) {
        return Err(SttError::AudioTooShort);
    }

    match voice_cfg.stt_engine {
        SttEngineKind::Disabled => Err(SttError::Config("Voice input is disabled".to_string())),
        SttEngineKind::SherpaOnnx => {
            let model_id = voice_cfg.stt_model_id.clone();
            let lang = voice_cfg.stt_language.clone();
            let model_dir = models.resolve_installed_model_dir(&model_id).ok_or_else(|| {
                SttError::ModelMissing(format!(
                    "'{}' is not downloaded yet. Open Voice Settings -> Voice Input to download it.",
                    model_id
                ))
            })?;

            let engine = {
                let existing = {
                    let guard = cached_asr.lock().unwrap_or_else(|e| e.into_inner());
                    guard
                        .as_ref()
                        .filter(|e| {
                            e.model_id == model_id
                                && e.model_dir == model_dir
                                && e.language == lang.trim().to_ascii_lowercase()
                        })
                        .cloned()
                };
                if let Some(e) = existing {
                    e
                } else {
                    let mid = model_id.clone();
                    let mdir = model_dir.clone();
                    let l = lang.clone();
                    let loaded = tokio::task::spawn_blocking(move || {
                        SherpaAsrEngine::load(&mid, &mdir, &l)
                    })
                    .await
                    .map_err(|e| SttError::Init(format!("ASR loader panicked: {}", e)))??;
                    let arc = Arc::new(loaded);
                    *cached_asr.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&arc));
                    arc
                }
            };

            let engine_clone = Arc::clone(&engine);
            tokio::task::spawn_blocking(move || engine_clone.transcribe_16k(&samples_16k))
                .await
                .map_err(|e| SttError::Recognition(format!("ASR worker panicked: {}", e)))?
        }
        SttEngineKind::OpenaiCompat => {
            transcribe_openai_compat(
                &voice_cfg.http_stt_url,
                &voice_cfg.http_stt_model,
                &voice_cfg.stt_language,
                http_api_key.as_deref(),
                &samples_16k,
            )
            .await
        }
    }
}

fn handle_transcription_outcome(
    app: &AppHandle,
    state_arc: &Arc<Mutex<String>>,
    voice_cfg: &VoiceConfig,
    result: Result<TranscriptionResult, SttError>,
    auto_send: bool,
) {
    match result {
        Ok(tr) => {
            let text = tr.text.trim().to_string();
            set_state_and_emit(app, state_arc, "idle", voice_cfg.stt_mode, None);

            if text.is_empty() {
                if auto_send {
                    let _ = app.emit("peekchan://status", Option::<String>::None);
                }
                let _ = app.emit(
                    "peekchan://stt-transcript",
                    SttTranscriptPayload {
                        text: String::new(),
                        language: tr.language,
                        engine: tr.engine,
                        duration_ms: tr.duration_ms,
                        processing_ms: tr.processing_ms,
                        auto_sent: false,
                    },
                );
                return;
            }

            let _ = app.emit(
                "peekchan://stt-transcript",
                SttTranscriptPayload {
                    text: text.clone(),
                    language: tr.language,
                    engine: tr.engine,
                    duration_ms: tr.duration_ms,
                    processing_ms: tr.processing_ms,
                    auto_sent: auto_send,
                },
            );

            if auto_send {
                let state = app.state::<AppState>();
                let cfg = state.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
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

                if let Err(err) = state.chat.send_user_message(
                    app.clone(),
                    cfg,
                    active_pack,
                    &state.secrets,
                    Arc::clone(&state.tts),
                    Arc::clone(&state.computer_use),
                    text,
                ) {
                    tracing::warn!("Failed to submit voice transcript to chat: {}", err);
                    let _ = app.emit("peekchan://status", Option::<String>::None);
                    let _ = app.emit("peekchan://stt-error", err);
                }
            }
        }
        Err(SttError::AudioTooShort) => {
            set_state_and_emit(app, state_arc, "idle", voice_cfg.stt_mode, None);
            if auto_send {
                let _ = app.emit("peekchan://status", Option::<String>::None);
            }
        }
        Err(err) => {
            tracing::warn!("STT transcription error: {}", err);
            set_state_and_emit(app, state_arc, "idle", voice_cfg.stt_mode, None);
            if auto_send {
                let _ = app.emit("peekchan://status", Option::<String>::None);
            }
            let _ = app.emit("peekchan://stt-error", err.to_string());
        }
    }
}

fn set_state_and_emit(
    app: &AppHandle,
    state_arc: &Arc<Mutex<String>>,
    new_state: &str,
    mode: SttMode,
    detail: Option<String>,
) {
    *state_arc.lock().unwrap_or_else(|e| e.into_inner()) = new_state.to_string();
    let _ = app.emit(
        "peekchan://stt-state",
        SttStatePayload {
            state: new_state.to_string(),
            mode,
            detail,
        },
    );
}

/// Spawns a dedicated audio-capture worker thread owning the non-Send `cpal::Stream`,
/// resampling all incoming frames to 16 kHz mono f32 and running either PTT buffering,
/// Hands-Free Silero VAD with echo suppression, or Mic Level testing.
#[allow(clippy::too_many_arguments)]
fn spawn_capture_thread(
    app: AppHandle,
    device_name: Option<String>,
    mode: CaptureMode,
    stop_flag: Arc<AtomicBool>,
    recorded_samples: Arc<Mutex<Vec<f32>>>,
    tts: Arc<TtsManager>,
    current_state: Arc<Mutex<String>>,
) -> Result<std::thread::JoinHandle<()>, String> {
    let (init_tx, init_rx) = std_mpsc::sync_channel::<Result<(), String>>(1);

    let handle = std::thread::Builder::new()
        .name("peekchan-mic-capture".to_string())
        .spawn(move || {
            let device = match select_input_device(device_name.as_deref()) {
                Ok(d) => d,
                Err(e) => {
                    let _ = init_tx.send(Err(e));
                    return;
                }
            };

            let supported_cfg = match device.default_input_config() {
                Ok(c) => c,
                Err(e) => {
                    let _ = init_tx.send(Err(format!("Failed to read mic config: {}", e)));
                    return;
                }
            };

            let sample_format = supported_cfg.sample_format();
            let input_channels = supported_cfg.channels().max(1) as usize;
            let input_rate = supported_cfg.sample_rate().0.max(8000);
            let stream_cfg: StreamConfig = supported_cfg.into();

            // Initialize Silero VAD on this thread if Hands-Free mode
            let mut vad_session = match &mode {
                CaptureMode::HandsFreeVad {
                    silero_path,
                    threshold,
                    min_silence_ms,
                } => match SileroVadSession::create(silero_path, *threshold, *min_silence_ms) {
                    Ok(v) => Some(v),
                    Err(e) => {
                        let _ = init_tx.send(Err(e.to_string()));
                        return;
                    }
                },
                _ => None,
            };

            // Resampler from device native sample rate to 16 kHz
            let resampler = if input_rate != STT_SAMPLE_RATE {
                LinearResampler::create(input_rate as i32, STT_SAMPLE_RATE as i32)
            } else {
                None
            };

            let (pcm_tx, pcm_rx) = std_mpsc::channel::<Vec<f32>>();

            let err_cb = |err: cpal::StreamError| {
                tracing::warn!("Microphone stream error: {}", err);
            };

            let stream_res = match sample_format {
                SampleFormat::F32 => {
                    let tx = pcm_tx.clone();
                    device.build_input_stream(
                        &stream_cfg,
                        move |data: &[f32], _| {
                            let mono = downmix_to_mono_f32(data, input_channels);
                            let _ = tx.send(mono);
                        },
                        err_cb,
                        None,
                    )
                }
                SampleFormat::I16 => {
                    let tx = pcm_tx.clone();
                    device.build_input_stream(
                        &stream_cfg,
                        move |data: &[i16], _| {
                            let mono = downmix_i16_to_mono_f32(data, input_channels);
                            let _ = tx.send(mono);
                        },
                        err_cb,
                        None,
                    )
                }
                SampleFormat::U16 => {
                    let tx = pcm_tx.clone();
                    device.build_input_stream(
                        &stream_cfg,
                        move |data: &[u16], _| {
                            let mono = downmix_u16_to_mono_f32(data, input_channels);
                            let _ = tx.send(mono);
                        },
                        err_cb,
                        None,
                    )
                }
                other => {
                    let _ = init_tx.send(Err(format!(
                        "Unsupported microphone sample format: {:?}",
                        other
                    )));
                    return;
                }
            };

            let stream = match stream_res {
                Ok(s) => s,
                Err(e) => {
                    let _ = init_tx.send(Err(format!("Failed to open microphone stream: {}", e)));
                    return;
                }
            };

            if let Err(e) = stream.play() {
                let _ = init_tx.send(Err(format!("Failed to start microphone stream: {}", e)));
                return;
            }

            let _ = init_tx.send(Ok(()));

            let mut smoothed_level = 0.0_f32;
            let mut last_level_emit = Instant::now() - Duration::from_millis(100);
            let mut last_tts_speaking_at: Option<Instant> = None;
            let mut echo_muted_ui = false;
            let mut speech_active_ui = false;

            while !stop_flag.load(Ordering::Relaxed) {
                let raw_mono = match pcm_rx.recv_timeout(Duration::from_millis(30)) {
                    Ok(chunk) => chunk,
                    Err(std_mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(std_mpsc::RecvTimeoutError::Disconnected) => break,
                };

                if raw_mono.is_empty() {
                    continue;
                }

                let samples_16k = if input_rate == STT_SAMPLE_RATE {
                    raw_mono
                } else if let Some(ref rs) = resampler {
                    rs.resample(&raw_mono, false)
                } else {
                    fallback_linear_resample(&raw_mono, input_rate, STT_SAMPLE_RATE)
                };

                if samples_16k.is_empty() {
                    continue;
                }

                // Compute live RMS level (~20 Hz)
                let rms = (samples_16k.iter().map(|s| s * s).sum::<f32>()
                    / samples_16k.len() as f32)
                    .sqrt();
                let norm = (rms * 5.0).clamp(0.0, 1.0);
                smoothed_level = smoothed_level * 0.4 + norm * 0.6;

                match &mode {
                    CaptureMode::MicTest => {
                        if last_level_emit.elapsed() >= Duration::from_millis(50) {
                            last_level_emit = Instant::now();
                            let _ = app.emit("peekchan://mic-level", smoothed_level);
                        }
                    }
                    CaptureMode::Ptt => {
                        if last_level_emit.elapsed() >= Duration::from_millis(55) {
                            last_level_emit = Instant::now();
                            let _ = app.emit("peekchan://mic-level", smoothed_level);
                        }
                        let mut buf = recorded_samples.lock().unwrap_or_else(|e| e.into_inner());
                        if buf.len() < MAX_PTT_SAMPLES {
                            let remaining = MAX_PTT_SAMPLES - buf.len();
                            let take = remaining.min(samples_16k.len());
                            buf.extend_from_slice(&samples_16k[..take]);
                        }
                    }
                    CaptureMode::HandsFreeVad { .. } => {
                        // Echo suppression: automatically mute mic input to VAD while PeekChan speaks
                        // plus a brief post-speech cooldown tail so speaker reverb cannot self-trigger.
                        let tts_active = tts.is_speaking();
                        if tts_active {
                            last_tts_speaking_at = Some(Instant::now());
                        }
                        let in_cooldown = last_tts_speaking_at
                            .map(|t| t.elapsed() < Duration::from_millis(ECHO_COOLDOWN_MS))
                            .unwrap_or(false);

                        if tts_active || in_cooldown {
                            if !echo_muted_ui {
                                echo_muted_ui = true;
                                speech_active_ui = false;
                                if let Some(ref mut v) = vad_session {
                                    v.reset();
                                }
                                set_state_and_emit(
                                    &app,
                                    &current_state,
                                    "paused_echo",
                                    SttMode::HandsFreeVad,
                                    Some("Echo-muted while speaking".to_string()),
                                );
                                let _ = app.emit("peekchan://mic-level", 0.0_f32);
                            }
                            continue;
                        }

                        if echo_muted_ui {
                            echo_muted_ui = false;
                            set_state_and_emit(
                                &app,
                                &current_state,
                                "vad_listening",
                                SttMode::HandsFreeVad,
                                Some("Hands-Free VAD active".to_string()),
                            );
                        }

                        if last_level_emit.elapsed() >= Duration::from_millis(75) {
                            last_level_emit = Instant::now();
                            let _ = app.emit("peekchan://mic-level", smoothed_level);
                        }

                        if let Some(ref mut vad) = vad_session {
                            let segments = vad.accept_samples(&samples_16k);
                            let detected = vad.is_speech_detected();

                            if detected && !speech_active_ui {
                                speech_active_ui = true;
                                set_state_and_emit(
                                    &app,
                                    &current_state,
                                    "vad_speech",
                                    SttMode::HandsFreeVad,
                                    Some("Hearing you...".to_string()),
                                );
                                let _ = app.emit("peekchan://status", Some("Listening...".to_string()));
                            } else if !detected && speech_active_ui && segments.is_empty() {
                                speech_active_ui = false;
                                set_state_and_emit(
                                    &app,
                                    &current_state,
                                    "vad_listening",
                                    SttMode::HandsFreeVad,
                                    Some("Hands-Free VAD active".to_string()),
                                );
                                let _ = app.emit("peekchan://status", Option::<String>::None);
                            }

                            for seg in segments {
                                speech_active_ui = false;
                                let state = app.state::<AppState>();
                                state.stt.submit_vad_segment(app.clone(), seg);
                            }
                        }
                    }
                }
            }

            // Flush any trailing resampled samples for PTT
            if let CaptureMode::Ptt = &mode {
                if let Some(ref rs) = resampler {
                    let tail = rs.resample(&[], true);
                    if !tail.is_empty() {
                        let mut buf = recorded_samples.lock().unwrap_or_else(|e| e.into_inner());
                        if buf.len() < MAX_PTT_SAMPLES {
                            let take = (MAX_PTT_SAMPLES - buf.len()).min(tail.len());
                            buf.extend_from_slice(&tail[..take]);
                        }
                    }
                }
            }

            drop(stream);
        })
        .map_err(|e| format!("Failed to spawn microphone thread: {}", e))?;

    match init_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(())) => Ok(handle),
        Ok(Err(err)) => {
            let _ = handle.join();
            Err(err)
        }
        Err(_) => Err("Timed out waiting for microphone initialization".to_string()),
    }
}

pub fn enumerate_mic_devices() -> Vec<MicDeviceInfo> {
    let host = cpal::default_host();
    let default_name = host
        .default_input_device()
        .and_then(|d| d.name().ok());

    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };

    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for dev in devices {
        if let Ok(name) = dev.name() {
            if seen.insert(name.clone()) {
                let is_default = default_name.as_deref() == Some(name.as_str());
                out.push(MicDeviceInfo { name, is_default });
            }
        }
    }
    // Put default microphone first
    out.sort_by(|a, b| b.is_default.cmp(&a.is_default).then(a.name.cmp(&b.name)));
    out
}

fn select_input_device(preferred_name: Option<&str>) -> Result<cpal::Device, String> {
    let host = cpal::default_host();
    if let Some(target) = preferred_name.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(devices) = host.input_devices() {
            for dev in devices {
                if dev.name().ok().as_deref() == Some(target) {
                    return Ok(dev);
                }
            }
        }
        tracing::warn!(
            "Preferred microphone '{}' not found; falling back to system default",
            target
        );
    }

    host.default_input_device()
        .ok_or_else(|| "No microphone input device found on this system.".to_string())
}

pub fn downmix_to_mono_f32(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    let frames = interleaved.len() / channels;
    let inv = 1.0 / channels as f32;
    let mut out = Vec::with_capacity(frames);
    for frame in interleaved.chunks_exact(channels) {
        let sum: f32 = frame.iter().copied().sum();
        out.push(sum * inv);
    }
    out
}

fn downmix_i16_to_mono_f32(interleaved: &[i16], channels: usize) -> Vec<f32> {
    let ch = channels.max(1);
    let frames = interleaved.len() / ch;
    let inv = 1.0 / (ch as f32 * 32768.0);
    let mut out = Vec::with_capacity(frames);
    for frame in interleaved.chunks_exact(ch) {
        let sum: f32 = frame.iter().map(|&s| s as f32).sum();
        out.push((sum * inv).clamp(-1.0, 1.0));
    }
    out
}

fn downmix_u16_to_mono_f32(interleaved: &[u16], channels: usize) -> Vec<f32> {
    let ch = channels.max(1);
    let frames = interleaved.len() / ch;
    let inv = 1.0 / (ch as f32 * 32768.0);
    let mut out = Vec::with_capacity(frames);
    for frame in interleaved.chunks_exact(ch) {
        let sum: f32 = frame.iter().map(|&s| (s as f32) - 32768.0).sum();
        out.push((sum * inv).clamp(-1.0, 1.0));
    }
    out
}

pub fn fallback_linear_resample(samples: &[f32], in_rate: u32, out_rate: u32) -> Vec<f32> {
    if samples.is_empty() || in_rate == 0 || out_rate == 0 || in_rate == out_rate {
        return samples.to_vec();
    }
    let ratio = in_rate as f64 / out_rate as f64;
    let out_len = ((samples.len() as f64) / ratio).round() as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let src_pos = (i as f64) * ratio;
        let idx = src_pos.floor() as usize;
        let frac = (src_pos - idx as f64) as f32;
        let a = samples.get(idx).copied().unwrap_or(0.0);
        let b = samples.get(idx + 1).copied().unwrap_or(a);
        out.push(a + (b - a) * frac);
    }
    out
}

/// Normalizes user-friendly shortcut strings (`Ctrl+Shift+Escape`, `Cmd+Shift+Escape`, `Alt+V`, `F8`)
/// into the canonical accelerator syntax accepted by `tauri-plugin-global-shortcut`.
pub fn normalize_shortcut_accelerator(raw: &str) -> String {
    raw.split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|part| match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => "Control".to_string(),
            "cmd" | "command" | "meta" | "super" | "win" => "Super".to_string(),
            "cmdorctrl" | "commandorcontrol" => "CommandOrControl".to_string(),
            "alt" | "option" | "opt" => "Alt".to_string(),
            "shift" => "Shift".to_string(),
            "esc" | "escape" => "Escape".to_string(),
            "space" | "spacebar" => "Space".to_string(),
            "return" | "enter" => "Enter".to_string(),
            other => {
                let is_fn_key =
                    other.starts_with('f') && other[1..].chars().all(|c| c.is_ascii_digit());
                if other.len() == 1 || is_fn_key {
                    other.to_ascii_uppercase()
                } else {
                    part.to_string()
                }
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;
    use tauri_plugin_global_shortcut::Shortcut;

    #[test]
    fn normalizes_and_parses_common_shortcuts() {
        for raw in [
            "Alt+V",
            "F8",
            "Alt+Shift+Space",
            "Ctrl+Shift+K",
            "Ctrl+Shift+Escape",
            "Cmd+Shift+Escape",
            "ctrl + alt + space",
        ] {
            let norm = normalize_shortcut_accelerator(raw);
            assert!(
                Shortcut::from_str(&norm).is_ok(),
                "Expected '{}' (normalized '{}') to parse as valid Shortcut",
                raw,
                norm
            );
        }
    }

    #[test]
    fn downmixes_stereo_and_resamples_to_16k() {
        let stereo = vec![0.2_f32, 0.6, -0.4, 0.4];
        let mono = downmix_to_mono_f32(&stereo, 2);
        assert_eq!(mono.len(), 2);
        assert!((mono[0] - 0.4).abs() < 1e-6);
        assert!((mono[1] - 0.0).abs() < 1e-6);

        let sr48 = vec![0.5_f32; 4800];
        let sr16 = fallback_linear_resample(&sr48, 48_000, 16_000);
        assert_eq!(sr16.len(), 1600);
    }
}
