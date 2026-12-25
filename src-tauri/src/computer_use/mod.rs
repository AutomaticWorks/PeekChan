pub mod accessibility;
pub mod input;
pub mod screen;

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::computer_use::accessibility::{
    default_os_accessibility, format_accessibility_for_llm,
};
use crate::computer_use::input::{
    clipboard_read_text, clipboard_write_text, detect_mouse_grab, execute_keyboard_action,
    execute_mouse_action, get_cursor_position, open_app_or_url_safe, parse_enigo_key,
    release_all_modifiers, run_shell_command_checked, validate_open_target, KeyboardActionParams,
    MouseActionParams, ValidatedOpenTarget, MOUSE_GRAB_THRESHOLD_PX,
};
use enigo::Key;
use crate::computer_use::screen::{
    capture_active_monitor, current_monitor_transform, CoordinateTransform, DEFAULT_JPEG_QUALITY,
    DEFAULT_MAX_SCREENSHOT_EDGE,
};
use crate::config::{AppMode, SafetyConfig, SafetyConfirmationTier};
use crate::llm::ToolDefinition;

const MAX_AUDIT_ENTRIES: usize = 500;
const MAX_WAIT_MS: u64 = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionRiskLevel {
    ReadOnly,
    Low,
    Destructive,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfirmationDecision {
    AllowOnce,
    AllowSession,
    Deny,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionConfirmationPayload {
    pub id: String,
    pub request_id: String,
    pub tool_name: String,
    pub title: String,
    pub description: String,
    pub detail: String,
    pub risk_level: ActionRiskLevel,
    pub allow_session_scope: bool,
    pub is_mouse_grab: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClickIndicatorPayload {
    pub action: String,
    pub x: i32,
    pub y: i32,
    pub screen_x: i32,
    pub screen_y: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionAuditEntry {
    pub id: String,
    pub timestamp: String,
    pub request_id: String,
    pub step: u32,
    pub tool_name: String,
    pub summary: String,
    pub arguments_json: String,
    pub risk_level: ActionRiskLevel,
    pub confirmation: String,
    /// `"executed"`, `"denied"`, `"blocked"`, `"aborted"`, or `"error"`
    pub status: String,
    pub result_preview: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopObservationTestResult {
    pub monitor_name: String,
    pub screen_width: u32,
    pub screen_height: u32,
    pub image_width: u32,
    pub image_height: u32,
    pub scale_factor: f32,
    pub jpeg_kb: u32,
    pub window_title: String,
    pub ui_element_count: usize,
    pub sample_elements: Vec<String>,
    pub accessibility_available: bool,
    pub accessibility_note: Option<String>,
    pub duration_ms: u64,
}

#[derive(Debug, Clone)]
pub struct ToolExecutionOutput {
    pub text: String,
    pub image: Option<(String, String)>, // (media_type, base64_data)
    pub aborted_by_user: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyVerdict {
    Allow,
    Blocked(String),
    NeedsConfirmation {
        risk: ActionRiskLevel,
        title: String,
        description: String,
        detail: String,
        session_key: String,
        allow_session: bool,
    },
}

// ── Persistent Action Audit Store ────────────────────────────────────────────

pub struct ActionAuditStore {
    file_path: PathBuf,
    entries: Vec<ActionAuditEntry>,
}

impl ActionAuditStore {
    pub fn load_or_empty(app_data_dir: &Path) -> Self {
        let file_path = app_data_dir.join("audit_log.json");
        let entries = if file_path.exists() {
            fs::read_to_string(&file_path)
                .ok()
                .and_then(|raw| serde_json::from_str::<Vec<ActionAuditEntry>>(&raw).ok())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        Self { file_path, entries }
    }

    pub fn list(&self) -> Vec<ActionAuditEntry> {
        self.entries.clone()
    }

    pub fn push(&mut self, entry: ActionAuditEntry) -> ActionAuditEntry {
        self.entries.push(entry.clone());
        if self.entries.len() > MAX_AUDIT_ENTRIES {
            let overflow = self.entries.len() - MAX_AUDIT_ENTRIES;
            self.entries.drain(0..overflow);
        }
        let _ = self.save();
        entry
    }

    pub fn clear(&mut self) -> Result<(), String> {
        self.entries.clear();
        self.save()
    }

    pub fn export_to_path(&self, dest: &Path) -> Result<(), String> {
        let ext = dest
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("json")
            .to_ascii_lowercase();

        let content = if ext == "md" || ext == "markdown" || ext == "txt" {
            let mut md = String::from("# PeekChan Computer-Use Action Audit Log\n\n");
            for e in &self.entries {
                md.push_str(&format!(
                    "- **{}** `[{}]` `{}` ({:?}, confirmation: {}, {}ms) — {}\n  - Args: `{}`\n  - Result: {}\n",
                    e.timestamp,
                    e.status,
                    e.tool_name,
                    e.risk_level,
                    e.confirmation,
                    e.duration_ms,
                    e.summary,
                    e.arguments_json,
                    e.result_preview
                ));
            }
            md
        } else {
            serde_json::to_string_pretty(&self.entries)
                .map_err(|e| format!("Failed to serialize audit log: {}", e))?
        };

        fs::write(dest, content).map_err(|e| format!("Failed to export audit log: {}", e))
    }

    fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.file_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create audit log directory: {}", e))?;
        }
        let tmp = self.file_path.with_extension("json.tmp");
        {
            let file = File::create(&tmp)
                .map_err(|e| format!("Failed to create audit log temp: {}", e))?;
            let mut writer = BufWriter::new(file);
            serde_json::to_writer(&mut writer, &self.entries)
                .map_err(|e| format!("Failed to serialize audit log: {}", e))?;
            writer
                .flush()
                .map_err(|e| format!("Failed to flush audit log temp: {}", e))?;
        }
        fs::rename(&tmp, &self.file_path)
            .map_err(|e| format!("Failed to replace audit log file: {}", e))?;
        Ok(())
    }
}

// ── Computer-Use Runtime Manager ─────────────────────────────────────────────

pub struct ComputerUseManager {
    audit: Arc<Mutex<ActionAuditStore>>,
    pending_confirmations: Arc<Mutex<HashMap<String, oneshot::Sender<ConfirmationDecision>>>>,
    session_allowlist: Arc<Mutex<HashSet<String>>>,
    last_transform: Arc<Mutex<Option<CoordinateTransform>>>,
    last_expected_cursor: Arc<Mutex<Option<(i32, i32)>>>,
}

impl ComputerUseManager {
    pub fn new(app_data_dir: &Path) -> Self {
        Self {
            audit: Arc::new(Mutex::new(ActionAuditStore::load_or_empty(app_data_dir))),
            pending_confirmations: Arc::new(Mutex::new(HashMap::new())),
            session_allowlist: Arc::new(Mutex::new(HashSet::new())),
            last_transform: Arc::new(Mutex::new(None)),
            last_expected_cursor: Arc::new(Mutex::new(None)),
        }
    }

    pub fn list_audit_log(&self) -> Vec<ActionAuditEntry> {
        crate::lock_unpoisoned(&self.audit).list()
    }

    pub fn clear_audit_log(&self, app: &AppHandle) -> Result<(), String> {
        crate::lock_unpoisoned(&self.audit).clear()?;
        let _ = app.emit("peekchan://audit-log-updated", ());
        Ok(())
    }

    pub fn export_audit_log(&self, dest: &Path) -> Result<(), String> {
        crate::lock_unpoisoned(&self.audit).export_to_path(dest)
    }

    pub fn record_audit(&self, app: &AppHandle, entry: ActionAuditEntry) {
        crate::lock_unpoisoned(&self.audit).push(entry);
        let _ = app.emit("peekchan://audit-log-updated", ());
    }

    pub fn reset_turn_tracking(&self) {
        *crate::lock_unpoisoned(&self.last_expected_cursor) = None;
    }

    pub fn clear_session_allowlist(&self) {
        crate::lock_unpoisoned(&self.session_allowlist).clear();
    }

    pub fn has_active_work(&self) -> bool {
        !crate::lock_unpoisoned(&self.pending_confirmations).is_empty()
            || crate::lock_unpoisoned(&self.last_expected_cursor).is_some()
    }

    /// Resolves a pending inline speech-bubble confirmation or mouse-grab prompt.
    pub fn resolve_confirmation(
        &self,
        app: &AppHandle,
        confirmation_id: &str,
        decision: ConfirmationDecision,
    ) -> bool {
        let sender = crate::lock_unpoisoned(&self.pending_confirmations).remove(confirmation_id);
        let _ = app.emit("peekchan://action-confirmation-resolved", confirmation_id);
        if let Some(tx) = sender {
            let _ = tx.send(decision);
            true
        } else {
            false
        }
    }

    /// Cancels all pending confirmation cards, releases any held keyboard modifiers/mouse buttons,
    /// clears session allowlist, and resets mouse-grab tracking.
    pub fn emergency_stop(&self, app: &AppHandle, log_audit: bool) {
        let drained: Vec<(String, oneshot::Sender<ConfirmationDecision>)> = {
            let mut guard = crate::lock_unpoisoned(&self.pending_confirmations);
            guard.drain().collect()
        };
        for (id, tx) in drained {
            let _ = tx.send(ConfirmationDecision::Deny);
            let _ = app.emit("peekchan://action-confirmation-resolved", id);
        }

        let had_active_cursor = crate::lock_unpoisoned(&self.last_expected_cursor)
            .take()
            .is_some();
        crate::lock_unpoisoned(&self.session_allowlist).clear();

        // Release any held keys in enigo so modifiers are never stuck
        release_all_modifiers();

        if log_audit || had_active_cursor {
            self.record_audit(
                app,
                ActionAuditEntry {
                    id: uuid::Uuid::new_v4().to_string(),
                    timestamp: Utc::now().to_rfc3339(),
                    request_id: "kill-switch".to_string(),
                    step: 0,
                    tool_name: "emergency_kill_switch".to_string(),
                    summary: "Emergency kill-switch triggered — aborted active tasks and released keys"
                        .to_string(),
                    arguments_json: "{}".to_string(),
                    risk_level: ActionRiskLevel::Critical,
                    confirmation: "emergency_stop".to_string(),
                    status: "aborted".to_string(),
                    result_preview: "Stopped! Hands off the keyboard!".to_string(),
                    duration_ms: 0,
                },
            );
        }
    }

    /// Safe read-only diagnostic invoked from Safety Settings ("Test Screen & UI Tree").
    pub async fn run_observation_test(
        &self,
        app: AppHandle,
    ) -> Result<DesktopObservationTestResult, String> {
        let start = Instant::now();
        let app_clone = app.clone();

        // Capture screenshot and OS accessibility tree concurrently so observation latency
        // is max(screen, accessibility) instead of screen + accessibility.
        let screen_task = tokio::task::spawn_blocking(move || {
            let cursor = get_cursor_position();
            capture_active_monitor(
                Some(&app_clone),
                cursor,
                DEFAULT_MAX_SCREENSHOT_EDGE,
                DEFAULT_JPEG_QUALITY,
            )
        });
        let ax_task =
            tokio::task::spawn_blocking(|| default_os_accessibility().capture_foreground_tree(40));

        let (screen_res, ax_res) = tokio::join!(screen_task, ax_task);
        let captured =
            screen_res.map_err(|e| format!("Observation test screen task failed: {}", e))??;
        let ax =
            ax_res.map_err(|e| format!("Observation test accessibility task failed: {}", e))?;

        let sample_elements: Vec<String> = ax
            .elements
            .iter()
            .take(8)
            .map(|el| {
                let (ix, iy) = captured
                    .transform
                    .screen_to_screenshot(el.screen_x, el.screen_y);
                format!("[{}] {} \"{}\" @({}, {})", el.ref_id, el.role, el.name, ix, iy)
            })
            .collect();

        Ok(DesktopObservationTestResult {
            monitor_name: captured.transform.monitor_name,
            screen_width: captured.transform.screen_width,
            screen_height: captured.transform.screen_height,
            image_width: captured.transform.image_width,
            image_height: captured.transform.image_height,
            scale_factor: captured.transform.scale_factor,
            jpeg_kb: ((captured.jpeg_bytes_len as f64) / 1024.0).ceil() as u32,
            window_title: ax.window_title,
            ui_element_count: ax.elements.len(),
            sample_elements,
            accessibility_available: ax.available,
            accessibility_note: ax.note,
            duration_ms: start.elapsed().as_millis() as u64,
        })
    }

    /// Executes a single LLM tool call within a bounded ReAct loop, enforcing:
    /// 1. Mode & safety policy checks (Chat-Only lock, blocked shell patterns)
    /// 2. Mouse-grab physical cursor movement guard (>150px)
    /// 3. Inline human-in-the-loop confirmation cards inside the speech bubble
    /// 4. Native execution + action status pills + persistent audit log
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_tool_call(
        &self,
        app: &AppHandle,
        request_id: &str,
        step: u32,
        mode: AppMode,
        safety: &SafetyConfig,
        supports_vision: bool,
        valid_moods: &[String],
        tool_name: &str,
        raw_arguments: &str,
        cancel: &CancellationToken,
    ) -> ToolExecutionOutput {
        let start = Instant::now();
        let args: Value = serde_json::from_str(raw_arguments).unwrap_or_else(|_| json!({}));

        // 1. Check safety & mode policy
        let verdict = {
            let allowlist = crate::lock_unpoisoned(&self.session_allowlist);
            evaluate_tool_policy(tool_name, &args, mode, safety, &allowlist)
        };

        let (risk_level, confirmation_label) = match verdict {
            PolicyVerdict::Blocked(reason) => {
                self.record_audit(
                    app,
                    ActionAuditEntry {
                        id: uuid::Uuid::new_v4().to_string(),
                        timestamp: Utc::now().to_rfc3339(),
                        request_id: request_id.to_string(),
                        step,
                        tool_name: tool_name.to_string(),
                        summary: summarize_tool_call(tool_name, &args),
                        arguments_json: compact_json(&args),
                        risk_level: classify_risk_with_safety(tool_name, &args, safety),
                        confirmation: "blocked".to_string(),
                        status: "blocked".to_string(),
                        result_preview: reason.clone(),
                        duration_ms: start.elapsed().as_millis() as u64,
                    },
                );
                return ToolExecutionOutput {
                    text: format!("Action blocked by safety settings: {}", reason),
                    image: None,
                    aborted_by_user: false,
                };
            }
            PolicyVerdict::Allow => (
                classify_risk_with_safety(tool_name, &args, safety),
                "auto".to_string(),
            ),
            PolicyVerdict::NeedsConfirmation {
                risk,
                title,
                description,
                detail,
                session_key,
                allow_session,
            } => {
                if let Some(m) = pick_mood(valid_moods, &["shy", "thinking"]) {
                    let _ = app.emit("peekchan://mood", m);
                }
                let _ = app.emit(
                    "peekchan://status",
                    Some(format!("Waiting for approval: {}", title)),
                );

                let decision = self
                    .request_user_confirmation(
                        app,
                        ActionConfirmationPayload {
                            id: uuid::Uuid::new_v4().to_string(),
                            request_id: request_id.to_string(),
                            tool_name: tool_name.to_string(),
                            title: title.clone(),
                            description,
                            detail,
                            risk_level: risk,
                            allow_session_scope: allow_session,
                            is_mouse_grab: false,
                        },
                        cancel,
                    )
                    .await;

                // Interacting with the confirmation card requires the user to move their mouse
                // onto the overlay, so reset expected cursor tracking to avoid an immediate
                // false-positive mouse-grab abort right after they click Allow/Deny.
                self.reset_turn_tracking();

                match decision {
                    Some(ConfirmationDecision::AllowOnce) => (risk, "allow_once".to_string()),
                    Some(ConfirmationDecision::AllowSession) => {
                        if allow_session {
                            crate::lock_unpoisoned(&self.session_allowlist).insert(session_key);
                        }
                        (risk, "allow_session".to_string())
                    }
                    Some(ConfirmationDecision::Deny) => {
                        self.record_audit(
                            app,
                            ActionAuditEntry {
                                id: uuid::Uuid::new_v4().to_string(),
                                timestamp: Utc::now().to_rfc3339(),
                                request_id: request_id.to_string(),
                                step,
                                tool_name: tool_name.to_string(),
                                summary: summarize_tool_call(tool_name, &args),
                                arguments_json: compact_json(&args),
                                risk_level: risk,
                                confirmation: "denied".to_string(),
                                status: "denied".to_string(),
                                result_preview: "Denied by user".to_string(),
                                duration_ms: start.elapsed().as_millis() as u64,
                            },
                        );
                        return ToolExecutionOutput {
                            text: format!(
                                "User denied permission to run '{}'. Respect their decision and ask how they'd like to proceed.",
                                title
                            ),
                            image: None,
                            aborted_by_user: false,
                        };
                    }
                    None => {
                        return ToolExecutionOutput {
                            text: "Action cancelled.".to_string(),
                            image: None,
                            aborted_by_user: true,
                        };
                    }
                }
            }
        };

        // 2. Physical Mouse-Grab Abort Guard before mutating actions
        if is_mutating_tool(tool_name) {
            let expected_cursor = *crate::lock_unpoisoned(&self.last_expected_cursor);
            if let Some(expected) = expected_cursor {
                if let Some((actual, dist)) = detect_mouse_grab(expected, MOUSE_GRAB_THRESHOLD_PX) {
                    if let Some(m) = pick_mood(valid_moods, &["surprised", "shy"]) {
                        let _ = app.emit("peekchan://mood", m);
                    }
                    let _ = app.emit(
                        "peekchan://status",
                        Some("Paused — mouse movement detected!".to_string()),
                    );

                    let decision = self
                        .request_user_confirmation(
                            app,
                            ActionConfirmationPayload {
                                id: uuid::Uuid::new_v4().to_string(),
                                request_id: request_id.to_string(),
                                tool_name: tool_name.to_string(),
                                title: "You moved the mouse!".to_string(),
                                description: format!(
                                    "Detected physical mouse movement ({:.0}px away to {}, {}). Resume or cancel?",
                                    dist, actual.0, actual.1
                                ),
                                detail: format!("Next planned step: {}", summarize_tool_call(tool_name, &args)),
                                risk_level: ActionRiskLevel::Destructive,
                                allow_session_scope: false,
                                is_mouse_grab: true,
                            },
                            cancel,
                        )
                        .await;

                    match decision {
                        Some(ConfirmationDecision::AllowOnce)
                        | Some(ConfirmationDecision::AllowSession) => {
                            *crate::lock_unpoisoned(&self.last_expected_cursor) = None;
                        }
                        None if cancel.is_cancelled() => {
                            *crate::lock_unpoisoned(&self.last_expected_cursor) = None;
                            return ToolExecutionOutput {
                                text: "Action cancelled.".to_string(),
                                image: None,
                                aborted_by_user: true,
                            };
                        }
                        _ => {
                            *crate::lock_unpoisoned(&self.last_expected_cursor) = None;
                            self.record_audit(
                                app,
                                ActionAuditEntry {
                                    id: uuid::Uuid::new_v4().to_string(),
                                    timestamp: Utc::now().to_rfc3339(),
                                    request_id: request_id.to_string(),
                                    step,
                                    tool_name: tool_name.to_string(),
                                    summary: format!(
                                        "Mouse-grab abort ({:.0}px) before {}",
                                        dist,
                                        summarize_tool_call(tool_name, &args)
                                    ),
                                    arguments_json: compact_json(&args),
                                    risk_level,
                                    confirmation: "mouse_grab_abort".to_string(),
                                    status: "aborted".to_string(),
                                    result_preview: "Paused & cancelled by user mouse movement"
                                        .to_string(),
                                    duration_ms: start.elapsed().as_millis() as u64,
                                },
                            );
                            return ToolExecutionOutput {
                                text: "Task aborted because the user took control of the mouse."
                                    .to_string(),
                                image: None,
                                aborted_by_user: true,
                            };
                        }
                    }
                }
            }
        }

        if cancel.is_cancelled() {
            return ToolExecutionOutput {
                text: "Action cancelled.".to_string(),
                image: None,
                aborted_by_user: true,
            };
        }

        // 3. Emit live status pill + working mood before executing
        if let Some(m) = pick_mood(valid_moods, &["thinking", "determined"]) {
            let _ = app.emit("peekchan://mood", m);
        }
        let _ = app.emit("peekchan://status", Some(status_pill_for_tool(tool_name, &args)));

        // 4. Dispatch tool execution
        let exec_res = self
            .dispatch_tool(app, tool_name, &args, supports_vision, cancel)
            .await;

        let duration_ms = start.elapsed().as_millis() as u64;

        match exec_res {
            Ok(out) => {
                self.record_audit(
                    app,
                    ActionAuditEntry {
                        id: uuid::Uuid::new_v4().to_string(),
                        timestamp: Utc::now().to_rfc3339(),
                        request_id: request_id.to_string(),
                        step,
                        tool_name: tool_name.to_string(),
                        summary: summarize_tool_call(tool_name, &args),
                        arguments_json: compact_json(&args),
                        risk_level,
                        confirmation: confirmation_label,
                        status: "executed".to_string(),
                        result_preview: truncate_preview(&out.text, 220),
                        duration_ms,
                    },
                );
                out
            }
            Err(err) => {
                let status = if cancel.is_cancelled() {
                    "aborted"
                } else {
                    "error"
                };
                self.record_audit(
                    app,
                    ActionAuditEntry {
                        id: uuid::Uuid::new_v4().to_string(),
                        timestamp: Utc::now().to_rfc3339(),
                        request_id: request_id.to_string(),
                        step,
                        tool_name: tool_name.to_string(),
                        summary: summarize_tool_call(tool_name, &args),
                        arguments_json: compact_json(&args),
                        risk_level,
                        confirmation: confirmation_label,
                        status: status.to_string(),
                        result_preview: truncate_preview(&err, 220),
                        duration_ms,
                    },
                );
                ToolExecutionOutput {
                    text: format!("Tool '{}' failed: {}", tool_name, err),
                    image: None,
                    aborted_by_user: cancel.is_cancelled(),
                }
            }
        }
    }

    async fn request_user_confirmation(
        &self,
        app: &AppHandle,
        payload: ActionConfirmationPayload,
        cancel: &CancellationToken,
    ) -> Option<ConfirmationDecision> {
        let id = payload.id.clone();
        let (tx, rx) = oneshot::channel::<ConfirmationDecision>();
        crate::lock_unpoisoned(&self.pending_confirmations).insert(id.clone(), tx);

        let _ = app.emit("peekchan://action-confirmation", &payload);

        let decision = tokio::select! {
            _ = cancel.cancelled() => {
                crate::lock_unpoisoned(&self.pending_confirmations).remove(&id);
                let _ = app.emit("peekchan://action-confirmation-resolved", &id);
                None
            }
            res = rx => res.ok(),
        };

        decision
    }

    async fn dispatch_tool(
        &self,
        app: &AppHandle,
        tool_name: &str,
        args: &Value,
        supports_vision: bool,
        cancel: &CancellationToken,
    ) -> Result<ToolExecutionOutput, String> {
        match tool_name {
            "observe_desktop" | "capture_screen" => {
                let want_screenshot = args
                    .get("include_screenshot")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let want_ui_tree = args
                    .get("include_ui_tree")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);

                // Automatically omit base64 screenshot if active LLM does not support vision
                let actually_attach_image = want_screenshot && supports_vision;
                let need_ui_tree = want_ui_tree || !supports_vision;
                let app_clone = app.clone();

                // Run screen capture + JPEG encoding concurrently with UI accessibility tree
                // capture so multi-step ReAct observations pay max(screen, ui_tree) latency.
                struct ScreenObservation {
                    transform: CoordinateTransform,
                    image: Option<(String, String)>,
                    jpeg_kb: Option<u32>,
                }

                let screen_task = tokio::task::spawn_blocking(move || -> Result<ScreenObservation, String> {
                    let cursor = get_cursor_position();
                    if actually_attach_image {
                        let cap = capture_active_monitor(
                            Some(&app_clone),
                            cursor,
                            DEFAULT_MAX_SCREENSHOT_EDGE,
                            DEFAULT_JPEG_QUALITY,
                        )?;
                        let kb = ((cap.jpeg_bytes_len as f64) / 1024.0).ceil() as u32;
                        Ok(ScreenObservation {
                            transform: cap.transform,
                            image: Some((cap.media_type, cap.base64_data)),
                            jpeg_kb: Some(kb),
                        })
                    } else {
                        let tf = current_monitor_transform(cursor, DEFAULT_MAX_SCREENSHOT_EDGE)?;
                        Ok(ScreenObservation {
                            transform: tf,
                            image: None,
                            jpeg_kb: None,
                        })
                    }
                });

                let ax_task = if need_ui_tree {
                    Some(tokio::task::spawn_blocking(|| {
                        default_os_accessibility().capture_foreground_tree(60)
                    }))
                } else {
                    None
                };

                let (screen_res, ax_opt) = match ax_task {
                    Some(ax_handle) => {
                        let (s, a) = tokio::join!(screen_task, ax_handle);
                        let snapshot =
                            a.map_err(|e| format!("Accessibility worker panicked: {}", e))?;
                        (s, Some(snapshot))
                    }
                    None => (screen_task.await, None),
                };

                let ScreenObservation {
                    transform,
                    image: image_opt,
                    jpeg_kb,
                } = screen_res.map_err(|e| format!("Observation worker panicked: {}", e))??;

                *crate::lock_unpoisoned(&self.last_transform) = Some(transform.clone());

                let mut text = format!(
                    "Desktop Observation (Monitor: '{}', Coordinate Space: {}x{}, OS Screen: {}x{} @ {:.0}% scale",
                    transform.monitor_name,
                    transform.image_width,
                    transform.image_height,
                    transform.screen_width,
                    transform.screen_height,
                    transform.scale_factor * 100.0
                );
                if let Some(kb) = jpeg_kb {
                    text.push_str(&format!(", Screenshot JPEG: {} KB", kb));
                } else if want_screenshot && !supports_vision {
                    text.push_str(", Vision omitted: current model is text-only — use UI tree coordinates below");
                }
                text.push_str(")\n");

                if let Some(snapshot) = ax_opt {
                    text.push_str(&format_accessibility_for_llm(&snapshot, Some(&transform)));
                }

                Ok(ToolExecutionOutput {
                    text,
                    image: image_opt,
                    aborted_by_user: false,
                })
            }

            "mouse_action" => {
                let params: MouseActionParams = serde_json::from_value(args.clone())
                    .map_err(|e| format!("Invalid mouse_action parameters: {}", e))?;

                let transform = {
                    let cached = crate::lock_unpoisoned(&self.last_transform).clone();
                    match cached {
                        Some(tf) => tf,
                        None => {
                            let tf = current_monitor_transform(
                                get_cursor_position(),
                                DEFAULT_MAX_SCREENSHOT_EDGE,
                            )?;
                            *crate::lock_unpoisoned(&self.last_transform) = Some(tf.clone());
                            tf
                        }
                    }
                };

                let params_clone = params.clone();
                let res = tokio::task::spawn_blocking(move || {
                    execute_mouse_action(&params_clone, &transform)
                })
                .await
                .map_err(|e| format!("Mouse action worker panicked: {}", e))??;

                *crate::lock_unpoisoned(&self.last_expected_cursor) =
                    Some((res.end_screen_x, res.end_screen_y));

                let _ = app.emit(
                    "peekchan://click-indicator",
                    ClickIndicatorPayload {
                        action: format!("{:?}", params.action).to_ascii_lowercase(),
                        x: params.x,
                        y: params.y,
                        screen_x: res.screen_x,
                        screen_y: res.screen_y,
                    },
                );

                Ok(ToolExecutionOutput {
                    text: res.summary,
                    image: None,
                    aborted_by_user: false,
                })
            }

            "keyboard_action" => {
                let params: KeyboardActionParams = serde_json::from_value(args.clone())
                    .map_err(|e| format!("Invalid keyboard_action parameters: {}", e))?;
                let summary = tokio::task::spawn_blocking(move || execute_keyboard_action(&params))
                    .await
                    .map_err(|e| format!("Keyboard action worker panicked: {}", e))??;
                Ok(ToolExecutionOutput {
                    text: summary,
                    image: None,
                    aborted_by_user: false,
                })
            }

            "open_app_or_url" => {
                let target = args
                    .get("target")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "open_app_or_url requires a 'target' string".to_string())?;
                let summary = open_app_or_url_safe(app, target)?;
                Ok(ToolExecutionOutput {
                    text: summary,
                    image: None,
                    aborted_by_user: false,
                })
            }

            "clipboard_read" => {
                let text = tokio::task::spawn_blocking(clipboard_read_text)
                    .await
                    .map_err(|e| format!("Clipboard read worker panicked: {}", e))??;
                Ok(ToolExecutionOutput {
                    text: if text.is_empty() {
                        "(Clipboard is empty)".to_string()
                    } else {
                        format!("Clipboard contents:\n{}", text)
                    },
                    image: None,
                    aborted_by_user: false,
                })
            }

            "clipboard_write" => {
                let text = args
                    .get("text")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "clipboard_write requires a 'text' string".to_string())?
                    .to_string();
                let summary = tokio::task::spawn_blocking(move || clipboard_write_text(&text))
                    .await
                    .map_err(|e| format!("Clipboard write worker panicked: {}", e))??;
                Ok(ToolExecutionOutput {
                    text: summary,
                    image: None,
                    aborted_by_user: false,
                })
            }

            "wait" => {
                let ms = args
                    .get("ms")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(1000)
                    .clamp(50, MAX_WAIT_MS);
                tokio::select! {
                    _ = cancel.cancelled() => return Err("Wait cancelled".to_string()),
                    _ = tokio::time::sleep(Duration::from_millis(ms)) => {}
                }
                Ok(ToolExecutionOutput {
                    text: format!("Waited {}ms", ms),
                    image: None,
                    aborted_by_user: false,
                })
            }

            "run_shell_command" => {
                let cmd = args
                    .get("command")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "run_shell_command requires a 'command' string".to_string())?;
                let output = run_shell_command_checked(cmd, cancel).await?;
                Ok(ToolExecutionOutput {
                    text: output,
                    image: None,
                    aborted_by_user: false,
                })
            }

            other => Err(format!("Unknown tool '{}'", other)),
        }
    }
}

// ── Tool Definitions Exposed to LLM ──────────────────────────────────────────

pub fn tools_for_mode(
    mode: AppMode,
    safety: &SafetyConfig,
    supports_vision: bool,
) -> Vec<ToolDefinition> {
    match mode {
        AppMode::ChatOnly => {
            if safety.allow_screen_peek_in_chat_mode {
                vec![ToolDefinition {
                    name: "capture_screen".to_string(),
                    description: if supports_vision {
                        "Read-only peek at the user's active screen (screenshot + active window UI elements) when the user asks you to look at something on their screen."
                    } else {
                        "Read-only peek at the user's active window title and UI elements when the user asks about what is on their screen."
                    }
                    .to_string(),
                    parameters: json!({
                        "type": "object",
                        "properties": {
                            "include_screenshot": {
                                "type": "boolean",
                                "description": "Whether to attach a compressed desktop screenshot (default true)."
                            },
                            "include_ui_tree": {
                                "type": "boolean",
                                "description": "Whether to include the OS Accessibility UI element list (default true)."
                            }
                        }
                    }),
                }]
            } else {
                Vec::new()
            }
        }
        AppMode::ComputerUse => {
            let mut tools = vec![
                ToolDefinition {
                    name: "observe_desktop".to_string(),
                    description: "Capture the active monitor (downscaled to max 1280px) and/or read the OS Accessibility UI element tree. Always call this first before clicking so coordinates match the returned coordinate space.".to_string(),
                    parameters: json!({
                        "type": "object",
                        "properties": {
                            "include_screenshot": {
                                "type": "boolean",
                                "description": "Attach compressed desktop screenshot if model supports vision (default true)."
                            },
                            "include_ui_tree": {
                                "type": "boolean",
                                "description": "Include structured interactive UI elements with @(x, y) coordinates (default true)."
                            }
                        }
                    }),
                },
                ToolDefinition {
                    name: "mouse_action".to_string(),
                    description: "Perform a mouse action at coordinates (x, y) in the coordinate space returned by observe_desktop.".to_string(),
                    parameters: json!({
                        "type": "object",
                        "required": ["action", "x", "y"],
                        "properties": {
                            "action": {
                                "type": "string",
                                "enum": ["move", "left_click", "right_click", "double_click", "drag", "scroll"]
                            },
                            "x": { "type": "integer", "description": "Target X coordinate from observe_desktop." },
                            "y": { "type": "integer", "description": "Target Y coordinate from observe_desktop." },
                            "to_x": { "type": "integer", "description": "Destination X coordinate (required for drag)." },
                            "to_y": { "type": "integer", "description": "Destination Y coordinate (required for drag)." },
                            "scroll_delta": { "type": "integer", "description": "Vertical scroll clicks (negative scrolls down, positive scrolls up)." }
                        }
                    }),
                },
                ToolDefinition {
                    name: "keyboard_action".to_string(),
                    description: "Type text, press individual keys, or trigger a keyboard shortcut chord (e.g. [\"ctrl\", \"c\"], [\"cmd\", \"space\"], [\"enter\"]).".to_string(),
                    parameters: json!({
                        "type": "object",
                        "required": ["action"],
                        "properties": {
                            "action": {
                                "type": "string",
                                "enum": ["type_text", "key_press", "hotkey"]
                            },
                            "text": { "type": "string", "description": "Text to type when action is type_text." },
                            "keys": {
                                "type": "array",
                                "items": { "type": "string" },
                                "description": "Key names for key_press or hotkey (e.g. [\"ctrl\", \"l\"] or [\"enter\"])."
                            }
                        }
                    }),
                },
                ToolDefinition {
                    name: "open_app_or_url".to_string(),
                    description: "Safely open an https:// URL in the default browser or launch a local application/file path.".to_string(),
                    parameters: json!({
                        "type": "object",
                        "required": ["target"],
                        "properties": {
                            "target": { "type": "string", "description": "URL (https://...) or application/file path to open." }
                        }
                    }),
                },
                ToolDefinition {
                    name: "clipboard_read".to_string(),
                    description: "Read the current plain text contents of the system clipboard.".to_string(),
                    parameters: json!({ "type": "object", "properties": {} }),
                },
                ToolDefinition {
                    name: "clipboard_write".to_string(),
                    description: "Copy plain text onto the system clipboard.".to_string(),
                    parameters: json!({
                        "type": "object",
                        "required": ["text"],
                        "properties": {
                            "text": { "type": "string", "description": "Text to write into the clipboard." }
                        }
                    }),
                },
                ToolDefinition {
                    name: "wait".to_string(),
                    description: "Pause briefly (up to 5000ms) while a page or application finishes loading.".to_string(),
                    parameters: json!({
                        "type": "object",
                        "required": ["ms"],
                        "properties": {
                            "ms": { "type": "integer", "description": "Milliseconds to wait (50..=5000)." }
                        }
                    }),
                },
            ];

            if safety.allow_shell_command {
                tools.push(ToolDefinition {
                    name: "run_shell_command".to_string(),
                    description: "Run a local shell command. Always subject to user confirmation and safety blocklists.".to_string(),
                    parameters: json!({
                        "type": "object",
                        "required": ["command"],
                        "properties": {
                            "command": { "type": "string", "description": "Shell command to execute." }
                        }
                    }),
                });
            }

            tools
        }
    }
}

// ── Policy & Safety Classification Helpers ───────────────────────────────────

pub fn evaluate_tool_policy(
    tool_name: &str,
    args: &Value,
    mode: AppMode,
    safety: &SafetyConfig,
    session_allowlist: &HashSet<String>,
) -> PolicyVerdict {
    // Hard mode enforcement
    if mode == AppMode::ChatOnly {
        if tool_name == "capture_screen" && safety.allow_screen_peek_in_chat_mode {
            return PolicyVerdict::Allow;
        }
        return PolicyVerdict::Blocked(
            "Desktop control tools are disabled in Chat-Only Mode.".to_string(),
        );
    }

    // Shell command opt-in + blocklist + prefix allowlist enforcement
    if tool_name == "run_shell_command" {
        if !safety.allow_shell_command {
            return PolicyVerdict::Blocked(
                "Shell command execution is disabled in Safety Settings.".to_string(),
            );
        }
        let cmd = args
            .get("command")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if cmd.contains('\0') {
            return PolicyVerdict::Blocked(
                "Shell command contains a disallowed NUL byte.".to_string(),
            );
        }
        let cmd_lower = cmd.to_ascii_lowercase();
        let cmd_normalized = normalize_shell_for_blocklist(&cmd_lower);
        for pattern in &safety.blocked_shell_patterns {
            let p = pattern.trim().to_ascii_lowercase();
            let p_normalized = normalize_shell_for_blocklist(&p);
            if (!p.is_empty() && cmd_lower.contains(&p))
                || (!p_normalized.is_empty() && cmd_normalized.contains(&p_normalized))
            {
                return PolicyVerdict::Blocked(format!(
                    "Command matched blocked safety pattern '{}'",
                    pattern
                ));
            }
        }
        let prefix_allowlisted = !contains_shell_chaining(cmd)
            && safety
                .allowed_shell_prefixes
                .iter()
                .any(|pref| matches_allowed_shell_prefix(&cmd_lower, pref));
        if prefix_allowlisted {
            return PolicyVerdict::Allow;
        }
        // Per safety spec: non-allowlisted shell commands ALWAYS require explicit confirmation
        return PolicyVerdict::NeedsConfirmation {
            risk: ActionRiskLevel::Critical,
            title: "Run Shell Command".to_string(),
            description: "PeekChan wants to execute a shell command on your computer.".to_string(),
            detail: cmd.to_string(),
            session_key: "run_shell_command".to_string(),
            allow_session: false,
        };
    }

    // Validate open_app_or_url targets against scheme/UNC/shell/script bypasses and require
    // explicit confirmation for local launches even in Autonomous mode.
    if tool_name == "open_app_or_url" {
        let target = args
            .get("target")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        match validate_open_target(target) {
            Err(reason) => return PolicyVerdict::Blocked(reason),
            Ok(ValidatedOpenTarget::LocalPath(local_target)) => {
                if text_matches_blocked_shell_patterns(local_target, safety) {
                    return PolicyVerdict::Blocked(
                        "Launch target matched a blocked safety pattern.".to_string(),
                    );
                }
                let (title, description, detail) = describe_confirmation(tool_name, args);
                return PolicyVerdict::NeedsConfirmation {
                    risk: ActionRiskLevel::Destructive,
                    title,
                    description,
                    detail,
                    session_key: "tool:open_app_or_url".to_string(),
                    allow_session: false,
                };
            }
            Ok(ValidatedOpenTarget::Url(_)) => {}
        }
    }

    let risk = classify_risk_with_safety(tool_name, args, safety);
    let session_key = format!("tool:{}", tool_name);

    // Pure observation & wait never require confirmation
    if matches!(tool_name, "observe_desktop" | "capture_screen" | "wait") {
        return PolicyVerdict::Allow;
    }

    // Destructive and Critical actions must never be auto-approved via a session allowlist.
    // This prevents both blanket session bypasses on dangerous tools (e.g. `open_app_or_url`)
    // and risk-tier privilege escalation where allowing benign `keyboard_action` typing for the
    // session would silently authorize destructive hotkeys/commands on the same tool.
    let is_high_risk = matches!(risk, ActionRiskLevel::Destructive | ActionRiskLevel::Critical);
    let session_bypassed = !is_high_risk && session_allowlist.contains(&session_key);

    let needs_prompt = match safety.confirmation_tier {
        SafetyConfirmationTier::AskBeforeEveryAction => !session_bypassed,
        SafetyConfirmationTier::AskOnDestructive => is_high_risk,
        SafetyConfirmationTier::Autonomous => false,
    };

    if needs_prompt {
        let (title, description, detail) = describe_confirmation(tool_name, args);
        PolicyVerdict::NeedsConfirmation {
            risk,
            title,
            description,
            detail,
            session_key,
            allow_session: !is_high_risk,
        }
    } else {
        PolicyVerdict::Allow
    }
}

fn matches_text_pattern(lower: &str, normalized: &str, pattern: &str) -> bool {
    let trailing_ws = pattern.ends_with(char::is_whitespace);
    let trimmed = pattern.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return false;
    }
    let raw_pat = if trailing_ws {
        format!("{} ", trimmed)
    } else {
        trimmed
    };
    let mut norm_pat = normalize_shell_for_blocklist(&raw_pat);
    if trailing_ws && !norm_pat.is_empty() {
        norm_pat.push(' ');
    }
    lower.contains(&raw_pat) || (!norm_pat.is_empty() && normalized.contains(&norm_pat))
}

