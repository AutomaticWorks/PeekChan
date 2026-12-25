use std::cmp::Ordering;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use reqwest::redirect::Policy;
use reqwest::{Client, StatusCode, Url};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};
use tokio_util::sync::CancellationToken;

use crate::lock_unpoisoned;

pub const GITHUB_REPO: &str = "AutomaticWorks/PeekChan";
pub const GITHUB_LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/AutomaticWorks/PeekChan/releases/latest";
pub const GITHUB_RELEASES_URL: &str = "https://github.com/AutomaticWorks/PeekChan/releases";

const MAX_INSTALLER_SIZE_BYTES: u64 = 512 * 1024 * 1024; // 512 MiB safety cap
const MAX_CHECKSUMS_SIZE_BYTES: usize = 256 * 1024; // 256 KiB

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_name: String,
    pub release_notes: String,
    pub release_url: String,
    pub published_at: Option<String>,
    pub asset_name: Option<String>,
    pub asset_size_bytes: Option<u64>,
    pub can_auto_install: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateDownloadProgressPayload {
    pub status: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: f32,
    pub speed_bps: u64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateInstallOutcome {
    pub action: String,
    pub message: String,
    pub installer_path: Option<String>,
    pub will_exit: bool,
}

#[derive(Debug, Clone)]
struct CachedRelease {
    latest_version: String,
    release_url: String,
    asset_name: Option<String>,
    asset_download_url: Option<String>,
    asset_size_bytes: Option<u64>,
    asset_sha256: Option<String>,
    checksums_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GithubReleaseResponse {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<GithubReleaseAsset>,
}

#[derive(Debug, Clone, Deserialize)]
struct GithubReleaseAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

struct ActiveDownloadGuard<'a> {
    slot: &'a Mutex<Option<CancellationToken>>,
}

impl Drop for ActiveDownloadGuard<'_> {
    fn drop(&mut self) {
        *lock_unpoisoned(self.slot) = None;
    }
}

pub struct UpdaterManager {
    updates_dir: PathBuf,
    latest_checked: Mutex<Option<CachedRelease>>,
    active_cancel: Mutex<Option<CancellationToken>>,
}

impl UpdaterManager {
    pub fn new(app_data_dir: &Path) -> Self {
        Self {
            updates_dir: app_data_dir.join("updates"),
            latest_checked: Mutex::new(None),
            active_cancel: Mutex::new(None),
        }
    }

    pub fn current_version() -> String {
        env!("CARGO_PKG_VERSION").to_string()
    }

    pub fn cancel_download(&self) -> bool {
        let guard = lock_unpoisoned(&self.active_cancel);
        if let Some(token) = guard.as_ref() {
            token.cancel();
            true
        } else {
            false
        }
    }

    pub fn open_release_page(&self, app: &AppHandle) -> Result<(), String> {
        use tauri_plugin_opener::OpenerExt;

        let url = {
            let guard = lock_unpoisoned(&self.latest_checked);
            guard
                .as_ref()
                .map(|r| r.release_url.clone())
                .filter(|u| is_trusted_github_url(u))
                .unwrap_or_else(|| GITHUB_RELEASES_URL.to_string())
        };

        app.opener()
            .open_url(&url, None::<&str>)
            .map_err(|e| format!("Failed to open release page: {}", e))
    }

    pub async fn check_for_updates(&self) -> Result<UpdateCheckResult, String> {
        let current_version = Self::current_version();
        let client = build_updater_client(Duration::from_secs(15))?;

        let resp = client
            .get(GITHUB_LATEST_RELEASE_API)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            .map_err(format_network_error)?;

        if resp.status() == StatusCode::NOT_FOUND {
            *lock_unpoisoned(&self.latest_checked) = None;
            return Ok(UpdateCheckResult {
                current_version: current_version.clone(),
                latest_version: current_version,
                update_available: false,
                release_name: String::new(),
                release_notes: String::new(),
                release_url: GITHUB_RELEASES_URL.to_string(),
                published_at: None,
                asset_name: None,
                asset_size_bytes: None,
                can_auto_install: false,
            });
        }

        if resp.status() == StatusCode::FORBIDDEN || resp.status() == StatusCode::TOO_MANY_REQUESTS
        {
            return Err(
                "GitHub API rate limit reached. Please try checking again in a few minutes."
                    .to_string(),
            );
        }

        if !resp.status().is_success() {
            return Err(format!(
                "Update server returned HTTP {}. Please try again later.",
                resp.status().as_u16()
            ));
        }

        let release: GithubReleaseResponse = resp
            .json()
            .await
            .map_err(|e| format!("Failed to parse GitHub release metadata: {}", e))?;

        if release.draft {
            *lock_unpoisoned(&self.latest_checked) = None;
            return Ok(UpdateCheckResult {
                current_version: current_version.clone(),
                latest_version: current_version,
                update_available: false,
                release_name: String::new(),
                release_notes: String::new(),
                release_url: GITHUB_RELEASES_URL.to_string(),
                published_at: None,
                asset_name: None,
                asset_size_bytes: None,
                can_auto_install: false,
            });
        }

        let latest_version = normalize_version_string(&release.tag_name);
        let update_available = is_newer_version(&current_version, &latest_version);

        let release_url = release
            .html_url
            .filter(|u| is_trusted_github_url(u))
            .unwrap_or_else(|| GITHUB_RELEASES_URL.to_string());

        let release_name = release
            .name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("PeekChan v{}", latest_version));

