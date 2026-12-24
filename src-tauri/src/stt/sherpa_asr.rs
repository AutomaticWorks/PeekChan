use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;
use sherpa_onnx::{
    OfflineMoonshineModelConfig, OfflineParaformerModelConfig, OfflineRecognizer,
    OfflineRecognizerConfig, OfflineSenseVoiceModelConfig, OfflineTransducerModelConfig,
    OfflineWhisperModelConfig, SileroVadModelConfig, VadModelConfig, VoiceActivityDetector,
};
use thiserror::Error;

use crate::stt::model_manager::{detect_stt_model_family, SttModelFamily};

pub const STT_SAMPLE_RATE: u32 = 16_000;
/// Silero VAD expects exact 512-sample windows at 16 kHz (32 ms per frame).
pub const SILERO_WINDOW_SAMPLES: usize = 512;

#[derive(Debug, Error)]
pub enum SttError {
    #[error("STT model is not installed: {0}")]
    ModelMissing(String),
    #[error("STT initialization failed: {0}")]
    Init(String),
    #[error("Speech recognition failed: {0}")]
    Recognition(String),
    #[error("STT HTTP request failed: {0}")]
    Http(String),
    #[error("STT configuration error: {0}")]
    Config(String),
    #[error("Audio clip is too short to transcribe")]
    AudioTooShort,
}

#[derive(Debug, Clone, Serialize)]
pub struct TranscriptionResult {
    pub text: String,
    pub language: Option<String>,
    pub engine: String,
    pub duration_ms: u64,
    pub processing_ms: u64,
}

/// Cached local `sherpa-onnx` OfflineRecognizer supporting SenseVoice, Whisper,
/// Paraformer, Transducer, and Moonshine ONNX models.
pub struct SherpaAsrEngine {
    pub model_id: String,
    pub model_dir: PathBuf,
    pub family: SttModelFamily,
    pub language: String,
    recognizer: OfflineRecognizer,
}

