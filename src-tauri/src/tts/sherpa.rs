use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use sherpa_onnx::{
    GenerationConfig, OfflineTts, OfflineTtsConfig, OfflineTtsKittenModelConfig,
    OfflineTtsKokoroModelConfig, OfflineTtsMatchaModelConfig, OfflineTtsModelConfig,
    OfflineTtsPocketModelConfig, OfflineTtsSupertonicModelConfig, OfflineTtsVitsModelConfig,
    OfflineTtsZipvoiceModelConfig, Wave,
};

use crate::tts::http_tts::decode_audio_bytes;
use crate::tts::model_manager::{detect_model_family, TtsModelFamily};
use crate::tts::{AudioBuffer, TtsEngine, TtsError, TtsOptions};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KokoroVoiceInfo {
    pub sid: i32,
    pub id: String,
    pub label: String,
    pub language: String,
    pub gender: String,
}

/// Complete 53-speaker table for `kokoro-multi-lang-v1_0` (`sid` 0..=52).
const KOKORO_MULTI_VOICES: &[(i32, &str, &str, &str, &str)] = &[
    // American English — Female
    (0, "af_alloy", "Alloy (EN-US)", "en", "female"),
    (1, "af_aoede", "Aoede (EN-US)", "en", "female"),
    (2, "af_bella", "Bella (EN-US)", "en", "female"),
    (3, "af_heart", "Heart (EN-US, Warm)", "en", "female"),
    (4, "af_jessica", "Jessica (EN-US)", "en", "female"),
    (5, "af_kore", "Kore (EN-US, Bright Anime Default)", "en", "female"),
    (6, "af_nicole", "Nicole (EN-US, Soft)", "en", "female"),
    (7, "af_nova", "Nova (EN-US)", "en", "female"),
    (8, "af_river", "River (EN-US)", "en", "female"),
    (9, "af_sarah", "Sarah (EN-US)", "en", "female"),
    (10, "af_sky", "Sky (EN-US, Youthful)", "en", "female"),
    // American English — Male
    (11, "am_adam", "Adam (EN-US)", "en", "male"),
    (12, "am_echo", "Echo (EN-US)", "en", "male"),
    (13, "am_eric", "Eric (EN-US)", "en", "male"),
    (14, "am_fenrir", "Fenrir (EN-US)", "en", "male"),
    (15, "am_liam", "Liam (EN-US)", "en", "male"),
    (16, "am_michael", "Michael (EN-US)", "en", "male"),
    (17, "am_onyx", "Onyx (EN-US)", "en", "male"),
    (18, "am_puck", "Puck (EN-US)", "en", "male"),
    (19, "am_santa", "Santa (EN-US)", "en", "male"),
    // British English
    (20, "bf_alice", "Alice (EN-GB)", "en", "female"),
    (21, "bf_emma", "Emma (EN-GB)", "en", "female"),
    (22, "bf_isabella", "Isabella (EN-GB)", "en", "female"),
    (23, "bf_lily", "Lily (EN-GB)", "en", "female"),
    (24, "bm_daniel", "Daniel (EN-GB)", "en", "male"),
    (25, "bm_fable", "Fable (EN-GB)", "en", "male"),
    (26, "bm_george", "George (EN-GB)", "en", "male"),
    (27, "bm_lewis", "Lewis (EN-GB)", "en", "male"),
    // Spanish & French
    (28, "ef_dora", "Dora (ES)", "es", "female"),
    (29, "em_alex", "Alex (ES)", "es", "male"),
    (30, "ff_siwis", "Siwis (FR)", "fr", "female"),
    // Hindi & Italian
    (31, "hf_alpha", "Alpha (HI)", "hi", "female"),
    (32, "hf_beta", "Beta (HI)", "hi", "female"),
    (33, "hm_omega", "Omega (HI)", "hi", "male"),
    (34, "hm_psi", "Psi (HI)", "hi", "male"),
    (35, "if_sara", "Sara (IT)", "it", "female"),
    (36, "im_nicola", "Nicola (IT)", "it", "male"),
    // Japanese
    (37, "jf_alpha", "Alpha (JA, Anime Default)", "ja", "female"),
    (38, "jf_gongitsune", "Gongitsune (JA, Cute)", "ja", "female"),
    (39, "jf_nezumi", "Nezumi (JA)", "ja", "female"),
    (40, "jf_tebukuro", "Tebukuro (JA)", "ja", "female"),
    (41, "jm_kumo", "Kumo (JA)", "ja", "male"),
    // Brazilian Portuguese
    (42, "pf_dora", "Dora (PT-BR)", "pt", "female"),
    (43, "pm_alex", "Alex (PT-BR)", "pt", "male"),
    (44, "pm_santa", "Santa (PT-BR)", "pt", "male"),
    // Mandarin Chinese
    (45, "zf_xiaobei", "Xiaobei (ZH)", "zh", "female"),
    (46, "zf_xiaoni", "Xiaoni (ZH, Bright Default)", "zh", "female"),
    (47, "zf_xiaoxiao", "Xiaoxiao (ZH)", "zh", "female"),
    (48, "zf_xiaoyi", "Xiaoyi (ZH, Youthful)", "zh", "female"),
    (49, "zm_yunjian", "Yunjian (ZH)", "zh", "male"),
    (50, "zm_yunxi", "Yunxi (ZH)", "zh", "male"),
    (51, "zm_yunxia", "Yunxia (ZH)", "zh", "male"),
    (52, "zm_yunyang", "Yunyang (ZH)", "zh", "male"),
];

