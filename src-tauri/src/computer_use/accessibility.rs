use serde::{Deserialize, Serialize};

use crate::computer_use::screen::CoordinateTransform;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiElementNode {
    pub ref_id: usize,
    pub role: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Bounding center in OS screen coordinates.
    pub screen_x: i32,
    pub screen_y: i32,
    pub width: i32,
    pub height: i32,
    pub enabled: bool,
    pub focused: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessibilitySnapshot {
    pub available: bool,
    pub platform: String,
    pub window_title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_name: Option<String>,
    pub elements: Vec<UiElementNode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OsPermissionStatus {
    pub platform: String,
    pub screen_capture_ok: bool,
    pub screen_capture_note: String,
    pub accessibility_ok: bool,
    pub accessibility_note: String,
    pub input_control_ok: bool,
    pub input_control_note: String,
    pub self_exclusion_mode: String,
    pub is_wayland: bool,
    pub needs_user_action: bool,
}

pub trait OsAccessibility: Send + Sync {
    fn capture_foreground_tree(&self, max_elements: usize) -> AccessibilitySnapshot;
}

pub fn default_os_accessibility() -> Box<dyn OsAccessibility> {
    #[cfg(target_os = "windows")]
    {
        Box::new(WindowsUiaAccessibility)
    }
    #[cfg(target_os = "macos")]
    {
        Box::new(MacOsAccessibility)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        Box::new(LinuxAccessibility)
    }
}

/// Formats an [`AccessibilitySnapshot`] into a compact, token-efficient element list for the LLM.
/// When `transform` is provided, every element center is mapped into the same downscaled screenshot
/// coordinate space so vision and UI tree coordinates are 100% consistent.
pub fn format_accessibility_for_llm(
    snapshot: &AccessibilitySnapshot,
    transform: Option<&CoordinateTransform>,
) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "Active Window: \"{}\"",
        if snapshot.window_title.is_empty() {
            "(untitled)"
        } else {
            &snapshot.window_title
        }
    ));
    if let Some(ref proc_name) = snapshot.process_name {
        out.push_str(&format!(" ({})", proc_name));
    }
    out.push('\n');

    if !snapshot.available {
        if let Some(ref note) = snapshot.note {
            out.push_str(&format!("UI Tree Note: {}\n", note));
        }
        return out;
    }

    if snapshot.elements.is_empty() {
        out.push_str("Interactive UI elements: (none exposed by active window)\n");
        if let Some(ref note) = snapshot.note {
            out.push_str(&format!("Note: {}\n", note));
        }
        return out;
    }

    out.push_str(&format!(
        "Interactive UI elements ({}):\n",
        snapshot.elements.len()
    ));
    for el in &snapshot.elements {
        let (cx, cy) = match transform {
            Some(tf) => tf.screen_to_screenshot(el.screen_x, el.screen_y),
            None => (el.screen_x, el.screen_y),
        };
        let label = el.name.replace('\n', " ").trim().to_string();
        let short_label = if label.chars().count() > 64 {
            format!("{}...", label.chars().take(64).collect::<String>())
        } else {
            label
        };
        let focused_tag = if el.focused { " [focused]" } else { "" };
        let disabled_tag = if !el.enabled { " [disabled]" } else { "" };
        out.push_str(&format!(
            "  [{}] {} \"{}\" @({}, {}){}{}\n",
            el.ref_id, el.role, short_label, cx, cy, focused_tag, disabled_tag
        ));
    }
    out
}