        let release_notes = release.body.unwrap_or_default().trim().to_string();

        let checksums_url = release
            .assets
            .iter()
            .find(|a| {
                let lower = a.name.to_ascii_lowercase();
                lower == "sha256sums.txt" || lower == "sha256sums"
            })
            .map(|a| a.browser_download_url.clone())
            .filter(|u| is_trusted_github_url(u));

        let selected_asset = select_platform_asset(
            &release.assets,
            std::env::consts::OS,
            std::env::consts::ARCH,
        );

        let (asset_name, asset_download_url, asset_size_bytes, asset_sha256) =
            if let Some(asset) = selected_asset {
                (
                    Some(asset.name.clone()),
                    Some(asset.browser_download_url.clone()),
                    (asset.size > 0).then_some(asset.size),
                    asset.digest.as_deref().and_then(parse_asset_digest),
                )
            } else {
                (None, None, None, None)
            };

        let can_auto_install = update_available && asset_download_url.is_some();

        if update_available {
            *lock_unpoisoned(&self.latest_checked) = Some(CachedRelease {
                latest_version: latest_version.clone(),
                release_url: release_url.clone(),
                asset_name: asset_name.clone(),
                asset_download_url,
                asset_size_bytes,
                asset_sha256,
                checksums_url,
            });
        } else {
            *lock_unpoisoned(&self.latest_checked) = None;
        }