impl SherpaAsrEngine {
    pub fn load(model_id: &str, model_dir: &Path, language: &str) -> Result<Self, SttError> {
        let family = detect_stt_model_family(model_dir).ok_or_else(|| {
            SttError::Init(format!(
                "Could not detect supported ONNX ASR model family in {}",
                model_dir.display()
            ))
        })?;

        let tokens = find_file_matching(model_dir, |n| n.ends_with("tokens.txt"))
            .ok_or_else(|| SttError::Init("Missing tokens.txt in STT model folder".to_string()))?;

        let num_threads = std::thread::available_parallelism()
            .map(|n| n.get().clamp(1, 4) as i32)
            .unwrap_or(2);

        let normalized_lang = normalize_language_hint(language);

        let mut cfg = OfflineRecognizerConfig::default();
        cfg.feat_config.sample_rate = STT_SAMPLE_RATE as i32;
        cfg.feat_config.feature_dim = 80;
        cfg.model_config.tokens = Some(path_str(&tokens));
        cfg.model_config.num_threads = num_threads;
        cfg.model_config.provider = Some("cpu".to_string());
        cfg.model_config.debug = false;
        cfg.decoding_method = Some("greedy_search".to_string());

        match family {
            SttModelFamily::SenseVoice => {
                let model = find_preferred_onnx(model_dir, |n| n.ends_with(".onnx"))
                    .ok_or_else(|| SttError::Init("Missing SenseVoice .onnx model file".to_string()))?;
                let sv_lang = match normalized_lang.as_deref() {
                    Some("zh" | "en" | "ja" | "ko" | "yue") => normalized_lang.clone(),
                    _ => Some("auto".to_string()),
                };
                cfg.model_config.sense_voice = OfflineSenseVoiceModelConfig {
                    model: Some(path_str(&model)),
                    language: sv_lang,
                    use_itn: true,
                };
            }
            SttModelFamily::Whisper => {
                let encoder =
                    find_preferred_onnx(model_dir, |n| n.contains("encoder") && n.ends_with(".onnx"))
                        .ok_or_else(|| {
                            SttError::Init("Missing Whisper encoder .onnx file".to_string())
                        })?;
                let decoder =
                    find_preferred_onnx(model_dir, |n| n.contains("decoder") && n.ends_with(".onnx"))
                        .ok_or_else(|| {
                            SttError::Init("Missing Whisper decoder .onnx file".to_string())
                        })?;
                cfg.model_config.whisper = OfflineWhisperModelConfig {
                    encoder: Some(path_str(&encoder)),
                    decoder: Some(path_str(&decoder)),
                    language: Some(normalized_lang.unwrap_or_default()),
                    task: Some("transcribe".to_string()),
                    tail_paddings: -1,
                    enable_token_timestamps: false,
                    enable_segment_timestamps: false,
                };
            }
            SttModelFamily::Paraformer => {
                let model = find_preferred_onnx(model_dir, |n| n.ends_with(".onnx"))
                    .ok_or_else(|| SttError::Init("Missing Paraformer .onnx file".to_string()))?;
                cfg.model_config.paraformer = OfflineParaformerModelConfig {
                    model: Some(path_str(&model)),
                };
            }
            SttModelFamily::Transducer => {
                let encoder =
                    find_preferred_onnx(model_dir, |n| n.contains("encoder") && n.ends_with(".onnx"))
                        .ok_or_else(|| {
                            SttError::Init("Missing Transducer encoder .onnx file".to_string())
                        })?;
                let decoder =
                    find_preferred_onnx(model_dir, |n| n.contains("decoder") && n.ends_with(".onnx"))
                        .ok_or_else(|| {
                            SttError::Init("Missing Transducer decoder .onnx file".to_string())
                        })?;
                let joiner =
                    find_preferred_onnx(model_dir, |n| n.contains("joiner") && n.ends_with(".onnx"))
                        .ok_or_else(|| {
                            SttError::Init("Missing Transducer joiner .onnx file".to_string())
                        })?;
                cfg.model_config.transducer = OfflineTransducerModelConfig {
                    encoder: Some(path_str(&encoder)),
                    decoder: Some(path_str(&decoder)),
                    joiner: Some(path_str(&joiner)),
                };
            }
            SttModelFamily::Moonshine => {
                let encoder =
                    find_preferred_onnx(model_dir, |n| n.contains("encoder") && n.ends_with(".onnx"))
                        .ok_or_else(|| {
                            SttError::Init("Missing Moonshine encoder .onnx file".to_string())
                        })?;
                let preprocessor = find_preferred_onnx(model_dir, |n| {
                    n.contains("preprocess") && n.ends_with(".onnx")
                });
                let uncached = find_preferred_onnx(model_dir, |n| {
                    n.contains("uncached_decoder") && n.ends_with(".onnx")
                });
                let cached = find_preferred_onnx(model_dir, |n| {
                    n.contains("cached_decoder") && n.ends_with(".onnx")
                });
                let merged = find_preferred_onnx(model_dir, |n| {
                    n.contains("merged_decoder") && n.ends_with(".onnx")
                });
                cfg.model_config.moonshine = OfflineMoonshineModelConfig {
                    preprocessor: preprocessor.as_deref().map(path_str),
                    encoder: Some(path_str(&encoder)),
                    uncached_decoder: uncached.as_deref().map(path_str),
                    cached_decoder: cached.as_deref().map(path_str),
                    merged_decoder: merged.as_deref().map(path_str),
                };
            }
            SttModelFamily::SileroVad => {
                return Err(SttError::Config(
                    "Silero VAD is a voice activity detector, not an ASR transcription model."
                        .to_string(),
                ));
            }
        }

        let recognizer = OfflineRecognizer::create(&cfg).ok_or_else(|| {
            SttError::Init(format!(
                "sherpa-onnx failed to initialize {:?} recognizer from {}",
                family,
                model_dir.display()
            ))
        })?;

        Ok(Self {
            model_id: model_id.to_string(),
            model_dir: model_dir.to_path_buf(),
            family,
            language: language.trim().to_ascii_lowercase(),
            recognizer,
        })
    }