pub fn list_kokoro_voices() -> Vec<KokoroVoiceInfo> {
    KOKORO_MULTI_VOICES
        .iter()
        .map(|(sid, id, label, lang, gender)| KokoroVoiceInfo {
            sid: *sid,
            id: (*id).to_string(),
            label: (*label).to_string(),
            language: (*lang).to_string(),
            gender: (*gender).to_string(),
        })
        .collect()
}

pub fn kokoro_voice_to_sid(voice_id: &str) -> Option<i32> {
    let trimmed = voice_id.trim();
    if let Ok(num) = trimmed.parse::<i32>() {
        if (0..53).contains(&num) {
            return Some(num);
        }
    }
    KOKORO_MULTI_VOICES
        .iter()
        .find(|(_, id, _, _, _)| id.eq_ignore_ascii_case(trimmed))
        .map(|(sid, _, _, _, _)| *sid)
}

/// Detects the ISO-639-1 language code of a sentence using fast Unicode script heuristics
/// combined with `whatlang` for Latin-script languages.
pub fn detect_sentence_language(text: &str) -> &'static str {
    let mut hiragana_katakana = 0_usize;
    let mut cjk_han = 0_usize;
    let mut hangul = 0_usize;
    let mut devanagari = 0_usize;
    let mut vietnamese_markers = 0_usize;

    for ch in text.chars() {
        match ch as u32 {
            0x3040..=0x309F | 0x30A0..=0x30FF | 0x31F0..=0x31FF => hiragana_katakana += 1,
            0x4E00..=0x9FFF | 0x3400..=0x4DBF => cjk_han += 1,
            0xAC00..=0xD7AF | 0x1100..=0x11FF => hangul += 1,
            0x0900..=0x097F => devanagari += 1,
            _ => {}
        }
        if matches!(
            ch,
            'ă' | 'Ă'
                | 'đ'
                | 'Đ'
                | 'ơ'
                | 'Ơ'
                | 'ư'
                | 'Ư'
                | 'ạ'
                | 'ả'
                | 'ấ'
                | 'ầ'
                | 'ẩ'
                | 'ẫ'
                | 'ậ'
                | 'ắ'
                | 'ằ'
                | 'ẳ'
                | 'ẵ'
                | 'ặ'
                | 'ẹ'
                | 'ẻ'
                | 'ẽ'
                | 'ế'
                | 'ề'
                | 'ể'
                | 'ễ'
                | 'ệ'
                | 'ỉ'
                | 'ị'
                | 'ọ'
                | 'ỏ'
                | 'ố'
                | 'ồ'
                | 'ổ'
                | 'ỗ'
                | 'ộ'
                | 'ớ'
                | 'ờ'
                | 'ở'
                | 'ỡ'
                | 'ợ'
                | 'ụ'
                | 'ủ'
                | 'ứ'
                | 'ừ'
                | 'ử'
                | 'ữ'
                | 'ự'
                | 'ỳ'
                | 'ỵ'
                | 'ỷ'
                | 'ỹ'
        ) {
            vietnamese_markers += 1;
        }
    }

    if hiragana_katakana > 0 {
        return "ja";
    }
    if hangul > 0 {
        return "ko";
    }
    if cjk_han > 0 {
        return "zh";
    }
    if devanagari > 0 {
        return "hi";
    }
    if vietnamese_markers > 0 {
        return "vi";
    }

    if let Some(info) = whatlang::detect(text) {
        if info.is_reliable() || text.chars().count() >= 18 {
            return match info.lang() {
                whatlang::Lang::Eng => "en",
                whatlang::Lang::Jpn => "ja",
                whatlang::Lang::Cmn => "zh",
                whatlang::Lang::Spa => "es",
                whatlang::Lang::Fra => "fr",
                whatlang::Lang::Hin => "hi",
                whatlang::Lang::Ita => "it",
                whatlang::Lang::Por => "pt",
                whatlang::Lang::Vie => "vi",
                whatlang::Lang::Kor => "ko",
                whatlang::Lang::Deu => "de",
                _ => "en",
            };
        }
    }

    "en"
}

