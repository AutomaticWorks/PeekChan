use std::io::Cursor;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::{resize, FilterType};
use image::ExtendedColorType;
use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use xcap::Monitor;

pub const DEFAULT_MAX_SCREENSHOT_EDGE: u32 = 1280;
pub const DEFAULT_JPEG_QUALITY: u8 = 78;

/// Bidirectional mapping between the downscaled screenshot sent to the LLM (`image_width x image_height`)
/// and the OS monitor coordinate space used by `enigo` (`monitor_x, monitor_y, screen_width, screen_height`).
/// Handles HiDPI / Retina / Windows 125%-200% scaling and multi-monitor offsets accurately.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoordinateTransform {
    pub monitor_name: String,
    pub monitor_x: i32,
    pub monitor_y: i32,
    pub screen_width: u32,
    pub screen_height: u32,
    pub scale_factor: f32,
    pub capture_width: u32,
    pub capture_height: u32,
    pub image_width: u32,
    pub image_height: u32,
}

impl CoordinateTransform {
    /// Maps a point `(img_x, img_y)` from screenshot image pixels into OS screen coordinates for `enigo`.
    pub fn screenshot_to_screen(&self, img_x: i32, img_y: i32) -> (i32, i32) {
        let cx = img_x.clamp(0, self.image_width as i32) as f64;
        let cy = img_y.clamp(0, self.image_height as i32) as f64;

        let scale_x = self.screen_width as f64 / self.image_width.max(1) as f64;
        let scale_y = self.screen_height as f64 / self.image_height.max(1) as f64;

        let sx = self.monitor_x + (cx * scale_x).round() as i32;
        let sy = self.monitor_y + (cy * scale_y).round() as i32;
        let min_x = self.monitor_x;
        let min_y = self.monitor_y;
        let max_x = self.monitor_x + self.screen_width.saturating_sub(1) as i32;
        let max_y = self.monitor_y + self.screen_height.saturating_sub(1) as i32;
        (sx.clamp(min_x, max_x), sy.clamp(min_y, max_y))
    }

    /// Maps an OS screen coordinate `(screen_x, screen_y)` (for example from an Accessibility Tree
    /// bounding box) into the unified downscaled screenshot coordinate space.
    pub fn screen_to_screenshot(&self, screen_x: i32, screen_y: i32) -> (i32, i32) {
        let rel_x = (screen_x - self.monitor_x) as f64;
        let rel_y = (screen_y - self.monitor_y) as f64;
        let scale_x = self.image_width as f64 / self.screen_width.max(1) as f64;
        let scale_y = self.image_height as f64 / self.screen_height.max(1) as f64;

        let ix = (rel_x * scale_x).round() as i32;
        let iy = (rel_y * scale_y).round() as i32;
        let max_ix = self.image_width.saturating_sub(1) as i32;
        let max_iy = self.image_height.saturating_sub(1) as i32;
        (ix.clamp(0, max_ix), iy.clamp(0, max_iy))
    }

    /// Checks whether a screen coordinate falls inside this monitor's bounds.
    pub fn contains_screen_point(&self, screen_x: i32, screen_y: i32) -> bool {
        screen_x >= self.monitor_x
            && screen_y >= self.monitor_y
            && screen_x < self.monitor_x + self.screen_width as i32
            && screen_y < self.monitor_y + self.screen_height as i32
    }
}

#[derive(Debug, Clone)]
pub struct CapturedScreen {
    pub transform: CoordinateTransform,
    pub media_type: String,
    pub base64_data: String,
    pub jpeg_bytes_len: usize,
}

/// Computes target `(width, height)` preserving aspect ratio so `max(width, height) <= max_edge`.
pub fn compute_downscaled_dimensions(width: u32, height: u32, max_edge: u32) -> (u32, u32) {
    let w = width.max(1);
    let h = height.max(1);
    let cap = max_edge.max(64);
    let longest = w.max(h);
    if longest <= cap {
        return (w, h);
    }
    let ratio = cap as f64 / longest as f64;
    let nw = ((w as f64 * ratio).round() as u32).max(1);
    let nh = ((h as f64 * ratio).round() as u32).max(1);
    (nw, nh)
}

