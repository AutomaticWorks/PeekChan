use std::io::Cursor;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::Client;
use rodio::Source;
use serde::{Deserialize, Serialize};

use crate::tts::{AudioBuffer, TtsEngine, TtsError, TtsOptions};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoicevoxSpeakerInfo {
    pub id: u32,
    pub speaker_name: String,
    pub style_name: String,
    pub display_name: String,
}

#[derive(Debug, Deserialize)]
struct VoicevoxSpeakerRaw {
    name: String,
    styles: Vec<VoicevoxStyleRaw>,
}

#[derive(Debug, Deserialize)]
struct VoicevoxStyleRaw {
    id: u32,
    name: String,
}

/// Fetches all available speakers & styles from a running VOICEVOX Engine (`GET /speakers`).
pub async fn fetch_voicevox_speakers(base_url: &str) -> Result<Vec<VoicevoxSpeakerInfo>, TtsError> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(TtsError::Config("VOICEVOX URL cannot be empty".to_string()));
    }

    let client = Client::builder()
        .timeout(Duration::from_secs(8))
        .build()
        .map_err(|e| TtsError::Http(e.to_string()))?;

    let url = format!("{}/speakers", trimmed);
    let resp = client.get(&url).send().await.map_err(|e| {
        TtsError::Http(format!(
            "Could not connect to VOICEVOX at {} ({}). Make sure VOICEVOX Engine is running.",
            trimmed, e
        ))
    })?;

    if !resp.status().is_success() {
        return Err(TtsError::Http(format!(
            "VOICEVOX /speakers returned HTTP {}",
            resp.status()
        )));
    }

    let raw: Vec<VoicevoxSpeakerRaw> = resp
        .json()
        .await
        .map_err(|e| TtsError::Http(format!("Invalid VOICEVOX /speakers JSON: {}", e)))?;

    let mut out = Vec::new();
    for sp in raw {
        for style in sp.styles {
            let display_name = format!("{} ({})", sp.name, style.name);
            out.push(VoicevoxSpeakerInfo {
                id: style.id,
                speaker_name: sp.name.clone(),
                style_name: style.name,
                display_name,
            });
        }
    }
    Ok(out)
}

/// Native VOICEVOX HTTP TTS backend (`POST /audio_query` + `POST /synthesis`).
pub struct VoicevoxTts {
    base_url: String,
    speaker_id: u32,
    client: Client,
}

impl VoicevoxTts {
    pub fn new(base_url: String, speaker_id: u32) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            base_url: base_url.trim().trim_end_matches('/').to_string(),
            speaker_id,
            client,
        }
    }
}

#[async_trait]
impl TtsEngine for VoicevoxTts {
    fn name(&self) -> &'static str {
        "VOICEVOX"
    }

    async fn synthesize(&self, text: &str, opts: &TtsOptions) -> Result<AudioBuffer, TtsError> {
        if self.base_url.is_empty() {
            return Err(TtsError::Config("VOICEVOX URL is not configured".to_string()));
        }

        let speaker_str = self.speaker_id.to_string();
        let query_url = format!("{}/audio_query", self.base_url);
        let query_resp = self
            .client
            .post(&query_url)
            .query(&[("text", text), ("speaker", speaker_str.as_str())])
            .send()
            .await
            .map_err(|e| {
                TtsError::Http(format!(
                    "VOICEVOX /audio_query failed at {}: {}",
                    self.base_url, e
                ))
            })?;

        if !query_resp.status().is_success() {
            let status = query_resp.status();
            let body = query_resp.text().await.unwrap_or_default();
            return Err(TtsError::Http(format!(
                "VOICEVOX /audio_query HTTP {}: {}",
                status, body
            )));
        }

        let mut audio_query: serde_json::Value = query_resp
            .json()
            .await
            .map_err(|e| TtsError::Http(format!("VOICEVOX invalid audio_query JSON: {}", e)))?;

        if let Some(obj) = audio_query.as_object_mut() {
            obj.insert(
                "speedScale".to_string(),
                serde_json::json!(opts.speed.clamp(0.5, 2.0)),
            );
            // Map semitones gently to VOICEVOX native pitchScale (-0.15..0.15) if requested
            if opts.anime_pitch_semitones.abs() >= 0.05 {
                let pitch_scale = (opts.anime_pitch_semitones * 0.025).clamp(-0.15, 0.15);
                obj.insert("pitchScale".to_string(), serde_json::json!(pitch_scale));
            }
        }

        let synth_url = format!("{}/synthesis", self.base_url);
        let synth_resp = self
            .client
            .post(&synth_url)
            .query(&[("speaker", speaker_str.as_str())])
            .json(&audio_query)
            .send()
            .await
            .map_err(|e| TtsError::Http(format!("VOICEVOX /synthesis failed: {}", e)))?;

        if !synth_resp.status().is_success() {
            let status = synth_resp.status();
            let body = synth_resp.text().await.unwrap_or_default();
            return Err(TtsError::Http(format!(
                "VOICEVOX /synthesis HTTP {}: {}",
                status, body
            )));
        }

        let wav_bytes = synth_resp
            .bytes()
            .await
            .map_err(|e| TtsError::Http(format!("Failed reading VOICEVOX audio bytes: {}", e)))?;

        decode_audio_bytes(&wav_bytes)
    }
}