const DESTRUCTIVE_TEXT_PATTERNS: &[&str] = &[
    "rm -rf",
    "del /",
    "sudo ",
    "format ",
    "drop table",
    "shutdown",
];

fn text_matches_destructive_patterns(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    let lower = text.to_ascii_lowercase();
    let normalized = normalize_shell_for_blocklist(&lower);
    DESTRUCTIVE_TEXT_PATTERNS
        .iter()
        .any(|pat| matches_text_pattern(&lower, &normalized, pat))
}

fn text_matches_blocked_shell_patterns(text: &str, safety: &SafetyConfig) -> bool {
    if text.is_empty() {
        return false;
    }
    let lower = text.to_ascii_lowercase();
    let normalized = normalize_shell_for_blocklist(&lower);
    safety
        .blocked_shell_patterns
        .iter()
        .any(|pattern| matches_text_pattern(&lower, &normalized, pattern))
}

fn extract_key_press_names(args: &Value) -> Vec<String> {
    // Mirror `execute_keyboard_action`: fall back to `text` when `keys` is absent/empty
    let keys_arr: Vec<String> = args
        .get("keys")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if !keys_arr.is_empty() {
        keys_arr
    } else if let Some(single) = args.get("text").and_then(|v| v.as_str()) {
        vec![single.to_string()]
    } else {
        Vec::new()
    }
}

