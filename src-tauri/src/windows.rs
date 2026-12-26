use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, Size, WebviewWindow};

use crate::config::AppConfig;
use crate::lock_unpoisoned;

pub const DASHBOARD_LABEL: &str = "dashboard";
pub const OVERLAY_LABEL: &str = "overlay";
/// Extra logical-pixel margin around interactive overlay widgets so hovering edges
/// (including the floating speech-bubble toolbar) feels forgiving.
pub const HIT_TEST_PADDING_LOGICAL: f64 = 10.0;
const HIT_TEST_POLL_MS: u64 = 40;

/// Interactive UI bounding box inside the overlay window, measured in CSS logical pixels
/// relative to the overlay window's inner top-left corner.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct InteractiveRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl InteractiveRect {
    pub fn is_valid(&self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width > 0.5
            && self.height > 0.5
    }
}

/// Pure hit-test function checking whether a physical OS cursor position lies within any
/// reported logical interactive rect (expanded by `pad_logical`).
///
/// Fails open (`true`) when `rects` is empty so an uninitialized overlay never locks the user out.
pub fn cursor_hits_any_rect(
    cursor_phys_x: f64,
    cursor_phys_y: f64,
    window_inner_x: i32,
    window_inner_y: i32,
    scale_factor: f64,
    rects: &[InteractiveRect],
    pad_logical: f64,
) -> bool {
    if rects.is_empty() {
        return true;
    }
    if !cursor_phys_x.is_finite() || !cursor_phys_y.is_finite() {
        return true;
    }
    let scale = if scale_factor.is_finite() && scale_factor > 0.1 {
        scale_factor
    } else {
        1.0
    };
    let pad = if pad_logical.is_finite() && pad_logical >= 0.0 {
        pad_logical
    } else {
        0.0
    };

    let local_x = (cursor_phys_x - window_inner_x as f64) / scale;
    let local_y = (cursor_phys_y - window_inner_y as f64) / scale;

    rects.iter().any(|r| {
        r.is_valid()
            && local_x >= (r.x - pad)
            && local_x <= (r.x + r.width + pad)
            && local_y >= (r.y - pad)
            && local_y <= (r.y + r.height + pad)
    })
}