    pub fn transcribe_16k(&self, samples: &[f32]) -> Result<TranscriptionResult, SttError> {
        if samples.len() < (STT_SAMPLE_RATE as usize / 6) {
            return Err(SttError::AudioTooShort);
        }

        let started = Instant::now();
        let duration_ms = ((samples.len() as f64 / STT_SAMPLE_RATE as f64) * 1000.0).round() as u64;

        let stream = self.recognizer.create_stream();
        stream.accept_waveform(STT_SAMPLE_RATE as i32, samples);
        self.recognizer.decode(&stream);

        let raw_result = stream
            .get_result()
            .ok_or_else(|| SttError::Recognition("Recognizer returned empty result".to_string()))?;

        let cleaned = clean_asr_transcript(&raw_result.text);
        let lang = {
            let l = raw_result.lang.trim().trim_matches(|c| c == '<' || c == '>' || c == '|');
            if l.is_empty() {
                None
            } else {
                Some(l.to_string())
            }
        };

        Ok(TranscriptionResult {
            text: cleaned,
            language: lang,
            engine: format!("sherpa-onnx ({:?})", self.family),
            duration_ms,
            processing_ms: started.elapsed().as_millis() as u64,
        })
    }
}

/// Stateful streaming Silero VAD wrapper operating on 16 kHz mono f32 audio.
pub struct SileroVadSession {
    vad: VoiceActivityDetector,
    pending: Vec<f32>,
}

impl SileroVadSession {
    pub fn create(
        silero_onnx_path: &Path,
        threshold: f32,
        min_silence_ms: u32,
    ) -> Result<Self, SttError> {
        let cfg = VadModelConfig {
            silero_vad: SileroVadModelConfig {
                model: Some(path_str(silero_onnx_path)),
                threshold: threshold.clamp(0.1, 0.95),
                min_silence_duration: (min_silence_ms.clamp(250, 3000) as f32) / 1000.0,
                min_speech_duration: 0.25,
                window_size: SILERO_WINDOW_SAMPLES as i32,
                max_speech_duration: 28.0,
            },
            sample_rate: STT_SAMPLE_RATE as i32,
            num_threads: 1,
            provider: Some("cpu".to_string()),
            debug: false,
            ..Default::default()
        };

        let vad = VoiceActivityDetector::create(&cfg, 30.0).ok_or_else(|| {
            SttError::Init(format!(
                "Failed to initialize Silero VAD from {}",
                silero_onnx_path.display()
            ))
        })?;

        Ok(Self {
            vad,
            pending: Vec::with_capacity(SILERO_WINDOW_SAMPLES * 2),
        })
    }

    /// Feeds arbitrary-length 16 kHz audio and returns any finalized speech segments.
    /// Processes 512-sample windows directly from slices without per-window heap allocations.
    pub fn accept_samples(&mut self, samples_16k: &[f32]) -> Vec<Vec<f32>> {
        self.pending.extend_from_slice(samples_16k);
        let mut segments = Vec::new();
        let mut offset = 0usize;

        while self.pending.len().saturating_sub(offset) >= SILERO_WINDOW_SAMPLES {
            let window = &self.pending[offset..offset + SILERO_WINDOW_SAMPLES];
            self.vad.accept_waveform(window);
            offset += SILERO_WINDOW_SAMPLES;
            while let Some(seg) = self.vad.front() {
                let s = seg.samples().to_vec();
                self.vad.pop();
                if !s.is_empty() {
                    segments.push(s);
                }
            }
        }

        if offset > 0 {
            self.pending.drain(..offset);
        }

        segments
    }