        Ok(UpdateCheckResult {
            current_version,
            latest_version,
            update_available,
            release_name,
            release_notes,
            release_url,
            published_at: release.published_at,
            asset_name,
            asset_size_bytes,
            can_auto_install,
        })
    }

    pub async fn install_update(&self, app: AppHandle) -> Result<UpdateInstallOutcome, String> {
        let cached = {
            let guard = lock_unpoisoned(&self.latest_checked);
            guard.clone()
        }
        .ok_or_else(|| "No pending update found. Please check for updates first.".to_string())?;

        let (Some(raw_asset_name), Some(download_url)) = (
            cached.asset_name.as_deref(),
            cached.asset_download_url.as_deref(),
        ) else {
            self.open_release_page(&app)?;
            return Ok(UpdateInstallOutcome {
                action: "opened_release_page".to_string(),
                message: format!(
                    "Opened PeekChan v{} on GitHub Releases in your browser.",
                    cached.latest_version
                ),
                installer_path: None,
                will_exit: false,
            });
        };

        if !is_trusted_github_url(download_url) {
            return Err("Refused to download update from an untrusted host.".to_string());
        }

        let safe_filename = sanitize_asset_filename(raw_asset_name)
            .ok_or_else(|| "Update installer filename is invalid.".to_string())?;

        // Ensure only one download runs at a time
        let cancel = {
            let mut slot = lock_unpoisoned(&self.active_cancel);
            if slot.is_some() {
                return Err("An update download is already in progress.".to_string());
            }
            let token = CancellationToken::new();
            *slot = Some(token.clone());
            token
        };
        let _guard = ActiveDownloadGuard {
            slot: &self.active_cancel,
        };

        let emit_progress = |payload: UpdateDownloadProgressPayload| {
            let _ = app.emit("peekchan://update-progress", &payload);
        };

        emit_progress(UpdateDownloadProgressPayload {
            status: "downloading".to_string(),
            downloaded_bytes: 0,
            total_bytes: cached.asset_size_bytes,
            percent: 0.0,
            speed_bps: 0,
            message: format!("Preparing download for {}...", safe_filename),
        });

        let client = build_updater_client(Duration::from_secs(60))?;

        // Resolve expected SHA-256 from asset digest or SHA256SUMS.txt if present.
        // Fail closed when a release publishes a checksums manifest that cannot be
        // fetched, validated, or matched to the selected installer.
        let mut expected_sha256 = cached.asset_sha256.clone();
        if expected_sha256.is_none() {
            if let Some(sums_url) = cached.checksums_url.as_deref() {
                if !is_trusted_github_url(sums_url) {
                    let msg =
                        "Refused to fetch release checksums from an untrusted host.".to_string();
                    emit_progress(UpdateDownloadProgressPayload {
                        status: "error".to_string(),
                        downloaded_bytes: 0,
                        total_bytes: cached.asset_size_bytes,
                        percent: 0.0,
                        speed_bps: 0,
                        message: msg.clone(),
                    });
                    return Err(msg);
                }

                match fetch_expected_sha256(&client, sums_url, raw_asset_name, &cancel).await {
                    Ok(hash) => expected_sha256 = Some(hash),
                    Err(err) => {
                        let status = if cancel.is_cancelled() {
                            "cancelled"
                        } else {
                            "error"
                        };
                        emit_progress(UpdateDownloadProgressPayload {
                            status: status.to_string(),
                            downloaded_bytes: 0,
                            total_bytes: cached.asset_size_bytes,
                            percent: 0.0,
                            speed_bps: 0,
                            message: err.clone(),
                        });
                        return Err(err);
                    }
                }
            }
        }

        if cancel.is_cancelled() {
            emit_progress(UpdateDownloadProgressPayload {
                status: "cancelled".to_string(),
                downloaded_bytes: 0,
                total_bytes: cached.asset_size_bytes,
                percent: 0.0,
                speed_bps: 0,
                message: "Update download cancelled.".to_string(),
            });
            return Err("Update download cancelled.".to_string());
        }

        fs::create_dir_all(&self.updates_dir)
            .map_err(|e| format!("Failed to create updates directory: {}", e))?;

        let dest_path = self.updates_dir.join(&safe_filename);
        let part_path =
            self.updates_dir
                .join(format!("{}.{}.part", safe_filename, uuid::Uuid::new_v4()));

        let download_result = download_installer_file(
            &client,
            download_url,
            &part_path,
            &safe_filename,
            cached.asset_size_bytes,
            &cancel,
            &emit_progress,
        )
        .await;

        let computed_sha256 = match download_result {
            Ok(hash) => hash,
            Err(err) => {
                let _ = fs::remove_file(&part_path);
                let status = if cancel.is_cancelled() {
                    "cancelled"
                } else {
                    "error"
                };
                emit_progress(UpdateDownloadProgressPayload {
                    status: status.to_string(),
                    downloaded_bytes: 0,
                    total_bytes: cached.asset_size_bytes,
                    percent: 0.0,
                    speed_bps: 0,
                    message: err.clone(),
                });
                return Err(err);
            }
        };

        if let Some(expected) = expected_sha256.as_deref() {
            emit_progress(UpdateDownloadProgressPayload {
                status: "verifying".to_string(),
                downloaded_bytes: cached.asset_size_bytes.unwrap_or(0),
                total_bytes: cached.asset_size_bytes,
                percent: 99.0,
                speed_bps: 0,
                message: "Verifying installer SHA-256 checksum...".to_string(),
            });

            if !computed_sha256.eq_ignore_ascii_case(expected) {
                let _ = fs::remove_file(&part_path);
                let msg = "Installer checksum verification failed. The downloaded file was discarded for your safety.".to_string();
                emit_progress(UpdateDownloadProgressPayload {
                    status: "error".to_string(),
                    downloaded_bytes: 0,
                    total_bytes: cached.asset_size_bytes,
                    percent: 0.0,
                    speed_bps: 0,
                    message: msg.clone(),
                });
                return Err(msg);
            }
        }

        if dest_path.exists() {
            let _ = fs::remove_file(&dest_path);
        }
        if let Err(e) = fs::rename(&part_path, &dest_path) {
            let _ = fs::remove_file(&part_path);
            let msg = format!("Failed to finalize installer file: {}", e);
            emit_progress(UpdateDownloadProgressPayload {
                status: "error".to_string(),
                downloaded_bytes: 0,
                total_bytes: cached.asset_size_bytes,
                percent: 0.0,
                speed_bps: 0,
                message: msg.clone(),
            });
            return Err(msg);
        }

        emit_progress(UpdateDownloadProgressPayload {
            status: "launching".to_string(),
            downloaded_bytes: cached.asset_size_bytes.unwrap_or(0),
            total_bytes: cached.asset_size_bytes,
            percent: 100.0,
            speed_bps: 0,
            message: format!("Launching {}...", safe_filename),
        });

        let outcome = match launch_downloaded_installer(&app, &dest_path, &cached.latest_version) {
            Ok(outcome) => outcome,
            Err(err) => {
                emit_progress(UpdateDownloadProgressPayload {
                    status: "error".to_string(),
                    downloaded_bytes: 0,
                    total_bytes: cached.asset_size_bytes,
                    percent: 100.0,
                    speed_bps: 0,
                    message: err.clone(),
                });
                return Err(err);
            }
        };

        emit_progress(UpdateDownloadProgressPayload {
            status: "completed".to_string(),
            downloaded_bytes: cached.asset_size_bytes.unwrap_or(0),
            total_bytes: cached.asset_size_bytes,
            percent: 100.0,
            speed_bps: 0,
            message: outcome.message.clone(),
        });

        Ok(outcome)
    }
}

fn build_updater_client(read_timeout: Duration) -> Result<Client, String> {
    let redirect_policy = Policy::custom(|attempt| {
        if attempt.previous().len() >= 5 {
            attempt.error("Too many redirects while contacting update server")
        } else if is_trusted_github_url(attempt.url().as_str()) {
            attempt.follow()
        } else {
            attempt.error("Refused redirect to untrusted host")
        }
    });

    Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(read_timeout)
        .redirect(redirect_policy)
        .user_agent(concat!(
            "PeekChan/",
            env!("CARGO_PKG_VERSION"),
            " (https://github.com/AutomaticWorks/PeekChan)"
        ))
        .build()
        .map_err(|e| format!("Failed to initialize HTTP client: {}", e))
}

fn format_network_error(err: reqwest::Error) -> String {
    if err.is_timeout() {
        "Timed out while contacting GitHub. Please check your internet connection.".to_string()
    } else if err.is_connect() {
        "Could not reach GitHub to check for updates. Please check your internet connection."
            .to_string()
    } else {
        format!("Update request failed: {}", err)
    }
}

