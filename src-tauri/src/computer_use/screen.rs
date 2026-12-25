use std::io::Cursor;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use image::codecs::jpeg::JpegEncoder;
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

    // Fuse RGBA -> RGB channel stripping directly into fixed-point triangle downscaling so we
    // skip alpha filtering, avoid multi-megabyte intermediate RGBA buffers, and eliminate a
    // second full-frame RGBA -> RGB copy pass before JPEG encoding.
    let rgb_bytes = if target_w != capture_width || target_h != capture_height {
        downscale_rgba_to_rgb(
            rgba.as_raw(),
            capture_width as usize,
            capture_height as usize,
            target_w as usize,
            target_h as usize,
        )
    } else {
        pack_rgba_to_rgb(rgba.as_raw())
    };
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

const RESIZE_WEIGHT_SHIFT: u32 = 15;
const RESIZE_WEIGHT_SCALE: u32 = 1 << RESIZE_WEIGHT_SHIFT;
const RESIZE_HALF_WEIGHT: u32 = 1 << (RESIZE_WEIGHT_SHIFT - 1);

struct TriangleAxisPlan {
    /// Per output coordinate: `(first_src_index, weight_offset, tap_count)`.
    spans: Vec<(usize, usize, usize)>,
    /// Contiguous normalized 15-bit fixed-point tap weights (each span sums to `RESIZE_WEIGHT_SCALE`).
    weights: Vec<u32>,
    max_taps: usize,
}

impl TriangleAxisPlan {
    fn build(src_len: usize, dst_len: usize) -> Self {
        let ratio = src_len as f64 / dst_len as f64;
        let support = ratio.max(1.0);
        let inv_support = 1.0 / support;

        let approx_taps = ((support * 2.0).ceil() as usize + 2).max(2);
        let mut spans = Vec::with_capacity(dst_len);
        let mut weights = Vec::with_capacity(dst_len * approx_taps);
        let mut max_taps = 1usize;
        let mut raw_weights = Vec::with_capacity(approx_taps);
        let mut quantized = Vec::with_capacity(approx_taps);

        for d in 0..dst_len {
            let center = (d as f64 + 0.5) * ratio - 0.5;
            let left = (center - support).ceil().max(0.0) as usize;
            let right = (center + support)
                .floor()
                .min((src_len - 1) as f64)
                .max(left as f64) as usize;

            raw_weights.clear();
            let mut w_sum = 0.0_f64;
            for s in left..=right {
                let dist = ((s as f64) - center).abs() * inv_support;
                let w = (1.0 - dist).max(0.0);
                raw_weights.push(w);
                w_sum += w;
            }

            if w_sum <= 0.0 {
                let nearest = center.round().clamp(0.0, (src_len - 1) as f64) as usize;
                let offset = weights.len();
                weights.push(RESIZE_WEIGHT_SCALE);
                spans.push((nearest, offset, 1));
                continue;
            }

            quantized.clear();
            let mut sum_q: i64 = 0;
            let mut max_idx = 0usize;
            let mut max_w = -1.0_f64;
            let norm = RESIZE_WEIGHT_SCALE as f64 / w_sum;

            for (i, &w) in raw_weights.iter().enumerate() {
                let q = (w * norm).round() as u32;
                quantized.push(q);
                sum_q += q as i64;
                if w > max_w {
                    max_w = w;
                    max_idx = i;
                }
            }

            let diff = RESIZE_WEIGHT_SCALE as i64 - sum_q;
            if diff > 0 {
                quantized[max_idx] += diff as u32;
            } else if diff < 0 {
                let mut excess = (-diff) as u32;
                let take = excess.min(quantized[max_idx]);
                quantized[max_idx] -= take;
                excess -= take;
                for q in &mut quantized {
                    if excess == 0 {
                        break;
                    }
                    let d_take = excess.min(*q);
                    *q -= d_take;
                    excess -= d_take;
                }
            }

            // Trim zero-weight boundary taps to minimize inner-loop work without altering output.
            let mut first_nz = 0usize;
            while first_nz + 1 < quantized.len() && quantized[first_nz] == 0 {
                first_nz += 1;
            }
            let mut last_nz = quantized.len() - 1;
            while last_nz > first_nz && quantized[last_nz] == 0 {
                last_nz -= 1;
            }

            let trimmed = &quantized[first_nz..=last_nz];
            let offset = weights.len();
            weights.extend_from_slice(trimmed);
            let tap_count = trimmed.len();
            max_taps = max_taps.max(tap_count);
            spans.push((left + first_nz, offset, tap_count));
        }

        Self {
            spans,
            weights,
            max_taps,
        }
    }
}

