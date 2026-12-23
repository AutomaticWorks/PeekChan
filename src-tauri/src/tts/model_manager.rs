use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bzip2::read::MultiBzDecoder;
use flate2::read::MultiGzDecoder;
use futures_util::StreamExt;
use reqwest::header::RANGE;
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tar::Archive;
use tauri::{AppHandle, Emitter};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TtsModelFamily {
    Kokoro,
    Pocket,
    Supertonic,
    Kitten,
    Matcha,
    Vits,
    Zipvoice,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TtsModelCatalogEntry {
    pub id: String,
    pub name: String,
    pub family: TtsModelFamily,
    pub description: String,
    pub languages: Vec<String>,
    pub size_mb: u32,
    pub license_name: String,
    pub license_notice: String,
    pub requires_license_ack: bool,
    pub supports_voice_cloning: bool,
    pub is_default: bool,
    pub is_custom: bool,
    pub download_url: Option<String>,
    /// Optional pinned SHA-256 hex digest verified during download.
    pub expected_sha256: Option<String>,
    pub installed: bool,
    pub installed_path: Option<String>,
    pub verified_sha256: Option<String>,
    pub installed_size_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelDownloadProgressPayload {
    pub model_id: String,
    /// One of `"downloading"`, `"verifying"`, `"extracting"`, `"completed"`, `"cancelled"`, `"error"`.
    pub status: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: f32,
    pub speed_bps: u64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct InstalledModelMeta {
    pub id: String,
    pub name: String,
    pub family: TtsModelFamily,
    pub is_custom: bool,
    pub sha256: Option<String>,
    pub installed_at: String,
}

struct BuiltinSpec {
    id: &'static str,
    name: &'static str,
    family: TtsModelFamily,
    description: &'static str,
    languages: &'static [&'static str],
    size_mb: u32,
    license_name: &'static str,
    license_notice: &'static str,
    requires_license_ack: bool,
    supports_voice_cloning: bool,
    is_default: bool,
    download_url: &'static str,
    /// Optional extra files `(filename, url)` fetched into the resolved model root after extraction
    /// (for example, `lexicon-en-us.txt` required by Kitten TTS under `sherpa-onnx` v2+).
    companion_files: &'static [(&'static str, &'static str)],
    expected_sha256: Option<&'static str>,
}

const BUILTIN_TTS_MODELS: &[BuiltinSpec] = &[
    BuiltinSpec {
        id: "kokoro-multi-lang-v1_0",
        name: "Kokoro-82M Multilingual (Default)",
        family: TtsModelFamily::Kokoro,
        description: "53 high-quality CPU voices across EN, JA, ZH, ES, FR, HI, IT, and PT with automatic language-to-anime-voice routing.",
        languages: &["EN", "JA", "ZH", "ES", "FR", "HI", "IT", "PT"],
        size_mb: 334,
        license_name: "Apache-2.0",
        license_notice: "Kokoro-82M weights are licensed under the Apache License 2.0 (free for personal & commercial open-source use).",
        requires_license_ack: false,
        supports_voice_cloning: false,
        is_default: true,
        download_url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/kokoro-multi-lang-v1_0.tar.bz2",
        companion_files: &[],
        expected_sha256: None,
    },
    BuiltinSpec {
        id: "pocket-tts-int8",
        name: "Pocket TTS 100M (Voice Cloning)",
        family: TtsModelFamily::Pocket,
        description: "CPU-friendly zero-shot voice cloning! Upload any 5–10 second clean .wav anime girl clip and PeekChan clones that voice locally.",
        languages: &["EN", "Zero-Shot Clone"],
        size_mb: 94,
        license_name: "CC-BY-4.0",
        license_notice: "Kyutai Pocket TTS ONNX weights are distributed under CC-BY-4.0 (attribution required). Only clone voices you have rights to use.",
        requires_license_ack: true,
        supports_voice_cloning: true,
        is_default: false,
        download_url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/sherpa-onnx-pocket-tts-int8-2026-01-26.tar.bz2",
        companion_files: &[],
        expected_sha256: None,
    },
    BuiltinSpec {
        id: "supertonic-3-tts-int8",
        name: "Supertonic 3 Multilingual (31 Languages)",
        family: TtsModelFamily::Supertonic,
        description: "Ultra-fast int8 multilingual CPU model covering 31 languages including Vietnamese, Japanese, Korean, French, German, and English.",
        languages: &["VI", "EN", "JA", "KO", "ZH", "FR", "DE", "ES", "+23 more"],
        size_mb: 123,
        license_name: "OpenRAIL-M",
        license_notice: "IMPORTANT: Supertonic 3 model weights are governed by the OpenRAIL-M license, which includes responsible-AI use restrictions. Review and accept the OpenRAIL-M terms before downloading.",
        requires_license_ack: true,
        supports_voice_cloning: false,
        is_default: false,
        download_url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/sherpa-onnx-supertonic-3-tts-int8-2026-05-11.tar.bz2",
        companion_files: &[],
        expected_sha256: None,
    },
    BuiltinSpec {
        id: "kitten-mini-en-v0_8",
        name: "Kitten TTS Mini v0.8 (Ultra-Light)",
        family: TtsModelFamily::Kitten,
        description: "Compact 82M-parameter ONNX voice model with crisp English delivery and minimal RAM footprint.",
        languages: &["EN"],
        size_mb: 70,
        license_name: "Apache-2.0",
        license_notice: "Kitten TTS weights are released under the Apache License 2.0.",
        requires_license_ack: false,
        supports_voice_cloning: false,
        is_default: false,
        download_url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/kitten-mini-en-v0_8.tar.bz2",
        companion_files: &[(
            "lexicon-en-us.txt",
            "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/lexicon-en-us.txt",
        )],
        expected_sha256: None,
    },
];

/// Manages local TTS model downloads, SHA-256 verification, archive extraction,
/// custom ONNX drop-in folder auto-detection, and reference `.wav` voice-clone clips.
pub struct ModelManager {
    tts_root: PathBuf,
    clones_root: PathBuf,
    active_downloads: Arc<Mutex<HashMap<String, CancellationToken>>>,
}

impl ModelManager {
    pub fn new(app_data_dir: &Path) -> Self {
        let tts_root = app_data_dir.join("models").join("tts");
        let clones_root = app_data_dir.join("voice_clones");
        let _ = fs::create_dir_all(&tts_root);
        let _ = fs::create_dir_all(&clones_root);
        Self {
            tts_root,
            clones_root,
            active_downloads: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn tts_root(&self) -> &Path {
        &self.tts_root
    }

    pub fn model_dir(&self, model_id: &str) -> PathBuf {
        self.tts_root.join(sanitize_model_id(model_id))
    }

    /// Resolves the actual directory containing the ONNX model files (handles archives
    /// that wrap their files in a single top-level subdirectory).
    pub fn resolve_installed_model_dir(&self, model_id: &str) -> Option<PathBuf> {
        let base = self.model_dir(model_id);
        if !base.exists() || !base.is_dir() {
            return None;
        }
        resolve_model_root(&base)
    }

    /// Lists all curated catalog models plus any user-imported custom ONNX folders.
    pub fn list_models(&self) -> Vec<TtsModelCatalogEntry> {
        let mut entries = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();

        for spec in BUILTIN_TTS_MODELS {
            seen_ids.insert(spec.id.to_string());
            let dir = self.model_dir(spec.id);
            let resolved = resolve_model_root(&dir);
            let installed = resolved.is_some();
            let meta = read_installed_meta(&dir);
            let installed_size_bytes = if installed {
                Some(dir_size_bytes(&dir))
            } else {
                None
            };

            entries.push(TtsModelCatalogEntry {
                id: spec.id.to_string(),
                name: spec.name.to_string(),
                family: spec.family,
                description: spec.description.to_string(),
                languages: spec.languages.iter().map(|s| s.to_string()).collect(),
                size_mb: spec.size_mb,
                license_name: spec.license_name.to_string(),
                license_notice: spec.license_notice.to_string(),
                requires_license_ack: spec.requires_license_ack,
                supports_voice_cloning: spec.supports_voice_cloning,
                is_default: spec.is_default,
                is_custom: false,
                download_url: Some(spec.download_url.to_string()),
                expected_sha256: spec.expected_sha256.map(|s| s.to_string()),
                installed,
                installed_path: resolved.map(|p| p.to_string_lossy().to_string()),
                verified_sha256: meta.and_then(|m| m.sha256),
                installed_size_bytes,
            });
        }

        // Scan for any custom drop-in folders inside `<app_data_dir>/models/tts/`
        if let Ok(read_dir) = fs::read_dir(&self.tts_root) {
            let mut custom_dirs: Vec<PathBuf> = read_dir
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            custom_dirs.sort();

            for dir in custom_dirs {
                let Some(folder_name) = dir.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if seen_ids.contains(folder_name) || folder_name.starts_with('.') {
                    continue;
                }
                let Some(resolved) = resolve_model_root(&dir) else {
                    continue;
                };
                let Some(detected_family) = detect_model_family(&resolved) else {
                    continue;
                };
                let meta = read_installed_meta(&dir);
                let size_bytes = dir_size_bytes(&dir);
                let size_mb = ((size_bytes as f64) / (1024.0 * 1024.0)).ceil() as u32;
                let display_name = meta
                    .as_ref()
                    .map(|m| m.name.clone())
                    .unwrap_or_else(|| format!("Custom: {}", folder_name));

                entries.push(TtsModelCatalogEntry {
                    id: folder_name.to_string(),
                    name: display_name,
                    family: detected_family,
                    description: format!(
                        "Custom local drop-in ONNX model (auto-detected {:?} family).",
                        detected_family
                    ),
                    languages: vec!["Custom".to_string()],
                    size_mb: size_mb.max(1),
                    license_name: "User-Provided".to_string(),
                    license_notice: "Imported locally by user.".to_string(),
                    requires_license_ack: false,
                    supports_voice_cloning: matches!(
                        detected_family,
                        TtsModelFamily::Pocket | TtsModelFamily::Zipvoice
                    ),
                    is_default: false,
                    is_custom: true,
                    download_url: None,
                    expected_sha256: None,
                    installed: true,
                    installed_path: Some(resolved.to_string_lossy().to_string()),
                    verified_sha256: meta.and_then(|m| m.sha256),
                    installed_size_bytes: Some(size_bytes),
                });
            }
        }

        entries
    }

    pub fn is_model_installed(&self, model_id: &str) -> bool {
        self.resolve_installed_model_dir(model_id).is_some()
    }

    /// Starts an asynchronous download, SHA-256 check, and archive extraction for a catalog model.
    pub fn start_download(&self, app: AppHandle, model_id: String) -> Result<(), String> {
        let spec = BUILTIN_TTS_MODELS
            .iter()
            .find(|s| s.id == model_id)
            .ok_or_else(|| format!("Unknown TTS model '{}'", model_id))?;

        let cancel = CancellationToken::new();
        {
            let mut active = crate::lock_unpoisoned(&self.active_downloads);
            if active.contains_key(&model_id) {
                return Err(format!("Model '{}' is already downloading", model_id));
            }
            active.insert(model_id.clone(), cancel.clone());
        }

        let active_map = Arc::clone(&self.active_downloads);
        let tts_root = self.tts_root.clone();
        let target_dir = self.model_dir(spec.id);
        let url = spec.download_url.to_string();
        let companion_files: Vec<(String, String)> = spec
            .companion_files
            .iter()
            .map(|(f, u)| ((*f).to_string(), (*u).to_string()))
            .collect();
        let expected_sha256 = spec.expected_sha256.map(|s| s.to_string());
        let id = spec.id.to_string();
        let name = spec.name.to_string();
        let family = spec.family;

        tauri::async_runtime::spawn(async move {
            let app_progress = app.clone();
            let res = run_download_and_extract(
                &tts_root,
                &target_dir,
                &id,
                &name,
                family,
                &url,
                &companion_files,
                expected_sha256.as_deref(),
                cancel.clone(),
                move |payload| emit_progress(&app_progress, payload),
            )
            .await;

            crate::lock_unpoisoned(&active_map).remove(&id);

            match res {
                Ok(sha256) => {
                    emit_progress(
                        &app,
                        ModelDownloadProgressPayload {
                            model_id: id.clone(),
                            status: "completed".to_string(),
                            downloaded_bytes: 0,
                            total_bytes: None,
                            percent: 100.0,
                            speed_bps: 0,
                            message: format!(
                                "Installed and verified (SHA-256: {}…)",
                                &sha256[..12.min(sha256.len())]
                            ),
                        },
                    );
                    let _ = app.emit("peekchan://tts-models-updated", ());
                }
                Err(DownloadErr::Cancelled) => {
                    emit_progress(
                        &app,
                        ModelDownloadProgressPayload {
                            model_id: id,
                            status: "cancelled".to_string(),
                            downloaded_bytes: 0,
                            total_bytes: None,
                            percent: 0.0,
                            speed_bps: 0,
                            message: "Download cancelled.".to_string(),
                        },
                    );
                }
                Err(DownloadErr::Failed(msg)) => {
                    tracing::error!("Model download failed for {}: {}", id, msg);
                    emit_progress(
                        &app,
                        ModelDownloadProgressPayload {
                            model_id: id,
                            status: "error".to_string(),
                            downloaded_bytes: 0,
                            total_bytes: None,
                            percent: 0.0,
                            speed_bps: 0,
                            message: msg,
                        },
                    );
                }
            }
        });

        Ok(())
    }

    pub fn cancel_download(&self, model_id: &str) -> bool {
        if let Some(token) = crate::lock_unpoisoned(&self.active_downloads).get(model_id) {
            token.cancel();
            true
        } else {
            false
        }
    }

    pub fn delete_model(&self, model_id: &str) -> Result<(), String> {
        self.cancel_download(model_id);
        let dir = self.model_dir(model_id);
        if dir.exists() {
            fs::remove_dir_all(&dir)
                .map_err(|e| format!("Failed to delete model '{}': {}", model_id, e))?;
        }
        Ok(())
    }

    /// Imports a user-selected local folder containing ONNX TTS model files
    /// (Piper, VITS, Matcha, Kokoro, Kitten, Pocket, Supertonic, or ZipVoice)
    /// into `<app_data_dir>/models/tts/custom-<slug>/`.
    pub fn import_custom_model_folder(
        &self,
        source_dir: &Path,
        display_name: Option<&str>,
    ) -> Result<TtsModelCatalogEntry, String> {
        if !source_dir.exists() || !source_dir.is_dir() {
            return Err("Selected path is not a valid folder".to_string());
        }
        let resolved_src = resolve_model_root(source_dir).ok_or_else(|| {
            "No supported ONNX TTS model files (.onnx + tokens/config) found in this folder."
                .to_string()
        })?;
        let family = detect_model_family(&resolved_src).ok_or_else(|| {
            "Could not auto-detect TTS model family (expected Kokoro, Pocket, Supertonic, Kitten, Matcha, VITS, or ZipVoice files).".to_string()
        })?;

        let raw_name = display_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                source_dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "custom-tts".to_string());

        let base_slug = format!("custom-{}", sanitize_model_id(&raw_name));
        let mut id = base_slug.clone();
        let mut suffix = 2_u32;
        while self.model_dir(&id).exists() {
            id = format!("{}-{}", base_slug, suffix);
            suffix += 1;
        }

        let dest_dir = self.model_dir(&id);
        copy_dir_recursive(&resolved_src, &dest_dir)
            .map_err(|e| format!("Failed to copy custom model folder: {}", e))?;

        let meta = InstalledModelMeta {
            id: id.clone(),
            name: raw_name,
            family,
            is_custom: true,
            sha256: None,
            installed_at: chrono::Utc::now().to_rfc3339(),
        };
        write_installed_meta(&dest_dir, &meta)?;

        self.list_models()
            .into_iter()
            .find(|m| m.id == id)
            .ok_or_else(|| "Imported model could not be reloaded".to_string())
    }

    /// Validates and copies a user-provided `.wav` reference clip into `<app_data_dir>/voice_clones/`
    /// so Pocket TTS / ZipVoice can safely clone from it even if the original file moves.
    pub fn import_clone_wav(&self, source_wav: &Path) -> Result<String, String> {
        if !source_wav.exists() || !source_wav.is_file() {
            return Err("Selected WAV file does not exist".to_string());
        }
        // Validate readable WAV via hound
        let reader = hound::WavReader::open(source_wav)
            .map_err(|e| format!("Invalid WAV file (please select a clean PCM/Float .wav clip): {}", e))?;
        let spec = reader.spec();
        if spec.sample_rate < 8000 {
            return Err(format!(
                "WAV sample rate ({} Hz) is too low; use 16 kHz–48 kHz.",
                spec.sample_rate
            ));
        }

        fs::create_dir_all(&self.clones_root)
            .map_err(|e| format!("Failed to create voice_clones directory: {}", e))?;

        let stem = source_wav
            .file_stem()
            .and_then(|s| s.to_str())
            .map(sanitize_model_id)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "voice_clone".to_string());
        let dest = self
            .clones_root
            .join(format!("{}-{}.wav", stem, &uuid::Uuid::new_v4().to_string()[..6]));
        fs::copy(source_wav, &dest)
            .map_err(|e| format!("Failed to save reference WAV clip: {}", e))?;

        Ok(dest.to_string_lossy().to_string())
    }
}

enum DownloadErr {
    Cancelled,
    Failed(String),
}

const MAX_DOWNLOAD_ATTEMPTS: usize = 3;

fn build_download_client() -> Result<Client, DownloadErr> {
    Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .user_agent(concat!(
            "PeekChan/",
            env!("CARGO_PKG_VERSION"),
            " (https://github.com/Khangle272/PeekChan)"
        ))
        .build()
        .map_err(|e| DownloadErr::Failed(e.to_string()))
}

fn is_retryable_status(status: StatusCode) -> bool {
    status == StatusCode::TOO_MANY_REQUESTS
        || status == StatusCode::REQUEST_TIMEOUT
        || status.is_server_error()
}

/// Downloads `url` to `dest_path` with automatic retry and HTTP `Range` resume on transient
/// network drops or 5xx/429 responses. Returns `(downloaded_bytes, total_bytes)`.
#[allow(clippy::too_many_arguments)]
async fn download_file_with_resume<F>(
    client: &Client,
    url: &str,
    dest_path: &Path,
    model_id: &str,
    label: &str,
    percent_start: f32,
    percent_span: f32,
    cancel: &CancellationToken,
    on_progress: &F,
) -> Result<(u64, Option<u64>), DownloadErr>
where
    F: Fn(ModelDownloadProgressPayload),
{
    let mut downloaded: u64 = 0;
    let mut expected_total: Option<u64> = None;
    let started = Instant::now();
    let mut last_emit = Instant::now() - Duration::from_secs(1);

    for attempt in 1..=MAX_DOWNLOAD_ATTEMPTS {
        if cancel.is_cancelled() {
            let _ = fs::remove_file(dest_path);
            return Err(DownloadErr::Cancelled);
        }

        let mut req = client.get(url);
        if downloaded > 0 {
            req = req.header(RANGE, format!("bytes={}-", downloaded));
        }

        let resp_res = tokio::select! {
            _ = cancel.cancelled() => {
                let _ = fs::remove_file(dest_path);
                return Err(DownloadErr::Cancelled);
            }
            r = req.send() => r,
        };

        let resp = match resp_res {
            Ok(r) => r,
            Err(e) => {
                if attempt < MAX_DOWNLOAD_ATTEMPTS {
                    on_progress(ModelDownloadProgressPayload {
                        model_id: model_id.to_string(),
                        status: "downloading".to_string(),
                        downloaded_bytes: downloaded,
                        total_bytes: expected_total,
                        percent: percent_start,
                        speed_bps: 0,
                        message: format!(
                            "Connection hiccup for {}, retrying ({}/{})…",
                            label,
                            attempt + 1,
                            MAX_DOWNLOAD_ATTEMPTS
                        ),
                    });
                    tokio::select! {
                        _ = cancel.cancelled() => {
                            let _ = fs::remove_file(dest_path);
                            return Err(DownloadErr::Cancelled);
                        }
                        _ = tokio::time::sleep(Duration::from_secs(attempt as u64 * 2)) => {}
                    }
                    continue;
                }
                let _ = fs::remove_file(dest_path);
                let msg = if e.is_connect() || e.is_timeout() {
                    format!(
                        "You appear to be offline or the model host is unreachable ({}). Check your internet connection and retry.",
                        e
                    )
                } else {
                    format!("Download request failed: {}", e)
                };
                return Err(DownloadErr::Failed(msg));
            }
        };

        let status = resp.status();
        if !status.is_success() {
            if is_retryable_status(status) && attempt < MAX_DOWNLOAD_ATTEMPTS {
                tokio::select! {
                    _ = cancel.cancelled() => {
                        let _ = fs::remove_file(dest_path);
                        return Err(DownloadErr::Cancelled);
                    }
                    _ = tokio::time::sleep(Duration::from_secs(attempt as u64 * 2)) => {}
                }
                continue;
            }
            let _ = fs::remove_file(dest_path);
            return Err(DownloadErr::Failed(format!(
                "Model host returned HTTP {} for {}",
                status, url
            )));
        }

        let mut file = if status == StatusCode::PARTIAL_CONTENT && downloaded > 0 {
            if expected_total.is_none() {
                expected_total = resp.content_length().map(|rem| downloaded + rem);
            }
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(dest_path)
                .map_err(|e| DownloadErr::Failed(format!("Failed to reopen temp file: {}", e)))?
        } else {
            downloaded = 0;
            expected_total = resp.content_length();
            File::create(dest_path)
                .map_err(|e| DownloadErr::Failed(format!("Failed to create temp archive: {}", e)))?
        };

        let mut stream = resp.bytes_stream();
        let mut stream_err: Option<String> = None;

        while let Some(item) = tokio::select! {
            _ = cancel.cancelled() => {
                drop(file);
                let _ = fs::remove_file(dest_path);
                return Err(DownloadErr::Cancelled);
            }
            next = stream.next() => next,
        } {
            let chunk = match item {
                Ok(c) => c,
                Err(e) => {
                    stream_err = Some(format!("Network error while downloading: {}", e));
                    break;
                }
            };
            if let Err(e) = file.write_all(&chunk) {
                drop(file);
                let _ = fs::remove_file(dest_path);
                return Err(DownloadErr::Failed(format!("Disk write error: {}", e)));
            }
            downloaded += chunk.len() as u64;

            if last_emit.elapsed() >= Duration::from_millis(180) {
                last_emit = Instant::now();
                let elapsed = started.elapsed().as_secs_f64().max(0.05);
                let speed_bps = (downloaded as f64 / elapsed) as u64;
                let frac = expected_total
                    .map(|t| if t > 0 { (downloaded as f32 / t as f32).clamp(0.0, 1.0) } else { 0.0 })
                    .unwrap_or(0.0);
                let percent = percent_start + frac * percent_span;
                on_progress(ModelDownloadProgressPayload {
                    model_id: model_id.to_string(),
                    status: "downloading".to_string(),
                    downloaded_bytes: downloaded,
                    total_bytes: expected_total,
                    percent,
                    speed_bps,
                    message: format!(
                        "Downloading {} ({:.1} MB{})…",
                        label,
                        downloaded as f64 / (1024.0 * 1024.0),
                        expected_total
                            .map(|t| format!(" / {:.1} MB", t as f64 / (1024.0 * 1024.0)))
                            .unwrap_or_default()
                    ),
                });
            }
        }

        if let Err(e) = file.flush() {
            drop(file);
            let _ = fs::remove_file(dest_path);
            return Err(DownloadErr::Failed(format!("Flush error: {}", e)));
        }
        drop(file);

        if let Some(err_msg) = stream_err {
            if attempt < MAX_DOWNLOAD_ATTEMPTS {
                on_progress(ModelDownloadProgressPayload {
                    model_id: model_id.to_string(),
                    status: "downloading".to_string(),
                    downloaded_bytes: downloaded,
                    total_bytes: expected_total,
                    percent: percent_start,
                    speed_bps: 0,
                    message: format!(
                        "Download interrupted for {}, resuming ({}/{})…",
                        label,
                        attempt + 1,
                        MAX_DOWNLOAD_ATTEMPTS
                    ),
                });
                tokio::select! {
                    _ = cancel.cancelled() => {
                        let _ = fs::remove_file(dest_path);
                        return Err(DownloadErr::Cancelled);
                    }
                    _ = tokio::time::sleep(Duration::from_secs(attempt as u64 * 2)) => {}
                }
                continue;
            }
            let _ = fs::remove_file(dest_path);
            return Err(DownloadErr::Failed(err_msg));
        }

        if let Some(total) = expected_total {
            if downloaded < total {
                if attempt < MAX_DOWNLOAD_ATTEMPTS {
                    tokio::select! {
                        _ = cancel.cancelled() => {
                            let _ = fs::remove_file(dest_path);
                            return Err(DownloadErr::Cancelled);
                        }
                        _ = tokio::time::sleep(Duration::from_secs(attempt as u64 * 2)) => {}
                    }
                    continue;
                }
                let _ = fs::remove_file(dest_path);
                return Err(DownloadErr::Failed(format!(
                    "Incomplete download for {}: received {} of {} bytes",
                    label, downloaded, total
                )));
            }
        }

        return Ok((downloaded, expected_total));
    }

    let _ = fs::remove_file(dest_path);
    Err(DownloadErr::Failed(format!(
        "Download failed for {} after {} attempts",
        label, MAX_DOWNLOAD_ATTEMPTS
    )))
}

#[allow(clippy::too_many_arguments)]
async fn run_download_and_extract<F>(
    tts_root: &Path,
    target_dir: &Path,
    model_id: &str,
    model_name: &str,
    family: TtsModelFamily,
    url: &str,
    companion_files: &[(String, String)],
    expected_sha256: Option<&str>,
    cancel: CancellationToken,
    on_progress: F,
) -> Result<String, DownloadErr>
where
    F: Fn(ModelDownloadProgressPayload),
{
    fs::create_dir_all(tts_root)
        .map_err(|e| DownloadErr::Failed(format!("Failed to create models dir: {}", e)))?;

    let tmp_ext = if url.ends_with(".tar.bz2") {
        "tar.bz2"
    } else if url.ends_with(".tar.gz") || url.ends_with(".tgz") {
        "tar.gz"
    } else if url.ends_with(".zip") {
        "zip"
    } else {
        "bin"
    };
    let archive_path = tts_root.join(format!(".{}.download.{}", model_id, tmp_ext));
    let stage_dir = tts_root.join(format!(".{}.staging", model_id));
    let _ = fs::remove_file(&archive_path);
    let _ = remove_dir_all_with_retry(&stage_dir);

    on_progress(ModelDownloadProgressPayload {
        model_id: model_id.to_string(),
        status: "downloading".to_string(),
        downloaded_bytes: 0,
        total_bytes: None,
        percent: 0.0,
        speed_bps: 0,
        message: format!("Connecting to model host for {}…", model_name),
    });

    let client = build_download_client()?;
    let main_span = if companion_files.is_empty() { 88.0 } else { 80.0 };
    let (downloaded, total_bytes) = download_file_with_resume(
        &client,
        url,
        &archive_path,
        model_id,
        model_name,
        0.0,
        main_span,
        &cancel,
        &on_progress,
    )
    .await?;

    // SHA-256 verification
    on_progress(ModelDownloadProgressPayload {
        model_id: model_id.to_string(),
        status: "verifying".to_string(),
        downloaded_bytes: downloaded,
        total_bytes,
        percent: 90.0,
        speed_bps: 0,
        message: "Verifying SHA-256 checksum…".to_string(),
    });

    let hash_path = archive_path.clone();
    let computed_sha256 = tokio::task::spawn_blocking(move || sha256_file(&hash_path))
        .await
        .map_err(|e| DownloadErr::Failed(format!("Checksum task panicked: {}", e)))?
        .map_err(|e| {
            let _ = fs::remove_file(&archive_path);
            DownloadErr::Failed(format!("Failed to verify checksum: {}", e))
        })?;

    if let Some(expected) = expected_sha256 {
        if !computed_sha256.eq_ignore_ascii_case(expected.trim()) {
            let _ = fs::remove_file(&archive_path);
            return Err(DownloadErr::Failed(format!(
                "SHA-256 mismatch! Expected {}, got {}",
                expected, computed_sha256
            )));
        }
    }

    if cancel.is_cancelled() {
        let _ = fs::remove_file(&archive_path);
        return Err(DownloadErr::Cancelled);
    }

    // Extract archive on blocking thread pool
    on_progress(ModelDownloadProgressPayload {
        model_id: model_id.to_string(),
        status: "extracting".to_string(),
        downloaded_bytes: downloaded,
        total_bytes,
        percent: 92.0,
        speed_bps: 0,
        message: "Extracting model archive…".to_string(),
    });

    let archive_clone = archive_path.clone();
    let stage_clone = stage_dir.clone();
    let ext_owned = tmp_ext.to_string();
    let extract_res = tokio::task::spawn_blocking(move || {
        fs::create_dir_all(&stage_clone)?;
        match ext_owned.as_str() {
            "tar.bz2" => extract_tar_bz2(&archive_clone, &stage_clone),
            "tar.gz" => extract_tar_gz(&archive_clone, &stage_clone),
            "zip" => extract_zip(&archive_clone, &stage_clone),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Unsupported archive format",
            )),
        }
    })
    .await
    .map_err(|e| DownloadErr::Failed(format!("Extraction task panicked: {}", e)))?;

    let _ = fs::remove_file(&archive_path);

    if let Err(err) = extract_res {
        let _ = remove_dir_all_with_retry(&stage_dir);
        return Err(DownloadErr::Failed(format!(
            "Failed to extract archive: {}",
            err
        )));
    }

    let Some(resolved_stage_root) = resolve_model_root(&stage_dir) else {
        let _ = remove_dir_all_with_retry(&stage_dir);
        return Err(DownloadErr::Failed(
            "Extracted archive did not contain valid ONNX model files.".to_string(),
        ));
    };

    // Fetch any required companion files (e.g. English lexicon for Kitten TTS on sherpa-onnx v2+)
    if !companion_files.is_empty() {
        let step_span = 5.0 / companion_files.len() as f32;
        for (idx, (filename, companion_url)) in companion_files.iter().enumerate() {
            let dest_file = resolved_stage_root.join(filename);
            if dest_file.exists() {
                continue;
            }
            let start_pct = 93.0 + (idx as f32) * step_span;
            if let Err(err) = download_file_with_resume(
                &client,
                companion_url,
                &dest_file,
                model_id,
                filename,
                start_pct,
                step_span,
                &cancel,
                &on_progress,
            )
            .await
            {
                let _ = remove_dir_all_with_retry(&stage_dir);
                return Err(err);
            }
        }
    }

    // Move staged directory into final model directory (with Windows AV/indexer lock retry)
    let stage_for_move = stage_dir.clone();
    let target_for_move = target_dir.to_path_buf();
    let move_res = tokio::task::spawn_blocking(move || {
        finalize_staged_dir(&stage_for_move, &target_for_move)
    })
    .await
    .map_err(|e| DownloadErr::Failed(format!("Finalize task panicked: {}", e)))?;

    if let Err(e) = move_res {
        let _ = remove_dir_all_with_retry(&stage_dir);
        return Err(DownloadErr::Failed(format!(
            "Failed to finalize model install: {}",
            e
        )));
    }

    let meta = InstalledModelMeta {
        id: model_id.to_string(),
        name: model_name.to_string(),
        family,
        is_custom: false,
        sha256: Some(computed_sha256.clone()),
        installed_at: chrono::Utc::now().to_rfc3339(),
    };
    let _ = write_installed_meta(target_dir, &meta);

    Ok(computed_sha256)
}

