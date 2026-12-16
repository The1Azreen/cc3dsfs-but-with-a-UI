//! HDR output: the game drawn in linear scRGB (or PQ), so it can be shown
//! brighter than SDR white. This makes up for the darkening of the screen
//! filter, like the HDR injection of the Morph 4K and RetroTINK 4K.
//!
//! Slint only draws SDR, so an HDR surface covers the Slint capture view
//! while it is shown, on its own thread:
//! - Windows (`d3d11.rs`): a Direct3D 11 window with an scRGB swap chain.
//! - Linux desktops on Wayland (`wayland.rs`): a Vulkan subsurface of the
//!   main window, through the compositor's colour management.
//!
//! This file has what both share: the shader parameters and the filter maths.

#[cfg(windows)]
mod d3d11;
#[cfg(windows)]
pub use d3d11::*;

#[cfg(target_os = "linux")]
mod wayland;
#[cfg(target_os = "linux")]
pub use wayland::*;

use crate::capture::frame::Plane;
use crate::layout;
use crate::settings::Settings;

/// scRGB: 1.0 is 80 nits.
pub(crate) const SCRGB_NITS: f32 = 80.0;

// Wayland's subsurface takes no input (the main window keeps it), so only
// Windows sends most of these.
#[allow(dead_code)]
pub enum HdrEvent {
    /// Esc or right click in the HDR window.
    OpenMenu,
    /// The window was closed (Alt+F4).
    Closed,
    /// F12 in the HDR window.
    Screenshot,
    /// A typed key (letters, digits, Tab), for the capture shortcuts.
    Key(String),
    /// F11 or a double click in the HDR window.
    ToggleFullscreen,
    /// Something went wrong (on Wayland, the output has stopped).
    Error(String),
    /// A message for the user; the output carries on.
    Notice(String),
}

#[derive(Default)]
pub struct HdrFrame {
    pub top: Option<Plane>,
    pub bottom: Option<Plane>,
}

/// Where the HDR window is shown.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Covering the monitor, with the focus (the main window is fullscreen).
    Fullscreen,
    /// Over the menu's live preview, beside a settings page.
    Preview,
    /// Over the game area of the main window, when it is not fullscreen.
    Windowed,
}

pub struct DisplayInfo {
    pub hdr_enabled: bool,
    pub max_nits: f32,
}

/// Width of the fine grid's lines in output pixels, for source pixels `cell`
/// output pixels wide. Same rule as `ui/filter.slint`.
pub fn fine_line_width(cell: f32) -> f32 {
    (cell * 0.2).round().max(1.0)
}

/// The filter drawn for a screen whose source pixels are `cell` output pixels
/// wide, as in `ui/filter.slint`: none below 2, and below 3 the soft LCD grid
/// and scanlines become 1-pixel snapped lines (2 fine grid, 4 thin scanlines),
/// since soft profiles that small only make moiré.
pub fn effective_style(style: i32, cell: f32) -> i32 {
    match style {
        _ if cell < 2.0 => 0,
        1 if cell < 3.0 => 2,
        3 if cell < 3.0 => 4,
        s => s,
    }
}

/// How much light a filter lets through, averaged over a source pixel, so
/// the brightness can be raised by the inverse. Integrates the same profiles
/// as the shaders, including their gamma-space darkening. `cell` is the source
/// pixel size in output pixels (the fine grid's lines depend on it).
pub fn filter_mean(style: i32, edge: f32, cell: f32) -> f32 {
    if style == 0 || edge <= 0.0 {
        return 1.0;
    }
    let soft = |t: f32| 0.5 + 0.5 * (std::f32::consts::TAU * t).cos();
    let half_line = (fine_line_width(cell) / cell).min(1.0) / 2.0;
    let fine = |t: f32| if t < half_line || t > 1.0 - half_line { 1.0 } else { 0.0 };
    const N: usize = 64;
    let mut total = 0.0;
    for i in 0..N {
        for j in 0..N {
            let (tx, ty) = ((i as f32 + 0.5) / N as f32, (j as f32 + 0.5) / N as f32);
            let (dx, dy) = match style {
                1 => (soft(tx), soft(ty)),
                2 => (fine(tx), fine(ty)),
                3 => (0.0, soft(ty)),
                _ => (0.0, fine(ty)),
            };
            total += ((1.0 - edge * dx) * (1.0 - edge * dy)).powf(2.2);
        }
    }
    total / (N * N) as f32
}