/// Captures the active monitor (or primary monitor fallback), excludes PeekChan's overlay
/// cleanly per-OS (Windows `WDA_EXCLUDEFROMCAPTURE`, macOS `NSWindowSharingNone`, Linux
/// brief 35ms hide/restore), resizes to `max_edge`, and JPEG-encodes to base64.
pub fn capture_active_monitor(
    app: Option<&AppHandle>,
    cursor_hint: Option<(i32, i32)>,
    max_edge: u32,
    jpeg_quality: u8,
) -> Result<CapturedScreen, String> {
    // On Linux, temporarily hide the overlay for ~35ms so PeekChan never appears in screenshots.
    #[cfg(target_os = "linux")]
    let _linux_hide_guard = LinuxOverlayHideGuard::hide_if_visible(app);
    #[cfg(not(target_os = "linux"))]
    let _ = app;

    let monitor = select_target_monitor(cursor_hint)?;
    let monitor_name = monitor
        .name()
        .unwrap_or_else(|_| "Primary Monitor".to_string());
    let monitor_x = monitor.x().unwrap_or(0);
    let monitor_y = monitor.y().unwrap_or(0);
    let screen_width = monitor.width().unwrap_or(1920).max(1);
    let screen_height = monitor.height().unwrap_or(1080).max(1);
    let scale_factor = monitor.scale_factor().unwrap_or(1.0).max(0.5);

    let rgba = monitor.capture_image().map_err(|e| {
        #[cfg(target_os = "macos")]
        {
            format!(
                "Screen capture permission denied or failed on '{}' ({}). Grant Screen Recording in System Settings -> Privacy & Security -> Screen Recording.",
                monitor_name, e
            )
        }
        #[cfg(target_os = "linux")]
        {
            format!(
                "Screen capture failed on '{}' ({}). On Wayland, approve the PipeWire/xdg-desktop-portal screen share prompt.",
                monitor_name, e
            )
        }
        #[cfg(target_os = "windows")]
        {
            format!("Screen capture failed on '{}': {}", monitor_name, e)
        }
    })?;

    let capture_width = rgba.width().max(1);
    let capture_height = rgba.height().max(1);
    let (target_w, target_h) =
        compute_downscaled_dimensions(capture_width, capture_height, max_edge);

    // Resize directly on the RGBA buffer when downscaling (fewer intermediate wrappers)
    // and pack RGBA -> RGB in a single contiguous pass for JPEG encoding.
    let resized_rgba = if target_w != capture_width || target_h != capture_height {
        resize(&rgba, target_w, target_h, FilterType::Triangle)
    } else {
        rgba
    };

    let rgb_bytes = pack_rgba_to_rgb(resized_rgba.as_raw());
    let mut jpeg_buf: Vec<u8> = Vec::with_capacity((target_w * target_h / 4) as usize);
    {
        let mut encoder =
            JpegEncoder::new_with_quality(Cursor::new(&mut jpeg_buf), jpeg_quality.clamp(40, 95));
        encoder
            .encode(&rgb_bytes, target_w, target_h, ExtendedColorType::Rgb8)
            .map_err(|e| format!("Failed to encode screenshot JPEG: {}", e))?;
    }

    let jpeg_bytes_len = jpeg_buf.len();
    let base64_data = BASE64.encode(&jpeg_buf);

    Ok(CapturedScreen {
        transform: CoordinateTransform {
            monitor_name,
            monitor_x,
            monitor_y,
            screen_width,
            screen_height,
            scale_factor,
            capture_width,
            capture_height,
            image_width: target_w,
            image_height: target_h,
        },
        media_type: "image/jpeg".to_string(),
        base64_data,
        jpeg_bytes_len,
    })
}