/// Resolves the best Kokoro speaker ID and voice name for a sentence based on detected language
/// and the user's preferred EN/JA/ZH anime voice IDs.
pub fn resolve_kokoro_speaker(text: &str, opts: &TtsOptions) -> (i32, String, &'static str) {
    let lang = detect_sentence_language(text);
    let voice_name = match lang {
        "ja" => opts.ja_voice_id.as_str(),
        "zh" => opts.zh_voice_id.as_str(),
        "es" => "ef_dora",
        "fr" => "ff_siwis",
        "hi" => "hf_alpha",
        "it" => "if_sara",
        "pt" => "pf_dora",
        _ => opts.voice_id.as_str(),
    };
    let sid = kokoro_voice_to_sid(voice_name)
        .or_else(|| kokoro_voice_to_sid(&opts.voice_id))
        .unwrap_or(5); // 5 = af_kore
    (sid, voice_name.to_string(), lang)
}

struct CachedReferenceWav {
    path: PathBuf,
    modified: Option<SystemTime>,
    file_len: u64,
    samples: Vec<f32>,
    sample_rate: u32,
}

/// Local CPU `sherpa-onnx` TTS engine supporting Kokoro, Pocket TTS (zero-shot cloning),
/// Supertonic 3, Kitten TTS, Matcha, VITS/Piper, and ZipVoice.
pub struct SherpaTtsEngine {
    pub model_id: String,
    pub family: TtsModelFamily,
    pub model_dir: PathBuf,
    pub num_speakers: i32,
    pub sample_rate: u32,
    inner: Arc<Mutex<OfflineTts>>,
    ref_wav_cache: Mutex<Option<CachedReferenceWav>>,
}

impl SherpaTtsEngine {
    pub fn load(model_id: &str, model_dir: &Path) -> Result<Self, TtsError> {
        let family = detect_model_family(model_dir).ok_or_else(|| {
            TtsError::ModelMissing(format!(
                "Could not identify a valid sherpa-onnx TTS model inside '{}'",
                model_dir.display()
            ))
        })?;

        let tts_config = build_offline_tts_config(model_dir, family)?;
        let tts = OfflineTts::create(&tts_config).ok_or_else(|| {
            TtsError::Init(format!(
                "sherpa-onnx failed to initialize {:?} model '{}'. Check that all model files are intact.",
                family, model_id
            ))
        })?;

        let sample_rate = tts.sample_rate().max(8000) as u32;
        let num_speakers = tts.num_speakers().max(1);

        tracing::info!(
            "Loaded local sherpa-onnx TTS '{}' (family={:?}, speakers={}, sample_rate={}Hz)",
            model_id,
            family,
            num_speakers,
            sample_rate
        );

        Ok(Self {
            model_id: model_id.to_string(),
            family,
            model_dir: model_dir.to_path_buf(),
            num_speakers,
            sample_rate,
            inner: Arc::new(Mutex::new(tts)),
            ref_wav_cache: Mutex::new(None),
        })
    }

