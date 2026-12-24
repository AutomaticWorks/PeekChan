pub mod dsp;
pub mod http_tts;
pub mod model_manager;
pub mod sherpa;

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc as std_mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use rodio::buffer::SamplesBuffer;
use rodio::{OutputStream, Sink, Source};
use serde::Serialize;
use tauri::{AppHandle, Emitter};
use thiserror::Error;
use tokio::sync::{mpsc, Notify, OwnedSemaphorePermit, Semaphore};

use crate::config::{TtsEngineKind, VoiceConfig};
use crate::tts::dsp::apply_anime_voice_dsp;
use crate::tts::http_tts::{OpenAiCompatTts, VoicevoxTts};
use crate::tts::model_manager::{ModelManager, TtsModelCatalogEntry};
use crate::tts::sherpa::{detect_sentence_language, SherpaTtsEngine};

#[derive(Debug, Error)]
pub enum TtsError {
    #[error("TTS model is not installed: {0}")]
    ModelMissing(String),
    #[error("TTS configuration error: {0}")]
    Config(String),
    #[error("TTS initialization failed: {0}")]
    Init(String),
    #[error("TTS HTTP request failed: {0}")]
    Http(String),
    #[error("TTS synthesis failed: {0}")]
    Synthesis(String),
    #[error("Audio playback failed: {0}")]
    Playback(String),
    #[error("TTS synthesis cancelled")]
    Cancelled,
}

#[derive(Debug, Clone)]
pub struct AudioBuffer {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
}

#[derive(Debug, Clone)]
pub struct TtsOptions {
    pub voice_id: String,
    pub ja_voice_id: String,
    pub zh_voice_id: String,
    pub local_speaker_id: Option<i32>,
    pub speed: f32,
    pub anime_pitch_semitones: f32,
    pub anime_brightness: bool,
    pub custom_clone_wav_path: Option<String>,
}

impl Default for TtsOptions {
    fn default() -> Self {
        Self {
            voice_id: "af_kore".to_string(),
            ja_voice_id: "jf_alpha".to_string(),
            zh_voice_id: "zf_xiaoni".to_string(),
            local_speaker_id: None,
            speed: 1.05,
            anime_pitch_semitones: 1.5,
            anime_brightness: true,
            custom_clone_wav_path: None,
        }
    }
}

impl From<&VoiceConfig> for TtsOptions {
    fn from(v: &VoiceConfig) -> Self {
        Self {
            voice_id: v.voice_id.clone(),
            ja_voice_id: v.ja_voice_id.clone(),
            zh_voice_id: v.zh_voice_id.clone(),
            local_speaker_id: v.local_speaker_id,
            speed: v.speed,
            anime_pitch_semitones: v.anime_pitch_semitones,
            anime_brightness: v.anime_brightness,
            custom_clone_wav_path: v.custom_clone_wav_path.clone(),
        }
    }
}

#[async_trait]
pub trait TtsEngine: Send + Sync {
    fn name(&self) -> &'static str;
    async fn synthesize(&self, text: &str, opts: &TtsOptions) -> Result<AudioBuffer, TtsError>;
}

