use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, Size, WebviewWindow};

use crate::config::AppConfig;

pub const DASHBOARD_LABEL: &str = "dashboard";
pub const OVERLAY_LABEL: &str = "overlay";

/// Edge-awareness payload emitted to the overlay frontend so SpeechBubble & QuickActionPill
/// automatically flip away from monitor borders and never clip off-screen.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverlayEdgeInfo {
    /// "left" means place bubble/controls to the left of avatar (avatar is on right side of monitor).
    /// "right" means place bubble/controls to the right of avatar (avatar is near left edge).
    pub horizontal_side: String,
    /// "above" means place speech bubble above avatar (avatar is in lower half of monitor).
    /// "below" means place speech bubble below avatar (avatar is near top edge).
    pub vertical_side: String,
    pub window_x: i32,
    pub window_y: i32,
    pub window_width: u32,
    pub window_height: u32,
    pub scale_factor: f64,
}

/// Computes compact bounded logical window dimensions `(width, height)` for the overlay based on
/// `avatar_size` (120..=420). Never creates a fullscreen transparent window.
pub fn overlay_logical_dimensions(avatar_size: u32) -> (f64, f64) {
    let avatar = avatar_size.clamp(120, 420) as f64;
    // Leave generous room for speech bubble / mini chat input / quick action pill without bloating window.
    let width = (avatar + 220.0).clamp(380.0, 620.0);
    let height = (avatar + 300.0).clamp(460.0, 700.0);
    (width, height)
}

/// Applies platform-specific overlay window flags:
/// - Windows: `WS_EX_TOOLWINDOW` (hide from Alt+Tab) and `WDA_EXCLUDEFROMCAPTURE` (self-exclude from screenshots).
/// - macOS: `NSWindowSharingNone` (self-exclude from screenshots) — wired safely when compiled on macOS.
pub fn apply_overlay_platform_flags(window: &WebviewWindow) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowLongPtrW, SetWindowDisplayAffinity, SetWindowLongPtrW, GWL_EXSTYLE,
            WDA_EXCLUDEFROMCAPTURE, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
        };

        if let Ok(hwnd_raw) = window.hwnd() {
            let hwnd = HWND(hwnd_raw.0);
            unsafe {
                let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                let new_style = (ex_style | (WS_EX_TOOLWINDOW.0 as isize))
                    & !(WS_EX_APPWINDOW.0 as isize);
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_style);
                let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        use std::ffi::c_void;

        extern "C" {
            fn sel_registerName(name: *const std::ffi::c_char) -> *mut c_void;
            fn objc_msgSend();
        }

        if let Ok(ns_win) = window.ns_window() {
            if !ns_win.is_null() {
                unsafe {
                    let sel = sel_registerName(b"setSharingType:\0".as_ptr() as *const _);
                    // NSWindowSharingNone = 0 excludes the overlay from macOS screen capture
                    let msg_send: unsafe extern "C" fn(*mut c_void, *mut c_void, usize) =
                        std::mem::transmute(objc_msgSend as *const ());
                    msg_send(ns_win, sel, 0);
                }
            }
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = window;
    }
}

/// Resizes the overlay window cleanly to match `avatar_size` in config.
pub fn sync_overlay_window_size(app: &AppHandle, avatar_size: u32) -> Result<(), String> {
    let Some(overlay) = app.get_webview_window(OVERLAY_LABEL) else {
        return Ok(());
    };
    let (w, h) = overlay_logical_dimensions(avatar_size);
    overlay
        .set_size(Size::Logical(LogicalSize::new(w, h)))
        .map_err(|e| format!("Failed to resize overlay window: {}", e))?;
    apply_overlay_platform_flags(&overlay);
    let edge = compute_overlay_edge_info(&overlay);
    let _ = overlay.emit("peekchan://overlay-edge", &edge);
    Ok(())
}

/// Positions the overlay window at either the user's saved coordinates (clamped onto an active monitor
/// so it's never lost off-screen after unplugging a monitor) or the bottom-right work area.
pub fn position_overlay(overlay: &WebviewWindow, cfg: &AppConfig) -> Result<OverlayEdgeInfo, String> {
    let (lw, lh) = overlay_logical_dimensions(cfg.overlay.avatar_size);
    let _ = overlay.set_size(Size::Logical(LogicalSize::new(lw, lh)));

    let monitor = overlay
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| overlay.primary_monitor().ok().flatten());

    let scale = monitor.as_ref().map(|m| m.scale_factor()).unwrap_or(1.0);
    let phys_w = (lw * scale).round() as i32;
    let phys_h = (lh * scale).round() as i32;

    let (target_x, target_y) = if let (Some(saved_x), Some(saved_y)) =
        (cfg.overlay.position_x, cfg.overlay.position_y)
    {
        // Verify saved position is visible on at least one available monitor; otherwise fall back.
        let monitors = overlay.available_monitors().unwrap_or_default();
        let on_some_monitor = monitors.iter().any(|m| {
            let pos = m.position();
            let size = m.size();
            let mx0 = pos.x - phys_w + 60;
            let my0 = pos.y - 40;
            let mx1 = pos.x + size.width as i32 - 60;
            let my1 = pos.y + size.height as i32 - 60;
            saved_x >= mx0 && saved_x <= mx1 && saved_y >= my0 && saved_y <= my1
        });

        if on_some_monitor || monitors.is_empty() {
            (saved_x, saved_y)
        } else {
            default_bottom_right(monitor.as_ref(), phys_w, phys_h, scale)
        }
    } else {
        default_bottom_right(monitor.as_ref(), phys_w, phys_h, scale)
    };

    overlay
        .set_position(PhysicalPosition::new(target_x, target_y))
        .map_err(|e| format!("Failed to position overlay: {}", e))?;

    apply_overlay_platform_flags(overlay);
    let edge = compute_overlay_edge_info(overlay);
    let _ = overlay.emit("peekchan://overlay-edge", &edge);
    Ok(edge)
}

