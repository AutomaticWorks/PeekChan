use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const ALLOWED_IMAGE_EXTENSIONS: &[&str] = &["png", "webp", "gif", "apng", "jpg", "jpeg"];

#[derive(Debug, Error)]
pub enum ManifestError {
    #[error("Character ID cannot be empty")]
    EmptyId,
    #[error("Character name cannot be empty")]
    EmptyName,
    #[error("Character pack must contain at least 1 mood image")]
    NoMoods,
    #[error("Duplicate mood ID '{0}'")]
    DuplicateMoodId(String),
    #[error("Invalid mood ID '{0}': must contain at least one alphanumeric character")]
    InvalidMoodId(String),
    #[error("Invalid file reference '{0}': must be a flat relative filename without path separators")]
    InvalidFileReference(String),
    #[error("Unsupported image extension for '{0}'")]
    UnsupportedExtension(String),
    #[error("Default mood '{0}' does not exist in moods list")]
    MissingDefaultMood(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct RecommendedVoice {
    pub engine: String,
    pub voice_id: String,
    pub ja_voice_id: Option<String>,
    pub pitch_semitones: f32,
    pub speed: f32,
}

impl Default for RecommendedVoice {
    fn default() -> Self {
        Self {
            engine: "kokoro".to_string(),
            voice_id: "af_kore".to_string(),
            ja_voice_id: Some("jf_alpha".to_string()),
            pitch_semitones: 1.5,
            speed: 1.05,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MoodDefinition {
    pub id: String,
    pub file: String,
    #[serde(default)]
    pub talking_file: Option<String>,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CharacterManifest {
    pub id: String,
    pub name: String,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default = "default_author")]
    pub author: String,
    pub default_mood: String,
    #[serde(default)]
    pub recommended_voice: RecommendedVoice,
    pub moods: Vec<MoodDefinition>,
}

fn default_version() -> String {
    "1.0.0".to_string()
}

fn default_author() -> String {
    "Custom".to_string()
}

/// Resolved mood sent to frontend with absolute filesystem paths for Tauri `convertFileSrc`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedMood {
    pub id: String,
    pub file: String,
    pub file_path: String,
    pub talking_file: Option<String>,
    pub talking_file_path: Option<String>,
    pub description: String,
}

/// Full resolved character pack sent to the frontend.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CharacterPack {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub default_mood: String,
    pub recommended_voice: RecommendedVoice,
    pub moods: Vec<ResolvedMood>,
    pub dir_path: String,
    pub is_builtin: bool,
    pub prompt_preview: String,
}

impl CharacterManifest {
    pub fn validate(&self) -> Result<(), ManifestError> {
        if self.id.trim().is_empty() {
            return Err(ManifestError::EmptyId);
        }
        if self.name.trim().is_empty() {
            return Err(ManifestError::EmptyName);
        }
        if self.moods.is_empty() {
            return Err(ManifestError::NoMoods);
        }

        let mut seen = std::collections::HashSet::new();
        for mood in &self.moods {
            let norm = sanitize_slug(&mood.id);
            if norm.is_empty() {
                return Err(ManifestError::InvalidMoodId(mood.id.clone()));
            }
            if !seen.insert(mood.id.to_lowercase()) {
                return Err(ManifestError::DuplicateMoodId(mood.id.clone()));
            }
            validate_flat_image_filename(&mood.file)?;
            if let Some(ref talk) = mood.talking_file {
                validate_flat_image_filename(talk)?;
            }
        }

        if !self.moods.iter().any(|m| m.id == self.default_mood) {
            return Err(ManifestError::MissingDefaultMood(self.default_mood.clone()));
        }

        Ok(())
    }

    /// Dynamically constructs the `[EXPRESSION CONTROL]` prompt block from `1..N` moods.
    /// Per spec:
    /// - If `moods.len() <= 1`: returns empty string (omit mood tag instructions completely).
    /// - If `moods.len() > 1`: emits the exact allowed `[mood:<id>]` tags and descriptions.
    pub fn build_expression_prompt(&self) -> String {
        if self.moods.len() <= 1 {
            return String::new();
        }
        let mut out = String::from(
            "[EXPRESSION CONTROL]\nYou have an on-screen avatar. Prefix sentences or mood shifts with one of these exact tags:\n",
        );
        for m in &self.moods {
            let desc = if m.description.trim().is_empty() {
                format!("{} expression", m.id)
            } else {
                m.description.trim().to_string()
            };
            out.push_str(&format!("- [mood:{}] — {}\n", m.id, desc));
        }
        out.push_str(
            "Only use tags from this exact list. You may switch moods mid-response when your emotion changes.",
        );
        out
    }
}

pub fn validate_flat_image_filename(name: &str) -> Result<(), ManifestError> {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
        || name.starts_with('.')
    {
        return Err(ManifestError::InvalidFileReference(name.to_string()));
    }
    let ext = name
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if !ALLOWED_IMAGE_EXTENSIONS.contains(&ext.as_str()) {
        return Err(ManifestError::UnsupportedExtension(name.to_string()));
    }
    Ok(())
}

/// Converts arbitrary user input or filenames into a safe lowercase slug (`[a-z0-9_-]`).
pub fn sanitize_slug(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_sep = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_sep = false;
        } else if (ch == '-' || ch == '_' || ch.is_whitespace()) && !prev_sep && !out.is_empty() {
            out.push('_');
            prev_sep = true;
        }
    }
    out.trim_end_matches('_').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_manifest(count: usize) -> CharacterManifest {
        let moods = (0..count)
            .map(|i| MoodDefinition {
                id: if i == 0 {
                    "idle".to_string()
                } else {
                    format!("mood_{}", i)
                },
                file: format!("sprite_{}.png", i),
                talking_file: None,
                description: format!("Description {}", i),
            })
            .collect();

        CharacterManifest {
            id: "test-pack".to_string(),
            name: "TestChan".to_string(),
            version: "1.0.0".to_string(),
            author: "Tester".to_string(),
            default_mood: "idle".to_string(),
            recommended_voice: RecommendedVoice::default(),
            moods,
        }
    }