    /// Synthesizes synchronously on a blocking thread with mid-generation cancellation support.
    pub fn synthesize_blocking(
        &self,
        text: &str,
        opts: &TtsOptions,
        cancel_flag: Arc<AtomicBool>,
    ) -> Result<(AudioBuffer, String, &'static str), TtsError> {
        // Strip NUL bytes so sherpa-onnx's internal CString::new never panics
        let clean_text = text.replace('\0', "").trim().to_string();
        if clean_text.is_empty() {
            return Err(TtsError::Synthesis("Empty text for synthesis".to_string()));
        }

        let detected_lang = detect_sentence_language(&clean_text);
        let (sid, voice_label) = match self.family {
            TtsModelFamily::Kokoro => {
                let (mut sid, label, _) = resolve_kokoro_speaker(&clean_text, opts);
                if sid >= self.num_speakers {
                    sid = 0;
                }
                (sid, label)
            }
            TtsModelFamily::Pocket => (
                0,
                opts.custom_clone_wav_path
                    .as_deref()
                    .and_then(|p| Path::new(p).file_name().and_then(|n| n.to_str()))
                    .unwrap_or("pocket-default-ref")
                    .to_string(),
            ),
            _ => {
                let sid = opts.local_speaker_id.unwrap_or(0).clamp(0, (self.num_speakers - 1).max(0));
                (sid, format!("speaker-{}", sid))
            }
        };

        let mut gen_cfg = GenerationConfig {
            speed: opts.speed.clamp(0.5, 2.0),
            sid,
            ..Default::default()
        };

        // Zero-shot voice cloning for Pocket TTS & ZipVoice (caches decoded reference WAV across sentences)
        if matches!(self.family, TtsModelFamily::Pocket | TtsModelFamily::Zipvoice) {
            let ref_wav_path = resolve_reference_wav(&self.model_dir, opts.custom_clone_wav_path.as_deref())?;
            let (ref_samples, ref_sr) = self.load_cached_reference_wav(&ref_wav_path)?;
            gen_cfg.reference_audio = Some(ref_samples);
            gen_cfg.reference_sample_rate = ref_sr as i32;
            let mut extra = HashMap::new();
            extra.insert(
                "max_reference_audio_len".to_string(),
                serde_json::json!(10.0),
            );
            gen_cfg.extra = Some(extra);
        } else if self.family == TtsModelFamily::Supertonic {
            let mut extra = HashMap::new();
            extra.insert("lang".to_string(), serde_json::json!(detected_lang));
            gen_cfg.extra = Some(extra);
        }

        let tts_guard = self
            .inner
            .lock()
            .map_err(|_| TtsError::Synthesis("TTS engine lock poisoned".to_string()))?;

        if cancel_flag.load(Ordering::Relaxed) {
            return Err(TtsError::Cancelled);
        }

        let cb_flag = Arc::clone(&cancel_flag);
        let generated = tts_guard.generate_with_config(
            &clean_text,
            &gen_cfg,
            Some(move |_chunk: &[f32], _progress: f32| -> bool {
                !cb_flag.load(Ordering::Relaxed)
            }),
        );

        if cancel_flag.load(Ordering::Relaxed) {
            return Err(TtsError::Cancelled);
        }

        let audio = generated.ok_or_else(|| {
            TtsError::Synthesis(format!(
                "sherpa-onnx produced no audio for model '{}'",
                self.model_id
            ))
        })?;

        let samples = audio.samples().to_vec();
        let sample_rate = audio.sample_rate().max(8000) as u32;
        if samples.is_empty() {
            return Err(TtsError::Synthesis(
                "Synthesized audio buffer was empty".to_string(),
            ));
        }

        Ok((AudioBuffer { samples, sample_rate }, voice_label, detected_lang))
    }

    fn load_cached_reference_wav(&self, path: &Path) -> Result<(Vec<f32>, u32), TtsError> {
        let meta = fs::metadata(path).ok();
        let modified = meta.as_ref().and_then(|m| m.modified().ok());
        let file_len = meta.as_ref().map(|m| m.len()).unwrap_or(0);

        {
            let guard = crate::lock_unpoisoned(&self.ref_wav_cache);
            if let Some(ref cached) = *guard {
                if cached.path == path && cached.modified == modified && cached.file_len == file_len
                {
                    return Ok((cached.samples.clone(), cached.sample_rate));
                }
            }
        }

        let (samples, sample_rate) = load_reference_wav_mono(path)?;
        *crate::lock_unpoisoned(&self.ref_wav_cache) = Some(CachedReferenceWav {
            path: path.to_path_buf(),
            modified,
            file_len,
            samples: samples.clone(),
            sample_rate,
        });
        Ok((samples, sample_rate))
    }
}

