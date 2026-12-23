use std::time::Duration;

use enigo::{Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use crate::computer_use::screen::CoordinateTransform;

/// Physical mouse movement beyond this distance (px) from PeekChan's last expected cursor position
/// triggers the Mouse-Grab Abort safety pause.
pub const MOUSE_GRAB_THRESHOLD_PX: f64 = 150.0;
const MAX_SHELL_OUTPUT_CHARS: usize = 4000;
const SHELL_TIMEOUT_SECS: u64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseActionKind {
    Move,
    LeftClick,
    RightClick,
    DoubleClick,
    Drag,
    Scroll,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MouseActionParams {
    pub action: MouseActionKind,
    pub x: i32,
    pub y: i32,
    #[serde(default)]
    pub to_x: Option<i32>,
    #[serde(default)]
    pub to_y: Option<i32>,
    #[serde(default)]
    pub scroll_delta: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MouseExecutionResult {
    pub summary: String,
    pub screen_x: i32,
    pub screen_y: i32,
    pub end_screen_x: i32,
    pub end_screen_y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyboardActionKind {
    TypeText,
    KeyPress,
    Hotkey,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyboardActionParams {
    pub action: KeyboardActionKind,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub keys: Option<Vec<String>>,
}

/// Computes Euclidean distance between two screen points.
pub fn cursor_distance(a: (i32, i32), b: (i32, i32)) -> f64 {
    let dx = (a.0 - b.0) as f64;
    let dy = (a.1 - b.1) as f64;
    (dx * dx + dy * dy).sqrt()
}

/// Reads the live OS cursor position (fast native path on Windows, `enigo::Mouse::location` elsewhere).
pub fn get_cursor_position() -> Option<(i32, i32)> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

        let mut pt = POINT::default();
        unsafe {
            if GetCursorPos(&mut pt).is_ok() {
                return Some((pt.x, pt.y));
            }
        }
    }

    Enigo::new(&Settings::default())
        .ok()
        .and_then(|e| e.location().ok())
}

/// Checks if the user physically grabbed and moved the mouse further than `threshold_px` away from
/// PeekChan's last expected target position.
pub fn detect_mouse_grab(expected: (i32, i32), threshold_px: f64) -> Option<((i32, i32), f64)> {
    let actual = get_cursor_position()?;
    let dist = cursor_distance(expected, actual);
    if dist > threshold_px {
        Some((actual, dist))
    } else {
        None
    }
}

/// Executes a mouse action mapped cleanly through `transform` from screenshot coordinates into
/// OS screen coordinates.
pub fn execute_mouse_action(
    params: &MouseActionParams,
    transform: &CoordinateTransform,
) -> Result<MouseExecutionResult, String> {
    let (sx, sy) = transform.screenshot_to_screen(params.x, params.y);
    let mut enigo = Enigo::new(&Settings::default()).map_err(|e| {
        #[cfg(target_os = "macos")]
        {
            format!(
                "Mouse control permission denied ({}). Grant Accessibility in System Settings -> Privacy & Security -> Accessibility.",
                e
            )
        }
        #[cfg(target_os = "linux")]
        {
            format!(
                "Failed to initialize mouse input driver ({}). Wayland sessions may require X11/XWayland or compositor input portal permissions.",
                e
            )
        }
        #[cfg(target_os = "windows")]
        {
            format!("Failed to initialize input driver: {}", e)
        }
    })?;

    enigo
        .move_mouse(sx, sy, Coordinate::Abs)
        .map_err(|e| format!("Failed to move mouse to ({}, {}): {}", sx, sy, e))?;

    let mut end_x = sx;
    let mut end_y = sy;

    let summary = match params.action {
        MouseActionKind::Move => format!("Moved cursor to ({}, {}) [screen ({}, {})]", params.x, params.y, sx, sy),
        MouseActionKind::LeftClick => {
            std::thread::sleep(Duration::from_millis(20));
            enigo
                .button(Button::Left, Direction::Click)
                .map_err(|e| format!("Left click failed: {}", e))?;
            format!("Left-clicked at ({}, {}) [screen ({}, {})]", params.x, params.y, sx, sy)
        }
        MouseActionKind::RightClick => {
            std::thread::sleep(Duration::from_millis(20));
            enigo
                .button(Button::Right, Direction::Click)
                .map_err(|e| format!("Right click failed: {}", e))?;
            format!("Right-clicked at ({}, {}) [screen ({}, {})]", params.x, params.y, sx, sy)
        }
        MouseActionKind::DoubleClick => {
            std::thread::sleep(Duration::from_millis(20));
            enigo
                .button(Button::Left, Direction::Click)
                .map_err(|e| format!("Double-click (1st) failed: {}", e))?;
            std::thread::sleep(Duration::from_millis(45));
            enigo
                .button(Button::Left, Direction::Click)
                .map_err(|e| format!("Double-click (2nd) failed: {}", e))?;
            format!("Double-clicked at ({}, {}) [screen ({}, {})]", params.x, params.y, sx, sy)
        }
        MouseActionKind::Drag => {
            let (tx_img, ty_img) = match (params.to_x, params.to_y) {
                (Some(tx), Some(ty)) => (tx, ty),
                _ => {
                    return Err("Drag action requires both 'to_x' and 'to_y' coordinates".to_string())
                }
            };
            let (tx, ty) = transform.screenshot_to_screen(tx_img, ty_img);
            std::thread::sleep(Duration::from_millis(25));
            enigo
                .button(Button::Left, Direction::Press)
                .map_err(|e| format!("Drag mouse press failed: {}", e))?;
            std::thread::sleep(Duration::from_millis(40));
            let move_res = enigo.move_mouse(tx, ty, Coordinate::Abs);
            std::thread::sleep(Duration::from_millis(40));
            let rel_res = enigo.button(Button::Left, Direction::Release);
            move_res.map_err(|e| format!("Drag move failed: {}", e))?;
            rel_res.map_err(|e| format!("Drag release failed: {}", e))?;
            end_x = tx;
            end_y = ty;
            format!(
                "Dragged from ({}, {}) to ({}, {}) [screen ({}, {}) -> ({}, {})]",
                params.x, params.y, tx_img, ty_img, sx, sy, tx, ty
            )
        }
        MouseActionKind::Scroll => {
            let delta = params.scroll_delta.unwrap_or(-3).clamp(-40, 40);
            std::thread::sleep(Duration::from_millis(15));
            enigo
                .scroll(delta, Axis::Vertical)
                .map_err(|e| format!("Scroll failed: {}", e))?;
            format!(
                "Scrolled {} clicks at ({}, {}) [screen ({}, {})]",
                delta, params.x, params.y, sx, sy
            )
        }
    };

    Ok(MouseExecutionResult {
        summary,
        screen_x: sx,
        screen_y: sy,
        end_screen_x: end_x,
        end_screen_y: end_y,
    })
}

/// Parses a human-friendly key name (e.g. `"ctrl"`, `"enter"`, `"a"`, `"f5"`, `"cmd"`) into an `enigo::Key`.
pub fn parse_enigo_key(raw: &str) -> Result<Key, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Empty key name".to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    let key = match lower.as_str() {
        "ctrl" | "control" | "lctrl" | "rctrl" => Key::Control,
        "shift" | "lshift" | "rshift" => Key::Shift,
        "alt" | "option" | "lalt" | "ralt" => Key::Alt,
        "cmd" | "command" | "meta" | "super" | "win" | "windows" => Key::Meta,
        "enter" | "return" => Key::Return,
        "tab" => Key::Tab,
        "space" | "spacebar" | " " => Key::Space,
        "esc" | "escape" => Key::Escape,
        "backspace" | "bksp" => Key::Backspace,
        "del" | "delete" => Key::Delete,
        #[cfg(any(target_os = "windows", all(unix, not(target_os = "macos"))))]
        "ins" | "insert" => Key::Insert,
        #[cfg(target_os = "macos")]
        "ins" | "insert" => Key::Help,
        "up" | "arrowup" | "uparrow" => Key::UpArrow,
        "down" | "arrowdown" | "downarrow" => Key::DownArrow,
        "left" | "arrowleft" | "leftarrow" => Key::LeftArrow,
        "right" | "arrowright" | "rightarrow" => Key::RightArrow,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" | "pgup" => Key::PageUp,
        "pagedown" | "pgdn" => Key::PageDown,
        "capslock" => Key::CapsLock,
        "volumeup" => Key::VolumeUp,
        "volumedown" => Key::VolumeDown,
        "volumemute" => Key::VolumeMute,
        "f1" => Key::F1,
        "f2" => Key::F2,
        "f3" => Key::F3,
        "f4" => Key::F4,
        "f5" => Key::F5,
        "f6" => Key::F6,
        "f7" => Key::F7,
        "f8" => Key::F8,
        "f9" => Key::F9,
        "f10" => Key::F10,
        "f11" => Key::F11,
        "f12" => Key::F12,
        _ => {
            let mut chars = trimmed.chars();
            match (chars.next(), chars.next()) {
                (Some(ch), None) => Key::Unicode(ch.to_ascii_lowercase()),
                _ => return Err(format!("Unsupported key name: '{}'", raw)),
            }
        }
    };
    Ok(key)
}

/// Executes typing, single key presses, or key chords via `enigo`.
pub fn execute_keyboard_action(params: &KeyboardActionParams) -> Result<String, String> {
    let mut enigo = Enigo::new(&Settings::default()).map_err(|e| {
        #[cfg(target_os = "macos")]
        {
            format!(
                "Keyboard control permission denied ({}). Grant Accessibility in System Settings -> Privacy & Security -> Accessibility.",
                e
            )
        }
        #[cfg(target_os = "linux")]
        {
            format!(
                "Failed to initialize keyboard driver ({}). Wayland sessions may require X11/XWayland or compositor input portal permissions.",
                e
            )
        }
        #[cfg(target_os = "windows")]
        {
            format!("Failed to initialize keyboard driver: {}", e)
        }
    })?;

    match params.action {
        KeyboardActionKind::TypeText => {
            let text = params
                .text
                .as_deref()
                .ok_or_else(|| "type_text requires a 'text' argument".to_string())?;
            if text.is_empty() {
                return Ok("Typed empty text (no-op)".to_string());
            }
            enigo
                .text(text)
                .map_err(|e| format!("Failed to type text: {}", e))?;
            let preview = if text.chars().count() > 48 {
                format!("{}...", text.chars().take(48).collect::<String>())
            } else {
                text.to_string()
            };
            Ok(format!("Typed {} chars: \"{}\"", text.chars().count(), preview))
        }
        KeyboardActionKind::KeyPress => {
            let keys = params.keys.as_deref().unwrap_or(&[]);
            let key_names: Vec<String> = if !keys.is_empty() {
                keys.to_vec()
            } else if let Some(ref single) = params.text {
                vec![single.clone()]
            } else {
                return Err("key_press requires 'keys' (e.g. [\"enter\"])".to_string());
            };

            for name in &key_names {
                let parsed = parse_enigo_key(name)?;
                enigo
                    .key(parsed, Direction::Click)
                    .map_err(|e| format!("Failed to press key '{}': {}", name, e))?;
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(format!("Pressed key(s): {}", key_names.join(", ")))
        }
        KeyboardActionKind::Hotkey => {
            let keys = params
                .keys
                .as_deref()
                .filter(|k| !k.is_empty())
                .ok_or_else(|| "hotkey requires a non-empty 'keys' array (e.g. [\"ctrl\", \"c\"])".to_string())?;

            let mut parsed = Vec::with_capacity(keys.len());
            for k in keys {
                parsed.push(parse_enigo_key(k)?);
            }

            let mut pressed = Vec::with_capacity(parsed.len());
            let mut first_err: Option<String> = None;

            for (idx, k) in parsed.iter().enumerate() {
                if let Err(e) = enigo.key(*k, Direction::Press) {
                    first_err = Some(format!("Failed to press '{}' in hotkey: {}", keys[idx], e));
                    break;
                }
                pressed.push(*k);
                std::thread::sleep(Duration::from_millis(12));
            }

            std::thread::sleep(Duration::from_millis(25));

            // Always release pressed keys in reverse order even if an error occurred
            for k in pressed.into_iter().rev() {
                let _ = enigo.key(k, Direction::Release);
                std::thread::sleep(Duration::from_millis(10));
            }

            if let Some(err) = first_err {
                return Err(err);
            }

            Ok(format!("Triggered hotkey: {}", keys.join("+")))
        }
    }
}

/// Best-effort release of all common modifier keys and mouse buttons on Emergency Kill-Switch.
pub fn release_all_modifiers() {
    if let Ok(mut enigo) = Enigo::new(&Settings::default()) {
        for key in [Key::Control, Key::Shift, Key::Alt, Key::Meta] {
            let _ = enigo.key(key, Direction::Release);
        }
        let _ = enigo.button(Button::Left, Direction::Release);
        let _ = enigo.button(Button::Right, Direction::Release);
    }
}

pub fn clipboard_read_text() -> Result<String, String> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|e| format!("Clipboard unavailable: {}", e))?;
    let text = clipboard
        .get_text()
        .map_err(|e| format!("Failed to read clipboard text: {}", e))?;
    if text.chars().count() > 4000 {
        let truncated: String = text.chars().take(4000).collect();
        Ok(format!("{}\n...[truncated]", truncated))
    } else {
        Ok(text)
    }
}