/// Inspects platform permissions for Screen Capture, Accessibility Tree, and Input Control.
pub fn check_os_permissions() -> OsPermissionStatus {
    #[cfg(target_os = "windows")]
    {
        let screen_ok = xcap::Monitor::all().map(|m| !m.is_empty()).unwrap_or(false);
        OsPermissionStatus {
            platform: "windows".to_string(),
            screen_capture_ok: screen_ok,
            screen_capture_note: if screen_ok {
                "Windows Desktop Duplication / GDI capture ready".to_string()
            } else {
                "No monitors detected for capture".to_string()
            },
            accessibility_ok: true,
            accessibility_note: "Windows UI Automation (UIA) ready".to_string(),
            input_control_ok: true,
            input_control_note: "Native SendInput mouse & keyboard ready (elevated/admin windows require PeekChan to match elevation)".to_string(),
            self_exclusion_mode: "WDA_EXCLUDEFROMCAPTURE (zero-flicker)".to_string(),
            is_wayland: false,
            needs_user_action: !screen_ok,
        }
    }

    #[cfg(target_os = "macos")]
    {
        let screen_ok = macos_screen_capture_granted();
        let ax_ok = macos_accessibility_granted();
        OsPermissionStatus {
            platform: "macos".to_string(),
            screen_capture_ok: screen_ok,
            screen_capture_note: if screen_ok {
                "Screen Recording permission granted".to_string()
            } else {
                "Grant Screen Recording permission in System Settings -> Privacy & Security".to_string()
            },
            accessibility_ok: ax_ok,
            accessibility_note: if ax_ok {
                "Accessibility permission granted (AXUIElement + input ready)".to_string()
            } else {
                "Grant Accessibility permission in System Settings -> Privacy & Security".to_string()
            },
            input_control_ok: ax_ok,
            input_control_note: if ax_ok {
                "CGEvent mouse & keyboard control permitted".to_string()
            } else {
                "Requires macOS Accessibility permission".to_string()
            },
            self_exclusion_mode: "NSWindowSharingNone (zero-flicker)".to_string(),
            is_wayland: false,
            needs_user_action: !screen_ok || !ax_ok,
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let is_wayland = std::env::var("WAYLAND_DISPLAY").is_ok()
            || std::env::var("XDG_SESSION_TYPE")
                .map(|v| v.eq_ignore_ascii_case("wayland"))
                .unwrap_or(false);
        let screen_ok = xcap::Monitor::all().map(|m| !m.is_empty()).unwrap_or(false);
        OsPermissionStatus {
            platform: "linux".to_string(),
            screen_capture_ok: screen_ok,
            screen_capture_note: if is_wayland {
                "Wayland session detected (PipeWire/xdg-desktop-portal capture)".to_string()
            } else if screen_ok {
                "X11 screen capture ready".to_string()
            } else {
                "Screen capture unavailable; verify DISPLAY / PipeWire portal".to_string()
            },
            accessibility_ok: false,
            accessibility_note: "AT-SPI fallback active (vision screenshots recommended on Linux)".to_string(),
            input_control_ok: !is_wayland,
            input_control_note: if is_wayland {
                "Wayland restricts synthetic input; XWayland/X11 or compositor portal permissions may be required".to_string()
            } else {
                "X11 synthetic input ready".to_string()
            },
            self_exclusion_mode: "Temporary overlay hide (~35ms) during capture".to_string(),
            is_wayland,
            needs_user_action: is_wayland || !screen_ok,
        }
    }
}

/// Opens the relevant OS permission settings pane (macOS Privacy & Security panes).
pub fn open_os_permission_settings(app: &tauri::AppHandle, kind: &str) -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        use tauri_plugin_opener::OpenerExt;
        let url = match kind {
            "screen" | "screen_recording" => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
            }
            "accessibility" | "input" => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
            }
            _ => "x-apple.systempreferences:com.apple.preference.security",
        };
        app.opener()
            .open_url(url, None::<&str>)
            .map_err(|e| format!("Failed to open macOS System Settings: {}", e))?;
        Ok("Opened macOS Privacy & Security settings".to_string())
    }

    #[cfg(target_os = "windows")]
    {
        use tauri_plugin_opener::OpenerExt;
        let url = match kind {
            "accessibility" => "ms-settings:easeofaccess",
            _ => "ms-settings:privacy",
        };
        app.opener()
            .open_url(url, None::<&str>)
            .map_err(|e| format!("Failed to open Windows Settings: {}", e))?;
        Ok("Opened Windows Settings".to_string())
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (app, kind);
        Ok("On Linux, configure PipeWire / xdg-desktop-portal permissions via your desktop environment settings.".to_string())
    }
}

// ── Windows UI Automation Implementation ─────────────────────────────────────

#[cfg(target_os = "windows")]
struct WindowsUiaAccessibility;

#[cfg(target_os = "windows")]
impl OsAccessibility for WindowsUiaAccessibility {
    fn capture_foreground_tree(&self, max_elements: usize) -> AccessibilitySnapshot {
        match capture_windows_uia(max_elements.clamp(10, 120)) {
            Ok(snap) => snap,
            Err(err) => AccessibilitySnapshot {
                available: false,
                platform: "windows".to_string(),
                window_title: String::new(),
                process_name: None,
                elements: Vec::new(),
                note: Some(err),
            },
        }
    }
}

