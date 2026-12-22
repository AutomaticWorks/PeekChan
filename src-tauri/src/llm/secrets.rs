use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::LlmProviderKind;

const KEYRING_SERVICE: &str = "dev.peekchan.app";
const HTTP_TTS_ACCOUNT_KEY: &str = "api_key:http_tts";
const HTTP_STT_ACCOUNT_KEY: &str = "api_key:http_stt";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NamedSecretStatus {
    pub name: String,
    pub has_key: bool,
    pub masked_preview: Option<String>,
    pub storage_backend: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiKeyStatus {
    pub provider: LlmProviderKind,
    pub has_key: bool,
    pub masked_preview: Option<String>,
    /// One of `"keychain"`, `"fallback_file"`, `"env"`, or `"none"`.
    pub storage_backend: String,
    pub requires_api_key: bool,
}

/// Manages LLM provider API keys using the OS keychain (`keyring`) with a graceful
/// fallback to `<app_data_dir>/secrets.json` (excluded from `config.json`) plus env vars.
pub struct SecretStore {
    fallback_path: PathBuf,
}

impl SecretStore {
    pub fn new(app_data_dir: &Path) -> Self {
        Self {
            fallback_path: app_data_dir.join("secrets.json"),
        }
    }

    pub fn provider_requires_key(provider: LlmProviderKind) -> bool {
        matches!(
            provider,
            LlmProviderKind::Deepseek
                | LlmProviderKind::Openrouter
                | LlmProviderKind::Openai
                | LlmProviderKind::Anthropic
                | LlmProviderKind::Gemini
        )
    }

    pub fn provider_account_key(provider: LlmProviderKind) -> String {
        format!("api_key:{:?}", provider).to_ascii_lowercase()
    }

    pub fn provider_env_var(provider: LlmProviderKind) -> Option<&'static str> {
        match provider {
            LlmProviderKind::Deepseek => Some("DEEPSEEK_API_KEY"),
            LlmProviderKind::Openrouter => Some("OPENROUTER_API_KEY"),
            LlmProviderKind::Openai => Some("OPENAI_API_KEY"),
            LlmProviderKind::Anthropic => Some("ANTHROPIC_API_KEY"),
            LlmProviderKind::Gemini => Some("GEMINI_API_KEY"),
            LlmProviderKind::Ollama
            | LlmProviderKind::LmStudio
            | LlmProviderKind::LlamaCpp
            | LlmProviderKind::Custom => None,
        }
    }

    /// Saves or clears a provider's API key. Empty/whitespace deletes the stored key.
    pub fn set_api_key(
        &self,
        provider: LlmProviderKind,
        raw_key: &str,
    ) -> Result<ApiKeyStatus, String> {
        let trimmed = raw_key.trim();
        if trimmed.is_empty() {
            return self.delete_api_key(provider);
        }

        let account = Self::provider_account_key(provider);
        let stored_in_keychain = match keyring::Entry::new(KEYRING_SERVICE, &account) {
            Ok(entry) => match entry.set_password(trimmed) {
                Ok(()) => {
                    // Clean up any stale fallback copy so keychain is single source of truth
                    let _ = self.remove_from_fallback(&account);
                    true
                }
                Err(err) => {
                    tracing::warn!(
                        "OS keychain write failed for {} ({}); using local secrets fallback",
                        account,
                        err
                    );
                    false
                }
            },
            Err(err) => {
                tracing::warn!(
                    "OS keychain unavailable ({}); using local secrets fallback",
                    err
                );
                false
            }
        };

        if !stored_in_keychain {
            self.write_to_fallback(&account, trimmed)?;
        }

        Ok(self.get_status(provider))
    }

    pub fn delete_api_key(&self, provider: LlmProviderKind) -> Result<ApiKeyStatus, String> {
        let account = Self::provider_account_key(provider);
        if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, &account) {
            let _ = entry.delete_credential();
        }
        let _ = self.remove_from_fallback(&account);
        Ok(self.get_status(provider))
    }

    /// Resolves the raw secret key (for backend HTTP requests only — never send raw keys to UI).
    pub fn get_api_key(&self, provider: LlmProviderKind) -> Option<(String, &'static str)> {
        let account = Self::provider_account_key(provider);

        // 1. OS Keychain
        if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, &account) {
            if let Ok(secret) = entry.get_password() {
                let trimmed = secret.trim().to_string();
                if !trimmed.is_empty() {
                    return Some((trimmed, "keychain"));
                }
            }
        }

        // 2. Local fallback secrets.json
        if let Some(secret) = self.read_from_fallback(&account) {
            let trimmed = secret.trim().to_string();
            if !trimmed.is_empty() {
                return Some((trimmed, "fallback_file"));
            }
        }

        // 3. Environment variable convenience fallback
        if let Some(env_name) = Self::provider_env_var(provider) {
            if let Ok(val) = std::env::var(env_name) {
                let trimmed = val.trim().to_string();
                if !trimmed.is_empty() {
                    return Some((trimmed, "env"));
                }
            }
        }

        None
    }

    pub fn get_status(&self, provider: LlmProviderKind) -> ApiKeyStatus {
        let requires_api_key = Self::provider_requires_key(provider);
        match self.get_api_key(provider) {
            Some((secret, backend)) => ApiKeyStatus {
                provider,
                has_key: true,
                masked_preview: Some(mask_secret(&secret)),
                storage_backend: backend.to_string(),
                requires_api_key,
            },
            None => ApiKeyStatus {
                provider,
                has_key: false,
                masked_preview: None,
                storage_backend: "none".to_string(),
                requires_api_key,
            },
        }
    }

    pub fn set_http_tts_api_key(&self, raw_key: &str) -> Result<NamedSecretStatus, String> {
        let trimmed = raw_key.trim();
        if trimmed.is_empty() {
            return self.delete_http_tts_api_key();
        }
        let stored_in_keychain = match keyring::Entry::new(KEYRING_SERVICE, HTTP_TTS_ACCOUNT_KEY) {
            Ok(entry) => match entry.set_password(trimmed) {
                Ok(()) => {
                    let _ = self.remove_from_fallback(HTTP_TTS_ACCOUNT_KEY);
                    true
                }
                Err(_) => false,
            },
            Err(_) => false,
        };
        if !stored_in_keychain {
            self.write_to_fallback(HTTP_TTS_ACCOUNT_KEY, trimmed)?;
        }
        Ok(self.get_http_tts_api_key_status())
    }

    pub fn delete_http_tts_api_key(&self) -> Result<NamedSecretStatus, String> {
        if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, HTTP_TTS_ACCOUNT_KEY) {
            let _ = entry.delete_credential();
        }
        let _ = self.remove_from_fallback(HTTP_TTS_ACCOUNT_KEY);
        Ok(self.get_http_tts_api_key_status())
    }

    pub fn get_http_tts_api_key(&self) -> Option<(String, &'static str)> {
        if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, HTTP_TTS_ACCOUNT_KEY) {
            if let Ok(secret) = entry.get_password() {
                let trimmed = secret.trim().to_string();
                if !trimmed.is_empty() {
                    return Some((trimmed, "keychain"));
                }
            }
        }
        if let Some(secret) = self.read_from_fallback(HTTP_TTS_ACCOUNT_KEY) {
            let trimmed = secret.trim().to_string();
            if !trimmed.is_empty() {
                return Some((trimmed, "fallback_file"));
            }
        }
        None
    }

    pub fn get_http_tts_api_key_status(&self) -> NamedSecretStatus {
        match self.get_http_tts_api_key() {
            Some((secret, backend)) => NamedSecretStatus {
                name: "http_tts".to_string(),
                has_key: true,
                masked_preview: Some(mask_secret(&secret)),
                storage_backend: backend.to_string(),
            },
            None => NamedSecretStatus {
                name: "http_tts".to_string(),
                has_key: false,
                masked_preview: None,
                storage_backend: "none".to_string(),
            },
        }
    }

    pub fn set_http_stt_api_key(&self, raw_key: &str) -> Result<NamedSecretStatus, String> {
        let trimmed = raw_key.trim();
        if trimmed.is_empty() {
            return self.delete_http_stt_api_key();
        }
        let stored_in_keychain = match keyring::Entry::new(KEYRING_SERVICE, HTTP_STT_ACCOUNT_KEY) {
            Ok(entry) => match entry.set_password(trimmed) {
                Ok(()) => {
                    let _ = self.remove_from_fallback(HTTP_STT_ACCOUNT_KEY);
                    true
                }
                Err(_) => false,
            },
            Err(_) => false,
        };
        if !stored_in_keychain {
            self.write_to_fallback(HTTP_STT_ACCOUNT_KEY, trimmed)?;
        }
        Ok(self.get_http_stt_api_key_status())
    }

    pub fn delete_http_stt_api_key(&self) -> Result<NamedSecretStatus, String> {
        if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, HTTP_STT_ACCOUNT_KEY) {
            let _ = entry.delete_credential();
        }
        let _ = self.remove_from_fallback(HTTP_STT_ACCOUNT_KEY);
        Ok(self.get_http_stt_api_key_status())
    }

    pub fn get_http_stt_api_key(&self) -> Option<(String, &'static str)> {
        if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, HTTP_STT_ACCOUNT_KEY) {
            if let Ok(secret) = entry.get_password() {
                let trimmed = secret.trim().to_string();
                if !trimmed.is_empty() {
                    return Some((trimmed, "keychain"));
                }
            }
        }
        if let Some(secret) = self.read_from_fallback(HTTP_STT_ACCOUNT_KEY) {
            let trimmed = secret.trim().to_string();
            if !trimmed.is_empty() {
                return Some((trimmed, "fallback_file"));
            }
        }
        None
    }

    pub fn get_http_stt_api_key_status(&self) -> NamedSecretStatus {
        match self.get_http_stt_api_key() {
            Some((secret, backend)) => NamedSecretStatus {
                name: "http_stt".to_string(),
                has_key: true,
                masked_preview: Some(mask_secret(&secret)),
                storage_backend: backend.to_string(),
            },
            None => NamedSecretStatus {
                name: "http_stt".to_string(),
                has_key: false,
                masked_preview: None,
                storage_backend: "none".to_string(),
            },
        }
    }

    fn read_fallback_map(&self) -> HashMap<String, String> {
        let Ok(raw) = fs::read_to_string(&self.fallback_path) else {
            return HashMap::new();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    fn read_from_fallback(&self, account: &str) -> Option<String> {
        self.read_fallback_map().get(account).cloned()
    }

    fn write_to_fallback(&self, account: &str, value: &str) -> Result<(), String> {
        if let Some(parent) = self.fallback_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Failed to create secrets dir: {}", e))?;
        }
        let mut map = self.read_fallback_map();
        map.insert(account.to_string(), value.to_string());
        let json = serde_json::to_string_pretty(&map)
            .map_err(|e| format!("Failed to serialize secrets: {}", e))?;
        fs::write(&self.fallback_path, json)
            .map_err(|e| format!("Failed to write fallback secrets file: {}", e))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.fallback_path, fs::Permissions::from_mode(0o600));
        }

        Ok(())
    }

    fn remove_from_fallback(&self, account: &str) -> Result<(), String> {
        if !self.fallback_path.exists() {
            return Ok(());
        }
        let mut map = self.read_fallback_map();
        if map.remove(account).is_some() {
            let json = serde_json::to_string_pretty(&map)
                .map_err(|e| format!("Failed to serialize secrets: {}", e))?;
            fs::write(&self.fallback_path, json)
                .map_err(|e| format!("Failed to update fallback secrets file: {}", e))?;
        }
        Ok(())
    }
}

pub fn mask_secret(secret: &str) -> String {
    let chars: Vec<char> = secret.chars().collect();
    if chars.len() <= 6 {
        return "••••••".to_string();
    }
    let prefix: String = chars.iter().take(4).collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    format!("{}••••{}", prefix, suffix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_api_keys_safely() {
        assert_eq!(mask_secret("sk-1234567890abcd"), "sk-1••••abcd");
        assert_eq!(mask_secret("short"), "••••••");
    }

    #[test]
    fn fallback_file_roundtrip_works() {
        let dir = tempfile::tempdir().unwrap();
        let store = SecretStore::new(dir.path());
        store
            .write_to_fallback("api_key:custom", "sk-test-secret-9999")
            .unwrap();
        assert_eq!(
            store.read_from_fallback("api_key:custom").as_deref(),
            Some("sk-test-secret-9999")
        );
        store.remove_from_fallback("api_key:custom").unwrap();
        assert!(store.read_from_fallback("api_key:custom").is_none());
    }
}