/// Resizes an RGBA8 image into a tightly-packed RGB8 buffer using a separable fixed-point
/// Triangle (tent) filter with an L1/L2-resident ring buffer of horizontally-filtered rows.
///
/// Skipping alpha filtering, streaming intermediate rows through a tiny ring buffer
/// (~15–35 KB per worker instead of ~11+ MB at 4K), and parallelizing large frames across
/// horizontal row bands cuts both latency and memory traffic before JPEG encoding.
pub(crate) fn downscale_rgba_to_rgb(
    rgba: &[u8],
    src_w: usize,
    src_h: usize,
    dst_w: usize,
    dst_h: usize,
) -> Vec<u8> {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return Vec::new();
    }
    let Some(expected_rgba_len) = src_w.checked_mul(src_h).and_then(|n| n.checked_mul(4)) else {
        return Vec::new();
    };
    if rgba.len() < expected_rgba_len {
        return Vec::new();
    }
    if src_w == dst_w && src_h == dst_h {
        return pack_rgba_to_rgb(&rgba[..expected_rgba_len]);
    }

    let x_plan = TriangleAxisPlan::build(src_w, dst_w);
    let y_plan = TriangleAxisPlan::build(src_h, dst_h);

    let dst_row_bytes = dst_w * 3;
    let mut output = vec![0u8; dst_row_bytes * dst_h];

    let src_pixels_total = src_w * src_h;
    let worker_count = if src_pixels_total >= 512 * 512 && dst_h >= 64 {
        std::thread::available_parallelism()
            .map(|n| n.get().clamp(1, 8))
            .unwrap_or(1)
            .min(dst_h / 32)
            .max(1)
    } else {
        1
    };

    if worker_count <= 1 {
        downscale_band_rgba_to_rgb(
            rgba,
            src_w,
            dst_w,
            &x_plan,
            &y_plan,
            0..dst_h,
            &mut output,
        );
    } else {
        let rows_per_band = dst_h.div_ceil(worker_count);
        let bytes_per_band = rows_per_band * dst_row_bytes;
        let x_plan_ref = &x_plan;
        let y_plan_ref = &y_plan;

        std::thread::scope(|scope| {
            for (band_idx, out_chunk) in output.chunks_mut(bytes_per_band).enumerate() {
                let dy_start = band_idx * rows_per_band;
                let band_rows = out_chunk.len() / dst_row_bytes;
                let dy_end = dy_start + band_rows;
                scope.spawn(move || {
                    downscale_band_rgba_to_rgb(
                        rgba,
                        src_w,
                        dst_w,
                        x_plan_ref,
                        y_plan_ref,
                        dy_start..dy_end,
                        out_chunk,
                    );
                });
            }
        });
    }

    output
}