/// The shaders' parameters (the HLSL constant buffer, the Vulkan push
/// constants): 128 bytes, the most push constants every Vulkan GPU takes.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Params {
    pub top_rect: [f32; 4],
    pub bottom_rect: [f32; 4],
    pub top_size: [f32; 2],
    pub bottom_size: [f32; 2],
    pub top_style: f32,
    pub bottom_style: f32,
    pub edge: f32,
    pub peak: f32,
    pub top_gain: f32,
    pub bottom_gain: f32,
    pub top_line: f32,
    pub bottom_line: f32,
    pub toast_rect: [f32; 4],
    pub stats_rect: [f32; 4],
    /// scRGB value of the overlay text's white.
    pub overlay_gain: f32,
    /// 1 to encode the output as HDR10 (BT.2020 primaries, PQ) instead of
    /// scRGB. Only Vulkan uses it.
    pub output_pq: f32,
    pub _pad: [f32; 2],
}

const _: () = assert!(size_of::<Params>() == 128);

/// Lay out the screens on an `out_w` x `out_h` output and work out each
/// one's filter and brightness. `overlays` are the message and stats text
/// sizes, when there is text.
#[allow(clippy::too_many_arguments)]
pub(crate) fn shader_params(
    frame: &HdrFrame,
    settings: &Settings,
    out_w: f32,
    out_h: f32,
    peak_nits: f32,
    bfi_gain: f32,
    overlays: [Option<(f32, f32)>; 2],
    show_overlays: bool,
    output_pq: bool,
) -> Params {
    let size = |p: &Option<Plane>| p.as_ref().map(|p| (p.width as f32, p.height as f32));
    // With split windows the bottom screen is in its own window, as in the Slint view.
    let placement = layout::compute(settings, out_w, out_h, size(&frame.top), size(&frame.bottom), settings.split_windows);

    // Same rules as the Slint filter, per screen (see `effective_style`).
    // Each screen is compensated for its own filter.
    let edge = settings.filter_strength.clamp(0.0, 100.0) / 100.0 * 0.6;
    let white = settings.hdr_brightness / SCRGB_NITS * bfi_gain;
    let screen = |p: Option<layout::Placement>, s: Option<(f32, f32)>| {
        let cell = match (p, s) {
            (Some(p), Some((w, h))) => (p.w / w).min(p.h / h),
            _ => 0.0,
        };
        let style = effective_style(settings.filter_style, cell);
        (style as f32, white / filter_mean(style, edge, cell), fine_line_width(cell))
    };
    let (top_style, top_gain, top_line) = screen(placement.top, size(&frame.top));
    let (bottom_style, bottom_gain, bottom_line) = screen(placement.bottom, size(&frame.bottom));

    let rect = |p: Option<layout::Placement>| p.map(|p| [p.x, p.y, p.w, p.h]).unwrap_or_default();
    // Text goes where the Slint window shows it: the message centred near
    // the top, stats in the top-left corner.
    let overlay_rect = |slot: usize, centred: bool| match overlays[slot] {
        Some((w, h)) if show_overlays => {
            let margin = (out_h * 0.012).round();
            let x = if centred { ((out_w - w) / 2.0).round() } else { margin };
            let y = if centred { (out_h * 0.05).round() } else { margin };
            [x, y, w, h]
        }
        _ => [0.0; 4],
    };
    Params {
        top_rect: rect(placement.top),
        bottom_rect: rect(placement.bottom),
        top_size: size(&frame.top).map(|(w, h)| [w, h]).unwrap_or_default(),
        bottom_size: size(&frame.bottom).map(|(w, h)| [w, h]).unwrap_or_default(),
        top_style,
        bottom_style,
        edge,
        peak: peak_nits / SCRGB_NITS,
        top_gain,
        bottom_gain,
        top_line,
        bottom_line,
        toast_rect: overlay_rect(0, true),
        stats_rect: overlay_rect(1, false),
        overlay_gain: settings.hdr_brightness / SCRGB_NITS,
        output_pq: if output_pq { 1.0 } else { 0.0 },
        _pad: [0.0; 2],
    }
}