/// Returns monitor metadata for the primary/active monitor without capturing pixels.
pub fn current_monitor_transform(
    cursor_hint: Option<(i32, i32)>,
    max_edge: u32,
) -> Result<CoordinateTransform, String> {
    let monitor = select_target_monitor(cursor_hint)?;
    let monitor_name = monitor
        .name()
        .unwrap_or_else(|_| "Primary Monitor".to_string());
    let monitor_x = monitor.x().unwrap_or(0);
    let monitor_y = monitor.y().unwrap_or(0);
    let screen_width = monitor.width().unwrap_or(1920).max(1);
    let screen_height = monitor.height().unwrap_or(1080).max(1);
    let scale_factor = monitor.scale_factor().unwrap_or(1.0).max(0.5);
    let (image_width, image_height) =
        compute_downscaled_dimensions(screen_width, screen_height, max_edge);

    Ok(CoordinateTransform {
        monitor_name,
        monitor_x,
        monitor_y,
        screen_width,
        screen_height,
        scale_factor,
        capture_width: screen_width,
        capture_height: screen_height,
        image_width,
        image_height,
    })
}

/// Strips the alpha channel from tightly-packed RGBA8 pixels into an RGB8 buffer
/// in a single preallocated pass suitable for direct JPEG encoding.
fn pack_rgba_to_rgb(rgba: &[u8]) -> Vec<u8> {
    let (chunks, _) = rgba.as_chunks::<4>();
    let mut rgb = Vec::with_capacity(chunks.len() * 3);
    for &[r, g, b, _] in chunks {
        rgb.extend_from_slice(&[r, g, b]);
    }
    rgb
}

fn select_target_monitor(cursor_hint: Option<(i32, i32)>) -> Result<Monitor, String> {
    if let Some((cx, cy)) = cursor_hint {
        if let Ok(m) = Monitor::from_point(cx, cy) {
            return Ok(m);
        }
    }

    let monitors = Monitor::all().map_err(|e| format!("Failed to enumerate monitors: {}", e))?;
    if monitors.is_empty() {
        return Err("No displays detected for screen capture".to_string());
    }

    if let Some(primary) = monitors
        .iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .cloned()
    {
        return Ok(primary);
    }

    monitors
        .into_iter()
        .next()
        .ok_or_else(|| "No displays detected for screen capture".to_string())
}

#[cfg(target_os = "linux")]
struct LinuxOverlayHideGuard {
    window: Option<tauri::WebviewWindow>,
}

#[cfg(target_os = "linux")]
impl LinuxOverlayHideGuard {
    fn hide_if_visible(app: Option<&AppHandle>) -> Self {
        use tauri::Manager;
        if let Some(app_handle) = app {
            if let Some(overlay) = app_handle.get_webview_window(crate::windows::OVERLAY_LABEL) {
                if overlay.is_visible().unwrap_or(false) {
                    let _ = overlay.hide();
                    std::thread::sleep(std::time::Duration::from_millis(35));
                    return Self {
                        window: Some(overlay),
                    };
                }
            }
        }
        Self { window: None }
    }
}