/// Returns `true` when the primary or secondary mouse button is physically held down on Windows,
/// preventing the click-through watcher from ever flipping to ignore mid-drag or mid-PTT hold.
fn is_mouse_button_physically_down() -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON,
        };
        unsafe {
            (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0
                || (GetAsyncKeyState(VK_RBUTTON.0 as i32) as u16 & 0x8000) != 0
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Manages selective click-through for the transparent companion overlay using Rust-side cursor
/// hit-testing against frontend-reported interactive widget rectangles.
///
/// Using a Rust cursor watcher solves the WebView2/OS limitation where DOM `mousemove` stops
/// firing once `set_ignore_cursor_events(true)` is active.
pub struct OverlayClickThroughController {
    rects: Mutex<Vec<InteractiveRect>>,
    pointer_active: AtomicBool,
    ignoring_cursor: AtomicBool,
    watcher_running: AtomicBool,
}

impl Default for OverlayClickThroughController {
    fn default() -> Self {
        Self::new()
    }
}

impl OverlayClickThroughController {
    pub fn new() -> Self {
        Self {
            rects: Mutex::new(Vec::new()),
            pointer_active: AtomicBool::new(false),
            ignoring_cursor: AtomicBool::new(false),
            watcher_running: AtomicBool::new(false),
        }
    }

    /// Updates the set of interactive CSS logical rectangles reported by the overlay frontend.
    pub fn set_interactive_rects(&self, rects: Vec<InteractiveRect>) {
        let valid: Vec<InteractiveRect> = rects
            .into_iter()
            .filter(InteractiveRect::is_valid)
            .take(64)
            .collect();
        *lock_unpoisoned(&self.rects) = valid;
    }

    /// Tracks active pointer gestures (dragging avatar, holding PTT mic, selecting text) so
    /// click-through never activates mid-gesture.
    pub fn set_pointer_active(&self, active: bool, app: &AppHandle) {
        self.pointer_active.store(active, Ordering::SeqCst);
        if active {
            self.apply_ignore_state(app, false);
        }
    }

    /// Immediately makes the overlay interactive (clears click-through).
    pub fn force_interactive(&self, app: &AppHandle) {
        self.apply_ignore_state(app, false);
    }

    fn apply_ignore_state(&self, app: &AppHandle, should_ignore: bool) {
        let prev = self.ignoring_cursor.load(Ordering::SeqCst);
        if prev == should_ignore {
            return;
        }
        let Some(overlay) = app.get_webview_window(OVERLAY_LABEL) else {
            self.ignoring_cursor.store(false, Ordering::SeqCst);
            return;
        };
        match overlay.set_ignore_cursor_events(should_ignore) {
            Ok(()) => {
                self.ignoring_cursor.store(should_ignore, Ordering::SeqCst);
                ensure_overlay_toolwindow_style(&overlay);
            }
            Err(err) => {
                tracing::debug!("set_ignore_cursor_events({}) failed: {}", should_ignore, err);
                self.ignoring_cursor.store(false, Ordering::SeqCst);
            }
        }
    }

    /// Starts or stops the lightweight 40ms hit-test loop based on overlay visibility and config.
    pub fn sync_watcher(self: &Arc<Self>, app: &AppHandle, enabled: bool) {
        let should_run = enabled && is_overlay_visible(app);
        if !should_run {
            self.watcher_running.store(false, Ordering::SeqCst);
            self.pointer_active.store(false, Ordering::SeqCst);
            self.force_interactive(app);
            return;
        }

        if self.watcher_running.swap(true, Ordering::SeqCst) {
            return;
        }

        let controller = Arc::clone(self);
        let app_handle = app.clone();

        tauri::async_runtime::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(HIT_TEST_POLL_MS));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

            while controller.watcher_running.load(Ordering::SeqCst) {
                interval.tick().await;

                if !is_overlay_visible(&app_handle) {
                    break;
                }

                let still_enabled = app_handle
                    .try_state::<crate::AppState>()
                    .map(|st| lock_unpoisoned(&st.config).overlay.click_through_empty)
                    .unwrap_or(false);
                if !still_enabled {
                    break;
                }

                let Some(overlay) = app_handle.get_webview_window(OVERLAY_LABEL) else {
                    break;
                };

                let Ok(cursor) = overlay.cursor_position() else {
                    controller.apply_ignore_state(&app_handle, false);
                    continue;
                };
                let Ok(inner_pos) = overlay.inner_position() else {
                    controller.apply_ignore_state(&app_handle, false);
                    continue;
                };
                let scale = overlay.scale_factor().unwrap_or(1.0);

                let rects_snapshot = lock_unpoisoned(&controller.rects).clone();
                let hits = cursor_hits_any_rect(
                    cursor.x,
                    cursor.y,
                    inner_pos.x,
                    inner_pos.y,
                    scale,
                    &rects_snapshot,
                    HIT_TEST_PADDING_LOGICAL,
                );

                let currently_ignoring = controller.ignoring_cursor.load(Ordering::SeqCst);
                let os_button_down = is_mouse_button_physically_down();
                #[cfg(target_os = "windows")]
                let pointer_held = {
                    // On Windows, native OS drags (`startDragging`) can swallow WebView `pointerup`.
                    // Clear stale frontend `pointer_active` whenever OS reports no mouse buttons held.
                    if !os_button_down && controller.pointer_active.load(Ordering::Relaxed) {
                        controller.pointer_active.store(false, Ordering::SeqCst);
                    }
                    os_button_down
                };
                #[cfg(not(target_os = "windows"))]
                let pointer_held =
                    controller.pointer_active.load(Ordering::SeqCst) || os_button_down;

                // Never transition into click-through while the user is actively dragging or holding a button.
                let should_ignore = if !currently_ignoring && pointer_held {
                    false
                } else {
                    !hits
                };

                controller.apply_ignore_state(&app_handle, should_ignore);
            }

            controller.watcher_running.store(false, Ordering::SeqCst);
            controller.apply_ignore_state(&app_handle, false);
        });
    }
}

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

/// Ensures `WS_EX_TOOLWINDOW` stays applied on Windows after any extended window style update
/// (such as toggling `WS_EX_TRANSPARENT` for click-through) so PeekChan never appears in Alt+Tab.
fn ensure_overlay_toolwindow_style(window: &WebviewWindow) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
        };

        if let Ok(hwnd_raw) = window.hwnd() {
            let hwnd = HWND(hwnd_raw.0);
            unsafe {
                let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                let desired = (ex_style | (WS_EX_TOOLWINDOW.0 as isize))
                    & !(WS_EX_APPWINDOW.0 as isize);
                if desired != ex_style {
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, desired);
                }
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
    }
}