/// Reconstructs the text typed by a sequential `key_press` sequence, preserving each
/// line submitted via `Key::Return` so trailing backspaces cannot erase an already-submitted line.
fn reconstruct_key_press_text(keys: &[Key]) -> String {
    let mut submitted = String::new();
    let mut current = String::new();
    for key in keys {
        match key {
            Key::Unicode(ch) => current.push(*ch),
            Key::Space => current.push(' '),
            Key::Tab => current.push('\t'),
            Key::Return => {
                if !submitted.is_empty() {
                    submitted.push('\n');
                }
                submitted.push_str(&current);
                current.clear();
            }
            Key::Backspace => {
                current.pop();
            }
            _ => {}
        }
    }
    if !current.is_empty() {
        if !submitted.is_empty() {
            submitted.push('\n');
        }
        submitted.push_str(&current);
    }
    submitted
}

fn classify_risk_with_safety(
    tool_name: &str,
    args: &Value,
    safety: &SafetyConfig,
) -> ActionRiskLevel {
    let base = classify_risk(tool_name, args);
    if base != ActionRiskLevel::Low || tool_name != "keyboard_action" {
        return base;
    }
    let action = args
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if action == "type_text" {
        let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
        if text_matches_blocked_shell_patterns(text, safety) {
            return ActionRiskLevel::Destructive;
        }
    } else if action == "key_press" {
        let effective_keys = extract_key_press_names(args);
        let parsed = parse_normalized_keys(&effective_keys);
        let reconstructed = reconstruct_key_press_text(&parsed);
        if text_matches_blocked_shell_patterns(&reconstructed, safety) {
            return ActionRiskLevel::Destructive;
        }
    }
    base
}