#[cfg(target_os = "linux")]
impl Drop for LinuxOverlayHideGuard {
    fn drop(&mut self) {
        if let Some(ref overlay) = self.window {
            let _ = overlay.show();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downscale_preserves_aspect_ratio_and_never_upscales() {
        assert_eq!(compute_downscaled_dimensions(1920, 1080, 1280), (1280, 720));
        assert_eq!(compute_downscaled_dimensions(2560, 1440, 1280), (1280, 720));
        assert_eq!(compute_downscaled_dimensions(3840, 2160, 1280), (1280, 720));
        assert_eq!(compute_downscaled_dimensions(800, 600, 1280), (800, 600));
        assert_eq!(compute_downscaled_dimensions(1080, 1920, 1280), (720, 1280));
    }

    #[test]
    fn hidpi_coordinate_mapping_handles_windows_150_percent_and_secondary_monitor() {
        // Secondary 4K monitor to the right of a 1920x1080 primary monitor, downscaled to 1280x720
        let tf = CoordinateTransform {
            monitor_name: "Monitor 2".into(),
            monitor_x: 1920,
            monitor_y: 0,
            screen_width: 3840,
            screen_height: 2160,
            scale_factor: 1.5,
            capture_width: 3840,
            capture_height: 2160,
            image_width: 1280,
            image_height: 720,
        };

        // Top-left maps to monitor origin
        assert_eq!(tf.screenshot_to_screen(0, 0), (1920, 0));
        // Center of screenshot (640, 360) maps to exact center of secondary monitor (1920 + 1920, 1080)
        assert_eq!(tf.screenshot_to_screen(640, 360), (3840, 1080));
        // Round-trip from OS screen coordinates back to screenshot space
        assert_eq!(tf.screen_to_screenshot(3840, 1080), (640, 360));
        // Out-of-bounds screenshot coordinates clamp safely to monitor bounds
        assert_eq!(tf.screenshot_to_screen(-50, -10), (1920, 0));
        assert_eq!(tf.screenshot_to_screen(9999, 9999), (1920 + 3839, 2159));
    }

    #[test]
    fn retina_macos_logical_screen_coordinates_map_cleanly_from_2x_capture() {
        // macOS Retina display: logical screen is 1440x900 (enigo space), raw capture is 2880x1800,
        // downscaled image sent to LLM is 1280x800.
        let tf = CoordinateTransform {
            monitor_name: "Built-in Retina".into(),
            monitor_x: 0,
            monitor_y: 0,
            screen_width: 1440,
            screen_height: 900,
            scale_factor: 2.0,
            capture_width: 2880,
            capture_height: 1800,
            image_width: 1280,
            image_height: 800,
        };

        // Center (640, 400) maps cleanly to logical center (720, 450)
        assert_eq!(tf.screenshot_to_screen(640, 400), (720, 450));
        assert_eq!(tf.screen_to_screenshot(720, 450), (640, 400));
    }

    #[test]
    fn negative_offset_left_and_top_monitors_map_and_clamp_accurately() {
        // Secondary monitor positioned to the LEFT and slightly ABOVE primary monitor
        let tf = CoordinateTransform {
            monitor_name: "Left Display".into(),
            monitor_x: -2560,
            monitor_y: -360,
            screen_width: 2560,
            screen_height: 1440,
            scale_factor: 1.25,
            capture_width: 2560,
            capture_height: 1440,
            image_width: 1280,
            image_height: 720,
        };

        assert_eq!(tf.screenshot_to_screen(0, 0), (-2560, -360));
        assert_eq!(tf.screenshot_to_screen(640, 360), (-1280, 360));
        assert_eq!(tf.screenshot_to_screen(1280, 720), (-1, 1079));
        assert_eq!(tf.screen_to_screenshot(-1280, 360), (640, 360));

        assert!(tf.contains_screen_point(-2560, -360));
        assert!(tf.contains_screen_point(-1, 1079));
        assert!(!tf.contains_screen_point(0, 0));
        assert!(!tf.contains_screen_point(-2561, 0));
    }

    #[test]
    fn portrait_ultrawide_and_degenerate_dimensions_never_panic() {
        // Portrait 1080x1920 -> 720x1280
        let (pw, ph) = compute_downscaled_dimensions(1080, 1920, 1280);
        assert_eq!((pw, ph), (720, 1280));

        // Ultrawide 3440x1440 -> 1280x536
        let (uw, uh) = compute_downscaled_dimensions(3440, 1440, 1280);
        assert_eq!((uw, uh), (1280, 536));

        // Zero inputs safely clamp to >= 1 without divide-by-zero
        let (zw, zh) = compute_downscaled_dimensions(0, 0, 0);
        assert_eq!((zw, zh), (1, 1));

        let tf = CoordinateTransform {
            monitor_name: "Ultrawide".into(),
            monitor_x: 0,
            monitor_y: 0,
            screen_width: 3440,
            screen_height: 1440,
            scale_factor: 1.75,
            capture_width: 3440,
            capture_height: 1440,
            image_width: uw,
            image_height: uh,
        };
        let (sx, sy) = tf.screenshot_to_screen(640, 268);
        assert_eq!((sx, sy), (1720, 720));
        let (rx, ry) = tf.screen_to_screenshot(sx, sy);
        assert!((rx - 640).abs() <= 1 && (ry - 268).abs() <= 1);
    }

    #[test]
    fn pack_rgba_to_rgb_strips_alpha_accurately() {
        let rgba = [10u8, 20, 30, 255, 40, 50, 60, 128];
        let rgb = pack_rgba_to_rgb(&rgba);
        assert_eq!(rgb, vec![10, 20, 30, 40, 50, 60]);
    }
}