/// Applies platform-specific overlay window flags:
/// - Windows: `WS_EX_TOOLWINDOW` (hide from Alt+Tab) and `WDA_EXCLUDEFROMCAPTURE` (self-exclude from screenshots).
/// - macOS: `NSWindowSharingNone` (self-exclude from screenshots) — wired safely when compiled on macOS.
pub fn apply_overlay_platform_flags(window: &WebviewWindow) {
    ensure_overlay_toolwindow_style(window);

    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE,
        };

        if let Ok(hwnd_raw) = window.hwnd() {
            let hwnd = HWND(hwnd_raw.0);
            unsafe {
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
                    let sel = sel_registerName(c"setSharingType:".as_ptr());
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

/// Summons the overlay (showing it if currently hidden), ensures it can receive keyboard focus,
/// and notifies the frontend to open & focus the floating MiniChatInput drawer.
/// Returns `true` if the overlay was previously hidden and just became visible.
pub fn summon_quick_chat_overlay(
    app: &AppHandle,
    cfg: &AppConfig,
    hit_test: &Arc<OverlayClickThroughController>,
) -> Result<bool, String> {
    let was_hidden = !is_overlay_visible(app);
    if was_hidden {
        start_peekchan_overlay(app, cfg)?;
    }

    hit_test.force_interactive(app);

    if let Some(overlay) = app.get_webview_window(OVERLAY_LABEL) {
        let _ = overlay.set_always_on_top(true);
        let _ = overlay.set_focus();
    }

    hit_test.sync_watcher(app, cfg.overlay.click_through_empty);
    let _ = app.emit("peekchan://quick-chat-summon", ());
    Ok(was_hidden)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_test_fails_open_when_rects_empty() {
        assert!(cursor_hits_any_rect(100.0, 100.0, 0, 0, 1.0, &[], 6.0));
    }

    #[test]
    fn hit_test_handles_hidpi_scaling_padding_and_negative_monitor_offsets() {
        let rects = vec![
            // Avatar sitting in bottom-right of a 420x520 overlay window
            InteractiveRect {
                x: 212.0,
                y: 312.0,
                width: 200.0,
                height: 200.0,
            },
        ];

        // 150% DPI monitor positioned to the left of primary monitor (inner_pos = (-1000, 200))
        // Avatar logical center is (312, 412) -> physical (-1000 + 468, 200 + 618) = (-532, 818)
        assert!(cursor_hits_any_rect(
            -532.0,
            818.0,
            -1000,
            200,
            1.5,
            &rects,
            HIT_TEST_PADDING_LOGICAL
        ));

        // 8 logical px outside left edge (204.0) -> still hits because padding is 10.0
        assert!(cursor_hits_any_rect(
            -1000.0 + 204.0 * 1.5,
            200.0 + 400.0 * 1.5,
            -1000,
            200,
            1.5,
            &rects,
            HIT_TEST_PADDING_LOGICAL
        ));

        // Empty upper-left transparent region (logical 50, 50) -> passes through (false)
        assert!(!cursor_hits_any_rect(
            -1000.0 + 50.0 * 1.5,
            200.0 + 50.0 * 1.5,
            -1000,
            200,
            1.5,
            &rects,
            HIT_TEST_PADDING_LOGICAL
        ));
    }

    #[test]
    fn hit_test_ignores_invalid_or_non_finite_rects() {
        let rects = vec![
            InteractiveRect {
                x: f64::NAN,
                y: 0.0,
                width: 100.0,
                height: 100.0,
            },
            InteractiveRect {
                x: 10.0,
                y: 10.0,
                width: 0.0,
                height: 50.0,
            },
            InteractiveRect {
                x: 100.0,
                y: 100.0,
                width: 50.0,
                height: 50.0,
            },
        ];

        assert!(!cursor_hits_any_rect(10.0, 10.0, 0, 0, 1.0, &rects, 4.0));
        assert!(cursor_hits_any_rect(120.0, 120.0, 0, 0, 1.0, &rects, 4.0));
    }
}