fn parse_normalized_keys(raw_keys: &[String]) -> Vec<Key> {
    raw_keys
        .iter()
        .filter_map(|k| parse_enigo_key(k).ok())
        .collect()
}

pub fn classify_risk(tool_name: &str, args: &Value) -> ActionRiskLevel {
    match tool_name {
        "observe_desktop" | "capture_screen" | "wait" | "clipboard_read" => {
            ActionRiskLevel::ReadOnly
        }
        "run_shell_command" => ActionRiskLevel::Critical,
        "open_app_or_url" | "clipboard_write" => ActionRiskLevel::Destructive,
        "keyboard_action" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            if action == "hotkey" {
                let raw_keys: Vec<String> = args
                    .get("keys")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let parsed = parse_normalized_keys(&raw_keys);
                let has = |target: Key| parsed.contains(&target);

                let has_delete = has(Key::Delete);
                let has_alt_f4 = has(Key::Alt) && has(Key::F4);
                let has_close_or_quit = (has(Key::Meta) || has(Key::Control))
                    && (has(Key::Unicode('q')) || has(Key::Unicode('w')));
                let has_os_launcher = (has(Key::Meta)
                    && (has(Key::Unicode('r')) || has(Key::Unicode('x')) || has(Key::Space)))
                    || (has(Key::Control) && has(Key::Shift) && has(Key::Escape))
                    || (has(Key::Control) && has(Key::Escape))
                    || (has(Key::Control) && has(Key::Alt) && has(Key::Unicode('t')))
                    || (has(Key::Alt) && has(Key::F2));
                let has_force_quit = has(Key::Meta) && has(Key::Alt) && has(Key::Escape);

                if has_delete
                    || has_alt_f4
                    || has_close_or_quit
                    || has_os_launcher
                    || has_force_quit
                {
                    return ActionRiskLevel::Destructive;
                }
            } else if action == "key_press" {
                let effective_keys = extract_key_press_names(args);
                let parsed = parse_normalized_keys(&effective_keys);
                if parsed.contains(&Key::Delete) || parsed.contains(&Key::Meta) {
                    return ActionRiskLevel::Destructive;
                }
                let reconstructed = reconstruct_key_press_text(&parsed);
                if text_matches_destructive_patterns(&reconstructed) {
                    return ActionRiskLevel::Destructive;
                }
            } else if action == "type_text" {
                let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
                if text_matches_destructive_patterns(text) {
                    return ActionRiskLevel::Destructive;
                }
            }
            ActionRiskLevel::Low
        }
        "mouse_action" => ActionRiskLevel::Low,
        _ => ActionRiskLevel::Destructive,
    }
}