fn downscale_band_rgba_to_rgb(
    rgba: &[u8],
    src_w: usize,
    dst_w: usize,
    x_plan: &TriangleAxisPlan,
    y_plan: &TriangleAxisPlan,
    dy_range: std::ops::Range<usize>,
    out_band: &mut [u8],
) {
    if dy_range.is_empty() {
        return;
    }

    let src_row_bytes = src_w * 4;
    let dst_row_bytes = dst_w * 3;
    let ring_cap = y_plan.max_taps.max(1);
    let mut ring: Vec<Vec<u8>> = (0..ring_cap).map(|_| vec![0u8; dst_row_bytes]).collect();
    let mut row_acc = vec![0u32; dst_row_bytes];

    let mut next_src_row = y_plan.spans[dy_range.start].0;

    for (local_dy, dy) in dy_range.enumerate() {
        let (y_start, y_off, y_len) = y_plan.spans[dy];
        if next_src_row < y_start {
            next_src_row = y_start;
        }
        let y_end = y_start + y_len;

        // Horizontally downscale any newly required source rows directly from RGBA -> RGB.
        while next_src_row < y_end {
            let src_row = &rgba[next_src_row * src_row_bytes..(next_src_row + 1) * src_row_bytes];
            let (src_rgba, _) = src_row.as_chunks::<4>();
            let ring_row = &mut ring[next_src_row % ring_cap];
            let (dst_pixels, _) = ring_row.as_chunks_mut::<3>();

            if src_w == dst_w {
                for (&[r, g, b, _], dst_px) in src_rgba.iter().zip(dst_pixels.iter_mut()) {
                    *dst_px = [r, g, b];
                }
            } else {
                for (&(x_start, x_off, x_len), dst_px) in
                    x_plan.spans.iter().zip(dst_pixels.iter_mut())
                {
                    let mut r = RESIZE_HALF_WEIGHT;
                    let mut g = RESIZE_HALF_WEIGHT;
                    let mut b = RESIZE_HALF_WEIGHT;
                    let src_slice = &src_rgba[x_start..x_start + x_len];
                    let w_slice = &x_plan.weights[x_off..x_off + x_len];
                    for (&[sr, sg, sb, _], &wx) in src_slice.iter().zip(w_slice.iter()) {
                        r += (sr as u32) * wx;
                        g += (sg as u32) * wx;
                        b += (sb as u32) * wx;
                    }
                    *dst_px = [
                        (r >> RESIZE_WEIGHT_SHIFT) as u8,
                        (g >> RESIZE_WEIGHT_SHIFT) as u8,
                        (b >> RESIZE_WEIGHT_SHIFT) as u8,
                    ];
                }
            }

            next_src_row += 1;
        }

        // Vertically blend cached RGB rows into the output row (contiguous SIMD-friendly loop).
        let dst_row = &mut out_band[local_dy * dst_row_bytes..(local_dy + 1) * dst_row_bytes];
        let v_weights = &y_plan.weights[y_off..y_off + y_len];
        if v_weights.len() == 1 {
            dst_row.copy_from_slice(&ring[y_start % ring_cap]);
        } else {
            row_acc.fill(RESIZE_HALF_WEIGHT);
            for (tap_idx, &wy) in v_weights.iter().enumerate() {
                let cached_row = &ring[(y_start + tap_idx) % ring_cap];
                for (acc, &px) in row_acc.iter_mut().zip(cached_row.iter()) {
                    *acc += (px as u32) * wy;
                }
            }
            for (dst, &acc) in dst_row.iter_mut().zip(row_acc.iter()) {
                *dst = (acc >> RESIZE_WEIGHT_SHIFT) as u8;
            }
        }
    }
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

    #[test]
    fn downscale_rgba_to_rgb_matches_reference_triangle_filter() {
        use image::imageops::{resize, FilterType};
        use image::RgbaImage;

        let cases = [
            (320u32, 180u32, 213u32, 120u32),
            (600, 400, 200, 133),
            (1920, 1080, 1280, 720), // exercises multi-threaded horizontal band path
            (144, 90, 128, 80),
            (111, 73, 55, 37),
            (100, 50, 100, 25),
            (100, 50, 50, 50),
            (64, 64, 64, 64),
        ];

        for (sw, sh, dw, dh) in cases {
            let mut img = RgbaImage::new(sw, sh);
            for (x, y, px) in img.enumerate_pixels_mut() {
                let r = ((x * 7 + y * 3) % 256) as u8;
                let g = ((x * 2 + y * 11 + ((x ^ y) & 15) * 8) % 256) as u8;
                let b = ((255_u32.saturating_sub(x % 256) + y * 5) % 256) as u8;
                let a = ((x + y) % 256) as u8; // varying alpha must be ignored cleanly
                *px = image::Rgba([r, g, b, a]);
            }

            let reference_rgba = resize(&img, dw, dh, FilterType::Triangle);
            let reference_rgb = pack_rgba_to_rgb(reference_rgba.as_raw());
            let fast_rgb = downscale_rgba_to_rgb(
                img.as_raw(),
                sw as usize,
                sh as usize,
                dw as usize,
                dh as usize,
            );

            assert_eq!(
                fast_rgb.len(),
                reference_rgb.len(),
                "length mismatch for {}x{} -> {}x{}",
                sw,
                sh,
                dw,
                dh
            );

            let max_diff = fast_rgb
                .iter()
                .zip(reference_rgb.iter())
                .map(|(&a, &b)| a.abs_diff(b))
                .max()
                .unwrap_or(0);
            assert!(
                max_diff <= 1,
                "max channel diff {} exceeded 1 for {}x{} -> {}x{}",
                max_diff,
                sw,
                sh,
                dw,
                dh
            );
        }
    }

    #[test]
    fn downscale_rgba_to_rgb_preserves_solid_colors_and_handles_edge_cases() {
        for color in [[0u8, 0, 0, 255], [127, 64, 200, 128], [255, 255, 255, 0]] {
            let mut rgba = Vec::with_capacity(97 * 53 * 4);
            for _ in 0..(97 * 53) {
                rgba.extend_from_slice(&color);
            }
            let out = downscale_rgba_to_rgb(&rgba, 97, 53, 32, 18);
            assert_eq!(out.len(), 32 * 18 * 3);
            let (pixels, rem) = out.as_chunks::<3>();
            assert!(rem.is_empty());
            for px in pixels {
                assert_eq!(px, &color[..3]);
            }
        }

        // Degenerate / malformed inputs return empty without panicking
        assert!(downscale_rgba_to_rgb(&[], 0, 10, 5, 5).is_empty());
        assert!(downscale_rgba_to_rgb(&[1, 2, 3, 4], 10, 10, 5, 5).is_empty());
        assert_eq!(
            downscale_rgba_to_rgb(&[12, 34, 56, 255], 1, 1, 1, 1),
            vec![12, 34, 56]
        );
    }
}