#[cfg(target_os = "windows")]
fn capture_windows_uia(max_elements: usize) -> Result<AccessibilitySnapshot, String> {
    use std::collections::VecDeque;
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, UIA_ButtonControlTypeId,
        UIA_CheckBoxControlTypeId, UIA_ComboBoxControlTypeId, UIA_DocumentControlTypeId,
        UIA_EditControlTypeId, UIA_HyperlinkControlTypeId, UIA_ListItemControlTypeId,
        UIA_MenuItemControlTypeId, UIA_RadioButtonControlTypeId, UIA_SliderControlTypeId,
        UIA_TabItemControlTypeId, UIA_TextControlTypeId, UIA_TreeItemControlTypeId,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    };

    unsafe {
        let com_hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let should_uninit = com_hr.is_ok();

        struct ComGuard(bool);
        impl Drop for ComGuard {
            fn drop(&mut self) {
                if self.0 {
                    unsafe {
                        CoUninitialize();
                    }
                }
            }
        }
        let _guard = ComGuard(should_uninit);

        let hwnd: HWND = GetForegroundWindow();
        if hwnd.0.is_null() {
            return Err("No active foreground window".to_string());
        }

        let title_len = GetWindowTextLengthW(hwnd);
        let window_title = if title_len > 0 {
            let mut buf = vec![0u16; (title_len + 1) as usize];
            let copied = GetWindowTextW(hwnd, &mut buf);
            String::from_utf16_lossy(&buf[..copied as usize])
        } else {
            String::new()
        };

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let process_name = if pid != 0 {
            Some(format!("PID {}", pid))
        } else {
            None
        };

        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("Failed to initialize UI Automation: {}", e))?;

        let root: IUIAutomationElement = uia
            .ElementFromHandle(hwnd)
            .map_err(|e| format!("Failed to inspect foreground window: {}", e))?;

        let walker = uia
            .ControlViewWalker()
            .map_err(|e| format!("Failed to obtain UIA ControlViewWalker: {}", e))?;

        let mut elements: Vec<UiElementNode> = Vec::with_capacity(max_elements);
        let mut queue: VecDeque<(IUIAutomationElement, usize)> = VecDeque::new();
        queue.push_back((root, 0));

        const MAX_DEPTH: usize = 8;
        const MAX_VISITED: usize = 600;
        let mut visited = 0usize;

        while let Some((el, depth)) = queue.pop_front() {
            if elements.len() >= max_elements || visited >= MAX_VISITED {
                break;
            }
            visited += 1;

            if depth > 0 {
                let ctrl_type = el.CurrentControlType().unwrap_or_default();
                #[allow(non_upper_case_globals)]
                let role_opt = match ctrl_type {
                    UIA_ButtonControlTypeId => Some("Button"),
                    UIA_EditControlTypeId => Some("Edit"),
                    UIA_HyperlinkControlTypeId => Some("Link"),
                    UIA_MenuItemControlTypeId => Some("MenuItem"),
                    UIA_TabItemControlTypeId => Some("Tab"),
                    UIA_CheckBoxControlTypeId => Some("CheckBox"),
                    UIA_RadioButtonControlTypeId => Some("RadioButton"),
                    UIA_ComboBoxControlTypeId => Some("ComboBox"),
                    UIA_ListItemControlTypeId => Some("ListItem"),
                    UIA_TreeItemControlTypeId => Some("TreeItem"),
                    UIA_SliderControlTypeId => Some("Slider"),
                    UIA_DocumentControlTypeId => Some("Document"),
                    UIA_TextControlTypeId => Some("Text"),
                    _ => None,
                };

                if let Some(role) = role_opt {
                    let is_offscreen = el
                        .CurrentIsOffscreen()
                        .map(|b| b.as_bool())
                        .unwrap_or(false);
                    if !is_offscreen {
                        let rect: RECT = el.CurrentBoundingRectangle().unwrap_or_default();
                        let width = rect.right - rect.left;
                        let height = rect.bottom - rect.top;
                        if width > 2 && height > 2 {
                            let name = el
                                .CurrentName()
                                .map(|b| b.to_string())
                                .unwrap_or_default()
                                .trim()
                                .to_string();

                            // Skip unlabeled static text nodes to keep UI tree dense & useful
                            if (role != "Text" || (!name.is_empty() && name.len() <= 80))
                                && (!name.is_empty() || role == "Edit" || role == "Document")
                            {
                                let enabled = el
                                    .CurrentIsEnabled()
                                    .map(|b| b.as_bool())
                                    .unwrap_or(true);
                                let focused = el
                                    .CurrentHasKeyboardFocus()
                                    .map(|b| b.as_bool())
                                    .unwrap_or(false);
                                elements.push(UiElementNode {
                                    ref_id: elements.len() + 1,
                                    role: role.to_string(),
                                    name: if name.is_empty() {
                                        format!("({})", role)
                                    } else {
                                        name
                                    },
                                    value: None,
                                    screen_x: rect.left + width / 2,
                                    screen_y: rect.top + height / 2,
                                    width,
                                    height,
                                    enabled,
                                    focused,
                                });
                            }
                        }
                    }
                }
            }

            if depth < MAX_DEPTH {
                if let Ok(mut child) = walker.GetFirstChildElement(&el) {
                    let mut siblings = 0usize;
                    loop {
                        queue.push_back((child.clone(), depth + 1));
                        siblings += 1;
                        if siblings >= 48 || visited + queue.len() >= MAX_VISITED {
                            break;
                        }
                        match walker.GetNextSiblingElement(&child) {
                            Ok(next) => child = next,
                            Err(_) => break,
                        }
                    }
                }
            }
        }

        Ok(AccessibilitySnapshot {
            available: true,
            platform: "windows".to_string(),
            window_title,
            process_name,
            elements,
            note: None,
        })
    }
}