fn sha256_file(path: &Path) -> io::Result<String> {
    let file = File::open(path)?;
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_lower(&hasher.finalize()))
}

fn remove_dir_all_with_retry(dir: &Path) -> io::Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    let mut last_err = None;
    for attempt in 0..8 {
        match fs::remove_dir_all(dir) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                std::thread::sleep(Duration::from_millis(80 * (attempt + 1)));
            }
        }
    }
    Err(last_err.unwrap_or_else(|| io::Error::other("failed to remove directory")))
}

/// Atomically moves `stage_dir` to `target_dir`, retrying briefly on Windows where Defender or
/// Search Indexer can temporarily lock freshly unpacked `.onnx` / `espeak-ng-data` files.
fn finalize_staged_dir(stage_dir: &Path, target_dir: &Path) -> io::Result<()> {
    if target_dir.exists() {
        remove_dir_all_with_retry(target_dir)?;
    }

    let mut last_err = None;
    for attempt in 0..10 {
        match fs::rename(stage_dir, target_dir) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                std::thread::sleep(Duration::from_millis(100 * (attempt + 1)));
            }
        }
    }

    // Fallback when rename is blocked by a stubborn file lock or cross-volume move
    copy_dir_recursive(stage_dir, target_dir).map_err(|copy_err| {
        last_err.unwrap_or(copy_err)
    })?;
    let _ = remove_dir_all_with_retry(stage_dir);
    Ok(())
}