#[async_trait]
impl TtsEngine for SherpaTtsEngine {
    fn name(&self) -> &'static str {
        "Local sherpa-onnx"
    }

    async fn synthesize(&self, text: &str, opts: &TtsOptions) -> Result<AudioBuffer, TtsError> {
        let cancel = Arc::new(AtomicBool::new(false));
        let (buf, _, _) = self.synthesize_blocking(text, opts, cancel)?;
        Ok(buf)
    }
}

fn build_offline_tts_config(
    dir: &Path,
    family: TtsModelFamily,
) -> Result<OfflineTtsConfig, TtsError> {
    let num_threads = std::thread::available_parallelism()
        .map(|n| (n.get() / 2).clamp(2, 4) as i32)
        .unwrap_or(2);

    let mut model_cfg = OfflineTtsModelConfig {
        num_threads,
        debug: false,
        provider: Some("cpu".to_string()),
        ..Default::default()
    };

    let espeak_dir = find_subdir(dir, "espeak-ng-data");
    let dict_dir = find_subdir(dir, "dict");
    let lexicons = find_joined_files(dir, |name| {
        name.starts_with("lexicon") && name.ends_with(".txt")
    });
    let rule_fsts = find_joined_files(dir, |name| name.ends_with(".fst"));
    let rule_fars = find_joined_files(dir, |name| name.ends_with(".far"));

    match family {
        TtsModelFamily::Kokoro => {
            let model = find_file(dir, |n| n.ends_with(".onnx"))
                .ok_or_else(|| TtsError::Init("Kokoro model .onnx file missing".into()))?;
            let voices = find_file(dir, |n| n == "voices.bin")
                .ok_or_else(|| TtsError::Init("Kokoro voices.bin missing".into()))?;
            let tokens = find_file(dir, |n| n == "tokens.txt")
                .ok_or_else(|| TtsError::Init("Kokoro tokens.txt missing".into()))?;

            model_cfg.kokoro = OfflineTtsKokoroModelConfig {
                model: Some(model),
                voices: Some(voices),
                tokens: Some(tokens),
                data_dir: espeak_dir,
                dict_dir,
                lexicon: lexicons,
                length_scale: 1.0,
                lang: None,
            };
        }
        TtsModelFamily::Pocket => {
            model_cfg.pocket = OfflineTtsPocketModelConfig {
                lm_flow: find_file(dir, |n| n.starts_with("lm_flow") && n.ends_with(".onnx")),
                lm_main: find_file(dir, |n| n.starts_with("lm_main") && n.ends_with(".onnx")),
                encoder: find_file(dir, |n| n.starts_with("encoder") && n.ends_with(".onnx")),
                decoder: find_file(dir, |n| n.starts_with("decoder") && n.ends_with(".onnx")),
                text_conditioner: find_file(dir, |n| {
                    n.starts_with("text_conditioner") && n.ends_with(".onnx")
                }),
                vocab_json: find_file(dir, |n| n == "vocab.json"),
                token_scores_json: find_file(dir, |n| n == "token_scores.json"),
                voice_embedding_cache_capacity: 16,
            };
        }
        TtsModelFamily::Supertonic => {
            model_cfg.supertonic = OfflineTtsSupertonicModelConfig {
                duration_predictor: find_file(dir, |n| {
                    n.starts_with("duration_predictor") && n.ends_with(".onnx")
                }),
                text_encoder: find_file(dir, |n| {
                    n.starts_with("text_encoder") && n.ends_with(".onnx")
                }),
                vector_estimator: find_file(dir, |n| {
                    n.starts_with("vector_estimator") && n.ends_with(".onnx")
                }),
                vocoder: find_file(dir, |n| n.starts_with("vocoder") && n.ends_with(".onnx")),
                tts_json: find_file(dir, |n| n == "tts.json"),
                unicode_indexer: find_file(dir, |n| {
                    n.starts_with("unicode_indexer") && (n.ends_with(".bin") || n.ends_with(".json"))
                }),
                voice_style: find_file(dir, |n| {
                    (n.starts_with("voice") && n.ends_with(".bin")) || n == "voice.bin"
                }),
            };
        }
        TtsModelFamily::Kitten => {
            let model = find_file(dir, |n| n.ends_with(".onnx"))
                .ok_or_else(|| TtsError::Init("Kitten model .onnx file missing".into()))?;
            let voices = find_file(dir, |n| n == "voices.bin")
                .ok_or_else(|| TtsError::Init("Kitten voices.bin missing".into()))?;
            let tokens = find_file(dir, |n| n == "tokens.txt")
                .ok_or_else(|| TtsError::Init("Kitten tokens.txt missing".into()))?;
            if lexicons.is_none() {
                return Err(TtsError::Init(
                    "Kitten TTS requires a lexicon-*.txt file (e.g. lexicon-en-us.txt) with sherpa-onnx v2. Delete and re-download Kitten TTS in Voice Settings to install it automatically.".into(),
                ));
            }

            model_cfg.kitten = OfflineTtsKittenModelConfig {
                model: Some(model),
                voices: Some(voices),
                tokens: Some(tokens),
                data_dir: espeak_dir,
                lexicon: lexicons,
                length_scale: 1.0,
            };
        }
        TtsModelFamily::Matcha => {
            let acoustic = find_file(dir, |n| {
                (n.contains("acoustic") || n.starts_with("model-steps")) && n.ends_with(".onnx")
            })
            .ok_or_else(|| TtsError::Init("Matcha acoustic model .onnx missing".into()))?;
            let vocoder = find_file(dir, |n| {
                (n.contains("vocos") || n.contains("vocoder")) && n.ends_with(".onnx")
            })
            .ok_or_else(|| TtsError::Init("Matcha vocoder .onnx missing".into()))?;
            let tokens = find_file(dir, |n| n == "tokens.txt")
                .ok_or_else(|| TtsError::Init("Matcha tokens.txt missing".into()))?;

            model_cfg.matcha = OfflineTtsMatchaModelConfig {
                acoustic_model: Some(acoustic),
                vocoder: Some(vocoder),
                lexicon: lexicons,
                tokens: Some(tokens),
                data_dir: espeak_dir,
                dict_dir,
                noise_scale: 0.667,
                length_scale: 1.0,
            };
        }
        TtsModelFamily::Zipvoice => {
            model_cfg.zipvoice = OfflineTtsZipvoiceModelConfig {
                tokens: find_file(dir, |n| n == "tokens.txt"),
                encoder: find_file(dir, |n| n.contains("encoder") && n.ends_with(".onnx")),
                decoder: find_file(dir, |n| n.contains("decoder") && n.ends_with(".onnx")),
                vocoder: find_file(dir, |n| n.contains("vocoder") && n.ends_with(".onnx")),
                data_dir: espeak_dir,
                lexicon: lexicons,
                ..Default::default()
            };
        }
        TtsModelFamily::Vits => {
            let model = find_file(dir, |n| n.ends_with(".onnx"))
                .ok_or_else(|| TtsError::Init("VITS/Piper model .onnx file missing".into()))?;
            let tokens = find_file(dir, |n| n == "tokens.txt")
                .ok_or_else(|| TtsError::Init("VITS/Piper tokens.txt missing".into()))?;

            model_cfg.vits = OfflineTtsVitsModelConfig {
                model: Some(model),
                lexicon: lexicons,
                tokens: Some(tokens),
                data_dir: espeak_dir,
                dict_dir,
                ..Default::default()
            };
        }
    }

    Ok(OfflineTtsConfig {
        model: model_cfg,
        rule_fsts,
        rule_fars,
        max_num_sentences: 1,
        silence_scale: 0.2,
    })
}