fn is_mutating_tool(tool_name: &str) -> bool {
    matches!(
        tool_name,
        "mouse_action" | "keyboard_action" | "open_app_or_url" | "clipboard_write" | "run_shell_command"
    )
}

fn describe_confirmation(tool_name: &str, args: &Value) -> (String, String, String) {
    match tool_name {
        "mouse_action" => {
            let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("click");
            let x = args.get("x").and_then(|v| v.as_i64()).unwrap_or(0);
            let y = args.get("y").and_then(|v| v.as_i64()).unwrap_or(0);
            (
                format!("Mouse: {}", action.replace('_', " ")),
                format!("Allow PeekChan to {} at ({}, {})?", action.replace('_', " "), x, y),
                compact_json(args),
            )
        }
        "keyboard_action" => {
            let summary = summarize_tool_call(tool_name, args);
            (
                "Keyboard Input".to_string(),
                "Allow PeekChan to perform keyboard input?".to_string(),
                summary,
            )
        }
        "open_app_or_url" => {
            let target = args.get("target").and_then(|v| v.as_str()).unwrap_or("");
            (
                "Open App or URL".to_string(),
                "Allow PeekChan to open this target on your system?".to_string(),
                target.to_string(),
            )
        }
        "clipboard_read" => (
            "Read Clipboard".to_string(),
            "Allow PeekChan to read your clipboard contents?".to_string(),
            "Reads current system clipboard text".to_string(),
        ),
        "clipboard_write" => {
            let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
            (
                "Write Clipboard".to_string(),
                "Allow PeekChan to overwrite your clipboard?".to_string(),
                truncate_preview(text, 160),
            )
        }
        _ => (
            format!("Run {}", tool_name),
            format!("Allow PeekChan to run '{}'?", tool_name),
            compact_json(args),
        ),
    }
}