    #[test]
    fn single_image_character_omits_mood_prompt() {
        let m = sample_manifest(1);
        assert!(m.validate().is_ok());
        assert!(m.build_expression_prompt().is_empty());
    }

    #[test]
    fn multi_image_character_generates_exact_mood_tags() {
        let m = sample_manifest(3);
        assert!(m.validate().is_ok());
        let prompt = m.build_expression_prompt();
        assert!(prompt.contains("[mood:idle]"));
        assert!(prompt.contains("[mood:mood_1]"));
        assert!(prompt.contains("[mood:mood_2]"));
    }

    #[test]
    fn rejects_path_traversal_and_duplicate_moods() {
        let mut m = sample_manifest(2);
        m.moods[1].file = "../evil.png".to_string();
        assert!(matches!(
            m.validate(),
            Err(ManifestError::InvalidFileReference(_))
        ));

        let mut dup = sample_manifest(2);
        dup.moods[1].id = "idle".to_string();
        assert!(matches!(
            dup.validate(),
            Err(ManifestError::DuplicateMoodId(_))
        ));
    }

    #[test]
    fn slug_sanitization_works() {
        assert_eq!(sanitize_slug("  Super Happy! "), "super_happy");
        assert_eq!(sanitize_slug("sleepy-cat_01"), "sleepy_cat_01");
        assert_eq!(sanitize_slug("!!!"), "");
    }