fn resolve_reference_wav(model_dir: &Path, custom_wav: Option<&str>) -> Result<PathBuf, TtsError> {
    if let Some(path_str) = custom_wav {
        let p = PathBuf::from(path_str);
        if p.exists() && p.is_file() {
            return Ok(p);
        }
    }

    // Fallback: look for bundled sample WAVs inside `test_wavs/` or root of the model directory
    let candidates = [model_dir.join("test_wavs"), model_dir.to_path_buf()];
    for folder in candidates {
        if let Ok(entries) = fs::read_dir(&folder) {
            let mut wavs: Vec<PathBuf> = entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| {
                    p.is_file()
                        && p.extension()
                            .and_then(|ext| ext.to_str())
                            .map(|ext| ext.eq_ignore_ascii_case("wav"))
                            .unwrap_or(false)
                })
                .collect();
            wavs.sort();
            if let Some(first) = wavs.into_iter().next() {
                return Ok(first);
            }
        }
    }

    Err(TtsError::Config(
        "Voice cloning model requires a 5–10s reference .wav file. Upload one in Voice Settings -> Custom Voice Clone.".to_string(),
    ))
}

fn load_reference_wav_mono(path: &Path) -> Result<(Vec<f32>, u32), TtsError> {
    // Prefer sherpa-onnx's Wave::read for 16-bit mono WAVs; fallback to our universal decoder for stereo/float WAVs
    if let Some(path_str) = path.to_str() {
        if !path_str.contains('\0') {
            if let Some(wave) = Wave::read(path_str) {
                let samples = wave.samples();
                if !samples.is_empty() && wave.sample_rate() > 0 {
                    return Ok((samples.to_vec(), wave.sample_rate() as u32));
                }
            }
        }
    }
    let bytes = fs::read(path)
        .map_err(|e| TtsError::Config(format!("Failed to read reference WAV '{}': {}", path.display(), e)))?;
    let buf = decode_audio_bytes(&bytes)?;
    Ok((buf.samples, buf.sample_rate))
}