pub fn status_pill_for_tool(tool_name: &str, args: &Value) -> String {
    match tool_name {
        "observe_desktop" | "capture_screen" => "Peeking at screen...".to_string(),
        "mouse_action" => {
            let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("click");
            let x = args.get("x").and_then(|v| v.as_i64()).unwrap_or(0);
            let y = args.get("y").and_then(|v| v.as_i64()).unwrap_or(0);
            match action {
                "move" => format!("Moving cursor to ({}, {})...", x, y),
                "right_click" => format!("Right-clicking ({}, {})...", x, y),
                "double_click" => format!("Double-clicking ({}, {})...", x, y),
                "drag" => format!("Dragging from ({}, {})...", x, y),
                "scroll" => "Scrolling window...".to_string(),
                _ => format!("Clicking ({}, {})...", x, y),
            }
        }
        "keyboard_action" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("type")
                .trim()
                .to_ascii_lowercase();
            if action == "hotkey" {
                let chord = args
                    .get("keys")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str())
                            .collect::<Vec<_>>()
                            .join("+")
                    })
                    .unwrap_or_default();
                format!("Pressing {}...", chord)
            } else if action == "key_press" {
                let keys = extract_key_press_names(args).join(", ");
                if keys.is_empty() {
                    "Pressing key...".to_string()
                } else {
                    format!("Pressing {}...", truncate_preview(&keys, 30))
                }
            } else {
                "Typing text...".to_string()
            }
        }
        "open_app_or_url" => {
            let target = args.get("target").and_then(|v| v.as_str()).unwrap_or("app");
            format!("Opening {}...", truncate_preview(target, 30))
        }
        "clipboard_read" => "Reading clipboard...".to_string(),
        "clipboard_write" => "Updating clipboard...".to_string(),
        "wait" => "Waiting briefly...".to_string(),
        "run_shell_command" => "Running shell command...".to_string(),
        _ => format!("Running {}...", tool_name),
    }
}

pub fn summarize_tool_call(tool_name: &str, args: &Value) -> String {
    match tool_name {
        "observe_desktop" | "capture_screen" => "Observed desktop screenshot & UI tree".to_string(),
        "mouse_action" => {
            let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("click");
            let x = args.get("x").and_then(|v| v.as_i64()).unwrap_or(0);
            let y = args.get("y").and_then(|v| v.as_i64()).unwrap_or(0);
            format!("mouse {} @({}, {})", action, x, y)
        }
        "keyboard_action" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            if action == "type_text" {
                let t = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
                format!("type \"{}\"", truncate_preview(t, 40))
            } else if action == "key_press" {
                let keys = extract_key_press_names(args).join(", ");
                format!("key_press [{}]", truncate_preview(&keys, 60))
            } else {
                let keys = args
                    .get("keys")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str())
                            .collect::<Vec<_>>()
                            .join("+")
                    })
                    .unwrap_or_default();
                format!("{} [{}]", action, keys)
            }
        }
        "open_app_or_url" => {
            let target = args.get("target").and_then(|v| v.as_str()).unwrap_or("");
            format!("open {}", truncate_preview(target, 60))
        }
        "clipboard_read" => "read clipboard".to_string(),
        "clipboard_write" => "write clipboard".to_string(),
        "wait" => {
            let ms = args.get("ms").and_then(|v| v.as_u64()).unwrap_or(1000);
            format!("wait {}ms", ms)
        }
        "run_shell_command" => {
            let cmd = args.get("command").and_then(|v| v.as_str()).unwrap_or("");
            format!("shell: {}", truncate_preview(cmd, 60))
        }
        _ => tool_name.to_string(),
    }
}

/// Returns true if the command contains shell chaining, redirection, subshell, escape,
/// or variable expansion metacharacters that must never bypass confirmation via prefix allowlists.
fn contains_shell_chaining(cmd: &str) -> bool {
    cmd.contains('&')
        || cmd.contains('|')
        || cmd.contains(';')
        || cmd.contains('`')
        || cmd.contains('$')
        || cmd.contains('%')
        || cmd.contains('>')
        || cmd.contains('<')
        || cmd.contains('(')
        || cmd.contains(')')
        || cmd.contains('^')
        || cmd.contains('\n')
        || cmd.contains('\r')
        || cmd.contains('\0')
}

/// Checks whether a lowercase shell command starts with an allowlisted prefix on a clean
/// token boundary (either exact match or immediately followed by whitespace).
fn matches_allowed_shell_prefix(cmd_lower: &str, prefix: &str) -> bool {
    let p = prefix.trim().to_ascii_lowercase();
    if p.is_empty() || !cmd_lower.starts_with(&p) {
        return false;
    }
    match cmd_lower[p.len()..].chars().next() {
        None => true,
        Some(ch) => ch.is_whitespace(),
    }
}