    pub fn is_speech_detected(&self) -> bool {
        self.vad.detected()
    }

    pub fn flush(&mut self) -> Vec<Vec<f32>> {
        if !self.pending.is_empty() {
            let mut pad = std::mem::take(&mut self.pending);
            pad.resize(SILERO_WINDOW_SAMPLES, 0.0);
            self.vad.accept_waveform(&pad);
        }
        self.vad.flush();
        let mut segments = Vec::new();
        while let Some(seg) = self.vad.front() {
            let s = seg.samples().to_vec();
            self.vad.pop();
            if !s.is_empty() {
                segments.push(s);
            }
        }
        segments
    }

    pub fn reset(&mut self) {
        self.pending.clear();
        self.vad.reset();
        self.vad.clear();
    }
}

/// Trims leading/trailing silence from a Push-to-Talk recording using Silero VAD if available,
/// or falls back to a fast RMS energy gate so PTT works even before Silero VAD is downloaded.
pub fn trim_ptt_silence(
    samples_16k: &[f32],
    silero_onnx_path: Option<&Path>,
    threshold: f32,
) -> Vec<f32> {
    if samples_16k.len() < SILERO_WINDOW_SAMPLES {
        return samples_16k.to_vec();
    }

    if let Some(vad_path) = silero_onnx_path {
        if let Ok(mut session) = SileroVadSession::create(vad_path, threshold, 350) {
            let mut merged = Vec::new();
            for seg in session.accept_samples(samples_16k) {
                merged.extend_from_slice(&seg);
            }
            for seg in session.flush() {
                merged.extend_from_slice(&seg);
            }
            // If VAD found speech, return the cleanly trimmed speech; otherwise fall back to raw clip
            if merged.len() >= (STT_SAMPLE_RATE as usize / 6) {
                return merged;
            }
        }
    }

    trim_silence_energy(samples_16k)
}

/// Lightweight energy-based silence trimmer (keeps ~150 ms padding around detected voice).
pub fn trim_silence_energy(samples_16k: &[f32]) -> Vec<f32> {
    if samples_16k.is_empty() {
        return Vec::new();
    }
    let frame = 320; // 20 ms at 16 kHz
    let pad_samples = (STT_SAMPLE_RATE as usize * 150) / 1000;
    let energy_threshold = 0.008_f32;

    let mut first_active: Option<usize> = None;
    let mut last_active: usize = 0;

    for (idx, chunk) in samples_16k.chunks(frame).enumerate() {
        let rms = (chunk.iter().map(|s| s * s).sum::<f32>() / chunk.len() as f32).sqrt();
        if rms >= energy_threshold {
            let start = idx * frame;
            if first_active.is_none() {
                first_active = Some(start);
            }
            last_active = (start + chunk.len()).min(samples_16k.len());
        }
    }

    let Some(start) = first_active else {
        return Vec::new();
    };
    let padded_start = start.saturating_sub(pad_samples);
    let padded_end = (last_active + pad_samples).min(samples_16k.len());
    samples_16k[padded_start..padded_end].to_vec()
}