fn find_file<F>(dir: &Path, pred: F) -> Option<String>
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
                .map(|n| pred(&n.to_ascii_lowercase()))
                .unwrap_or(false)
        })
        .collect();
    matches.sort();
    matches
        .into_iter()
        .next()
        .map(|p| p.to_string_lossy().to_string())
}

fn find_joined_files<F>(dir: &Path, pred: F) -> Option<String>
where
    F: Fn(&str) -> bool,
{
    let mut matches: Vec<String> = fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| pred(&n.to_ascii_lowercase()))
                .unwrap_or(false)
        })
        .map(|p| p.to_string_lossy().to_string())
        .collect();
    matches.sort();
    if matches.is_empty() {
        None
    } else {
        Some(matches.join(","))
    }
}

fn find_subdir(dir: &Path, name: &str) -> Option<String> {
    let sub = dir.join(name);
    if sub.exists() && sub.is_dir() {
        Some(sub.to_string_lossy().to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_kokoro_anime_voices_to_exact_sids() {
        assert_eq!(kokoro_voice_to_sid("af_kore"), Some(5));
        assert_eq!(kokoro_voice_to_sid("af_heart"), Some(3));
        assert_eq!(kokoro_voice_to_sid("jf_alpha"), Some(37));
        assert_eq!(kokoro_voice_to_sid("jf_gongitsune"), Some(38));
        assert_eq!(kokoro_voice_to_sid("zf_xiaoni"), Some(46));
        assert_eq!(kokoro_voice_to_sid("zf_xiaoyi"), Some(48));
        assert_eq!(list_kokoro_voices().len(), 53);
    }

    #[test]
    fn detects_languages_and_routes_kokoro_voices() {
        let opts = TtsOptions::default();

        let (sid_en, voice_en, lang_en) =
            resolve_kokoro_speaker("Hello there! Let's get some work done.", &opts);
        assert_eq!(lang_en, "en");
        assert_eq!(voice_en, "af_kore");
        assert_eq!(sid_en, 5);

        let (sid_ja, voice_ja, lang_ja) =
            resolve_kokoro_speaker("こんにちは！今日も一緒に頑張ろうね！", &opts);
        assert_eq!(lang_ja, "ja");
        assert_eq!(voice_ja, "jf_alpha");
        assert_eq!(sid_ja, 37);

        let (sid_zh, voice_zh, lang_zh) = resolve_kokoro_speaker("你好呀！今天过得怎么样？", &opts);
        assert_eq!(lang_zh, "zh");
        assert_eq!(voice_zh, "zf_xiaoni");
        assert_eq!(sid_zh, 46);

        assert_eq!(
            detect_sentence_language("Chào bạn! Mình là PeekChan, rất vui được giúp bạn."),
            "vi"
        );
    }
}