fn emit_progress(app: &AppHandle, payload: ModelDownloadProgressPayload) {
    let _ = app.emit("peekchan://model-download-progress", payload);
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{:02x}", b);
    }
    out
}

fn extract_tar_bz2(archive_path: &Path, dest: &Path) -> io::Result<()> {
    let file = File::open(archive_path)?;
    let reader = BufReader::with_capacity(256 * 1024, file);
    let decoder = MultiBzDecoder::new(reader);
    let mut archive = Archive::new(decoder);
    unpack_tar_safely(&mut archive, dest)
}

fn extract_tar_gz(archive_path: &Path, dest: &Path) -> io::Result<()> {
    let file = File::open(archive_path)?;
    let reader = BufReader::with_capacity(256 * 1024, file);
    let decoder = MultiGzDecoder::new(reader);
    let mut archive = Archive::new(decoder);
    unpack_tar_safely(&mut archive, dest)
}

fn unpack_tar_safely<R: Read>(archive: &mut Archive<R>, dest: &Path) -> io::Result<()> {
    for entry in archive.entries()? {
        let mut entry = entry?;
        let rel_path = entry.path()?.into_owned();
        if !is_safe_rel_path(&rel_path) {
            continue;
        }
        let target = dest.join(&rel_path);
        if entry.header().entry_type().is_dir() {
            fs::create_dir_all(&target)?;
        } else if entry.header().entry_type().is_file() {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&target)?;
            io::copy(&mut entry, &mut out)?;
        }
    }
    Ok(())
}