/// External OpenAI-compatible STT adapter (`POST /v1/audio/transcriptions`).
pub async fn transcribe_openai_compat(
    endpoint_url: &str,
    model: &str,
    language: &str,
    api_key: Option<&str>,
    samples_16k: &[f32],
) -> Result<TranscriptionResult, SttError> {
    let url = endpoint_url.trim();
    if url.is_empty() {
        return Err(SttError::Config(
            "OpenAI-compatible STT endpoint URL is empty.".to_string(),
        ));
    }
    if samples_16k.len() < (STT_SAMPLE_RATE as usize / 6) {
        return Err(SttError::AudioTooShort);
    }

    let started = Instant::now();
    let duration_ms = ((samples_16k.len() as f64 / STT_SAMPLE_RATE as f64) * 1000.0).round() as u64;
    let wav_bytes = encode_pcm16_wav(samples_16k, STT_SAMPLE_RATE)?;

    let boundary = format!("----PeekChanSTT{}", uuid::Uuid::new_v4().simple());
    let body = build_multipart_transcription_body(
        &boundary,
        &wav_bytes,
        if model.trim().is_empty() {
            "whisper-1"
        } else {
            model.trim()
        },
        normalize_language_hint(language).as_deref(),
    );

    let client = crate::shared_http_client();

    let mut req = client
        .post(url)
        .timeout(Duration::from_secs(60))
        .header(
            reqwest::header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={}", boundary),
        )
        .body(body);

    if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
        req = req.bearer_auth(key);
    }

    let resp = req
        .send()
        .await
        .map_err(|e| SttError::Http(format!("Failed to reach STT endpoint: {}", e)))?;

    let status = resp.status();
    let resp_text = resp
        .text()
        .await
        .map_err(|e| SttError::Http(format!("Failed to read STT response: {}", e)))?;

    if !status.is_success() {
        return Err(SttError::Http(format!(
            "STT endpoint returned HTTP {}: {}",
            status,
            resp_text.chars().take(240).collect::<String>()
        )));
    }

    let (parsed_text, parsed_lang) =
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(&resp_text) {
            let text = json
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let lang = json
                .get("language")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            (clean_asr_transcript(&text), lang)
        } else {
            (clean_asr_transcript(&resp_text), None)
        };

    Ok(TranscriptionResult {
        text: parsed_text,
        language: parsed_lang,
        engine: "OpenAI-Compatible HTTP".to_string(),
        duration_ms,
        processing_ms: started.elapsed().as_millis() as u64,
    })
}

/// Encodes mono f32 samples into a standard 16-bit PCM WAV byte vector.
pub fn encode_pcm16_wav(samples: &[f32], sample_rate: u32) -> Result<Vec<u8>, SttError> {
    let mut cursor = Cursor::new(Vec::with_capacity(samples.len() * 2 + 44));
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    {
        let mut writer = hound::WavWriter::new(&mut cursor, spec)
            .map_err(|e| SttError::Recognition(format!("Failed to create WAV encoder: {}", e)))?;
        for &s in samples {
            let clamped = s.clamp(-1.0, 1.0);
            let pcm = (clamped * i16::MAX as f32).round() as i16;
            writer
                .write_sample(pcm)
                .map_err(|e| SttError::Recognition(format!("WAV write error: {}", e)))?;
        }
        writer
            .finalize()
            .map_err(|e| SttError::Recognition(format!("WAV finalize error: {}", e)))?;
    }
    Ok(cursor.into_inner())
}

fn build_multipart_transcription_body(
    boundary: &str,
    wav_bytes: &[u8],
    model: &str,
    language: Option<&str>,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(wav_bytes.len() + 512);

    // model field
    out.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
    out.extend_from_slice(b"Content-Disposition: form-data; name=\"model\"\r\n\r\n");
    out.extend_from_slice(model.as_bytes());
    out.extend_from_slice(b"\r\n");

    // response_format field
    out.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
    out.extend_from_slice(b"Content-Disposition: form-data; name=\"response_format\"\r\n\r\n");
    out.extend_from_slice(b"json\r\n");

    // optional language field
    if let Some(lang) = language {
        out.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
        out.extend_from_slice(b"Content-Disposition: form-data; name=\"language\"\r\n\r\n");
        out.extend_from_slice(lang.as_bytes());
        out.extend_from_slice(b"\r\n");
    }

    // file field
    out.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
    out.extend_from_slice(
        b"Content-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\n",
    );
    out.extend_from_slice(b"Content-Type: audio/wav\r\n\r\n");
    out.extend_from_slice(wav_bytes);
    out.extend_from_slice(b"\r\n");

    // closing boundary
    out.extend_from_slice(format!("--{}--\r\n", boundary).as_bytes());
    out
}