/// A screen as RGBA (opaque) into `rgba`, reusing its allocation.
pub(crate) fn rgba_into(rgba: &mut Vec<u8>, plane: &Plane) {
    rgba.clear();
    rgba.reserve(plane.width * plane.height * 4);
    for px in plane.rgb.chunks_exact(3) {
        rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
    }
}

/// Sizes of the message and stats text, in pixels, for an output `out_h` high.
pub(crate) fn overlay_text_px(out_h: f32) -> [i32; 2] {
    [(out_h / 40.0).max(16.0) as i32, (out_h / 60.0).max(13.0) as i32]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_screens_get_thin_lines() {
        // The 0.4x bottom screen on a 4K side-by-side layout is ~2.9 pixels per 3DS pixel.
        assert_eq!(effective_style(1, 2.9), 2);
        assert_eq!(effective_style(3, 2.9), 4);
        assert_eq!(effective_style(2, 2.9), 2);
        assert_eq!(effective_style(1, 1.9), 0);
        assert_eq!(effective_style(1, 7.0), 1);
        assert!(filter_mean(4, 0.42, 2.9) < 1.0);
    }

    #[test]
    fn filter_mean_bounds() {
        assert_eq!(filter_mean(0, 0.5, 9.0), 1.0);
        let lcd = filter_mean(1, 0.18, 9.0);
        assert!(lcd > 0.6 && lcd < 0.9, "{lcd}");
        assert!(filter_mean(1, 0.36, 9.0) < lcd);
        assert!(filter_mean(3, 0.18, 9.0) > lcd);
    }

    #[test]
    fn fine_grid_lines_are_whole_pixels() {
        assert_eq!(fine_line_width(3.0), 1.0);
        assert_eq!(fine_line_width(7.27), 1.0);
        assert_eq!(fine_line_width(9.0), 2.0);
        // Thicker lines (relative to the pixel) let less light through.
        assert!(filter_mean(2, 0.42, 9.0) < filter_mean(2, 0.42, 7.27));
    }

    #[test]
    fn params_place_screens_and_text() {
        let frame = HdrFrame {
            top: Some(Plane { width: 400, height: 240, rgb: vec![0; 400 * 240 * 3] }),
            bottom: Some(Plane { width: 320, height: 240, rgb: vec![0; 320 * 240 * 3] }),
        };
        let settings = Settings::default();
        let p = shader_params(&frame, &settings, 1920.0, 1080.0, 1000.0, 1.0, [Some((200.0, 40.0)), None], true, false);
        assert!(p.top_rect[2] > 0.0 && p.bottom_rect[2] > 0.0);
        assert_eq!(p.top_size, [400.0, 240.0]);
        assert_eq!(p.toast_rect[2], 200.0);
        assert_eq!(p.stats_rect, [0.0; 4]);
        assert_eq!(p.peak, 1000.0 / SCRGB_NITS);
        // Over the preview, no text.
        let p = shader_params(&frame, &settings, 1920.0, 1080.0, 1000.0, 1.0, [Some((200.0, 40.0)), None], false, true);
        assert_eq!(p.toast_rect, [0.0; 4]);
        assert_eq!(p.output_pq, 1.0);
    }
}