async fn fetch_expected_sha256(
    client: &Client,
    checksums_url: &str,
    asset_name: &str,
    cancel: &CancellationToken,
) -> Result<String, String> {
    let resp = tokio::select! {
        _ = cancel.cancelled() => return Err("Update download cancelled.".to_string()),
        res = client.get(checksums_url).send() => res.map_err(format_network_error)?,
    };

    if !resp.status().is_success() {
        return Err(format!(
            "Failed to download release checksums (HTTP {}).",
            resp.status().as_u16()
        ));
    }

    if resp
        .content_length()
        .is_some_and(|len| len > MAX_CHECKSUMS_SIZE_BYTES as u64)
    {
        return Err("Release checksums file exceeds maximum allowed size.".to_string());
    }

    let mut bytes = Vec::new();
    let mut stream = resp.bytes_stream();
    loop {
        let next_chunk = tokio::select! {
            _ = cancel.cancelled() => return Err("Update download cancelled.".to_string()),
            chunk = stream.next() => chunk,
        };
        let Some(chunk_res) = next_chunk else {
            break;
        };
        let chunk = chunk_res.map_err(|e| format!("Failed to read checksums file: {}", e))?;
        if bytes.len().saturating_add(chunk.len()) > MAX_CHECKSUMS_SIZE_BYTES {
            return Err("Release checksums file exceeds maximum allowed size.".to_string());
        }
        bytes.extend_from_slice(&chunk);
    }

    let text = String::from_utf8_lossy(&bytes);
    parse_sha256_from_sums_file(&text, asset_name).ok_or_else(|| {
        format!(
            "Release checksums file does not contain a valid SHA-256 entry for '{}'.",
            asset_name
        )
    })
}

async fn download_installer_file<F>(
    client: &Client,
    url: &str,
    part_path: &Path,
    display_name: &str,
    fallback_total: Option<u64>,
    cancel: &CancellationToken,
    on_progress: &F,
) -> Result<String, String>
where
    F: Fn(UpdateDownloadProgressPayload),
{
    let resp = tokio::select! {
        _ = cancel.cancelled() => return Err("Update download cancelled.".to_string()),
        res = client.get(url).send() => res.map_err(format_network_error)?,
    };

    if !resp.status().is_success() {
        return Err(format!(
            "Failed to download installer (HTTP {}).",
            resp.status().as_u16()
        ));
    }

    let content_length = resp.content_length();
    let total_bytes = content_length.or(fallback_total);
    if let Some(total) = total_bytes {
        if total > MAX_INSTALLER_SIZE_BYTES {
            return Err("Installer file exceeds the maximum allowed download size.".to_string());
        }
    }

    let mut file =
        File::create(part_path).map_err(|e| format!("Failed to create installer file: {}", e))?;
    let mut hasher = Sha256::new();
    let mut stream = resp.bytes_stream();
    let mut downloaded: u64 = 0;
    let started = Instant::now();
    let mut last_emit = Instant::now() - Duration::from_secs(1);

    loop {
        let next_chunk = tokio::select! {
            _ = cancel.cancelled() => return Err("Update download cancelled.".to_string()),
            chunk = stream.next() => chunk,
        };

        let Some(chunk_res) = next_chunk else {
            break;
        };

        let chunk = chunk_res.map_err(|e| format!("Download interrupted: {}", e))?;
        downloaded = downloaded.saturating_add(chunk.len() as u64);
        if downloaded > MAX_INSTALLER_SIZE_BYTES {
            return Err("Installer download exceeded maximum allowed size.".to_string());
        }

        file.write_all(&chunk)
            .map_err(|e| format!("Failed to write installer file: {}", e))?;
        hasher.update(&chunk);

        if last_emit.elapsed() >= Duration::from_millis(120) {
            let elapsed_secs = started.elapsed().as_secs_f64().max(0.05);
            let speed_bps = (downloaded as f64 / elapsed_secs) as u64;
            let percent = total_bytes
                .filter(|&t| t > 0)
                .map(|t| ((downloaded as f64 / t as f64) * 98.0).min(98.0) as f32)
                .unwrap_or(0.0);

            on_progress(UpdateDownloadProgressPayload {
                status: "downloading".to_string(),
                downloaded_bytes: downloaded,
                total_bytes,
                percent,
                speed_bps,
                message: format!("Downloading {}...", display_name),
            });
            last_emit = Instant::now();
        }
    }

    if downloaded == 0 {
        return Err("Downloaded installer file was empty.".to_string());
    }
    if let Some(expected_len) = content_length {
        if downloaded != expected_len {
            return Err(format!(
                "Incomplete installer download: received {} of {} bytes.",
                downloaded, expected_len
            ));
        }
    }

    file.flush()
        .map_err(|e| format!("Failed to flush installer file: {}", e))?;

    let digest = hasher.finalize();
    Ok(hex_encode(&digest))
}