/// Strips stray ASR special tokens (e.g. `<|en|>`, `[BLANK_AUDIO]`, `(silence)`) and collapses whitespace.
pub fn clean_asr_transcript(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '<' && i + 1 < chars.len() && chars[i + 1] == '|' {
            // Skip `<|...|>` tag
            let mut j = i + 2;
            while j + 1 < chars.len() && !(chars[j] == '|' && chars[j + 1] == '>') {
                j += 1;
            }
            if j + 1 < chars.len() {
                i = j + 2;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }

    let collapsed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = collapsed.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "" | "[blank_audio]" | "(blank audio)" | "[silence]" | "(silence)" | "you" | "."
    ) {
        return String::new();
    }
    collapsed
}

fn normalize_language_hint(lang: &str) -> Option<String> {
    let trimmed = lang.trim().to_ascii_lowercase();
    if trimmed.is_empty() || trimmed == "auto" {
        None
    } else {
        Some(trimmed)
    }
}

fn find_file_matching<F>(dir: &Path, pred: F) -> Option<PathBuf>
where
    F: Fn(&str) -> bool,
{
    let mut matches: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|s| pred(&s.to_ascii_lowercase()))
                .unwrap_or(false)
        })
        .collect();
    matches.sort();
    matches.into_iter().next()
}

/// Prefers quantized `int8` ONNX weights when both `int8` and fp32 exist (faster on CPU).
fn find_preferred_onnx<F>(dir: &Path, pred: F) -> Option<PathBuf>
where
    F: Fn(&str) -> bool,
{
    let mut matches: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|s| pred(&s.to_ascii_lowercase()))
                .unwrap_or(false)
        })
        .collect();
    matches.sort_by_key(|p| {
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let int8_rank = if name.contains("int8") { 0 } else { 1 };
        (int8_rank, name)
    });
    matches.into_iter().next()
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_sensevoice_and_whisper_artifacts() {
        assert_eq!(
            clean_asr_transcript("<|en|><|NEUTRAL|><|Speech|>  Hello   PeekChan! "),
            "Hello PeekChan!"
        );
        assert_eq!(clean_asr_transcript("[BLANK_AUDIO]"), "");
        assert_eq!(clean_asr_transcript("   (silence)  "), "");
        assert_eq!(clean_asr_transcript("こんにちは！"), "こんにちは！");
    }

    #[test]
    fn encodes_valid_16k_wav_bytes() {
        let samples: Vec<f32> = (0..1600).map(|i| ((i as f32) * 0.05).sin() * 0.4).collect();
        let bytes = encode_pcm16_wav(&samples, STT_SAMPLE_RATE).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        let reader = hound::WavReader::new(Cursor::new(bytes)).unwrap();
        assert_eq!(reader.spec().sample_rate, 16_000);
        assert_eq!(reader.spec().channels, 1);
        assert_eq!(reader.len(), 1600);
    }

    #[test]
    fn trims_leading_and_trailing_silence() {
        let mut audio = vec![0.0_f32; 16_000]; // 1s silence
        audio.extend(std::iter::repeat_n(0.25_f32, 8_000)); // 0.5s tone
        audio.extend(std::iter::repeat_n(0.0_f32, 16_000)); // 1s silence
        let trimmed = trim_silence_energy(&audio);
        assert!(trimmed.len() >= 8_000);
        assert!(trimmed.len() < 16_000);
    }

    #[test]
    fn prefers_int8_onnx_over_fp32() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("base-encoder.onnx"), b"fp32").unwrap();
        fs::write(tmp.path().join("base-encoder.int8.onnx"), b"int8").unwrap();
        let chosen =
            find_preferred_onnx(tmp.path(), |n| n.contains("encoder") && n.ends_with(".onnx"))
                .unwrap();
        assert!(chosen
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .contains("int8"));
    }
}