pub fn clipboard_write_text(text: &str) -> Result<String, String> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|e| format!("Clipboard unavailable: {}", e))?;
    clipboard
        .set_text(text.to_string())
        .map_err(|e| format!("Failed to write clipboard: {}", e))?;
    Ok(format!("Wrote {} characters to clipboard", text.chars().count()))
}

/// Classification of a validated `open_app_or_url` target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValidatedOpenTarget<'a> {
    /// An allowlisted web or email URL (`http://`, `https://`, or `mailto:`).
    Url(&'a str),
    /// A local application name or file path that passed shell/script/UNC/ADS safety checks.
    LocalPath(&'a str),
}

/// Shell interpreters, script engines, and administrative LOLBins that must never be launched
/// through `open_app_or_url` (shell execution belongs strictly to `run_shell_command`).
const BLOCKED_OPEN_EXECUTABLES: &[&str] = &[
    "cmd",
    "command",
    "powershell",
    "pwsh",
    "wscript",
    "cscript",
    "mshta",
    "rundll32",
    "regsvr32",
    "msiexec",
    "certutil",
    "bitsadmin",
    "conhost",
    "wt",
    "wsl",
    "bash",
    "sh",
    "zsh",
    "fish",
    "csh",
    "tcsh",
    "ksh",
    "dash",
    "osascript",
    "terminal",
    "iterm",
    "iterm2",
    "regedit",
    "reg",
    "schtasks",
    "sc",
    "wmic",
    "forfiles",
    "pcalua",
];

/// Script, shortcut, installer, and executable-handler extensions blocked in `open_app_or_url`.
const BLOCKED_OPEN_EXTENSIONS: &[&str] = &[
    "bat",
    "cmd",
    "ps1",
    "psm1",
    "psd1",
    "ps1xml",
    "pssc",
    "vbs",
    "vbe",
    "vb",
    "vba",
    "js",
    "jse",
    "wsf",
    "wsh",
    "hta",
    "lnk",
    "url",
    "pif",
    "scr",
    "com",
    "msi",
    "msp",
    "mst",
    "cpl",
    "inf",
    "reg",
    "msc",
    "jar",
    "jnlp",
    "sh",
    "bash",
    "zsh",
    "csh",
    "ksh",
    "command",
    "tool",
    "workflow",
    "scpt",
    "applescript",
    "py",
    "pyw",
    "rb",
    "pl",
    "php",
    "scf",
    "desktop",
    "application",
    "appref-ms",
    "settingcontent-ms",
    "diagcab",
    "dll",
    "ocx",
    "sys",
];

fn is_windows_drive_prefix(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
}

fn is_rfc3986_scheme(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

fn check_local_segment(segment: &str) -> Result<(), String> {
    // Windows ShellExecuteW strips trailing dots and spaces when resolving filenames/extensions.
    let cleaned = segment
        .trim_end_matches(|c: char| c == '.' || c.is_whitespace())
        .to_ascii_lowercase();
    if cleaned.is_empty() {
        return Ok(());
    }

    let stem = cleaned
        .strip_suffix(".exe")
        .or_else(|| cleaned.strip_suffix(".com"))
        .or_else(|| cleaned.strip_suffix(".app"))
        .unwrap_or(&cleaned);

    if BLOCKED_OPEN_EXECUTABLES.contains(&cleaned.as_str())
        || BLOCKED_OPEN_EXECUTABLES.contains(&stem)
    {
        return Err(format!(
            "Blocked shell or system interpreter '{}' in open_app_or_url (use run_shell_command when enabled).",
            segment
        ));
    }

    if let Some((_, ext)) = cleaned.rsplit_once('.') {
        if BLOCKED_OPEN_EXTENSIONS.contains(&ext) {
            return Err(format!(
                "Blocked script or executable handler extension '.{}' in open_app_or_url.",
                ext
            ));
        }
    }

    Ok(())
}

/// Validates and classifies a target for `open_app_or_url`.
///
/// Enforces:
/// - Only `http://`, `https://`, and `mailto:` URI schemes are permitted (case-insensitive).
/// - UNC/network/device paths (`\\...`, `//...`), control characters, NTFS Alternate Data Streams,
///   shell/script interpreters, and dangerous script/shortcut/installer extensions are rejected.
pub fn validate_open_target(target: &str) -> Result<ValidatedOpenTarget<'_>, String> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Err("Target URL or application cannot be empty".to_string());
    }

    if trimmed.chars().any(|c| c.is_control()) {
        return Err("Target contains disallowed control characters.".to_string());
    }

    if trimmed.starts_with("\\\\") || trimmed.starts_with("//") {
        return Err(
            "Blocked network/UNC or device path in open_app_or_url.".to_string(),
        );
    }

    let has_drive_prefix = is_windows_drive_prefix(trimmed);

    // Check URI scheme before any path separator when this is not a Windows drive path (`C:\...`).
    if !has_drive_prefix {
        let first_sep = trimmed.find(['/', '\\']);
        if let Some(colon_idx) = trimmed.find(':') {
            if first_sep.map_or(true, |sep| colon_idx < sep) {
                let before = &trimmed[..colon_idx];
                let after = &trimmed[colon_idx + 1..];
                if is_rfc3986_scheme(before) {
                    let scheme = before.to_ascii_lowercase();
                    if scheme == "http" || scheme == "https" {
                        if !after.starts_with("//") {
                            return Err(format!(
                                "Malformed {} URL in open_app_or_url (expected '{}://host').",
                                scheme, scheme
                            ));
                        }
                        if trimmed.chars().any(char::is_whitespace) {
                            return Err(
                                "URL in open_app_or_url cannot contain whitespace.".to_string()
                            );
                        }
                        let rest = &after[2..];
                        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
                        let host_part = authority.rsplit('@').next().unwrap_or("");
                        if host_part.is_empty() {
                            return Err("URL in open_app_or_url must include a host.".to_string());
                        }
                        return Ok(ValidatedOpenTarget::Url(trimmed));
                    } else if scheme == "mailto" {
                        if after.is_empty() || trimmed.chars().any(char::is_whitespace) {
                            return Err(
                                "Malformed mailto: URL in open_app_or_url.".to_string()
                            );
                        }
                        return Ok(ValidatedOpenTarget::Url(trimmed));
                    } else {
                        return Err(format!(
                            "Blocked disallowed URI scheme '{}:' in open_app_or_url (only http://, https://, and mailto: are permitted).",
                            scheme
                        ));
                    }
                } else {
                    return Err(
                        "Blocked target with invalid colon/scheme syntax in open_app_or_url."
                            .to_string(),
                    );
                }
            }
        }
    }

    // For local targets, reject any colon outside index 1 of a valid `X:\` / `X:/` drive prefix
    // (blocks Windows NTFS Alternate Data Streams like `file.txt:evil.exe` and drive-relative `C:cmd`).
    let rest_after_drive = if has_drive_prefix { &trimmed[2..] } else { trimmed };
    if rest_after_drive.contains(':') {
        return Err(
            "Blocked target containing an unexpected ':' (disallowed stream or scheme syntax)."
                .to_string(),
        );
    }

    if trimmed.contains('"') || trimmed.contains('`') {
        return Err("Blocked quoted or backtick-escaped target in open_app_or_url.".to_string());
    }

    // Inspect the full path basename as well as the first whitespace-delimited token's basename
    // (blocks both `C:\Windows\System32\powershell.exe` and `powershell -Command ...`).
    if let Some(last_seg) = trimmed.rsplit(['/', '\\']).next() {
        check_local_segment(last_seg)?;
    }
    if let Some(first_tok) = trimmed.split_whitespace().next() {
        if let Some(tok_seg) = first_tok.rsplit(['/', '\\']).next() {
            check_local_segment(tok_seg)?;
        }
    }

    Ok(ValidatedOpenTarget::LocalPath(trimmed))
}