#[derive(Debug, Clone, Serialize)]
pub struct TtsTestResult {
    pub engine: String,
    pub voice_used: String,
    pub language_detected: String,
    pub sample_rate: u32,
    pub duration_ms: u64,
    pub synthesis_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TtsStatusInfo {
    pub engine: TtsEngineKind,
    pub muted: bool,
    pub ready: bool,
    pub active_model_id: String,
    pub active_model_installed: bool,
    pub speaking: bool,
    pub detail: String,
}

struct SpeechJob {
    generation: u64,
    text: String,
    voice_cfg: VoiceConfig,
    http_api_key: Option<String>,
    app: AppHandle,
}

struct PlayCompletion {
    pending_jobs: Arc<AtomicU64>,
    idle_notify: Arc<Notify>,
    _permit: OwnedSemaphorePermit,
}

impl Drop for PlayCompletion {
    fn drop(&mut self) {
        decrement_pending(&self.pending_jobs, &self.idle_notify);
    }
}

enum PlayerCmd {
    Play {
        generation: u64,
        samples: Vec<f32>,
        sample_rate: u32,
        app: AppHandle,
        completion: Option<PlayCompletion>,
    },
    Stop {
        app: Option<AppHandle>,
    },
}

/// Manages local `sherpa-onnx` TTS caching, external HTTP/VOICEVOX backends,
/// ordered sentence-level streaming synthesis, `rodio` playback with 20 Hz RMS
/// amplitude events (`peekchan://audio-level`), and instant barge-in cancellation.
pub struct TtsManager {
    pub models: ModelManager,
    cached_sherpa: Arc<Mutex<Option<Arc<SherpaTtsEngine>>>>,
    active_generation: Arc<AtomicU64>,
    cancel_synth: Arc<Mutex<Arc<AtomicBool>>>,
    is_speaking: Arc<AtomicBool>,
    pending_jobs: Arc<AtomicU64>,
    idle_notify: Arc<Notify>,
    job_tx: mpsc::UnboundedSender<SpeechJob>,
    player_tx: std_mpsc::Sender<PlayerCmd>,
}

impl TtsManager {
    pub fn new(app_data_dir: &Path) -> Self {
        let models = ModelManager::new(app_data_dir);
        let cached_sherpa: Arc<Mutex<Option<Arc<SherpaTtsEngine>>>> = Arc::new(Mutex::new(None));
        let active_generation = Arc::new(AtomicU64::new(0));
        let cancel_synth = Arc::new(Mutex::new(Arc::new(AtomicBool::new(false))));
        let is_speaking = Arc::new(AtomicBool::new(false));
        let pending_jobs = Arc::new(AtomicU64::new(0));
        let idle_notify = Arc::new(Notify::new());

        let player_tx = spawn_audio_player_thread(
            Arc::clone(&active_generation),
            Arc::clone(&is_speaking),
        );

        let (job_tx, job_rx) = mpsc::unbounded_channel::<SpeechJob>();

        let worker_models_root = app_data_dir.to_path_buf();
        let worker_cache = Arc::clone(&cached_sherpa);
        let worker_gen = Arc::clone(&active_generation);
        let worker_cancel = Arc::clone(&cancel_synth);
        let worker_pending = Arc::clone(&pending_jobs);
        let worker_idle = Arc::clone(&idle_notify);
        let worker_player_tx = player_tx.clone();

        tauri::async_runtime::spawn(async move {
            run_tts_worker(
                job_rx,
                worker_models_root,
                worker_cache,
                worker_gen,
                worker_cancel,
                worker_pending,
                worker_idle,
                worker_player_tx,
            )
            .await;
        });

        Self {
            models,
            cached_sherpa,
            active_generation,
            cancel_synth,
            is_speaking,
            pending_jobs,
            idle_notify,
            job_tx,
            player_tx,
        }
    }

    /// Returns `true` while TTS audio is actively playing (also used for VAD echo suppression).
    pub fn is_speaking(&self) -> bool {
        self.is_speaking.load(Ordering::Relaxed)
    }

    pub fn current_generation(&self) -> u64 {
        self.active_generation.load(Ordering::SeqCst)
    }

    pub fn invalidate_model_cache(&self, model_id: &str) {
        let mut guard = crate::lock_unpoisoned(&self.cached_sherpa);
        if let Some(ref engine) = *guard {
            if engine.model_id == model_id {
                *guard = None;
            }
        }
    }

    /// Immediately stops active playback, cancels any in-progress synthesis, and clears queued sentences.
    pub fn stop_and_clear(&self, app: Option<&AppHandle>) {
        self.active_generation.fetch_add(1, Ordering::SeqCst);
        {
            let mut flag_guard = crate::lock_unpoisoned(&self.cancel_synth);
            flag_guard.store(true, Ordering::SeqCst);
            *flag_guard = Arc::new(AtomicBool::new(false));
        }
        self.is_speaking.store(false, Ordering::SeqCst);
        let _ = self.player_tx.send(PlayerCmd::Stop {
            app: app.cloned(),
        });
        if let Some(a) = app {
            let _ = a.emit("peekchan://audio-level", 0.0_f32);
            let _ = a.emit("peekchan://tts-speaking", false);
        }
        self.idle_notify.notify_waiters();
    }

