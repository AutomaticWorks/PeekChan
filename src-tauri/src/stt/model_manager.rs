use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bzip2::read::MultiBzDecoder;
use flate2::read::MultiGzDecoder;
use futures_util::StreamExt;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tar::Archive;
use tauri::{AppHandle, Emitter};
use tokio_util::sync::CancellationToken;

use crate::tts::model_manager::ModelDownloadProgressPayload;

pub const SILERO_VAD_MODEL_ID: &str = "silero-vad";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SttModelFamily {
    SenseVoice,
    Whisper,
    SileroVad,
    Paraformer,
    Transducer,
    Moonshine,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SttModelCatalogEntry {
    pub id: String,
    pub name: String,
    pub family: SttModelFamily,
    pub is_vad: bool,
    pub description: String,
    pub languages: Vec<String>,
    pub size_mb: u32,
    pub license_name: String,
    pub license_notice: String,
    pub requires_license_ack: bool,
    pub is_default: bool,
    pub is_custom: bool,
    pub download_url: Option<String>,
    pub expected_sha256: Option<String>,
    pub installed: bool,
    pub installed_path: Option<String>,
    pub verified_sha256: Option<String>,
    pub installed_size_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct InstalledSttModelMeta {
    pub id: String,
    pub name: String,
    pub family: SttModelFamily,
    pub is_custom: bool,
    pub sha256: Option<String>,
    pub installed_at: String,
}

struct BuiltinSttSpec {
    id: &'static str,
    name: &'static str,
    family: SttModelFamily,
    is_vad: bool,
    description: &'static str,
    languages: &'static [&'static str],
    size_mb: u32,
    license_name: &'static str,
    license_notice: &'static str,
    requires_license_ack: bool,
    is_default: bool,
    download_url: &'static str,
    expected_sha256: Option<&'static str>,
}

const BUILTIN_STT_MODELS: &[BuiltinSttSpec] = &[
    BuiltinSttSpec {
        id: "sensevoice-small-int8",
        name: "SenseVoice Small (int8, Default)",
        family: SttModelFamily::SenseVoice,
        is_vad: false,
        description: "Ultra-fast CPU speech recognition with automatic punctuation for English, Chinese, Japanese, Korean, and Cantonese.",
        languages: &["EN", "ZH", "JA", "KO", "YUE"],
        size_mb: 156,
        license_name: "MIT",
        license_notice: "FunAudioLLM SenseVoice weights are released under the MIT License.",
        requires_license_ack: false,
        is_default: true,
        download_url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2024-07-17.tar.bz2",
        expected_sha256: None,
    },
    BuiltinSttSpec {
        id: "whisper-base-onnx",
        name: "Whisper Base ONNX (90+ Languages)",
        family: SttModelFamily::Whisper,
        is_vad: false,
        description: "Balanced multilingual CPU speech recognition covering 90+ languages including Vietnamese, English, Japanese, French, German, and Spanish.",
        languages: &["VI", "EN", "JA", "ZH", "KO", "FR", "DE", "ES", "+85 more"],
        size_mb: 199,
        license_name: "MIT",
        license_notice: "OpenAI Whisper Base weights converted to ONNX under the MIT License.",
        requires_license_ack: false,
        is_default: false,
        download_url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-whisper-base.tar.bz2",
        expected_sha256: None,
    },
    BuiltinSttSpec {
        id: "whisper-small-onnx",
        name: "Whisper Small ONNX (High Accuracy)",
        family: SttModelFamily::Whisper,
        is_vad: false,
        description: "Higher-accuracy multilingual Whisper Small ONNX model for Vietnamese, English, Japanese, and 90+ languages.",
        languages: &["VI", "EN", "JA", "ZH", "KO", "FR", "DE", "ES", "+85 more"],
        size_mb: 610,
        license_name: "MIT",
        license_notice: "OpenAI Whisper Small weights converted to ONNX under the MIT License.",
        requires_license_ack: false,
        is_default: false,
        download_url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-whisper-small.tar.bz2",
        expected_sha256: None,
    },
    BuiltinSttSpec {
        id: SILERO_VAD_MODEL_ID,
        name: "Silero VAD (Hands-Free & Silence Trim)",
        family: SttModelFamily::SileroVad,
        is_vad: true,
        description: "Lightweight neural Voice Activity Detector (~2 MB) enabling Hands-Free listening and clean Push-to-Talk silence trimming.",
        languages: &["Universal VAD"],
        size_mb: 2,
        license_name: "MIT",
        license_notice: "Silero VAD ONNX weights are released under the MIT License.",
        requires_license_ack: false,
        is_default: true,
        download_url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx",
        expected_sha256: None,
    },
];

/// Manages local STT & Silero VAD ONNX model downloads, SHA-256 verification,
/// archive extraction, and custom local ASR drop-in folder detection.
pub struct SttModelManager {
    stt_root: PathBuf,
    active_downloads: Arc<Mutex<HashMap<String, CancellationToken>>>,
}

impl SttModelManager {
    pub fn new(app_data_dir: &Path) -> Self {
        let stt_root = app_data_dir.join("models").join("stt");
        let _ = fs::create_dir_all(&stt_root);
        Self {
            stt_root,
            active_downloads: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn stt_root(&self) -> &Path {
        &self.stt_root
    }

    pub fn model_dir(&self, model_id: &str) -> PathBuf {
        self.stt_root.join(sanitize_model_id(model_id))
    }

    pub fn resolve_installed_model_dir(&self, model_id: &str) -> Option<PathBuf> {
        let base = self.model_dir(model_id);
        if !base.exists() || !base.is_dir() {
            return None;
        }
        resolve_stt_model_root(&base)
    }

    pub fn resolve_silero_vad_onnx(&self) -> Option<PathBuf> {
        let dir = self.resolve_installed_model_dir(SILERO_VAD_MODEL_ID)?;
        find_silero_vad_file(&dir)
    }

    pub fn is_model_installed(&self, model_id: &str) -> bool {
        self.resolve_installed_model_dir(model_id).is_some()
    }

    pub fn is_vad_installed(&self) -> bool {
        self.resolve_silero_vad_onnx().is_some()
    }

    pub fn list_models(&self) -> Vec<SttModelCatalogEntry> {
        let mut entries = Vec::new();
        let mut seen_ids = HashSet::new();

        for spec in BUILTIN_STT_MODELS {
            seen_ids.insert(spec.id.to_string());
            let dir = self.model_dir(spec.id);
            let resolved = resolve_stt_model_root(&dir);
            let installed = resolved.is_some();
            let meta = read_installed_meta(&dir);
            let installed_size_bytes = if installed {
                Some(dir_size_bytes(&dir))
            } else {
                None
            };

            entries.push(SttModelCatalogEntry {
                id: spec.id.to_string(),
                name: spec.name.to_string(),
                family: spec.family,
                is_vad: spec.is_vad,
                description: spec.description.to_string(),
                languages: spec.languages.iter().map(|s| s.to_string()).collect(),
                size_mb: spec.size_mb,
                license_name: spec.license_name.to_string(),
                license_notice: spec.license_notice.to_string(),
                requires_license_ack: spec.requires_license_ack,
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

        // Scan custom drop-in folders inside `<app_data_dir>/models/stt/`
        if let Ok(read_dir) = fs::read_dir(&self.stt_root) {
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
                let Some(resolved) = resolve_stt_model_root(&dir) else {
                    continue;
                };
                let Some(detected_family) = detect_stt_model_family(&resolved) else {
                    continue;
                };
                let meta = read_installed_meta(&dir);
                let size_bytes = dir_size_bytes(&dir);
                let size_mb = ((size_bytes as f64) / (1024.0 * 1024.0)).ceil() as u32;
                let display_name = meta
                    .as_ref()
                    .map(|m| m.name.clone())
                    .unwrap_or_else(|| format!("Custom: {}", folder_name));

                entries.push(SttModelCatalogEntry {
                    id: folder_name.to_string(),
                    name: display_name,
                    family: detected_family,
                    is_vad: detected_family == SttModelFamily::SileroVad,
                    description: format!(
                        "Custom local drop-in ONNX ASR model (auto-detected {:?}).",
                        detected_family
                    ),
                    languages: vec!["Custom".to_string()],
                    size_mb: size_mb.max(1),
                    license_name: "User-Provided".to_string(),
                    license_notice: "Imported locally by user.".to_string(),
                    requires_license_ack: false,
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

    pub fn start_download(&self, app: AppHandle, model_id: String) -> Result<(), String> {
        let spec = BUILTIN_STT_MODELS
            .iter()
            .find(|s| s.id == model_id)
            .ok_or_else(|| format!("Unknown STT/VAD model '{}'", model_id))?;

        let cancel = CancellationToken::new();
        {
            let mut active = crate::lock_unpoisoned(&self.active_downloads);
            if active.contains_key(&model_id) {
                return Err(format!("Model '{}' is already downloading", model_id));
            }
            active.insert(model_id.clone(), cancel.clone());
        }

        let active_map = Arc::clone(&self.active_downloads);
        let stt_root = self.stt_root.clone();
        let target_dir = self.model_dir(spec.id);
        let url = spec.download_url.to_string();
        let expected_sha256 = spec.expected_sha256.map(|s| s.to_string());
        let id = spec.id.to_string();
        let name = spec.name.to_string();
        let family = spec.family;

        tauri::async_runtime::spawn(async move {
            let res = run_stt_download_and_install(
                &app,
                &stt_root,
                &target_dir,
                &id,
                &name,
                family,
                &url,
                expected_sha256.as_deref(),
                cancel.clone(),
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
                    let _ = app.emit("peekchan://stt-models-updated", ());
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
                    tracing::error!("STT model download failed for {}: {}", id, msg);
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
                .map_err(|e| format!("Failed to delete STT model '{}': {}", model_id, e))?;
        }
        Ok(())
    }

    pub fn import_custom_model_folder(
        &self,
        source_dir: &Path,
        display_name: Option<&str>,
    ) -> Result<SttModelCatalogEntry, String> {
        if !source_dir.exists() || !source_dir.is_dir() {
            return Err("Selected path is not a valid folder".to_string());
        }
        let resolved_src = resolve_stt_model_root(source_dir).ok_or_else(|| {
            "No supported ONNX ASR model files (SenseVoice / Whisper / Paraformer / Transducer + tokens.txt) found in this folder.".to_string()
        })?;
        let family = detect_stt_model_family(&resolved_src).ok_or_else(|| {
            "Could not auto-detect ASR model family in selected folder.".to_string()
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
            .unwrap_or_else(|| "custom-stt".to_string());

        let base_slug = format!("custom-{}", sanitize_model_id(&raw_name));
        let mut id = base_slug.clone();
        let mut suffix = 2_u32;
        while self.model_dir(&id).exists() {
            id = format!("{}-{}", base_slug, suffix);
            suffix += 1;
        }

        let dest_dir = self.model_dir(&id);
        copy_dir_recursive(&resolved_src, &dest_dir)
            .map_err(|e| format!("Failed to copy custom STT model folder: {}", e))?;

        let meta = InstalledSttModelMeta {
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
            .ok_or_else(|| "Imported STT model could not be reloaded".to_string())
    }
}

enum DownloadErr {
    Cancelled,
    Failed(String),
}

#[allow(clippy::too_many_arguments)]
async fn run_stt_download_and_install(
    app: &AppHandle,
    stt_root: &Path,
    target_dir: &Path,
    model_id: &str,
    model_name: &str,
    family: SttModelFamily,
    url: &str,
    expected_sha256: Option<&str>,
    cancel: CancellationToken,
) -> Result<String, DownloadErr> {
    fs::create_dir_all(stt_root)
        .map_err(|e| DownloadErr::Failed(format!("Failed to create STT models dir: {}", e)))?;

    let is_direct_onnx = url.to_ascii_lowercase().ends_with(".onnx");
    let tmp_ext = if is_direct_onnx {
        "onnx"
    } else if url.ends_with(".tar.bz2") {
        "tar.bz2"
    } else if url.ends_with(".tar.gz") || url.ends_with(".tgz") {
        "tar.gz"
    } else if url.ends_with(".zip") {
        "zip"
    } else {
        "bin"
    };

    let archive_path = stt_root.join(format!(".{}.download.{}", model_id, tmp_ext));
    let stage_dir = stt_root.join(format!(".{}.staging", model_id));
    let _ = fs::remove_file(&archive_path);
    let _ = fs::remove_dir_all(&stage_dir);

    emit_progress(
        app,
        ModelDownloadProgressPayload {
            model_id: model_id.to_string(),
            status: "downloading".to_string(),
            downloaded_bytes: 0,
            total_bytes: None,
            percent: 0.0,
            speed_bps: 0,
            message: format!("Connecting to model host for {}…", model_name),
        },
    );

    let client = Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .user_agent(concat!(
            "PeekChan/",
            env!("CARGO_PKG_VERSION"),
            " (https://github.com/Khangle272/PeekChan)"
        ))
        .build()
        .map_err(|e| DownloadErr::Failed(e.to_string()))?;

    let resp = tokio::select! {
        _ = cancel.cancelled() => return Err(DownloadErr::Cancelled),
        r = client.get(url).send() => r.map_err(|e| {
            let msg = if e.is_connect() || e.is_timeout() {
                format!("You appear to be offline or the model host is unreachable ({}). Check your internet connection and retry.", e)
            } else {
                format!("Download request failed: {}", e)
            };
            DownloadErr::Failed(msg)
        })?,
    };

    if !resp.status().is_success() {
        return Err(DownloadErr::Failed(format!(
            "Model host returned HTTP {} for {}",
            resp.status(),
            url
        )));
    }

    let total_bytes = resp.content_length();
    let mut file = File::create(&archive_path)
        .map_err(|e| DownloadErr::Failed(format!("Failed to create temp file: {}", e)))?;
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let started = Instant::now();
    let mut last_emit = Instant::now() - Duration::from_secs(1);

    let mut stream = resp.bytes_stream();
    while let Some(item) = tokio::select! {
        _ = cancel.cancelled() => {
            drop(file);
            let _ = fs::remove_file(&archive_path);
            return Err(DownloadErr::Cancelled);
        }
        next = stream.next() => next,
    } {
        let chunk = item.map_err(|e| {
            let _ = fs::remove_file(&archive_path);
            DownloadErr::Failed(format!("Network error while downloading: {}", e))
        })?;
        file.write_all(&chunk).map_err(|e| {
            let _ = fs::remove_file(&archive_path);
            DownloadErr::Failed(format!("Disk write error: {}", e))
        })?;
        hasher.update(&chunk);
        downloaded += chunk.len() as u64;

        if last_emit.elapsed() >= Duration::from_millis(180) {
            last_emit = Instant::now();
            let elapsed = started.elapsed().as_secs_f64().max(0.05);
            let speed_bps = (downloaded as f64 / elapsed) as u64;
            let percent = total_bytes
                .map(|t| if t > 0 { (downloaded as f32 / t as f32) * 90.0 } else { 0.0 })
                .unwrap_or(0.0);
            emit_progress(
                app,
                ModelDownloadProgressPayload {
                    model_id: model_id.to_string(),
                    status: "downloading".to_string(),
                    downloaded_bytes: downloaded,
                    total_bytes,
                    percent,
                    speed_bps,
                    message: format!(
                        "Downloading {:.1} MB{}…",
                        downloaded as f64 / (1024.0 * 1024.0),
                        total_bytes
                            .map(|t| format!(" / {:.1} MB", t as f64 / (1024.0 * 1024.0)))
                            .unwrap_or_default()
                    ),
                },
            );
        }
    }
    file.flush()
        .map_err(|e| DownloadErr::Failed(format!("Flush error: {}", e)))?;
    drop(file);

    emit_progress(
        app,
        ModelDownloadProgressPayload {
            model_id: model_id.to_string(),
            status: "verifying".to_string(),
            downloaded_bytes: downloaded,
            total_bytes,
            percent: 92.0,
            speed_bps: 0,
            message: "Verifying SHA-256 checksum…".to_string(),
        },
    );

    let computed_sha256 = hex_lower(&hasher.finalize());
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

    if is_direct_onnx {
        fs::create_dir_all(&stage_dir)
            .map_err(|e| DownloadErr::Failed(format!("Failed to create staging dir: {}", e)))?;
        let filename = url
            .rsplit('/')
            .next()
            .filter(|s| s.ends_with(".onnx"))
            .unwrap_or("silero_vad.onnx");
        let dest_onnx = stage_dir.join(filename);
        fs::rename(&archive_path, &dest_onnx).map_err(|e| {
            let _ = fs::remove_file(&archive_path);
            let _ = fs::remove_dir_all(&stage_dir);
            DownloadErr::Failed(format!("Failed to stage ONNX file: {}", e))
        })?;
    } else {
        emit_progress(
            app,
            ModelDownloadProgressPayload {
                model_id: model_id.to_string(),
                status: "extracting".to_string(),
                downloaded_bytes: downloaded,
                total_bytes,
                percent: 95.0,
                speed_bps: 0,
                message: "Extracting model archive…".to_string(),
            },
        );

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
            let _ = fs::remove_dir_all(&stage_dir);
            return Err(DownloadErr::Failed(format!(
                "Failed to extract archive: {}",
                err
            )));
        }
    }

    if resolve_stt_model_root(&stage_dir).is_none() {
        let _ = fs::remove_dir_all(&stage_dir);
        return Err(DownloadErr::Failed(
            "Downloaded package did not contain valid ONNX STT/VAD model files.".to_string(),
        ));
    }

    if target_dir.exists() {
        let _ = fs::remove_dir_all(target_dir);
    }
    fs::rename(&stage_dir, target_dir).map_err(|e| {
        let _ = fs::remove_dir_all(&stage_dir);
        DownloadErr::Failed(format!("Failed to finalize STT model install: {}", e))
    })?;

    let meta = InstalledSttModelMeta {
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

fn emit_progress(app: &AppHandle, payload: ModelDownloadProgressPayload) {
    let _ = app.emit("peekchan://stt-model-download-progress", payload);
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

pub fn find_silero_vad_file(dir: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.filter_map(Result::ok) {
        let p = entry.path();
        if p.is_file() {
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                let lower = name.to_ascii_lowercase();
                if lower.contains("silero") && lower.ends_with(".onnx") {
                    return Some(p);
                }
            }
        }
    }
    None
}

/// Resolves the root folder containing ONNX STT/VAD model files (handles wrapper subdirectories).
pub fn resolve_stt_model_root(dir: &Path) -> Option<PathBuf> {
    if !dir.exists() || !dir.is_dir() {
        return None;
    }
    if detect_stt_model_family(dir).is_some() {
        return Some(dir.to_path_buf());
    }
    let subdirs: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    subdirs
        .into_iter()
        .find(|sub| detect_stt_model_family(sub).is_some())
}

/// Auto-detects the `sherpa-onnx` offline ASR or Silero VAD model family from folder contents.
pub fn detect_stt_model_family(dir: &Path) -> Option<SttModelFamily> {
    let entries: Vec<String> = fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().to_str().map(|s| s.to_ascii_lowercase()))
        .collect();

    let has = |pred: &dyn Fn(&str) -> bool| entries.iter().any(|name| pred(name));
    let dir_hint = dir.to_string_lossy().to_ascii_lowercase();

    // 1. Silero VAD: silero*.onnx (no tokens.txt needed)
    if has(&|n| n.contains("silero") && n.ends_with(".onnx")) {
        return Some(SttModelFamily::SileroVad);
    }

    let has_tokens = has(&|n| n.ends_with("tokens.txt"));
    if !has_tokens {
        return None;
    }

    // 2. Transducer: encoder + decoder + joiner + tokens
    if has(&|n| n.contains("encoder") && n.ends_with(".onnx"))
        && has(&|n| n.contains("decoder") && n.ends_with(".onnx"))
        && has(&|n| n.contains("joiner") && n.ends_with(".onnx"))
    {
        return Some(SttModelFamily::Transducer);
    }

    // 3. Moonshine: preprocessor/merged_decoder + encoder + tokens
    if has(&|n| n.contains("encoder") && n.ends_with(".onnx"))
        && (has(&|n| n.contains("merged_decoder") && n.ends_with(".onnx"))
            || has(&|n| n.contains("uncached_decoder") && n.ends_with(".onnx"))
            || dir_hint.contains("moonshine"))
    {
        return Some(SttModelFamily::Moonshine);
    }

    // 4. Whisper: *encoder*.onnx + *decoder*.onnx + *tokens.txt
    if has(&|n| n.contains("encoder") && n.ends_with(".onnx"))
        && has(&|n| n.contains("decoder") && n.ends_with(".onnx"))
    {
        return Some(SttModelFamily::Whisper);
    }

    // 5. SenseVoice vs Paraformer: single model*.onnx + tokens.txt
    if has(&|n| n.ends_with(".onnx")) {
        if dir_hint.contains("paraformer") {
            return Some(SttModelFamily::Paraformer);
        }
        return Some(SttModelFamily::SenseVoice);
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
    dir.join(".peekchan_stt_model.json")
}

fn read_installed_meta(dir: &Path) -> Option<InstalledSttModelMeta> {
    let raw = fs::read_to_string(meta_file_path(dir)).ok()?;
    serde_json::from_str(&raw).ok()
}

fn write_installed_meta(dir: &Path, meta: &InstalledSttModelMeta) -> Result<(), String> {
    let json = serde_json::to_string_pretty(meta)
        .map_err(|e| format!("Failed to serialize STT model metadata: {}", e))?;
    fs::write(meta_file_path(dir), json)
        .map_err(|e| format!("Failed to write STT model metadata: {}", e))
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
    fn auto_detects_stt_and_vad_model_families() {
        let tmp = tempfile::tempdir().unwrap();

        let sv = tmp.path().join("sensevoice-small-int8");
        fs::create_dir_all(&sv).unwrap();
        fs::write(sv.join("model.int8.onnx"), b"").unwrap();
        fs::write(sv.join("tokens.txt"), b"").unwrap();
        assert_eq!(detect_stt_model_family(&sv), Some(SttModelFamily::SenseVoice));

        let wh = tmp.path().join("whisper-base");
        fs::create_dir_all(&wh).unwrap();
        fs::write(wh.join("base-encoder.int8.onnx"), b"").unwrap();
        fs::write(wh.join("base-decoder.int8.onnx"), b"").unwrap();
        fs::write(wh.join("base-tokens.txt"), b"").unwrap();
        assert_eq!(detect_stt_model_family(&wh), Some(SttModelFamily::Whisper));

        let vad = tmp.path().join("silero-vad");
        fs::create_dir_all(&vad).unwrap();
        fs::write(vad.join("silero_vad.onnx"), b"").unwrap();
        assert_eq!(detect_stt_model_family(&vad), Some(SttModelFamily::SileroVad));
        assert!(find_silero_vad_file(&vad).is_some());
    }

    #[test]
    fn custom_stt_dropin_import_works() {
        let app_dir = tempfile::tempdir().unwrap();
        let src_dir = tempfile::tempdir().unwrap();
        fs::write(src_dir.path().join("tiny-encoder.int8.onnx"), b"enc").unwrap();
        fs::write(src_dir.path().join("tiny-decoder.int8.onnx"), b"dec").unwrap();
        fs::write(src_dir.path().join("tiny-tokens.txt"), b"a 0\n").unwrap();

        let mgr = SttModelManager::new(app_dir.path());
        let imported = mgr
            .import_custom_model_folder(src_dir.path(), Some("My Whisper Tiny"))
            .unwrap();
        assert!(imported.is_custom);
        assert!(imported.installed);
        assert_eq!(imported.family, SttModelFamily::Whisper);
        assert!(mgr.list_models().iter().any(|m| m.id == imported.id));
    }

    fn build_sample_stt_tar_bytes() -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        let files: &[(&str, Vec<u8>)] = &[
            ("sensevoice-small/model.int8.onnx", vec![0xAB; 4096]),
            ("sensevoice-small/tokens.txt", b"a 0\nb 1\n".to_vec()),
        ];
        for (rel_path, content) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(content.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, *rel_path, content.as_slice())
                .unwrap();
        }
        builder.into_inner().unwrap()
    }

    #[test]
    fn extracts_multistream_tar_bz2_archives_completely() {
        let tmp = tempfile::tempdir().unwrap();
        let tar_bytes = build_sample_stt_tar_bytes();
        let split = tar_bytes.len() / 2;

        // Concatenate two independent bzip2 streams (as produced by pbzip2/lbzip2).
        let mut combined = Vec::new();
        for chunk in [&tar_bytes[..split], &tar_bytes[split..]] {
            let mut enc = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
            enc.write_all(chunk).unwrap();
            combined.extend_from_slice(&enc.finish().unwrap());
        }

        let archive_path = tmp.path().join("sensevoice.tar.bz2");
        let extract_dir = tmp.path().join("extracted");
        fs::write(&archive_path, &combined).unwrap();
        fs::create_dir_all(&extract_dir).unwrap();

        extract_tar_bz2(&archive_path, &extract_dir).unwrap();

        let root = resolve_stt_model_root(&extract_dir).expect("resolved model root");
        assert_eq!(detect_stt_model_family(&root), Some(SttModelFamily::SenseVoice));
        assert_eq!(fs::read(root.join("model.int8.onnx")).unwrap(), vec![0xAB; 4096]);
        assert_eq!(fs::read(root.join("tokens.txt")).unwrap(), b"a 0\nb 1\n");
    }

    #[test]
    fn extracts_multimember_tar_gz_archives_completely() {
        let tmp = tempfile::tempdir().unwrap();
        let tar_bytes = build_sample_stt_tar_bytes();
        let split = tar_bytes.len() / 2;

        // Concatenate two independent gzip members (as produced by pigz).
        let mut combined = Vec::new();
        for chunk in [&tar_bytes[..split], &tar_bytes[split..]] {
            let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            enc.write_all(chunk).unwrap();
            combined.extend_from_slice(&enc.finish().unwrap());
        }

        let archive_path = tmp.path().join("sensevoice.tar.gz");
        let extract_dir = tmp.path().join("extracted");
        fs::write(&archive_path, &combined).unwrap();
        fs::create_dir_all(&extract_dir).unwrap();

        extract_tar_gz(&archive_path, &extract_dir).unwrap();

        let root = resolve_stt_model_root(&extract_dir).expect("resolved model root");
        assert_eq!(detect_stt_model_family(&root), Some(SttModelFamily::SenseVoice));
        assert_eq!(fs::read(root.join("model.int8.onnx")).unwrap(), vec![0xAB; 4096]);
        assert_eq!(fs::read(root.join("tokens.txt")).unwrap(), b"a 0\nb 1\n");
    }
}