    #[test]
    fn rejects_empty_fields_invalid_moods_and_missing_default_mood() {
        let mut empty_id = sample_manifest(1);
        empty_id.id = "   ".to_string();
        assert!(matches!(empty_id.validate(), Err(ManifestError::EmptyId)));

        let mut empty_name = sample_manifest(1);
        empty_name.name = "".to_string();
        assert!(matches!(empty_name.validate(), Err(ManifestError::EmptyName)));

        let mut no_moods = sample_manifest(0);
        no_moods.default_mood = "idle".to_string();
        assert!(matches!(no_moods.validate(), Err(ManifestError::NoMoods)));

        let mut bad_mood = sample_manifest(2);
        bad_mood.moods[1].id = "!!!".to_string();
        assert!(matches!(
            bad_mood.validate(),
            Err(ManifestError::InvalidMoodId(_))
        ));

        let mut case_dup = sample_manifest(2);
        case_dup.moods[1].id = "IDLE".to_string();
        assert!(matches!(
            case_dup.validate(),
            Err(ManifestError::DuplicateMoodId(_))
        ));

        let mut missing_default = sample_manifest(2);
        missing_default.default_mood = "nonexistent".to_string();
        assert!(matches!(
            missing_default.validate(),
            Err(ManifestError::MissingDefaultMood(_))
        ));
    }

    #[test]
    fn validates_talking_files_and_supported_image_extensions() {
        let mut bad_talk = sample_manifest(1);
        bad_talk.moods[0].talking_file = Some("nested/talk.png".to_string());
        assert!(matches!(
            bad_talk.validate(),
            Err(ManifestError::InvalidFileReference(_))
        ));

        let mut hidden_file = sample_manifest(1);
        hidden_file.moods[0].file = ".secret.png".to_string();
        assert!(matches!(
            hidden_file.validate(),
            Err(ManifestError::InvalidFileReference(_))
        ));

        let mut bad_ext = sample_manifest(1);
        bad_ext.moods[0].file = "sprite.svg".to_string();
        assert!(matches!(
            bad_ext.validate(),
            Err(ManifestError::UnsupportedExtension(_))
        ));

        let mut all_valid = sample_manifest(1);
        all_valid.moods = vec![
            MoodDefinition { id: "m1".into(), file: "a.png".into(), talking_file: Some("a_talk.webp".into()), description: "PNG".into() },
            MoodDefinition { id: "m2".into(), file: "b.gif".into(), talking_file: Some("b_talk.apng".into()), description: "GIF".into() },
            MoodDefinition { id: "m3".into(), file: "c.jpg".into(), talking_file: Some("c_talk.jpeg".into()), description: "JPG".into() },
        ];
        all_valid.default_mood = "m1".into();
        assert!(all_valid.validate().is_ok());
    }

    #[test]
    fn deserializes_minimal_character_json_with_defaults() {
        let raw = r#"{
            "id": "mini-chan",
            "name": "MiniChan",
            "default_mood": "idle",
            "moods": [
                { "id": "idle", "file": "idle.webp" }
            ]
        }"#;
        let parsed: CharacterManifest = serde_json::from_str(raw).unwrap();
        assert!(parsed.validate().is_ok());
        assert_eq!(parsed.version, "1.0.0");
        assert_eq!(parsed.author, "Custom");
        assert_eq!(parsed.recommended_voice.engine, "kokoro");
        assert!(parsed.build_expression_prompt().is_empty());
    }

    #[test]
    fn bundled_default_character_json_is_valid_and_all_sprites_exist() {
        let default_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("characters")
            .join("default");
        let raw = std::fs::read_to_string(default_dir.join("character.json"))
            .expect("Bundled default character.json should exist");
        let manifest: CharacterManifest =
            serde_json::from_str(&raw).expect("Bundled character.json must parse cleanly");
        assert!(manifest.validate().is_ok());
        assert!(!manifest.moods.is_empty());

        for mood in &manifest.moods {
            assert!(
                default_dir.join(&mood.file).exists(),
                "Missing bundled sprite file '{}' for mood '{}'",
                mood.file,
                mood.id
            );
            if let Some(ref talk) = mood.talking_file {
                assert!(
                    default_dir.join(talk).exists(),
                    "Missing bundled talking sprite '{}'",
                    talk
                );
            }
        }
    }
}