/// OpenAI-Compatible HTTP TTS backend (`POST /v1/audio/speech`).
/// Compatible with Kokoro-FastAPI, Qwen3-TTS, Chatterbox, Fish Audio, LocalAI, OpenAI, etc.
pub struct OpenAiCompatTts {
    endpoint_url: String,
    model: String,
    voice: String,
    api_key: Option<String>,
    client: Client,
}

impl OpenAiCompatTts {
    pub fn new(
        endpoint_url: String,
        model: String,
        voice: String,
        api_key: Option<String>,
    ) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            endpoint_url: endpoint_url.trim().to_string(),
            model: if model.trim().is_empty() {
                "kokoro".to_string()
            } else {
                model.trim().to_string()
            },
            voice: if voice.trim().is_empty() {
                "af_kore".to_string()
            } else {
                voice.trim().to_string()
            },
            api_key,
            client,
        }
    }
}

#[async_trait]
impl TtsEngine for OpenAiCompatTts {
    fn name(&self) -> &'static str {
        "OpenAI-Compatible HTTP TTS"
    }

    async fn synthesize(&self, text: &str, opts: &TtsOptions) -> Result<AudioBuffer, TtsError> {
        if self.endpoint_url.is_empty() {
            return Err(TtsError::Config(
                "HTTP TTS endpoint URL is not configured".to_string(),
            ));
        }

        let payload = serde_json::json!({
            "model": self.model,
            "input": text,
            "voice": self.voice,
            "speed": opts.speed.clamp(0.5, 2.0),
            "response_format": "wav"
        });

        let mut req = self.client.post(&self.endpoint_url).json(&payload);
        if let Some(ref key) = self.api_key {
            let trimmed = key.trim();
            if !trimmed.is_empty() {
                req = req.bearer_auth(trimmed);
            }
        }

        let resp = req.send().await.map_err(|e| {
            TtsError::Http(format!(
                "HTTP TTS request to {} failed: {}",
                self.endpoint_url, e
            ))
        })?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            return Err(TtsError::Http(format!(
                "HTTP TTS returned {}: {}",
                status,
                body.chars().take(240).collect::<String>()
            )));
        }

        let bytes = resp
            .bytes()
            .await
            .map_err(|e| TtsError::Http(format!("Failed to read HTTP TTS audio: {}", e)))?;

        decode_audio_bytes(&bytes)
    }
}

/// Decodes WAV, MP3, OGG, or FLAC audio bytes into a mono `f32` `AudioBuffer`.
pub fn decode_audio_bytes(bytes: &[u8]) -> Result<AudioBuffer, TtsError> {
    if bytes.is_empty() {
        return Err(TtsError::Synthesis("TTS server returned empty audio".to_string()));
    }

    // Fast path: standard PCM/IEEE-float WAV via `hound`
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        if let Ok(buf) = decode_wav_hound(bytes) {
            return Ok(buf);
        }
    }

    // General path: WAV / MP3 / OGG / FLAC via `rodio::Decoder`
    let cursor = Cursor::new(bytes.to_vec());
    let decoder = rodio::Decoder::new(cursor)
        .map_err(|e| TtsError::Synthesis(format!("Failed to decode TTS audio stream: {}", e)))?;
    let sample_rate = decoder.sample_rate();
    let channels = decoder.channels().max(1) as usize;
    let interleaved: Vec<f32> = decoder.convert_samples::<f32>().collect();
    let mono = downmix_to_mono(&interleaved, channels);
    Ok(AudioBuffer {
        samples: mono,
        sample_rate,
    })
}

fn decode_wav_hound(bytes: &[u8]) -> Result<AudioBuffer, TtsError> {
    let cursor = Cursor::new(bytes);
    let mut reader = hound::WavReader::new(cursor)
        .map_err(|e| TtsError::Synthesis(format!("WAV decode error: {}", e)))?;
    let spec = reader.spec();
    let channels = spec.channels.max(1) as usize;
    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .filter_map(Result::ok)
            .collect(),
        hound::SampleFormat::Int => {
            let max_val = ((1_i64 << (spec.bits_per_sample.saturating_sub(1).max(1))) as f32).max(1.0);
            reader
                .samples::<i32>()
                .filter_map(Result::ok)
                .map(|s| (s as f32 / max_val).clamp(-1.0, 1.0))
                .collect()
        }
    };
    let mono = downmix_to_mono(&interleaved, channels);
    Ok(AudioBuffer {
        samples: mono,
        sample_rate: spec.sample_rate,
    })
}

fn downmix_to_mono(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    let mut mono = Vec::with_capacity(interleaved.len() / channels);
    for frame in interleaved.chunks(channels) {
        let sum: f32 = frame.iter().copied().sum();
        mono.push(sum / frame.len() as f32);
    }
    mono
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_pcm16_stereo_wav_to_mono() {
        let mut cursor = Cursor::new(Vec::new());
        {
            let spec = hound::WavSpec {
                channels: 2,
                sample_rate: 24000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut writer = hound::WavWriter::new(&mut cursor, spec).unwrap();
            for _ in 0..100 {
                writer.write_sample(16384_i16).unwrap();
                writer.write_sample(0_i16).unwrap();
            }
            writer.finalize().unwrap();
        }
        let buf = decode_audio_bytes(&cursor.into_inner()).unwrap();
        assert_eq!(buf.sample_rate, 24000);
        assert_eq!(buf.samples.len(), 100);
        assert!((buf.samples[0] - 0.25).abs() < 0.01);
    }
}