fn launch_downloaded_installer(
    app: &AppHandle,
    installer_path: &Path,
    latest_version: &str,
) -> Result<UpdateInstallOutcome, String> {
    use tauri_plugin_opener::OpenerExt;

    let path_str = installer_path.to_string_lossy().to_string();

    #[cfg(target_os = "windows")]
    {
        app.opener()
            .open_path(&path_str, None::<&str>)
            .map_err(|e| format!("Failed to launch Windows installer: {}", e))?;
        Ok(UpdateInstallOutcome {
            action: "installer_launched".to_string(),
            message: format!(
                "PeekChan v{} installer started. PeekChan will close so the update can finish.",
                latest_version
            ),
            installer_path: Some(path_str),
            will_exit: true,
        })
    }

    #[cfg(target_os = "macos")]
    {
        app.opener()
            .open_path(&path_str, None::<&str>)
            .map_err(|e| format!("Failed to open macOS installer: {}", e))?;
        Ok(UpdateInstallOutcome {
            action: "installer_launched".to_string(),
            message: format!(
                "Opened PeekChan v{} installer. Follow the on-screen steps and relaunch PeekChan.",
                latest_version
            ),
            installer_path: Some(path_str),
            will_exit: false,
        })
    }

    #[cfg(target_os = "linux")]
    {
        let lower = path_str.to_ascii_lowercase();
        if lower.ends_with(".appimage") {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(installer_path)
                .map_err(|e| format!("Failed to read AppImage metadata: {}", e))?
                .permissions();
            perms.set_mode(0o755);
            fs::set_permissions(installer_path, perms)
                .map_err(|e| format!("Failed to mark AppImage executable: {}", e))?;

            if let Some(parent) = installer_path.parent() {
                let _ = app
                    .opener()
                    .open_path(parent.to_string_lossy().as_ref(), None::<&str>);
            }
            return Ok(UpdateInstallOutcome {
                action: "downloaded_to_disk".to_string(),
                message: format!(
                    "Downloaded PeekChan v{} AppImage to {}. Launch it to replace this version.",
                    latest_version, path_str
                ),
                installer_path: Some(path_str),
                will_exit: false,
            });
        }

        app.opener()
            .open_path(&path_str, None::<&str>)
            .map_err(|e| format!("Failed to open Linux package: {}", e))?;
        Ok(UpdateInstallOutcome {
            action: "installer_launched".to_string(),
            message: format!("Opened PeekChan v{} package installer.", latest_version),
            installer_path: Some(path_str),
            will_exit: false,
        })
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = app;
        Ok(UpdateInstallOutcome {
            action: "downloaded_to_disk".to_string(),
            message: format!(
                "Downloaded PeekChan v{} update to {}.",
                latest_version, path_str
            ),
            installer_path: Some(path_str),
            will_exit: false,
        })
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub fn normalize_version_string(raw: &str) -> String {
    raw.trim().trim_start_matches(['v', 'V']).trim().to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Vec<PreId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PreId {
    Numeric(u64),
    AlphaNum(String),
}

impl Ord for PreId {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (PreId::Numeric(a), PreId::Numeric(b)) => a.cmp(b),
            (PreId::Numeric(_), PreId::AlphaNum(_)) => Ordering::Less,
            (PreId::AlphaNum(_), PreId::Numeric(_)) => Ordering::Greater,
            (PreId::AlphaNum(a), PreId::AlphaNum(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PreId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => self.pre.cmp(&other.pre),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn parse_semver(raw: &str) -> Option<SemVer> {
    let cleaned = normalize_version_string(raw);
    let without_build = cleaned.split('+').next()?;
    let mut parts = without_build.splitn(2, '-');
    let core = parts.next()?;
    let pre_part = parts.next();

    let mut nums = core.split('.');
    let major = nums.next()?.parse::<u64>().ok()?;
    let minor = nums.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = nums.next().unwrap_or("0").parse::<u64>().ok()?;
    if nums.next().is_some() {
        return None;
    }

    let pre = match pre_part {
        Some(p) if !p.is_empty() => p
            .split('.')
            .map(|id| match id.parse::<u64>() {
                Ok(n) => PreId::Numeric(n),
                Err(_) => PreId::AlphaNum(id.to_string()),
            })
            .collect(),
        _ => Vec::new(),
    };

    Some(SemVer {
        major,
        minor,
        patch,
        pre,
    })
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

pub fn is_trusted_github_url(raw: &str) -> bool {
    let Ok(url) = Url::parse(raw) else {
        return false;
    };
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let host_lower = host.to_ascii_lowercase();
    host_lower == "github.com"
        || host_lower == "api.github.com"
        || host_lower.ends_with(".githubusercontent.com")
}

pub fn sanitize_asset_filename(name: &str) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.contains('\0')
    {
        return None;
    }
    let valid_chars = trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' '));
    if !valid_chars || trimmed.starts_with('.') {
        return None;
    }
    Some(trimmed.to_string())
}

pub fn parse_asset_digest(digest: &str) -> Option<String> {
    let trimmed = digest.trim();
    let hex = trimmed
        .strip_prefix("sha256:")
        .or_else(|| trimmed.strip_prefix("SHA256:"))?;
    if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(hex.to_ascii_lowercase())
    } else {
        None
    }
}

pub fn parse_sha256_from_sums_file(contents: &str, target_filename: &str) -> Option<String> {
    let mut basename_match: Option<String> = None;
    let mut ambiguous_basename = false;

    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut split = trimmed.splitn(2, |c: char| c.is_ascii_whitespace());
        let Some(hash) = split.next().map(str::trim) else {
            continue;
        };
        let Some(rest) = split.next().map(|s| s.trim().trim_start_matches('*')) else {
            continue;
        };
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let normalized_hash = hash.to_ascii_lowercase();
        if rest == target_filename {
            return Some(normalized_hash);
        }
        if rest.rsplit(['/', '\\']).next() == Some(target_filename) {
            match &basename_match {
                None => basename_match = Some(normalized_hash),
                Some(prev) if prev == &normalized_hash => {}
                Some(_) => ambiguous_basename = true,
            }
        }
    }

    if ambiguous_basename {
        None
    } else {
        basename_match
    }
}

fn arch_matches(name_lower: &str, arch: &str) -> Option<bool> {
    let mentions_arm64 = name_lower.contains("arm64") || name_lower.contains("aarch64");
    let mentions_x64 =
        name_lower.contains("x64") || name_lower.contains("x86_64") || name_lower.contains("amd64");
    let mentions_universal = name_lower.contains("universal");

    if mentions_universal {
        return Some(true);
    }

    match arch {
        "x86_64" => {
            if mentions_x64 {
                Some(true)
            } else if mentions_arm64 {
                Some(false)
            } else {
                None
            }
        }
        "aarch64" => {
            if mentions_arm64 {
                Some(true)
            } else if mentions_x64 {
                Some(false)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn select_platform_asset<'a>(
    assets: &'a [GithubReleaseAsset],
    os: &str,
    arch: &str,
) -> Option<&'a GithubReleaseAsset> {
    let mut best: Option<(u32, &'a GithubReleaseAsset)> = None;

    for asset in assets {
        if !is_trusted_github_url(&asset.browser_download_url)
            || sanitize_asset_filename(&asset.name).is_none()
        {
            continue;
        }

        let lower = asset.name.to_ascii_lowercase();
        if lower.ends_with(".sig")
            || lower.ends_with(".txt")
            || lower.ends_with(".json")
            || lower.ends_with(".sha256")
        {
            continue;
        }

        let arch_match = arch_matches(&lower, arch);
        if arch_match == Some(false) {
            continue;
        }

        let base_score: u32 = match os {
            "windows" => {
                if lower.ends_with("-setup.exe") || lower.ends_with("_setup.exe") {
                    100
                } else if lower.ends_with(".msi") {
                    80
                } else if lower.ends_with(".exe") {
                    60
                } else {
                    0
                }
            }
            "macos" => {
                if lower.ends_with(".dmg") {
                    100
                } else if lower.ends_with(".pkg") {
                    80
                } else {
                    0
                }
            }
            "linux" => {
                if lower.ends_with(".appimage") {
                    100
                } else if lower.ends_with(".deb") {
                    80
                } else if lower.ends_with(".rpm") {
                    60
                } else {
                    0
                }
            }
            _ => 0,
        };

        if base_score == 0 {
            continue;
        }

        let score = base_score + if arch_match == Some(true) { 10 } else { 0 };
        if best.is_none_or(|(best_score, _)| score > best_score) {
            best = Some((score, asset));
        }
    }

    best.map(|(_, asset)| asset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_prefixes_prereleases_and_build_metadata() {
        assert!(is_newer_version("0.1.0", "0.2.0"));
        assert!(is_newer_version("v0.1.0", "v0.1.1"));
        assert!(is_newer_version("0.1.0", "1.0.0"));
        assert!(is_newer_version("0.9.9", "0.10.0"));

        assert!(!is_newer_version("0.1.0", "0.1.0"));
        assert!(!is_newer_version("0.2.0", "0.1.9"));
        assert!(!is_newer_version("1.0.0", "0.9.9"));

        // Pre-release precedence
        assert!(is_newer_version("0.1.0-alpha.1", "0.1.0"));
        assert!(!is_newer_version("0.1.0", "0.1.0-rc.1"));
        assert!(is_newer_version("0.1.0-alpha.2", "0.1.0-alpha.10"));
        assert!(is_newer_version("0.1.0-alpha.1", "0.1.0-beta.1"));

        // Build metadata ignored
        assert!(!is_newer_version("0.1.0+build1", "0.1.0+build2"));
    }

    #[test]
    fn trusted_github_url_validation() {
        assert!(is_trusted_github_url(
            "https://github.com/AutomaticWorks/PeekChan/releases/tag/v0.2.0"
        ));
        assert!(is_trusted_github_url(
            "https://objects.githubusercontent.com/github-production-release-asset-123/file.exe"
        ));
        assert!(is_trusted_github_url(
            "https://release-assets.githubusercontent.com/file.exe"
        ));

        assert!(!is_trusted_github_url(
            "http://github.com/AutomaticWorks/PeekChan/releases"
        ));
        assert!(!is_trusted_github_url("https://evil-github.com/file.exe"));
        assert!(!is_trusted_github_url(
            "https://github.com.evil.com/file.exe"
        ));
        assert!(!is_trusted_github_url("https://user@github.com/file.exe"));
        assert!(!is_trusted_github_url("https://github.com:8443/file.exe"));
        assert!(!is_trusted_github_url("file:///etc/passwd"));
    }

    #[test]
    fn sanitize_filename_blocks_traversal() {
        assert_eq!(
            sanitize_asset_filename("PeekChan_0.2.0_x64-setup.exe").as_deref(),
            Some("PeekChan_0.2.0_x64-setup.exe")
        );
        assert!(sanitize_asset_filename("../evil.exe").is_none());
        assert!(sanitize_asset_filename("dir/evil.exe").is_none());
        assert!(sanitize_asset_filename("dir\\evil.exe").is_none());
        assert!(sanitize_asset_filename(".hidden").is_none());
        assert!(sanitize_asset_filename("").is_none());
    }

    #[test]
    fn parses_asset_digest_and_sha256sums() {
        let valid_hash = "eee34bee21876978467b914ea1565825899a387e697e4885a069bf33e850d2a3";
        assert_eq!(
            parse_asset_digest(&format!("sha256:{}", valid_hash)).as_deref(),
            Some(valid_hash)
        );
        assert!(parse_asset_digest("md5:deadbeef").is_none());
        assert!(parse_asset_digest("sha256:nothex").is_none());

        let sums = format!(
            "{}  PeekChan_0.2.0_x64-setup.exe\nc17c488646f9191aa43e18f920af281fa679545b28d54dae5d6eec5adfbbd74e *PeekChan_0.2.0_x64_en-US.msi\n",
            valid_hash
        );
        assert_eq!(
            parse_sha256_from_sums_file(&sums, "PeekChan_0.2.0_x64-setup.exe").as_deref(),
            Some(valid_hash)
        );
        assert_eq!(
            parse_sha256_from_sums_file(&sums, "PeekChan_0.2.0_x64_en-US.msi").as_deref(),
            Some("c17c488646f9191aa43e18f920af281fa679545b28d54dae5d6eec5adfbbd74e")
        );
        assert!(parse_sha256_from_sums_file(&sums, "other.exe").is_none());
    }

    #[test]
    fn selects_best_platform_asset() {
        let assets = vec![
            GithubReleaseAsset {
                name: "SHA256SUMS.txt".into(),
                browser_download_url: "https://github.com/a/b/SHA256SUMS.txt".into(),
                size: 190,
                digest: None,
            },
            GithubReleaseAsset {
                name: "PeekChan_0.2.0_x64_en-US.msi".into(),
                browser_download_url: "https://github.com/a/b/PeekChan_0.2.0_x64_en-US.msi".into(),
                size: 17_000_000,
                digest: None,
            },
            GithubReleaseAsset {
                name: "PeekChan_0.2.0_x64-setup.exe".into(),
                browser_download_url: "https://github.com/a/b/PeekChan_0.2.0_x64-setup.exe".into(),
                size: 12_000_000,
                digest: None,
            },
            GithubReleaseAsset {
                name: "PeekChan_0.2.0_aarch64.dmg".into(),
                browser_download_url: "https://github.com/a/b/PeekChan_0.2.0_aarch64.dmg".into(),
                size: 14_000_000,
                digest: None,
            },
            GithubReleaseAsset {
                name: "PeekChan_0.2.0_amd64.AppImage".into(),
                browser_download_url: "https://github.com/a/b/PeekChan_0.2.0_amd64.AppImage".into(),
                size: 15_000_000,
                digest: None,
            },
        ];

        assert_eq!(
            select_platform_asset(&assets, "windows", "x86_64").map(|a| a.name.as_str()),
            Some("PeekChan_0.2.0_x64-setup.exe")
        );
        assert!(select_platform_asset(&assets, "windows", "aarch64").is_none());
        assert_eq!(
            select_platform_asset(&assets, "macos", "aarch64").map(|a| a.name.as_str()),
            Some("PeekChan_0.2.0_aarch64.dmg")
        );
        assert!(select_platform_asset(&assets, "macos", "x86_64").is_none());
        assert_eq!(
            select_platform_asset(&assets, "linux", "x86_64").map(|a| a.name.as_str()),
            Some("PeekChan_0.2.0_amd64.AppImage")
        );
    }

    #[test]
    fn parses_path_prefixed_sha256sums_and_rejects_ambiguous_basenames() {
        let h1 = "1111111111111111111111111111111111111111111111111111111111111111";
        let h2 = "2222222222222222222222222222222222222222222222222222222222222222";

        let sums = format!(
            "{h1}  ./PeekChan_0.2.0_x64-setup.exe\n{h2} *bundle\\msi\\PeekChan_0.2.0_x64_en-US.msi\n"
        );
        assert_eq!(
            parse_sha256_from_sums_file(&sums, "PeekChan_0.2.0_x64-setup.exe").as_deref(),
            Some(h1)
        );
        assert_eq!(
            parse_sha256_from_sums_file(&sums, "PeekChan_0.2.0_x64_en-US.msi").as_deref(),
            Some(h2)
        );

        // Conflicting hashes for the same basename without an exact match must fail closed
        let ambiguous =
            format!("{h1}  a/PeekChan_0.2.0_x64-setup.exe\n{h2}  b/PeekChan_0.2.0_x64-setup.exe\n");
        assert!(parse_sha256_from_sums_file(&ambiguous, "PeekChan_0.2.0_x64-setup.exe").is_none());

        // Exact filename match takes precedence over path-prefixed entries
        let exact_wins = format!(
            "{h1}  dist/PeekChan_0.2.0_x64-setup.exe\n{h2}  PeekChan_0.2.0_x64-setup.exe\n"
        );
        assert_eq!(
            parse_sha256_from_sums_file(&exact_wins, "PeekChan_0.2.0_x64-setup.exe").as_deref(),
            Some(h2)
        );
    }

    #[test]
    fn platform_asset_selection_skips_untrusted_or_invalid_higher_scoring_assets() {
        let assets = vec![
            GithubReleaseAsset {
                name: "PeekChan_0.2.0_x64-setup.exe".into(),
                browser_download_url: "https://evil.example.com/PeekChan_0.2.0_x64-setup.exe"
                    .into(),
                size: 12_000_000,
                digest: None,
            },
            GithubReleaseAsset {
                name: "../PeekChan_0.2.0_x64-setup.exe".into(),
                browser_download_url: "https://github.com/a/b/setup.exe".into(),
                size: 12_000_000,
                digest: None,
            },
            GithubReleaseAsset {
                name: "PeekChan_0.2.0_x64_en-US.msi".into(),
                browser_download_url: "https://github.com/a/b/PeekChan_0.2.0_x64_en-US.msi".into(),
                size: 17_000_000,
                digest: None,
            },
        ];

        assert_eq!(
            select_platform_asset(&assets, "windows", "x86_64").map(|a| a.name.as_str()),
            Some("PeekChan_0.2.0_x64_en-US.msi")
        );
    }

    async fn spawn_one_shot_http_server(raw_response: Vec<u8>) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut socket, _)) = listener.accept().await {
                let mut req_buf = [0u8; 1024];
                let _ = socket.read(&mut req_buf).await;
                let _ = socket.write_all(&raw_response).await;
                let _ = socket.shutdown().await;
            }
        });
        format!("http://{}/asset", addr)
    }

    #[tokio::test]
    async fn fetch_expected_sha256_fails_closed_on_http_error_missing_entry_and_oversized_body() {
        let client = Client::new();
        let cancel = CancellationToken::new();

        // 1. Non-2xx response must error instead of silently disabling verification
        let err_url = spawn_one_shot_http_server(
            b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\n\r\n".to_vec(),
        )
        .await;
        assert!(fetch_expected_sha256(&client, &err_url, "app.exe", &cancel)
            .await
            .is_err());

        // 2. Missing target asset entry must error
        let missing_body =
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  other.exe\n";
        let missing_resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
            missing_body.len(),
            missing_body
        );
        let missing_url = spawn_one_shot_http_server(missing_resp.into_bytes()).await;
        assert!(
            fetch_expected_sha256(&client, &missing_url, "app.exe", &cancel)
                .await
                .is_err()
        );

        // 3. Oversized checksums file must be rejected
        let huge_resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
            MAX_CHECKSUMS_SIZE_BYTES + 1
        );
        let huge_url = spawn_one_shot_http_server(huge_resp.into_bytes()).await;
        assert!(
            fetch_expected_sha256(&client, &huge_url, "app.exe", &cancel)
                .await
                .is_err()
        );

        // 4. Valid ./-prefixed checksums entry succeeds
        let expected = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let ok_body = format!("{}  ./app.exe\n", expected);
        let ok_resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
            ok_body.len(),
            ok_body
        );
        let ok_url = spawn_one_shot_http_server(ok_resp.into_bytes()).await;
        assert_eq!(
            fetch_expected_sha256(&client, &ok_url, "app.exe", &cancel)
                .await
                .unwrap(),
            expected
        );
    }

    #[tokio::test]
    async fn download_installer_file_rejects_empty_and_truncated_responses() {
        let client = Client::new();
        let cancel = CancellationToken::new();
        let dir = tempfile::tempdir().unwrap();

        // 1. Empty 0-byte installer must be rejected
        let empty_url =
            spawn_one_shot_http_server(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec())
                .await;
        let empty_part = dir.path().join("empty.part");
        let err = download_installer_file(
            &client,
            &empty_url,
            &empty_part,
            "app.exe",
            None,
            &cancel,
            &|_| {},
        )
        .await
        .unwrap_err();
        assert!(err.to_ascii_lowercase().contains("empty"), "got: {err}");

        // 2. Truncated response (declares 100 bytes, sends 5) must be rejected
        let trunc_url = spawn_one_shot_http_server(
            b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nhello".to_vec(),
        )
        .await;
        let trunc_part = dir.path().join("trunc.part");
        assert!(download_installer_file(
            &client,
            &trunc_url,
            &trunc_part,
            "app.exe",
            Some(100),
            &cancel,
            &|_| {},
        )
        .await
        .is_err());

        // 3. Complete response succeeds and returns accurate SHA-256
        let payload = b"installer-bytes";
        let ok_resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
            payload.len()
        );
        let mut raw = ok_resp.into_bytes();
        raw.extend_from_slice(payload);
        let ok_url = spawn_one_shot_http_server(raw).await;
        let ok_part = dir.path().join("ok.part");
        let sha = download_installer_file(
            &client,
            &ok_url,
            &ok_part,
            "app.exe",
            Some(payload.len() as u64),
            &cancel,
            &|_| {},
        )
        .await
        .unwrap();
        let expected_sha = hex_encode(&Sha256::digest(payload));
        assert_eq!(sha, expected_sha);
    }
}