/// Normalizes a lowercase shell string for blocklist inspection by stripping common shell
/// quote/escape obfuscators (`"`, `'`, `` ` ``, `^`, `\`) and collapsing whitespace runs.
fn normalize_shell_for_blocklist(lower: &str) -> String {
    let stripped: String = lower
        .chars()
        .filter(|&c| !matches!(c, '"' | '\'' | '`' | '^' | '\\'))
        .collect();
    stripped.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn compact_json(val: &Value) -> String {
    let s = serde_json::to_string(val).unwrap_or_else(|_| "{}".to_string());
    truncate_preview(&s, 260)
}

fn truncate_preview(s: &str, max_chars: usize) -> String {
    if s.chars().count() > max_chars {
        format!("{}...", s.chars().take(max_chars).collect::<String>())
    } else {
        s.to_string()
    }
}

fn pick_mood(valid_moods: &[String], preferred: &[&str]) -> Option<String> {
    for candidate in preferred {
        if let Some(found) = valid_moods
            .iter()
            .find(|m| m.eq_ignore_ascii_case(candidate))
        {
            return Some(found.clone());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_only_mode_blocks_desktop_control_tools_and_allows_optional_screen_peek() {
        let mut safety = SafetyConfig::default();
        assert!(tools_for_mode(AppMode::ChatOnly, &safety, true).is_empty());

        let allowlist = HashSet::new();
        assert!(matches!(
            evaluate_tool_policy("mouse_action", &json!({"action":"left_click","x":10,"y":10}), AppMode::ChatOnly, &safety, &allowlist),
            PolicyVerdict::Blocked(_)
        ));

        safety.allow_screen_peek_in_chat_mode = true;
        let tools = tools_for_mode(AppMode::ChatOnly, &safety, true);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "capture_screen");
        assert_eq!(
            evaluate_tool_policy("capture_screen", &json!({}), AppMode::ChatOnly, &safety, &allowlist),
            PolicyVerdict::Allow
        );
    }

    #[test]
    fn shell_command_enforces_opt_in_blocklist_allowlist_and_confirmation() {
        let mut safety = SafetyConfig {
            confirmation_tier: SafetyConfirmationTier::Autonomous,
            ..Default::default()
        };
        let allowlist = HashSet::new();

        // Disabled by default
        assert!(matches!(
            evaluate_tool_policy(
                "run_shell_command",
                &json!({"command":"echo hi"}),
                AppMode::ComputerUse,
                &safety,
                &allowlist
            ),
            PolicyVerdict::Blocked(_)
        ));

        safety.allow_shell_command = true;
        safety.allowed_shell_prefixes = vec!["git status".into()];

        // Blocked pattern is rejected even in Autonomous mode
        assert!(matches!(
            evaluate_tool_policy(
                "run_shell_command",
                &json!({"command":"rm -rf /tmp/test"}),
                AppMode::ComputerUse,
                &safety,
                &allowlist
            ),
            PolicyVerdict::Blocked(_)
        ));

        // Prefix-allowlisted command runs directly
        assert_eq!(
            evaluate_tool_policy(
                "run_shell_command",
                &json!({"command":"git status -s"}),
                AppMode::ComputerUse,
                &safety,
                &allowlist
            ),
            PolicyVerdict::Allow
        );

        // Chained command starting with an allowlisted prefix must NOT bypass confirmation
        assert!(matches!(
            evaluate_tool_policy(
                "run_shell_command",
                &json!({"command":"git status && whoami"}),
                AppMode::ComputerUse,
                &safety,
                &allowlist
            ),
            PolicyVerdict::NeedsConfirmation {
                risk: ActionRiskLevel::Critical,
                ..
            }
        ));

        // Non-allowlisted shell command ALWAYS asks confirmation even in Autonomous mode
        assert!(matches!(
            evaluate_tool_policy(
                "run_shell_command",
                &json!({"command":"dir"}),
                AppMode::ComputerUse,
                &safety,
                &allowlist
            ),
            PolicyVerdict::NeedsConfirmation {
                risk: ActionRiskLevel::Critical,
                ..
            }
        ));
    }

    #[test]
    fn shell_policy_blocks_single_ampersand_prefix_boundary_and_obfuscation_bypasses() {
        let safety = SafetyConfig {
            confirmation_tier: SafetyConfirmationTier::Autonomous,
            allow_shell_command: true,
            allowed_shell_prefixes: vec!["git status".into(), "ls".into()],
            ..Default::default()
        };
        let allowlist = HashSet::new();

        // Exact allowlisted command and Windows-path arguments still run cleanly
        assert_eq!(
            evaluate_tool_policy(
                "run_shell_command",
                &json!({"command":"git status"}),
                AppMode::ComputerUse,
                &safety,
                &allowlist
            ),
            PolicyVerdict::Allow
        );
        assert_eq!(
            evaluate_tool_policy(
                "run_shell_command",
                &json!({"command":"git status src-tauri\\src\\lib.rs"}),
                AppMode::ComputerUse,
                &safety,
                &allowlist
            ),
            PolicyVerdict::Allow
        );

        // Single `&`, caret escapes, subshells, and variable expansions must NOT bypass confirmation
        for bypass_cmd in [
            "git status & whoami",
            "git status & calc.exe",
            "git status ^& whoami",
            "git status (whoami)",
            "git status $OPENAI_API_KEY",
            "git status %OPENAI_API_KEY%",
            "ls -la & id",
        ] {
            assert!(
                matches!(
                    evaluate_tool_policy(
                        "run_shell_command",
                        &json!({"command": bypass_cmd}),
                        AppMode::ComputerUse,
                        &safety,
                        &allowlist
                    ),
                    PolicyVerdict::NeedsConfirmation {
                        risk: ActionRiskLevel::Critical,
                        ..
                    }
                ),
                "Expected confirmation for metacharacter bypass attempt: {}",
                bypass_cmd
            );
        }

        // Prefix matches without a whitespace/token boundary must NOT bypass confirmation
        for boundary_cmd in ["git status-evil", "git status_evil", "lsblk", "lsof -i"] {
            assert!(
                matches!(
                    evaluate_tool_policy(
                        "run_shell_command",
                        &json!({"command": boundary_cmd}),
                        AppMode::ComputerUse,
                        &safety,
                        &allowlist
                    ),
                    PolicyVerdict::NeedsConfirmation {
                        risk: ActionRiskLevel::Critical,
                        ..
                    }
                ),
                "Expected confirmation for non-boundary prefix match: {}",
                boundary_cmd
            );
        }

        // Obfuscated blocked commands and NUL bytes must still be hard-blocked
        for blocked_cmd in [
            "rm   -rf /tmp/test",
            "rm\t-rf /tmp/test",
            "\"rm\" -rf /tmp/test",
            "r''m -rf /tmp/test",
            "r\\m -rf /tmp/test",
            "r^m -rf /tmp/test",
            "de^l /s C:\\temp",
            "shut^down /s /t 0",
            "sh\"\"utdown -h now",
            "git status\0whoami",
        ] {
            assert!(
                matches!(
                    evaluate_tool_policy(
                        "run_shell_command",
                        &json!({"command": blocked_cmd}),
                        AppMode::ComputerUse,
                        &safety,
                        &allowlist
                    ),
                    PolicyVerdict::Blocked(_)
                ),
                "Expected hard block for obfuscated dangerous command: {:?}",
                blocked_cmd
            );
        }
    }

    #[test]
    fn confirmation_tiers_classify_destructive_vs_normal_actions() {
        let mut safety = SafetyConfig::default();
        let allowlist = HashSet::new();

        // AskOnDestructive allows normal click, prompts on Alt+F4 and open_app_or_url
        assert_eq!(
            evaluate_tool_policy(
                "mouse_action",
                &json!({"action":"left_click","x":100,"y":200}),
                AppMode::ComputerUse,
                &safety,
                &allowlist
            ),
            PolicyVerdict::Allow
        );
        assert!(matches!(
            evaluate_tool_policy(
                "keyboard_action",
                &json!({"action":"hotkey","keys":["alt","f4"]}),
                AppMode::ComputerUse,
                &safety,
                &allowlist
            ),
            PolicyVerdict::NeedsConfirmation {
                risk: ActionRiskLevel::Destructive,
                ..
            }
        ));
        assert!(matches!(
            evaluate_tool_policy(
                "open_app_or_url",
                &json!({"target":"https://example.com"}),
                AppMode::ComputerUse,
                &safety,
                &allowlist
            ),
            PolicyVerdict::NeedsConfirmation { .. }
        ));

        // AskBeforeEveryAction prompts even on normal mouse clicks, unless session-allowlisted
        safety.confirmation_tier = SafetyConfirmationTier::AskBeforeEveryAction;
        assert!(matches!(
            evaluate_tool_policy(
                "mouse_action",
                &json!({"action":"left_click","x":100,"y":200}),
                AppMode::ComputerUse,
                &safety,
                &allowlist
            ),
            PolicyVerdict::NeedsConfirmation { .. }
        ));

        let mut session_allowed = HashSet::new();
        session_allowed.insert("tool:mouse_action".to_string());
        assert_eq!(
            evaluate_tool_policy(
                "mouse_action",
                &json!({"action":"left_click","x":100,"y":200}),
                AppMode::ComputerUse,
                &safety,
                &session_allowed
            ),
            PolicyVerdict::Allow
        );
    }

    #[test]
    fn destructive_keyboard_actions_cannot_bypass_confirmation_via_order_aliases_text_or_obfuscation()
    {
        let mut safety = SafetyConfig::default(); // AskOnDestructive
        safety.blocked_shell_patterns.push("kubectl delete".into());
        let allowlist = HashSet::new();

        // Reordered keys, modifier aliases, whitespace, and OS run/launcher chords
        for hotkey_keys in [
            vec!["f4", "alt"],
            vec!["lalt", "f4"],
            vec!["ralt", "f4"],
            vec!["option", "f4"],
            vec![" alt ", " f4 "],
            vec!["q", "cmd"],
            vec!["command", "q"],
            vec!["meta", "q"],
            vec!["control", "w"],
            vec!["lctrl", "q"],
            vec!["w", "rctrl"],
            vec!["del", "alt", "ctrl"],
            vec!["shift", "delete"],
            vec!["win", "r"],
            vec!["super", "r"],
            vec!["windows", "x"],
            vec!["cmd", "option", "esc"],
        ] {
            let args = json!({ "action": "hotkey", "keys": hotkey_keys });
            assert!(
                matches!(
                    evaluate_tool_policy(
                        "keyboard_action",
                        &args,
                        AppMode::ComputerUse,
                        &safety,
                        &allowlist
                    ),
                    PolicyVerdict::NeedsConfirmation {
                        risk: ActionRiskLevel::Destructive,
                        allow_session: false,
                        ..
                    }
                ),
                "Expected Destructive confirmation (allow_session=false) for hotkey: {:?}",
                args
            );
        }

        // key_press via `text` fallback (supported by execute_keyboard_action) or padded `keys`
        for kp_args in [
            json!({ "action": "key_press", "text": "delete" }),
            json!({ "action": "key_press", "text": " DEL " }),
            json!({ "action": "key_press", "keys": [" Delete "] }),
        ] {
            assert!(
                matches!(
                    evaluate_tool_policy(
                        "keyboard_action",
                        &kp_args,
                        AppMode::ComputerUse,
                        &safety,
                        &allowlist
                    ),
                    PolicyVerdict::NeedsConfirmation {
                        risk: ActionRiskLevel::Destructive,
                        allow_session: false,
                        ..
                    }
                ),
                "Expected Destructive confirmation for key_press: {:?}",
                kp_args
            );
        }

        // Obfuscated destructive type_text and custom blocked_shell_patterns
        for dangerous_text in [
            "rm   -rf /tmp/data",
            "r''m -rf /tmp/data",
            "de^l /s C:\\temp",
            "sudo\tchmod 777 /etc/passwd",
            "for^mat C:",
            "shut\"\"down /s /t 0",
            "kubectl   delete pod prod-api",
        ] {
            let args = json!({ "action": "type_text", "text": dangerous_text });
            assert!(
                matches!(
                    evaluate_tool_policy(
                        "keyboard_action",
                        &args,
                        AppMode::ComputerUse,
                        &safety,
                        &allowlist
                    ),
                    PolicyVerdict::NeedsConfirmation {
                        risk: ActionRiskLevel::Destructive,
                        allow_session: false,
                        ..
                    }
                ),
                "Expected Destructive confirmation for type_text: {:?}",
                dangerous_text
            );
        }

        // Benign typing (including words containing "format" or "sudo" as substrings) stays Low
        for safe_text in [
            "Please check the JSON formatting and information!",
            "Here is some pseudocode for the algorithm.",
        ] {
            let args = json!({ "action": "type_text", "text": safe_text });
            assert_eq!(
                evaluate_tool_policy(
                    "keyboard_action",
                    &args,
                    AppMode::ComputerUse,
                    &safety,
                    &allowlist
                ),
                PolicyVerdict::Allow,
                "Expected benign prose to remain Low risk: {:?}",
                safe_text
            );
        }
    }

    #[test]
    fn session_allowlist_cannot_escalate_low_approval_to_destructive_actions() {
        let mut session_allowed = HashSet::new();
        session_allowed.insert("tool:keyboard_action".to_string());
        session_allowed.insert("tool:open_app_or_url".to_string());
        session_allowed.insert("tool:clipboard_write".to_string());

        for tier in [
            SafetyConfirmationTier::AskBeforeEveryAction,
            SafetyConfirmationTier::AskOnDestructive,
        ] {
            let safety = SafetyConfig {
                confirmation_tier: tier,
                ..Default::default()
            };

            // Benign keyboard typing is allowed via session allowlist
            assert_eq!(
                evaluate_tool_policy(
                    "keyboard_action",
                    &json!({"action": "type_text", "text": "hello world"}),
                    AppMode::ComputerUse,
                    &safety,
                    &session_allowed
                ),
                PolicyVerdict::Allow
            );

            // Destructive actions on the SAME tool or high-risk tools MUST STILL prompt with allow_session=false
            for (tool, args) in [
                (
                    "keyboard_action",
                    json!({"action": "hotkey", "keys": ["alt", "f4"]}),
                ),
                (
                    "keyboard_action",
                    json!({"action": "type_text", "text": "rm -rf /"}),
                ),
                (
                    "open_app_or_url",
                    json!({"target": "https://example.com"}),
                ),
                (
                    "open_app_or_url",
                    json!({"target": "notepad.exe"}),
                ),
                (
                    "clipboard_write",
                    json!({"text": "sensitive override"}),
                ),
            ] {
                assert!(
                    matches!(
                        evaluate_tool_policy(
                            tool,
                            &args,
                            AppMode::ComputerUse,
                            &safety,
                            &session_allowed
                        ),
                        PolicyVerdict::NeedsConfirmation {
                            risk: ActionRiskLevel::Destructive,
                            allow_session: false,
                            ..
                        }
                    ),
                    "Expected Destructive confirmation despite session allowlist for {:?} {} {}",
                    tier,
                    tool,
                    args
                );
            }
        }
    }

    #[test]
    fn open_app_or_url_blocks_shells_scripts_unc_and_disallowed_schemes_and_prompts_local_in_autonomous()
    {
        let mut safety = SafetyConfig {
            confirmation_tier: SafetyConfirmationTier::Autonomous,
            allow_shell_command: false,
            ..Default::default()
        };
        safety.blocked_shell_patterns.push("eviltool".into());
        let allowlist = HashSet::new();

        // Dangerous targets must be hard-blocked across ALL tiers (including Autonomous)
        for blocked_target in [
            "",
            "   ",
            "cmd",
            "cmd.exe",
            "cmd.exe.",
            "C:\\Windows\\System32\\cmd.exe",
            "powershell",
            "powershell.exe",
            "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe",
            "powershell -NoProfile -Command whoami",
            "pwsh.exe",
            "wscript.exe",
            "mshta.exe",
            "/bin/sh",
            "/bin/bash -c id",
            "/Applications/Utilities/Terminal.app",
            "C:\\Temp\\payload.bat",
            "C:\\Temp\\payload.ps1",
            "C:\\Temp\\payload.vbs",
            "C:\\Temp\\payload.hta",
            "C:\\Temp\\shortcut.lnk",
            "C:\\Temp\\installer.msi",
            "C:\\Temp\\payload.bat. ",
            "/tmp/run.sh",
            "\\\\attacker.example\\share\\payload.exe",
            "//attacker.example/share/file.txt",
            "\\\\?\\C:\\Windows\\System32\\notepad.exe",
            "file:///etc/passwd",
            "FILE:///C:/Windows/System32/calc.exe",
            "ms-msdt:/id PCWDiagnostic",
            "search-ms:query=test",
            "javascript:alert(1)",
            "C:\\Users\\alice\\notes.txt:evil.exe",
            "C:notepad.exe",
            "\"notepad.exe\"",
            "https://example.com\nX-Injected: 1",
            "https://example.com/with space",
            "https://",
            "mailto:",
            "C:\\Tools\\eviltool.exe",
        ] {
            assert!(
                matches!(
                    evaluate_tool_policy(
                        "open_app_or_url",
                        &json!({ "target": blocked_target }),
                        AppMode::ComputerUse,
                        &safety,
                        &allowlist
                    ),
                    PolicyVerdict::Blocked(_)
                ),
                "Expected open_app_or_url to hard-block: {:?}",
                blocked_target
            );
            // Also verify direct validator blocks non-blocklist targets (except user custom pattern)
            if !blocked_target.contains("eviltool") {
                assert!(
                    validate_open_target(blocked_target).is_err(),
                    "Expected validate_open_target to reject: {:?}",
                    blocked_target
                );
            }
        }

        // Benign local applications/files MUST still prompt (allow_session=false) even in Autonomous mode
        for local_target in [
            "notepad.exe",
            "C:\\Program Files\\Mozilla Firefox\\firefox.exe",
            "C:\\Users\\alice\\Documents\\notes.txt",
            "/Applications/Safari.app",
        ] {
            assert!(
                matches!(
                    evaluate_tool_policy(
                        "open_app_or_url",
                        &json!({ "target": local_target }),
                        AppMode::ComputerUse,
                        &safety,
                        &allowlist
                    ),
                    PolicyVerdict::NeedsConfirmation {
                        risk: ActionRiskLevel::Destructive,
                        allow_session: false,
                        ..
                    }
                ),
                "Expected local launch to require confirmation in Autonomous mode: {:?}",
                local_target
            );
        }

        // Benign web/mailto URLs (including uppercase schemes) are allowed in Autonomous mode,
        // and require Destructive confirmation in AskOnDestructive.
        for safe_url in [
            "https://example.com/docs",
            "HTTPS://Example.COM/path?q=1",
            "http://localhost:3000",
            "mailto:alice@example.com",
            "MAILTO:alice@example.com",
        ] {
            assert_eq!(
                evaluate_tool_policy(
                    "open_app_or_url",
                    &json!({ "target": safe_url }),
                    AppMode::ComputerUse,
                    &safety,
                    &allowlist
                ),
                PolicyVerdict::Allow,
                "Expected valid URL to be allowed in Autonomous mode: {:?}",
                safe_url
            );

            let ask_destructive = SafetyConfig::default();
            assert!(
                matches!(
                    evaluate_tool_policy(
                        "open_app_or_url",
                        &json!({ "target": safe_url }),
                        AppMode::ComputerUse,
                        &ask_destructive,
                        &allowlist
                    ),
                    PolicyVerdict::NeedsConfirmation {
                        risk: ActionRiskLevel::Destructive,
                        allow_session: false,
                        ..
                    }
                ),
                "Expected valid URL to require confirmation in AskOnDestructive: {:?}",
                safe_url
            );
        }
    }

    #[test]
    fn key_press_sequences_and_os_launcher_chords_cannot_bypass_destructive_confirmation() {
        let mut safety = SafetyConfig::default(); // AskOnDestructive
        safety.blocked_shell_patterns.push("kubectl delete".into());
        let allowlist = HashSet::new();

        // Additional OS launcher / task manager / terminal chords
        for launcher_chord in [
            vec!["cmd", "space"],
            vec!["meta", "space"],
            vec!["super", "space"],
            vec!["ctrl", "shift", "esc"],
            vec!["ctrl", "esc"],
            vec!["ctrl", "alt", "t"],
            vec!["alt", "f2"],
        ] {
            let args = json!({ "action": "hotkey", "keys": launcher_chord });
            assert!(
                matches!(
                    evaluate_tool_policy(
                        "keyboard_action",
                        &args,
                        AppMode::ComputerUse,
                        &safety,
                        &allowlist
                    ),
                    PolicyVerdict::NeedsConfirmation {
                        risk: ActionRiskLevel::Destructive,
                        allow_session: false,
                        ..
                    }
                ),
                "Expected Destructive confirmation for launcher chord: {:?}",
                args
            );
        }

        // Standalone Meta/Win key_press and key-by-key destructive / blocked commands
        for kp_args in [
            json!({ "action": "key_press", "keys": ["win"] }),
            json!({ "action": "key_press", "text": "super" }),
            json!({ "action": "key_press", "keys": ["r", "m", "space", "-", "r", "f", "space", "/", "enter"] }),
            json!({ "action": "key_press", "keys": ["r", "m", "space", "-", "r", "f", "enter", "backspace", "backspace"] }),
            json!({ "action": "key_press", "keys": ["s", "h", "u", "t", "d", "o", "w", "n", "enter"] }),
            json!({
                "action": "key_press",
                "keys": ["k", "u", "b", "e", "c", "t", "l", "space", "d", "e", "l", "e", "t", "e", "enter"]
            }),
        ] {
            assert!(
                matches!(
                    evaluate_tool_policy(
                        "keyboard_action",
                        &kp_args,
                        AppMode::ComputerUse,
                        &safety,
                        &allowlist
                    ),
                    PolicyVerdict::NeedsConfirmation {
                        risk: ActionRiskLevel::Destructive,
                        allow_session: false,
                        ..
                    }
                ),
                "Expected Destructive confirmation for key_press bypass attempt: {:?}",
                kp_args
            );
        }

        // Benign key_press & normal editing hotkeys remain Low risk
        for safe_args in [
            json!({ "action": "key_press", "keys": ["enter"] }),
            json!({ "action": "key_press", "keys": ["tab", "enter"] }),
            json!({ "action": "key_press", "keys": ["h", "e", "l", "l", "o"] }),
            json!({ "action": "hotkey", "keys": ["ctrl", "c"] }),
            json!({ "action": "hotkey", "keys": ["cmd", "s"] }),
            json!({ "action": "hotkey", "keys": ["ctrl", "l"] }),
        ] {
            assert_eq!(
                evaluate_tool_policy(
                    "keyboard_action",
                    &safe_args,
                    AppMode::ComputerUse,
                    &safety,
                    &allowlist
                ),
                PolicyVerdict::Allow,
                "Expected benign keyboard_action to stay Low risk: {:?}",
                safe_args
            );
        }
    }

    #[test]
    fn audit_store_persists_and_exports() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = ActionAuditStore::load_or_empty(dir.path());
        store.push(ActionAuditEntry {
            id: "1".into(),
            timestamp: "2026-12-22T00:00:00Z".into(),
            request_id: "req-1".into(),
            step: 1,
            tool_name: "observe_desktop".into(),
            summary: "Observed desktop".into(),
            arguments_json: "{}".into(),
            risk_level: ActionRiskLevel::ReadOnly,
            confirmation: "auto".into(),
            status: "executed".into(),
            result_preview: "Monitor 1280x720".into(),
            duration_ms: 42,
        });
        let reloaded = ActionAuditStore::load_or_empty(dir.path());
        assert_eq!(reloaded.list().len(), 1);
        let md_path = dir.path().join("audit.md");
        reloaded.export_to_path(&md_path).unwrap();
        let md = fs::read_to_string(&md_path).unwrap();
        assert!(md.contains("observe_desktop"));
    }

    #[test]
    fn key_press_text_fallback_is_visible_in_confirmation_detail_audit_summary_and_status_pill() {
        let args = json!({ "action": "key_press", "text": "delete" });

        let summary = summarize_tool_call("keyboard_action", &args);
        assert_eq!(summary, "key_press [delete]");

        let (_, _, detail) = describe_confirmation("keyboard_action", &args);
        assert_eq!(detail, "key_press [delete]");

        let pill = status_pill_for_tool("keyboard_action", &args);
        assert_eq!(pill, "Pressing delete...");

        // Explicit `keys` array still takes precedence over `text`
        let multi = json!({ "action": "key_press", "keys": ["tab", "enter"], "text": "ignored" });
        assert_eq!(
            summarize_tool_call("keyboard_action", &multi),
            "key_press [tab, enter]"
        );
        assert_eq!(
            status_pill_for_tool("keyboard_action", &multi),
            "Pressing tab, enter..."
        );
    }

    #[test]
    fn reset_turn_tracking_clears_expected_cursor_and_active_work_state() {
        let dir = tempfile::tempdir().unwrap();
        let mgr = ComputerUseManager::new(dir.path());
        assert!(!mgr.has_active_work());

        *crate::lock_unpoisoned(&mgr.last_expected_cursor) = Some((400, 300));
        assert!(mgr.has_active_work());

        mgr.reset_turn_tracking();
        assert!(!mgr.has_active_work());
        assert!(crate::lock_unpoisoned(&mgr.last_expected_cursor).is_none());
    }
}