fn extract_zip(archive_path: &Path, dest: &Path) -> io::Result<()> {
    let file = File::open(archive_path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        let Some(rel_path) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let target = dest.join(&rel_path);
        if entry.is_dir() {
            fs::create_dir_all(&target)?;
        } else {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&target)?;
            io::copy(&mut entry, &mut out)?;
        }
    }
    Ok(())
}

fn is_safe_rel_path(p: &Path) -> bool {
    !p.is_absolute()
        && p.components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dst_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &dst_path)?;
        } else if ty.is_file() {
            fs::copy(entry.path(), dst_path)?;
        }
    }
    Ok(())
}

/// Resolves the root folder containing ONNX files (descends into a single wrapper subfolder if needed).
pub fn resolve_model_root(dir: &Path) -> Option<PathBuf> {
    if !dir.exists() || !dir.is_dir() {
        return None;
    }
    if detect_model_family(dir).is_some() {
        return Some(dir.to_path_buf());
    }
    // Many tarballs extract into a single top-level directory (e.g., `kokoro-multi-lang-v1_0/`)
    let subdirs: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    subdirs
        .into_iter()
        .find(|sub| detect_model_family(sub).is_some())
}

/// Auto-detects the `sherpa-onnx` TTS model family from folder contents.
pub fn detect_model_family(dir: &Path) -> Option<TtsModelFamily> {
    let entries: Vec<String> = fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().to_str().map(|s| s.to_ascii_lowercase()))
        .collect();

    let has = |pred: &dyn Fn(&str) -> bool| entries.iter().any(|name| pred(name));

    // 1. Pocket TTS: lm_flow + lm_main + text_conditioner
    if has(&|n| n.starts_with("lm_flow") && n.ends_with(".onnx"))
        && has(&|n| n.starts_with("lm_main") && n.ends_with(".onnx"))
    {
        return Some(TtsModelFamily::Pocket);
    }

    // 2. Supertonic: duration_predictor + vector_estimator + vocoder + tts.json
    if has(&|n| n.starts_with("duration_predictor") && n.ends_with(".onnx"))
        && has(&|n| n.starts_with("vector_estimator") && n.ends_with(".onnx"))
    {
        return Some(TtsModelFamily::Supertonic);
    }

    // 3. ZipVoice: encoder + decoder + vocoder + tokens.txt
    if has(&|n| n.contains("encoder") && n.ends_with(".onnx"))
        && has(&|n| n.contains("decoder") && n.ends_with(".onnx"))
        && has(&|n| n.contains("vocoder") && n.ends_with(".onnx"))
        && has(&|n| n == "tokens.txt")
    {
        return Some(TtsModelFamily::Zipvoice);
    }

    // 4. Matcha: model-steps / acoustic + vocos/vocoder + tokens.txt
    if has(&|n| (n.contains("acoustic") || n.starts_with("model-steps")) && n.ends_with(".onnx"))
        && has(&|n| (n.contains("vocos") || n.contains("vocoder")) && n.ends_with(".onnx"))
        && has(&|n| n == "tokens.txt")
    {
        return Some(TtsModelFamily::Matcha);
    }

    // 5. Kokoro vs Kitten: both have `voices.bin` + `*.onnx` + `tokens.txt`
    if has(&|n| n == "voices.bin")
        && has(&|n| n.ends_with(".onnx"))
        && has(&|n| n == "tokens.txt")
    {
        let dir_hint = dir
            .to_string_lossy()
            .to_ascii_lowercase();
        if dir_hint.contains("kitten") {
            return Some(TtsModelFamily::Kitten);
        }
        return Some(TtsModelFamily::Kokoro);
    }

    // 6. VITS / Piper drop-in: any `.onnx` + `tokens.txt`
    if has(&|n| n.ends_with(".onnx")) && has(&|n| n == "tokens.txt") {
        return Some(TtsModelFamily::Vits);
    }

    None
}