    /// Enqueues a cleaned sentence for streaming low-latency TTS synthesis & playback.
    pub fn enqueue_sentence(
        &self,
        app: AppHandle,
        voice_cfg: VoiceConfig,
        http_api_key: Option<String>,
        sentence: String,
    ) {
        if voice_cfg.muted || voice_cfg.tts_engine == TtsEngineKind::Muted {
            return;
        }
        let cleaned = sanitize_for_speech(&sentence);
        if cleaned.is_empty() {
            return;
        }

        let generation = self.active_generation.load(Ordering::SeqCst);
        self.pending_jobs.fetch_add(1, Ordering::SeqCst);
        if self
            .job_tx
            .send(SpeechJob {
                generation,
                text: cleaned,
                voice_cfg,
                http_api_key,
                app,
            })
            .is_err()
        {
            self.pending_jobs.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Waits until all queued TTS sentences for `generation` have finished playing (or barge-in occurs).
    pub async fn wait_until_idle(&self, generation: u64) {
        loop {
            if self.active_generation.load(Ordering::SeqCst) != generation {
                return;
            }
            if self.pending_jobs.load(Ordering::SeqCst) == 0 && !self.is_speaking() {
                return;
            }
            tokio::select! {
                _ = self.idle_notify.notified() => {}
                _ = tokio::time::sleep(Duration::from_millis(120)) => {}
            }
        }
    }

    /// Immediately synthesizes and plays a sample phrase for the Voice Settings "Test Voice" button.
    pub async fn test_voice(
        &self,
        app: AppHandle,
        voice_cfg: VoiceConfig,
        http_api_key: Option<String>,
        sample_text: String,
    ) -> Result<TtsTestResult, String> {
        if voice_cfg.tts_engine == TtsEngineKind::Muted {
            return Err("TTS engine is set to Muted. Select Local sherpa-onnx, VOICEVOX, or HTTP TTS first.".to_string());
        }

        let cleaned = sanitize_for_speech(&sample_text);
        if cleaned.is_empty() {
            return Err("Please enter a sample sentence to test.".to_string());
        }

        // Barge-in any current speech
        self.stop_and_clear(Some(&app));
        let generation = self.active_generation.load(Ordering::SeqCst);
        let cancel_flag = crate::lock_unpoisoned(&self.cancel_synth).clone();

        let started = Instant::now();
        let synth = synthesize_with_config(
            &self.models,
            &self.cached_sherpa,
            &voice_cfg,
            http_api_key,
            &cleaned,
            cancel_flag,
        )
        .await
        .map_err(|e| e.to_string())?;
        let synthesis_ms = started.elapsed().as_millis() as u64;

        let samples = apply_anime_voice_dsp(
            &synth.buffer.samples,
            synth.buffer.sample_rate,
            // VOICEVOX already maps pitch via its native pitchScale
            if voice_cfg.tts_engine == TtsEngineKind::Voicevox {
                0.0
            } else {
                voice_cfg.anime_pitch_semitones
            },
            voice_cfg.anime_brightness,
        );
        let duration_ms = ((samples.len() as f64 / synth.buffer.sample_rate.max(1) as f64) * 1000.0)
            .round() as u64;

        self.player_tx
            .send(PlayerCmd::Play {
                generation,
                samples,
                sample_rate: synth.buffer.sample_rate,
                app,
                completion: None,
            })
            .map_err(|_| "Audio playback thread is unavailable".to_string())?;

        Ok(TtsTestResult {
            engine: synth.engine_name,
            voice_used: synth.voice_used,
            language_detected: synth.language_detected.to_string(),
            sample_rate: synth.buffer.sample_rate,
            duration_ms,
            synthesis_ms,
        })
    }

    pub fn get_status(&self, voice_cfg: &VoiceConfig) -> TtsStatusInfo {
        let active_model_installed = self.models.is_model_installed(&voice_cfg.local_model_id);
        let (ready, detail) = if voice_cfg.muted || voice_cfg.tts_engine == TtsEngineKind::Muted {
            (false, "Voice muted".to_string())
        } else {
            match voice_cfg.tts_engine {
                TtsEngineKind::SherpaOnnx => {
                    if active_model_installed {
                        (true, format!("Local • {}", voice_cfg.local_model_id))
                    } else {
                        (
                            false,
                            format!("Download {} in Voice Settings", voice_cfg.local_model_id),
                        )
                    }
                }
                TtsEngineKind::Voicevox => (
                    !voice_cfg.voicevox_url.trim().is_empty(),
                    format!("VOICEVOX #{}", voice_cfg.voicevox_speaker_id),
                ),
                TtsEngineKind::OpenaiCompat => (
                    !voice_cfg.http_tts_url.trim().is_empty(),
                    format!("HTTP • {}", voice_cfg.http_tts_voice),
                ),
                TtsEngineKind::Muted => (false, "Muted".to_string()),
            }
        };

        TtsStatusInfo {
            engine: voice_cfg.tts_engine,
            muted: voice_cfg.muted,
            ready,
            active_model_id: voice_cfg.local_model_id.clone(),
            active_model_installed,
            speaking: self.is_speaking(),
            detail,
        }
    }

    pub fn list_models(&self) -> Vec<TtsModelCatalogEntry> {
        self.models.list_models()
    }
}

struct SynthOutput {
    buffer: AudioBuffer,
    engine_name: String,
    voice_used: String,
    language_detected: &'static str,
}

async fn synthesize_with_config(
    models: &ModelManager,
    cached_sherpa: &Arc<Mutex<Option<Arc<SherpaTtsEngine>>>>,
    voice_cfg: &VoiceConfig,
    http_api_key: Option<String>,
    text: &str,
    cancel_flag: Arc<AtomicBool>,
) -> Result<SynthOutput, TtsError> {
    let opts = TtsOptions::from(voice_cfg);
    match voice_cfg.tts_engine {
        TtsEngineKind::Muted => Err(TtsError::Cancelled),
        TtsEngineKind::SherpaOnnx => {
            let model_id = voice_cfg.local_model_id.clone();
            let model_dir = models.resolve_installed_model_dir(&model_id).ok_or_else(|| {
                TtsError::ModelMissing(format!(
                    "'{}' is not downloaded yet. Open Voice Settings -> Model Manager to download it.",
                    model_id
                ))
            })?;

            // Load or reuse cached SherpaTtsEngine on blocking thread pool
            let engine = {
                let existing = {
                    let guard = crate::lock_unpoisoned(cached_sherpa);
                    guard
                        .as_ref()
                        .filter(|e| e.model_id == model_id && e.model_dir == model_dir)
                        .cloned()
                };
                if let Some(e) = existing {
                    e
                } else {
                    let mid = model_id.clone();
                    let mdir = model_dir.clone();
                    let loaded = tokio::task::spawn_blocking(move || SherpaTtsEngine::load(&mid, &mdir))
                        .await
                        .map_err(|e| TtsError::Init(format!("Model loader panicked: {}", e)))??;
                    let arc = Arc::new(loaded);
                    *crate::lock_unpoisoned(cached_sherpa) = Some(Arc::clone(&arc));
                    arc
                }
            };

            let text_owned = text.to_string();
            let engine_clone = Arc::clone(&engine);
            let (buffer, voice_used, lang) = tokio::task::spawn_blocking(move || {
                engine_clone.synthesize_blocking(&text_owned, &opts, cancel_flag)
            })
            .await
            .map_err(|e| TtsError::Synthesis(format!("Synthesis worker panicked: {}", e)))??;

            Ok(SynthOutput {
                buffer,
                engine_name: format!("sherpa-onnx ({:?})", engine.family),
                voice_used,
                language_detected: lang,
            })
        }
        TtsEngineKind::Voicevox => {
            let engine = VoicevoxTts::new(voice_cfg.voicevox_url.clone(), voice_cfg.voicevox_speaker_id);
            let buffer = engine.synthesize(text, &opts).await?;
            Ok(SynthOutput {
                buffer,
                engine_name: "VOICEVOX".to_string(),
                voice_used: format!("speaker-{}", voice_cfg.voicevox_speaker_id),
                language_detected: detect_sentence_language(text),
            })
        }
        TtsEngineKind::OpenaiCompat => {
            let engine = OpenAiCompatTts::new(
                voice_cfg.http_tts_url.clone(),
                voice_cfg.http_tts_model.clone(),
                voice_cfg.http_tts_voice.clone(),
                http_api_key,
            );
            let buffer = engine.synthesize(text, &opts).await?;
            Ok(SynthOutput {
                buffer,
                engine_name: "OpenAI-Compatible HTTP".to_string(),
                voice_used: voice_cfg.http_tts_voice.clone(),
                language_detected: detect_sentence_language(text),
            })
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_tts_worker(
    mut rx: mpsc::UnboundedReceiver<SpeechJob>,
    app_data_dir: std::path::PathBuf,
    cached_sherpa: Arc<Mutex<Option<Arc<SherpaTtsEngine>>>>,
    active_generation: Arc<AtomicU64>,
    cancel_synth: Arc<Mutex<Arc<AtomicBool>>>,
    pending_jobs: Arc<AtomicU64>,
    idle_notify: Arc<Notify>,
    player_tx: std_mpsc::Sender<PlayerCmd>,
) {
    let models = ModelManager::new(&app_data_dir);
    // Pipeline up to 2 sentences ahead so sentence N+1 synthesizes while sentence N plays,
    // eliminating inter-sentence dead air while keeping memory bounded and barge-in instant.
    let pipeline_slots = Arc::new(Semaphore::new(2));

    while let Some(job) = rx.recv().await {
        if active_generation.load(Ordering::SeqCst) != job.generation {
            decrement_pending(&pending_jobs, &idle_notify);
            continue;
        }

        let Ok(permit) = Arc::clone(&pipeline_slots).acquire_owned().await else {
            decrement_pending(&pending_jobs, &idle_notify);
            break;
        };

        if active_generation.load(Ordering::SeqCst) != job.generation {
            drop(permit);
            decrement_pending(&pending_jobs, &idle_notify);
            continue;
        }

        let cancel_flag = crate::lock_unpoisoned(&cancel_synth).clone();
        let synth_res = synthesize_with_config(
            &models,
            &cached_sherpa,
            &job.voice_cfg,
            job.http_api_key,
            &job.text,
            cancel_flag,
        )
        .await;

        if active_generation.load(Ordering::SeqCst) != job.generation {
            drop(permit);
            decrement_pending(&pending_jobs, &idle_notify);
            continue;
        }

        match synth_res {
            Ok(synth) => {
                let pitch = if job.voice_cfg.tts_engine == TtsEngineKind::Voicevox {
                    0.0
                } else {
                    job.voice_cfg.anime_pitch_semitones
                };
                let brightness = job.voice_cfg.anime_brightness;
                let sr = synth.buffer.sample_rate;
                let samples = tokio::task::spawn_blocking(move || {
                    apply_anime_voice_dsp(&synth.buffer.samples, sr, pitch, brightness)
                })
                .await
                .unwrap_or_default();

                if active_generation.load(Ordering::SeqCst) == job.generation && !samples.is_empty()
                {
                    let completion = PlayCompletion {
                        pending_jobs: Arc::clone(&pending_jobs),
                        idle_notify: Arc::clone(&idle_notify),
                        _permit: permit,
                    };
                    // `PlayCompletion::drop` automatically decrements `pending_jobs` and releases
                    // the pipeline slot once playback finishes (or if the command is dropped on barge-in).
                    let _ = player_tx.send(PlayerCmd::Play {
                        generation: job.generation,
                        samples,
                        sample_rate: sr,
                        app: job.app.clone(),
                        completion: Some(completion),
                    });
                    continue;
                }
            }
            Err(TtsError::Cancelled) => {}
            Err(err) => {
                tracing::warn!("TTS synthesis skipped/failed: {}", err);
                let _ = job.app.emit("peekchan://tts-error", err.to_string());
            }
        }

        drop(permit);
        decrement_pending(&pending_jobs, &idle_notify);
    }
}

fn decrement_pending(pending_jobs: &AtomicU64, idle_notify: &Notify) {
    let prev = pending_jobs.fetch_sub(1, Ordering::SeqCst);
    if prev <= 1 {
        idle_notify.notify_waiters();
    }
}

fn spawn_audio_player_thread(
    active_generation: Arc<AtomicU64>,
    is_speaking: Arc<AtomicBool>,
) -> std_mpsc::Sender<PlayerCmd> {
    let (tx, rx) = std_mpsc::channel::<PlayerCmd>();

    std::thread::Builder::new()
        .name("peekchan-audio-player".to_string())
        .spawn(move || {
            let mut output_stream: Option<(OutputStream, rodio::OutputStreamHandle)> = None;
            let mut pending_cmds: VecDeque<PlayerCmd> = VecDeque::new();

            loop {
                let cmd = match pending_cmds.pop_front() {
                    Some(c) => c,
                    None => match rx.recv() {
                        Ok(c) => c,
                        Err(_) => break,
                    },
                };

                match cmd {
                    PlayerCmd::Stop { app } => {
                        pending_cmds.clear();
                        is_speaking.store(false, Ordering::SeqCst);
                        if let Some(a) = app {
                            let _ = a.emit("peekchan://audio-level", 0.0_f32);
                            let _ = a.emit("peekchan://tts-speaking", false);
                        }
                    }
                    PlayerCmd::Play {
                        generation,
                        samples,
                        sample_rate,
                        app,
                        completion,
                    } => {
                        if active_generation.load(Ordering::SeqCst) != generation {
                            drop(completion);
                            continue;
                        }

                        if output_stream.is_none() {
                            match OutputStream::try_default() {
                                Ok(pair) => output_stream = Some(pair),
                                Err(err) => {
                                    tracing::error!("Failed to open audio output device: {}", err);
                                    let _ = app.emit(
                                        "peekchan://tts-error",
                                        format!("Audio output unavailable: {}", err),
                                    );
                                    drop(completion);
                                    continue;
                                }
                            }
                        }

                        let Some((_, ref handle)) = output_stream else {
                            drop(completion);
                            continue;
                        };

                        let sink = match Sink::try_new(handle) {
                            Ok(s) => s,
                            Err(err) => {
                                tracing::error!("Failed to create rodio Sink: {}", err);
                                // Drop stream so next playback retries device initialization
                                output_stream = None;
                                drop(completion);
                                continue;
                            }
                        };

                        is_speaking.store(true, Ordering::SeqCst);
                        let _ = app.emit("peekchan://tts-speaking", true);

                        let level_bits = Arc::new(AtomicU32::new(0.0_f32.to_bits()));
                        let buf = SamplesBuffer::new(1, sample_rate.max(8000), samples);
                        let tapped = RmsTapSource::new(buf, Arc::clone(&level_bits));
                        sink.append(tapped);

                        let mut last_emitted_level = 0.0_f32;
                        let mut last_level_emit = Instant::now() - Duration::from_millis(50);

                        // Poll playback cleanly so `Stop` or barge-in interrupts within ~25ms
                        // and RMS amplitude events are emitted off the real-time audio thread.
                        loop {
                            if active_generation.load(Ordering::SeqCst) != generation {
                                sink.stop();
                                pending_cmds.clear();
                                break;
                            }
                            loop {
                                match rx.try_recv() {
                                    Ok(PlayerCmd::Stop { .. }) => {
                                        sink.stop();
                                        pending_cmds.clear();
                                        break;
                                    }
                                    Ok(next_play @ PlayerCmd::Play { .. }) => {
                                        pending_cmds.push_back(next_play);
                                    }
                                    Err(_) => break,
                                }
                            }
                            if active_generation.load(Ordering::SeqCst) != generation
                                || sink.empty()
                            {
                                break;
                            }

                            if last_level_emit.elapsed() >= Duration::from_millis(45) {
                                last_level_emit = Instant::now();
                                let lvl = f32::from_bits(level_bits.load(Ordering::Relaxed));
                                if (lvl - last_emitted_level).abs() > 0.006
                                    || (lvl == 0.0 && last_emitted_level != 0.0)
                                {
                                    last_emitted_level = lvl;
                                    let _ = app.emit("peekchan://audio-level", lvl);
                                }
                            }

                            std::thread::sleep(Duration::from_millis(25));
                        }

                        // Drain any newly queued commands from the channel so we can tell if
                        // another sentence in the same generation is ready back-to-back.
                        while let Ok(next_cmd) = rx.try_recv() {
                            match next_cmd {
                                PlayerCmd::Stop { .. } => {
                                    pending_cmds.clear();
                                    break;
                                }
                                next_play @ PlayerCmd::Play { .. } => {
                                    pending_cmds.push_back(next_play);
                                }
                            }
                        }

                        let has_next_same_gen = matches!(
                            pending_cmds.front(),
                            Some(PlayerCmd::Play {
                                generation: next_gen,
                                ..
                            }) if *next_gen == generation
                                && active_generation.load(Ordering::SeqCst) == generation
                        );

                        drop(completion);

                        if !has_next_same_gen {
                            is_speaking.store(false, Ordering::SeqCst);
                            let _ = app.emit("peekchan://audio-level", 0.0_f32);
                            let _ = app.emit("peekchan://tts-speaking", false);
                        }
                    }
                }
            }
        })
        .expect("Failed to spawn audio player thread");

    tx
}

/// Custom `rodio::Source` wrapper that taps live mono PCM samples and writes smoothed
/// RMS amplitude (`0.0..=1.0`) to a lock-free `AtomicU32` (never doing IPC/locks on the audio thread).
struct RmsTapSource<S>
where
    S: Source<Item = f32>,
{
    inner: S,
    level_bits: Arc<AtomicU32>,
    window_samples: usize,
    accum_sq: f32,
    count: usize,
    smoothed: f32,
}

impl<S> RmsTapSource<S>
where
    S: Source<Item = f32>,
{
    fn new(inner: S, level_bits: Arc<AtomicU32>) -> Self {
        // ~50ms window => 20 Hz amplitude updates
        let sr = inner.sample_rate().max(8000) as usize;
        let channels = inner.channels().max(1) as usize;
        let window_samples = ((sr * channels) / 20).max(256);
        Self {
            inner,
            level_bits,
            window_samples,
            accum_sq: 0.0,
            count: 0,
            smoothed: 0.0,
        }
    }
}

impl<S> Iterator for RmsTapSource<S>
where
    S: Source<Item = f32>,
{
    type Item = f32;

    fn next(&mut self) -> Option<Self::Item> {
        let sample = self.inner.next()?;
        self.accum_sq += sample * sample;
        self.count += 1;

        if self.count >= self.window_samples {
            let rms = (self.accum_sq / self.count as f32).sqrt();
            // Boost speech RMS (typically 0.05..0.28) into an expressive 0.0..1.0 animation curve
            let normalized = (rms * 3.8).clamp(0.0, 1.0);
            self.smoothed = self.smoothed * 0.35 + normalized * 0.65;
            self.level_bits
                .store(self.smoothed.to_bits(), Ordering::Relaxed);
            self.accum_sq = 0.0;
            self.count = 0;
        }

        Some(sample)
    }
}

impl<S> Source for RmsTapSource<S>
where
    S: Source<Item = f32>,
{
    fn current_frame_len(&self) -> Option<usize> {
        self.inner.current_frame_len()
    }

    fn channels(&self) -> u16 {
        self.inner.channels()
    }

    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }
}

/// Cleans stray markdown/symbols that sound unnatural when spoken aloud.
pub fn sanitize_for_speech(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '*' | '`' | '#' | '_' | '\0' => {}
            _ => out.push(ch),
        }
    }
    let trimmed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    // Skip chunks containing only punctuation/emoji with zero alphanumeric characters
    if trimmed.chars().any(|c| c.is_alphanumeric()) {
        trimmed
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_markdown_noise_for_speech() {
        assert_eq!(
            sanitize_for_speech("**Hello** `world`! #nice"),
            "Hello world! nice"
        );
        assert_eq!(sanitize_for_speech("... !!!"), "");
    }

    #[test]
    fn rms_tap_source_updates_atomic_level_without_blocking() {
        let samples = vec![0.25_f32; 2400]; // 100ms at 24 kHz (2 windows of 1200 samples)
        let buf = SamplesBuffer::new(1, 24_000, samples);
        let level_bits = Arc::new(AtomicU32::new(0.0_f32.to_bits()));
        let mut tapped = RmsTapSource::new(buf, Arc::clone(&level_bits));

        let drained: Vec<f32> = tapped.by_ref().collect();
        assert_eq!(drained.len(), 2400);

        let level = f32::from_bits(level_bits.load(Ordering::Relaxed));
        assert!(
            level > 0.5 && level <= 1.0,
            "Expected boosted RMS level in (0.5, 1.0], got {}",
            level
        );
    }
}