// ── macOS Accessibility Implementation ───────────────────────────────────────

#[cfg(target_os = "macos")]
fn macos_accessibility_granted() -> bool {
    extern "C" {
        fn AXIsProcessTrusted() -> bool;
    }
    unsafe { AXIsProcessTrusted() }
}

#[cfg(target_os = "macos")]
fn macos_screen_capture_granted() -> bool {
    extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
    }
    unsafe { CGPreflightScreenCaptureAccess() }
}

#[cfg(target_os = "macos")]
struct MacOsAccessibility;

#[cfg(target_os = "macos")]
impl OsAccessibility for MacOsAccessibility {
    fn capture_foreground_tree(&self, _max_elements: usize) -> AccessibilitySnapshot {
        if !macos_accessibility_granted() {
            return AccessibilitySnapshot {
                available: false,
                platform: "macos".to_string(),
                window_title: String::new(),
                process_name: None,
                elements: Vec::new(),
                note: Some(
                    "macOS Accessibility permission is required to read UI trees. Enable PeekChan in System Settings -> Privacy & Security -> Accessibility."
                        .to_string(),
                ),
            };
        }

        // Best-effort lightweight active window title check via AppleScript/AX fallback
        let title = std::process::Command::new("osascript")
            .args([
                "-e",
                "tell application \"System Events\" to get name of first application process whose frontmost is true",
            ])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();

        AccessibilitySnapshot {
            available: true,
            platform: "macos".to_string(),
            window_title: title,
            process_name: None,
            elements: Vec::new(),
            note: Some("Accessibility trusted; pair with vision screenshot for full element targeting.".to_string()),
        }
    }
}

// ── Linux Accessibility Implementation ───────────────────────────────────────

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
struct LinuxAccessibility;

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
impl OsAccessibility for LinuxAccessibility {
    fn capture_foreground_tree(&self, _max_elements: usize) -> AccessibilitySnapshot {
        let is_wayland = std::env::var("WAYLAND_DISPLAY").is_ok();
        AccessibilitySnapshot {
            available: false,
            platform: "linux".to_string(),
            window_title: String::new(),
            process_name: None,
            elements: Vec::new(),
            note: Some(if is_wayland {
                "Running on Wayland: AT-SPI tree inspection is limited; using screenshot vision.".to_string()
            } else {
                "AT-SPI UI tree unavailable; using screenshot vision.".to_string()
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_accessibility_tree_in_screenshot_coordinates() {
        let snap = AccessibilitySnapshot {
            available: true,
            platform: "windows".into(),
            window_title: "Notepad".into(),
            process_name: Some("notepad.exe".into()),
            elements: vec![UiElementNode {
                ref_id: 1,
                role: "Button".into(),
                name: "Save".into(),
                value: None,
                screen_x: 1920,
                screen_y: 1080,
                width: 80,
                height: 30,
                enabled: true,
                focused: true,
            }],
            note: None,
        };
        let tf = CoordinateTransform {
            monitor_name: "Primary".into(),
            monitor_x: 0,
            monitor_y: 0,
            screen_width: 3840,
            screen_height: 2160,
            scale_factor: 1.5,
            capture_width: 3840,
            capture_height: 2160,
            image_width: 1280,
            image_height: 720,
        };
        let text = format_accessibility_for_llm(&snap, Some(&tf));
        assert!(text.contains("Active Window: \"Notepad\""));
        assert!(text.contains("[1] Button \"Save\" @(640, 360) [focused]"));
    }
}