fn default_bottom_right(
    monitor: Option<&tauri::Monitor>,
    phys_w: i32,
    phys_h: i32,
    scale: f64,
) -> (i32, i32) {
    let margin = (16.0 * scale).round() as i32;
    if let Some(m) = monitor {
        let work = m.work_area();
        let x = work.position.x + work.size.width as i32 - phys_w - margin;
        let y = work.position.y + work.size.height as i32 - phys_h - margin;
        (x.max(work.position.x), y.max(work.position.y))
    } else {
        (800, 300)
    }
}

/// Computes which quadrant of the active monitor the overlay currently occupies,
/// so the speech bubble and controls flip cleanly away from screen edges.
pub fn compute_overlay_edge_info(overlay: &WebviewWindow) -> OverlayEdgeInfo {
    let pos = overlay
        .outer_position()
        .unwrap_or(PhysicalPosition::new(0, 0));
    let size = overlay.outer_size().unwrap_or(tauri::PhysicalSize::new(420, 520));
    let monitor = overlay
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| overlay.primary_monitor().ok().flatten());

    let scale_factor = monitor.as_ref().map(|m| m.scale_factor()).unwrap_or(1.0);

    let (horizontal_side, vertical_side) = if let Some(m) = monitor {
        let work = m.work_area();
        let center_x = pos.x + (size.width as i32) / 2;
        let center_y = pos.y + (size.height as i32) / 2;
        let work_mid_x = work.position.x + (work.size.width as i32) / 2;
        let work_mid_y = work.position.y + (work.size.height as i32) / 2;

        // If avatar window is in left half, put bubble/pill to the right; otherwise to the left.
        let horiz = if center_x < work_mid_x {
            "right".to_string()
        } else {
            "left".to_string()
        };
        // If avatar window is in upper 38% of screen, place bubble below; otherwise above.
        let top_threshold = work.position.y + ((work.size.height as f64) * 0.38) as i32;
        let vert = if center_y < top_threshold && center_y < work_mid_y {
            "below".to_string()
        } else {
            "above".to_string()
        };
        (horiz, vert)
    } else {
        ("left".to_string(), "above".to_string())
    };

    OverlayEdgeInfo {
        horizontal_side,
        vertical_side,
        window_x: pos.x,
        window_y: pos.y,
        window_width: size.width,
        window_height: size.height,
        scale_factor,
    }
}

/// Switches from Configuration Dashboard -> Companion Overlay.
pub fn start_peekchan_overlay(app: &AppHandle, cfg: &AppConfig) -> Result<OverlayEdgeInfo, String> {
    let overlay = app
        .get_webview_window(OVERLAY_LABEL)
        .ok_or_else(|| "Overlay window not found".to_string())?;

    let edge = position_overlay(&overlay, cfg)?;
    overlay
        .show()
        .map_err(|e| format!("Failed to show overlay: {}", e))?;
    let _ = overlay.set_always_on_top(true);
    let _ = overlay.set_skip_taskbar(true);
    apply_overlay_platform_flags(&overlay);
    let _ = overlay.set_focus();

    if let Some(dashboard) = app.get_webview_window(DASHBOARD_LABEL) {
        let _ = dashboard.hide();
    }

    let _ = app.emit("peekchan://overlay-visibility", true);
    Ok(edge)
}

/// Exits Companion Overlay -> restores Configuration Dashboard.
pub fn exit_overlay_to_dashboard(app: &AppHandle) -> Result<(), String> {
    if let Some(overlay) = app.get_webview_window(OVERLAY_LABEL) {
        let _ = overlay.hide();
    }
    if let Some(dashboard) = app.get_webview_window(DASHBOARD_LABEL) {
        dashboard
            .show()
            .map_err(|e| format!("Failed to show dashboard: {}", e))?;
        let _ = dashboard.unminimize();
        let _ = dashboard.set_focus();
    }
    let _ = app.emit("peekchan://overlay-visibility", false);
    Ok(())
}

/// Shows the dashboard without necessarily hiding the overlay (used by Tray "Open Configuration").
pub fn show_dashboard(app: &AppHandle) -> Result<(), String> {
    if let Some(dashboard) = app.get_webview_window(DASHBOARD_LABEL) {
        dashboard
            .show()
            .map_err(|e| format!("Failed to show dashboard: {}", e))?;
        let _ = dashboard.unminimize();
        let _ = dashboard.set_focus();
    }
    Ok(())
}

pub fn is_overlay_visible(app: &AppHandle) -> bool {
    app.get_webview_window(OVERLAY_LABEL)
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false)
}