/// Safely opens a URL or launches an application via `tauri-plugin-opener`.
pub fn open_app_or_url_safe(app: &tauri::AppHandle, target: &str) -> Result<String, String> {
    use tauri_plugin_opener::OpenerExt;

    match validate_open_target(target)? {
        ValidatedOpenTarget::Url(url) => {
            app.opener()
                .open_url(url, None::<&str>)
                .map_err(|e| format!("Failed to open URL '{}': {}", url, e))?;
            Ok(format!("Opened URL: {}", url))
        }
        ValidatedOpenTarget::LocalPath(path) => {
            app.opener()
                .open_path(path, None::<&str>)
                .map_err(|e| format!("Failed to launch '{}': {}", path, e))?;
            Ok(format!("Opened application/path: {}", path))
        }
    }
}

/// Executes a shell command with cancellation + timeout + output truncation.
/// Callers MUST enforce `allow_shell_command`, `blocked_shell_patterns`, and user confirmation first.
pub async fn run_shell_command_checked(
    command: &str,
    cancel: &CancellationToken,
) -> Result<String, String> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return Err("Shell command cannot be empty".to_string());
    }

    let mut cmd = if cfg!(target_os = "windows") {
        let mut c = Command::new("cmd");
        c.args(["/C", trimmed]);
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", trimmed]);
        c
    };
    cmd.kill_on_drop(true);

    let output = tokio::select! {
        _ = cancel.cancelled() => return Err("Shell command cancelled by user".to_string()),
        res = tokio::time::timeout(Duration::from_secs(SHELL_TIMEOUT_SECS), cmd.output()) => {
            match res {
                Ok(Ok(out)) => out,
                Ok(Err(e)) => return Err(format!("Failed to execute shell command: {}", e)),
                Err(_) => return Err(format!("Shell command timed out after {}s", SHELL_TIMEOUT_SECS)),
            }
        }
    };

    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    let mut combined = format!("Exit code: {}\n", code);
    if !stdout.trim().is_empty() {
        combined.push_str("STDOUT:\n");
        combined.push_str(stdout.trim());
        combined.push('\n');
    }
    if !stderr.trim().is_empty() {
        combined.push_str("STDERR:\n");
        combined.push_str(stderr.trim());
        combined.push('\n');
    }
    if combined.chars().count() > MAX_SHELL_OUTPUT_CHARS {
        let cut: String = combined.chars().take(MAX_SHELL_OUTPUT_CHARS).collect();
        combined = format!("{}\n...[output truncated]", cut);
    }
    Ok(combined.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_keys_and_rejects_unknown_multi_char_tokens() {
        assert_eq!(parse_enigo_key("ctrl").unwrap(), Key::Control);
        assert_eq!(parse_enigo_key("Cmd").unwrap(), Key::Meta);
        assert_eq!(parse_enigo_key("ENTER").unwrap(), Key::Return);
        assert_eq!(parse_enigo_key("Space").unwrap(), Key::Space);
        assert_eq!(parse_enigo_key("F12").unwrap(), Key::F12);
        assert_eq!(parse_enigo_key("C").unwrap(), Key::Unicode('c'));
        assert!(parse_enigo_key("not_a_real_key").is_err());
        assert!(parse_enigo_key("   ").is_err());
    }

    #[test]
    fn mouse_grab_distance_threshold_works() {
        assert!((cursor_distance((100, 100), (100, 100))).abs() < 1e-6);
        assert!((cursor_distance((0, 0), (30, 40)) - 50.0).abs() < 1e-6);
        assert!(cursor_distance((500, 500), (660, 500)) > MOUSE_GRAB_THRESHOLD_PX);
        assert!(cursor_distance((500, 500), (580, 580)) < MOUSE_GRAB_THRESHOLD_PX);
    }
}