fn sanitize_model_id(raw: &str) -> String {
    raw.trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

fn meta_file_path(dir: &Path) -> PathBuf {
    dir.join(".peekchan_model.json")
}

fn read_installed_meta(dir: &Path) -> Option<InstalledModelMeta> {
    let raw = fs::read_to_string(meta_file_path(dir)).ok()?;
    serde_json::from_str(&raw).ok()
}

fn write_installed_meta(dir: &Path, meta: &InstalledModelMeta) -> Result<(), String> {
    let json = serde_json::to_string_pretty(meta)
        .map_err(|e| format!("Failed to serialize model metadata: {}", e))?;
    fs::write(meta_file_path(dir), json)
        .map_err(|e| format!("Failed to write model metadata: {}", e))
}

fn dir_size_bytes(dir: &Path) -> u64 {
    let mut total = 0_u64;
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.filter_map(Result::ok) {
            let p = entry.path();
            if p.is_dir() {
                total += dir_size_bytes(&p);
            } else if let Ok(meta) = entry.metadata() {
                total += meta.len();
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_detects_all_supported_onnx_model_families() {
        let tmp = tempfile::tempdir().unwrap();

        let kokoro = tmp.path().join("kokoro-multi-lang-v1_0");
        fs::create_dir_all(&kokoro).unwrap();
        fs::write(kokoro.join("model.onnx"), b"").unwrap();
        fs::write(kokoro.join("voices.bin"), b"").unwrap();
        fs::write(kokoro.join("tokens.txt"), b"").unwrap();
        assert_eq!(detect_model_family(&kokoro), Some(TtsModelFamily::Kokoro));

        let kitten = tmp.path().join("kitten-mini-en-v0_8");
        fs::create_dir_all(&kitten).unwrap();
        fs::write(kitten.join("model.int8.onnx"), b"").unwrap();
        fs::write(kitten.join("voices.bin"), b"").unwrap();
        fs::write(kitten.join("tokens.txt"), b"").unwrap();
        assert_eq!(detect_model_family(&kitten), Some(TtsModelFamily::Kitten));

        let pocket = tmp.path().join("pocket");
        fs::create_dir_all(&pocket).unwrap();
        fs::write(pocket.join("lm_flow.int8.onnx"), b"").unwrap();
        fs::write(pocket.join("lm_main.int8.onnx"), b"").unwrap();
        assert_eq!(detect_model_family(&pocket), Some(TtsModelFamily::Pocket));

        let supertonic = tmp.path().join("supertonic");
        fs::create_dir_all(&supertonic).unwrap();
        fs::write(supertonic.join("duration_predictor.int8.onnx"), b"").unwrap();
        fs::write(supertonic.join("vector_estimator.int8.onnx"), b"").unwrap();
        assert_eq!(
            detect_model_family(&supertonic),
            Some(TtsModelFamily::Supertonic)
        );

        let vits = tmp.path().join("anime-vits");
        fs::create_dir_all(&vits).unwrap();
        fs::write(vits.join("anime_girl.onnx"), b"").unwrap();
        fs::write(vits.join("tokens.txt"), b"").unwrap();
        assert_eq!(detect_model_family(&vits), Some(TtsModelFamily::Vits));
    }

    #[test]
    fn custom_dropin_import_detects_family_and_lists_model() {
        let app_dir = tempfile::tempdir().unwrap();
        let src_dir = tempfile::tempdir().unwrap();
        fs::write(src_dir.path().join("my_anime.onnx"), b"fake-onnx").unwrap();
        fs::write(src_dir.path().join("tokens.txt"), b"a 0\n").unwrap();

        let mgr = ModelManager::new(app_dir.path());
        let imported = mgr
            .import_custom_model_folder(src_dir.path(), Some("My Anime VITS"))
            .unwrap();
        assert!(imported.is_custom);
        assert!(imported.installed);
        assert_eq!(imported.family, TtsModelFamily::Vits);
        assert!(mgr.list_models().iter().any(|m| m.id == imported.id));
    }

    #[test]
    fn builtin_catalog_urls_and_companion_files_are_valid() {
        let mut seen = std::collections::HashSet::new();
        for spec in BUILTIN_TTS_MODELS {
            assert!(seen.insert(spec.id), "duplicate builtin model id {}", spec.id);
            assert!(
                spec.download_url.starts_with("https://"),
                "expected HTTPS URL for {}",
                spec.id
            );
            for (filename, url) in spec.companion_files {
                assert!(!filename.is_empty());
                assert!(url.starts_with("https://"));
            }
        }
        let kitten = BUILTIN_TTS_MODELS
            .iter()
            .find(|s| s.id == "kitten-mini-en-v0_8")
            .expect("kitten model should exist");
        assert!(kitten.download_url.ends_with("/kitten-mini-en-v0_8.tar.bz2"));
        assert!(kitten
            .companion_files
            .iter()
            .any(|(name, _)| *name == "lexicon-en-us.txt"));
    }

    #[test]
    fn finalize_staged_dir_replaces_existing_target() {
        let tmp = tempfile::tempdir().unwrap();
        let stage = tmp.path().join(".model.staging");
        let target = tmp.path().join("model");
        fs::create_dir_all(&stage).unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("old.txt"), b"old").unwrap();
        fs::write(stage.join("new.txt"), b"new").unwrap();

        finalize_staged_dir(&stage, &target).unwrap();
        assert!(!stage.exists());
        assert!(!target.join("old.txt").exists());
        assert_eq!(fs::read(target.join("new.txt")).unwrap(), b"new");
    }
}
