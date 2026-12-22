pub mod manifest;

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use base64::Engine as _;
use thiserror::Error;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use manifest::{
    sanitize_slug, validate_flat_image_filename, CharacterManifest, CharacterPack, ManifestError,
    MoodDefinition, RecommendedVoice, ResolvedMood, ALLOWED_IMAGE_EXTENSIONS,
};

pub const DEFAULT_CHARACTER_ID: &str = "peekchan-default";
const MAX_ARCHIVE_ENTRIES: usize = 200;
const MAX_MANIFEST_BYTES: u64 = 512 * 1024;
const MAX_IMAGE_BYTES: u64 = 15 * 1024 * 1024;
const MAX_ARCHIVE_TOTAL_BYTES: u64 = 60 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum CharacterError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Manifest error: {0}")]
    Manifest(#[from] ManifestError),
    #[error("ZIP archive error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("Base64 decode error: {0}")]
    Base64(#[from] base64::DecodeError),
    #[error("Character pack '{0}' not found")]
    NotFound(String),
    #[error("Character pack '{0}' already exists")]
    AlreadyExists(String),
    #[error("Mood '{0}' not found in character pack")]
    MoodNotFound(String),
    #[error("Cannot delete the last remaining mood in a character pack")]
    CannotDeleteLastMood,
    #[error("Cannot delete the built-in default character pack")]
    CannotDeleteBuiltin,
    #[error("Invalid .peekpack archive: {0}")]
    InvalidArchive(String),
}

pub struct CharacterManager {
    characters_root: PathBuf,
}

impl CharacterManager {
    pub fn new(app_data_dir: &Path) -> Self {
        Self {
            characters_root: app_data_dir.join("characters"),
        }
    }

    pub fn characters_root(&self) -> &Path {
        &self.characters_root
    }

    /// Seeds `<app_data_dir>/characters/peekchan-default/` on first launch from bundled resources,
    /// and refreshes bundled default PNG assets whenever the bundled manifest version updates.
    pub fn ensure_default_seeded(&self, resource_default_dir: Option<&Path>) -> Result<(), CharacterError> {
        fs::create_dir_all(&self.characters_root)?;

        // Resolve source directory: bundled resource dir OR dev-mode relative path.
        let candidate_dirs: Vec<PathBuf> = [
            resource_default_dir.map(|p| p.to_path_buf()),
            Some(PathBuf::from("resources/characters/default")),
            Some(PathBuf::from("src-tauri/resources/characters/default")),
        ]
        .into_iter()
        .flatten()
        .collect();

        let Some(src_dir) = candidate_dirs
            .into_iter()
            .find(|p| p.join("character.json").exists())
        else {
            tracing::warn!(
                "Default character resource directory not found; skipping initial seeding"
            );
            return Ok(());
        };

        let target_dir = self.characters_root.join(DEFAULT_CHARACTER_ID);
        let installed_manifest_path = target_dir.join("character.json");

        if installed_manifest_path.exists() {
            let bundled = self.read_manifest(&src_dir)?;
            if let Ok(mut installed) = self.read_manifest(&target_dir) {
                if installed.version == bundled.version {
                    return Ok(());
                }
                // Refresh bundled sprite files and add any newly bundled moods while preserving user customizations.
                for entry in fs::read_dir(&src_dir)? {
                    let entry = entry?;
                    let path = entry.path();
                    if path.is_file() {
                        if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                            if name != "character.json" {
                                fs::copy(&path, target_dir.join(name))?;
                            }
                        }
                    }
                }
                for bundled_mood in bundled.moods {
                    let exists = installed
                        .moods
                        .iter()
                        .any(|m| m.id.eq_ignore_ascii_case(&bundled_mood.id));
                    if !exists {
                        installed.moods.push(bundled_mood);
                    }
                }
                installed.version = bundled.version;
                self.write_manifest(&target_dir, &installed)?;
                tracing::info!("Updated default PeekChan character sprites to v{}", installed.version);
                return Ok(());
            }
        }

        fs::create_dir_all(&target_dir)?;
        for entry in fs::read_dir(&src_dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_file() {
                if let Some(file_name) = path.file_name() {
                    fs::copy(&path, target_dir.join(file_name))?;
                }
            }
        }
        tracing::info!("Seeded default PeekChan character pack to {:?}", target_dir);
        Ok(())
    }

    pub fn list_packs(&self) -> Result<Vec<CharacterPack>, CharacterError> {
        fs::create_dir_all(&self.characters_root)?;
        let mut packs = Vec::new();
        for entry in fs::read_dir(&self.characters_root)? {
            let entry = entry?;
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let manifest_path = dir.join("character.json");
            if !manifest_path.exists() {
                continue;
            }
            match self.load_pack_from_dir(&dir) {
                Ok(pack) => packs.push(pack),
                Err(err) => {
                    tracing::warn!("Skipping invalid character pack {:?}: {}", dir, err);
                }
            }
        }

        packs.sort_by(|a, b| {
            let a_def = a.id == DEFAULT_CHARACTER_ID;
            let b_def = b.id == DEFAULT_CHARACTER_ID;
            b_def.cmp(&a_def).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(packs)
    }

    pub fn get_pack(&self, pack_id: &str) -> Result<CharacterPack, CharacterError> {
        let dir = self.pack_dir(pack_id)?;
        self.load_pack_from_dir(&dir)
    }

    /// Creates a brand new character pack seeded with 1 initial image (uploaded via path or base64).
    pub fn create_pack(
        &self,
        name: &str,
        author: Option<&str>,
        initial_mood_id: &str,
        initial_filename: &str,
        initial_image_bytes: &[u8],
        initial_description: Option<&str>,
    ) -> Result<CharacterPack, CharacterError> {
        let trimmed_name = name.trim();
        if trimmed_name.is_empty() {
            return Err(ManifestError::EmptyName.into());
        }
        let base_slug = sanitize_slug(trimmed_name);
        let id = if base_slug.is_empty() {
            format!("char-{}", &uuid::Uuid::new_v4().to_string()[..8])
        } else {
            self.unique_pack_id(&base_slug)
        };

        let mood_id = {
            let s = sanitize_slug(initial_mood_id);
            if s.is_empty() {
                "idle".to_string()
            } else {
                s
            }
        };

        let ext = extract_allowed_extension(initial_filename)?;
        let stored_file = format!("{}.{}", mood_id, ext);
        let dir = self.characters_root.join(&id);
        fs::create_dir_all(&dir)?;
        fs::write(dir.join(&stored_file), initial_image_bytes)?;

        let manifest = CharacterManifest {
            id: id.clone(),
            name: trimmed_name.to_string(),
            version: "1.0.0".to_string(),
            author: author
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Custom".to_string()),
            default_mood: mood_id.clone(),
            recommended_voice: RecommendedVoice::default(),
            moods: vec![MoodDefinition {
                id: mood_id,
                file: stored_file,
                talking_file: None,
                description: initial_description
                    .unwrap_or("Default relaxed listening expression")
                    .to_string(),
            }],
        };

        manifest.validate()?;
        self.write_manifest(&dir, &manifest)?;
        self.load_pack_from_dir(&dir)
    }

    /// Updates character pack metadata (name, author, default_mood).
    pub fn update_pack_meta(
        &self,
        pack_id: &str,
        name: Option<String>,
        author: Option<String>,
        default_mood: Option<String>,
    ) -> Result<CharacterPack, CharacterError> {
        let dir = self.pack_dir(pack_id)?;
        let mut manifest = self.read_manifest(&dir)?;

        if let Some(n) = name {
            if !n.trim().is_empty() {
                manifest.name = n.trim().to_string();
            }
        }
        if let Some(a) = author {
            manifest.author = a.trim().to_string();
        }
        if let Some(dm) = default_mood {
            if !manifest.moods.iter().any(|m| m.id == dm) {
                return Err(ManifestError::MissingDefaultMood(dm).into());
            }
            manifest.default_mood = dm;
        }

        manifest.validate()?;
        self.write_manifest(&dir, &manifest)?;
        self.load_pack_from_dir(&dir)
    }

    /// Deletes a non-builtin character pack.
    pub fn delete_pack(&self, pack_id: &str) -> Result<(), CharacterError> {
        if pack_id == DEFAULT_CHARACTER_ID {
            return Err(CharacterError::CannotDeleteBuiltin);
        }
        let dir = self.pack_dir(pack_id)?;
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    /// Adds a new mood image to an existing character pack (supports unlimited 1..N images).
    pub fn add_mood_from_bytes(
        &self,
        pack_id: &str,
        requested_mood_id: &str,
        original_filename: &str,
        image_bytes: &[u8],
        description: &str,
    ) -> Result<CharacterPack, CharacterError> {
        let dir = self.pack_dir(pack_id)?;
        let mut manifest = self.read_manifest(&dir)?;

        let ext = extract_allowed_extension(original_filename)?;
        let base_mood = {
            let s = sanitize_slug(requested_mood_id);
            if s.is_empty() {
                let stem = Path::new(original_filename)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("mood");
                let from_stem = sanitize_slug(stem);
                if from_stem.is_empty() {
                    "mood".to_string()
                } else {
                    from_stem
                }
            } else {
                s
            }
        };

        let mood_id = unique_mood_id(&manifest.moods, &base_mood);
        let file_name = unique_filename(&dir, &mood_id, &ext);
        fs::write(dir.join(&file_name), image_bytes)?;

        manifest.moods.push(MoodDefinition {
            id: mood_id,
            file: file_name,
            talking_file: None,
            description: description.trim().to_string(),
        });

        manifest.validate()?;
        self.write_manifest(&dir, &manifest)?;
        self.load_pack_from_dir(&dir)
    }

    /// Adds a mood image by copying a file from disk.
    pub fn add_mood_from_path(
        &self,
        pack_id: &str,
        requested_mood_id: &str,
        source_path: &Path,
        description: &str,
    ) -> Result<CharacterPack, CharacterError> {
        let filename = source_path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| ManifestError::InvalidFileReference(source_path.display().to_string()))?;
        let bytes = fs::read(source_path)?;
        self.add_mood_from_bytes(pack_id, requested_mood_id, filename, &bytes, description)
    }

    /// Updates a mood's ID and/or description.
    pub fn update_mood(
        &self,
        pack_id: &str,
        mood_id: &str,
        new_id: Option<String>,
        description: Option<String>,
    ) -> Result<CharacterPack, CharacterError> {
        let dir = self.pack_dir(pack_id)?;
        let mut manifest = self.read_manifest(&dir)?;

        let idx = manifest
            .moods
            .iter()
            .position(|m| m.id == mood_id)
            .ok_or_else(|| CharacterError::MoodNotFound(mood_id.to_string()))?;

        if let Some(desc) = description {
            manifest.moods[idx].description = desc.trim().to_string();
        }

        if let Some(raw_new_id) = new_id {
            let cleaned = sanitize_slug(&raw_new_id);
            if cleaned.is_empty() {
                return Err(ManifestError::InvalidMoodId(raw_new_id).into());
            }
            if cleaned != mood_id {
                if manifest
                    .moods
                    .iter()
                    .any(|m| m.id.eq_ignore_ascii_case(&cleaned))
                {
                    return Err(ManifestError::DuplicateMoodId(cleaned).into());
                }
                manifest.moods[idx].id = cleaned.clone();
                if manifest.default_mood == mood_id {
                    manifest.default_mood = cleaned;
                }
            }
        }

        manifest.validate()?;
        self.write_manifest(&dir, &manifest)?;
        self.load_pack_from_dir(&dir)
    }

    /// Sets or replaces the optional `talking_file` animation frame for a mood.
    pub fn set_mood_talking_file(
        &self,
        pack_id: &str,
        mood_id: &str,
        filename: Option<&str>,
        bytes: Option<&[u8]>,
    ) -> Result<CharacterPack, CharacterError> {
        let dir = self.pack_dir(pack_id)?;
        let mut manifest = self.read_manifest(&dir)?;

        let idx = manifest
            .moods
            .iter()
            .position(|m| m.id == mood_id)
            .ok_or_else(|| CharacterError::MoodNotFound(mood_id.to_string()))?;

        // Remove previous talking file if unreferenced elsewhere
        if let Some(old_talk) = manifest.moods[idx].talking_file.take() {
            remove_if_unreferenced(&dir, &manifest, &old_talk);
        }

        if let (Some(fname), Some(data)) = (filename, bytes) {
            let ext = extract_allowed_extension(fname)?;
            let stored = unique_filename(&dir, &format!("{}_talk", mood_id), &ext);
            fs::write(dir.join(&stored), data)?;
            manifest.moods[idx].talking_file = Some(stored);
        }

        manifest.validate()?;
        self.write_manifest(&dir, &manifest)?;
        self.load_pack_from_dir(&dir)
    }

    /// Removes a mood from a character pack (always keeps at least 1 mood).
    pub fn remove_mood(&self, pack_id: &str, mood_id: &str) -> Result<CharacterPack, CharacterError> {
        let dir = self.pack_dir(pack_id)?;
        let mut manifest = self.read_manifest(&dir)?;

        if manifest.moods.len() <= 1 {
            return Err(CharacterError::CannotDeleteLastMood);
        }

        let idx = manifest
            .moods
            .iter()
            .position(|m| m.id == mood_id)
            .ok_or_else(|| CharacterError::MoodNotFound(mood_id.to_string()))?;

        let removed = manifest.moods.remove(idx);
        if manifest.default_mood == removed.id {
            manifest.default_mood = manifest.moods[0].id.clone();
        }

        remove_if_unreferenced(&dir, &manifest, &removed.file);
        if let Some(ref talk) = removed.talking_file {
            remove_if_unreferenced(&dir, &manifest, talk);
        }

        manifest.validate()?;
        self.write_manifest(&dir, &manifest)?;
        self.load_pack_from_dir(&dir)
    }

    /// Exports a character pack as a `.peekpack` ZIP archive containing `character.json` + all referenced images.
    pub fn export_peekpack(&self, pack_id: &str, dest_zip_path: &Path) -> Result<(), CharacterError> {
        let dir = self.pack_dir(pack_id)?;
        let manifest = self.read_manifest(&dir)?;

        if let Some(parent) = dest_zip_path.parent() {
            fs::create_dir_all(parent)?;
        }

        let file = File::create(dest_zip_path)?;
        let mut zip = ZipWriter::new(file);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        let manifest_json = serde_json::to_string_pretty(&manifest)?;
        zip.start_file("character.json", options)?;
        zip.write_all(manifest_json.as_bytes())?;

        let mut written = std::collections::HashSet::new();
        for mood in &manifest.moods {
            for fname in std::iter::once(&mood.file).chain(mood.talking_file.iter()) {
                if written.insert(fname.clone()) {
                    let img_path = dir.join(fname);
                    if img_path.exists() {
                        let bytes = fs::read(&img_path)?;
                        zip.start_file(fname, options)?;
                        zip.write_all(&bytes)?;
                    }
                }
            }
        }

        zip.finish()?;
        Ok(())
    }

    /// Imports a `.peekpack` (or plain ZIP of character images) safely with zip-slip protection.
    pub fn import_peekpack(&self, zip_path: &Path) -> Result<CharacterPack, CharacterError> {
        let file = File::open(zip_path)?;
        let mut archive = ZipArchive::new(file)?;

        let mut manifest_opt: Option<CharacterManifest> = None;
        let mut image_entries: Vec<(String, Vec<u8>)> = Vec::new();
        let mut total_uncompressed_bytes: u64 = 0;

        if archive.len() > MAX_ARCHIVE_ENTRIES {
            return Err(CharacterError::InvalidArchive(format!(
                "Archive has too many entries ({}, max {})",
                archive.len(),
                MAX_ARCHIVE_ENTRIES
            )));
        }

        for i in 0..archive.len() {
            let entry = archive.by_index(i)?;
            if entry.is_dir() {
                continue;
            }
            // Take only flat basename to strictly prevent zip-slip path traversal
            let Some(enclosed) = entry.enclosed_name() else {
                continue;
            };
            let Some(base_name) = enclosed.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let base_name = base_name.to_string();

            if base_name.eq_ignore_ascii_case("character.json") {
                let mut raw = String::new();
                entry
                    .take(MAX_MANIFEST_BYTES + 1)
                    .read_to_string(&mut raw)?;
                if raw.len() as u64 > MAX_MANIFEST_BYTES {
                    return Err(CharacterError::InvalidArchive(
                        "character.json exceeds maximum allowed size (512 KB)".to_string(),
                    ));
                }
                manifest_opt = Some(serde_json::from_str::<CharacterManifest>(&raw)?);
            } else if validate_flat_image_filename(&base_name).is_ok() {
                let mut buf = Vec::new();
                entry.take(MAX_IMAGE_BYTES + 1).read_to_end(&mut buf)?;
                if buf.len() as u64 > MAX_IMAGE_BYTES {
                    return Err(CharacterError::InvalidArchive(format!(
                        "Image '{}' exceeds maximum allowed size (15 MB)",
                        base_name
                    )));
                }
                total_uncompressed_bytes = total_uncompressed_bytes.saturating_add(buf.len() as u64);
                if total_uncompressed_bytes > MAX_ARCHIVE_TOTAL_BYTES {
                    return Err(CharacterError::InvalidArchive(
                        "Archive exceeds maximum total uncompressed size (60 MB)".to_string(),
                    ));
                }
                image_entries.push((base_name, buf));
            }
        }

        if image_entries.is_empty() {
            return Err(CharacterError::InvalidArchive(
                "Archive contains no supported image files (PNG/WEBP/GIF/APNG)".to_string(),
            ));
        }

        let mut manifest = if let Some(m) = manifest_opt {
            m
        } else {
            // Auto-generate manifest from raw image zip!
            let fallback_name = zip_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Imported Character")
                .to_string();
            let mut moods = Vec::new();
            for (fname, _) in &image_entries {
                let stem = Path::new(fname)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("mood");
                let slug = {
                    let s = sanitize_slug(stem);
                    if s.is_empty() {
                        "mood".to_string()
                    } else {
                        s
                    }
                };
                let id = unique_mood_id(&moods, &slug);
                moods.push(MoodDefinition {
                    id: id.clone(),
                    file: fname.clone(),
                    talking_file: None,
                    description: format!("{} expression", id),
                });
            }
            let default_mood = moods
                .iter()
                .find(|m| m.id == "idle")
                .unwrap_or(&moods[0])
                .id
                .clone();

            CharacterManifest {
                id: sanitize_slug(&fallback_name),
                name: fallback_name,
                version: "1.0.0".to_string(),
                author: "Imported".to_string(),
                default_mood,
                recommended_voice: RecommendedVoice::default(),
                moods,
            }
        };

        // Ensure unique pack ID so we never overwrite built-in default or existing packs
        let base_id = {
            let s = sanitize_slug(&manifest.id);
            if s.is_empty() || s == DEFAULT_CHARACTER_ID {
                format!("imported-{}", sanitize_slug(&manifest.name))
            } else {
                s
            }
        };
        let final_id = self.unique_pack_id(&base_id);
        manifest.id = final_id.clone();

        // Filter out any moods whose file wasn't actually in the zip
        let available: std::collections::HashSet<&str> =
            image_entries.iter().map(|(n, _)| n.as_str()).collect();
        manifest.moods.retain(|m| available.contains(m.file.as_str()));
        for m in &mut manifest.moods {
            if let Some(ref talk) = m.talking_file {
                if !available.contains(talk.as_str()) {
                    m.talking_file = None;
                }
            }
        }
        if manifest.moods.is_empty() {
            return Err(CharacterError::InvalidArchive(
                "None of the images referenced by character.json exist in the archive".to_string(),
            ));
        }
        if !manifest.moods.iter().any(|m| m.id == manifest.default_mood) {
            manifest.default_mood = manifest.moods[0].id.clone();
        }

        manifest.validate()?;

        let target_dir = self.characters_root.join(&final_id);
        fs::create_dir_all(&target_dir)?;
        for (fname, data) in image_entries {
            fs::write(target_dir.join(fname), data)?;
        }
        self.write_manifest(&target_dir, &manifest)?;
        self.load_pack_from_dir(&target_dir)
    }

    pub fn decode_base64_payload(data_base64: &str) -> Result<Vec<u8>, CharacterError> {
        let stripped = match data_base64.split_once(",") {
            Some((prefix, rest)) if prefix.starts_with("data:") => rest,
            _ => data_base64,
        };
        Ok(base64::engine::general_purpose::STANDARD.decode(stripped.trim())?)
    }

    fn pack_dir(&self, pack_id: &str) -> Result<PathBuf, CharacterError> {
        if pack_id.contains('/') || pack_id.contains('\\') || pack_id.contains("..") {
            return Err(CharacterError::NotFound(pack_id.to_string()));
        }
        let dir = self.characters_root.join(pack_id);
        if !dir.join("character.json").exists() {
            return Err(CharacterError::NotFound(pack_id.to_string()));
        }
        Ok(dir)
    }

    fn read_manifest(&self, dir: &Path) -> Result<CharacterManifest, CharacterError> {
        let raw = fs::read_to_string(dir.join("character.json"))?;
        let manifest: CharacterManifest = serde_json::from_str(&raw)?;
        Ok(manifest)
    }

    fn write_manifest(&self, dir: &Path, manifest: &CharacterManifest) -> Result<(), CharacterError> {
        let json = serde_json::to_string_pretty(manifest)?;
        let tmp = dir.join("character.json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(&tmp, dir.join("character.json"))?;
        Ok(())
    }

    fn load_pack_from_dir(&self, dir: &Path) -> Result<CharacterPack, CharacterError> {
        let manifest = self.read_manifest(dir)?;
        manifest.validate()?;

        let moods = manifest
            .moods
            .iter()
            .map(|m| ResolvedMood {
                id: m.id.clone(),
                file: m.file.clone(),
                file_path: dir.join(&m.file).to_string_lossy().to_string(),
                talking_file: m.talking_file.clone(),
                talking_file_path: m
                    .talking_file
                    .as_ref()
                    .map(|t| dir.join(t).to_string_lossy().to_string()),
                description: m.description.clone(),
            })
            .collect();

        let prompt_preview = manifest.build_expression_prompt();

        Ok(CharacterPack {
            id: manifest.id.clone(),
            name: manifest.name,
            version: manifest.version,
            author: manifest.author,
            default_mood: manifest.default_mood,
            recommended_voice: manifest.recommended_voice,
            moods,
            dir_path: dir.to_string_lossy().to_string(),
            is_builtin: manifest.id == DEFAULT_CHARACTER_ID,
            prompt_preview,
        })
    }

    fn unique_pack_id(&self, base: &str) -> String {
        let clean = if base.is_empty() { "character" } else { base };
        if !self.characters_root.join(clean).exists() {
            return clean.to_string();
        }
        for n in 2..=999 {
            let candidate = format!("{}-{}", clean, n);
            if !self.characters_root.join(&candidate).exists() {
                return candidate;
            }
        }
        format!("{}-{}", clean, &uuid::Uuid::new_v4().to_string()[..8])
    }
}

fn extract_allowed_extension(filename: &str) -> Result<String, ManifestError> {
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !ALLOWED_IMAGE_EXTENSIONS.contains(&ext.as_str()) {
        return Err(ManifestError::UnsupportedExtension(filename.to_string()));
    }
    Ok(ext)
}

fn unique_mood_id(existing: &[MoodDefinition], base: &str) -> String {
    if !existing.iter().any(|m| m.id.eq_ignore_ascii_case(base)) {
        return base.to_string();
    }
    for n in 2..=999 {
        let candidate = format!("{}_{}", base, n);
        if !existing.iter().any(|m| m.id.eq_ignore_ascii_case(&candidate)) {
            return candidate;
        }
    }
    format!("{}_{}", base, &uuid::Uuid::new_v4().to_string()[..6])
}

fn unique_filename(dir: &Path, stem: &str, ext: &str) -> String {
    let first = format!("{}.{}", stem, ext);
    if !dir.join(&first).exists() {
        return first;
    }
    for n in 2..=999 {
        let candidate = format!("{}_{}.{}", stem, n, ext);
        if !dir.join(&candidate).exists() {
            return candidate;
        }
    }
    format!("{}_{}.{}", stem, &uuid::Uuid::new_v4().to_string()[..6], ext)
}

fn remove_if_unreferenced(dir: &Path, manifest: &CharacterManifest, filename: &str) {
    let still_used = manifest
        .moods
        .iter()
        .any(|m| m.file == filename || m.talking_file.as_deref() == Some(filename));
    if !still_used {
        let _ = fs::remove_file(dir.join(filename));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TINY_PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52,
    ];

    #[test]
    fn crud_unlimited_moods_and_peekpack_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let mgr = CharacterManager::new(tmp.path());

        // 1-image pack works & omits mood tags
        let pack = mgr
            .create_pack("Miko", Some("Dev"), "idle", "idle.png", TINY_PNG, Some("Idle look"))
            .unwrap();
        assert_eq!(pack.moods.len(), 1);
        assert!(pack.prompt_preview.is_empty());

        // Cannot delete last mood
        assert!(matches!(
            mgr.remove_mood(&pack.id, "idle"),
            Err(CharacterError::CannotDeleteLastMood)
        ));

        // Add multiple moods dynamically
        let pack = mgr
            .add_mood_from_bytes(&pack.id, "happy", "happy.webp", TINY_PNG, "Big smile")
            .unwrap();
        let pack = mgr
            .add_mood_from_bytes(&pack.id, "coding", "coding.gif", TINY_PNG, "Typing fast")
            .unwrap();
        assert_eq!(pack.moods.len(), 3);
        assert!(pack.prompt_preview.contains("[mood:coding]"));

        // Attach talking frame
        let pack = mgr
            .set_mood_talking_file(&pack.id, "happy", Some("talk.png"), Some(TINY_PNG))
            .unwrap();
        assert!(pack.moods.iter().find(|m| m.id == "happy").unwrap().talking_file.is_some());

        // Export to .peekpack and re-import as a new pack
        let zip_path = tmp.path().join("miko.peekpack");
        mgr.export_peekpack(&pack.id, &zip_path).unwrap();
        let imported = mgr.import_peekpack(&zip_path).unwrap();
        assert_ne!(imported.id, pack.id);
        assert_eq!(imported.moods.len(), 3);
        assert!(imported
            .moods
            .iter()
            .find(|m| m.id == "happy")
            .unwrap()
            .talking_file
            .is_some());
    }
}
