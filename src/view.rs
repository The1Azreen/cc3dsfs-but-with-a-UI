//! Crops and rotation applied to captured frames before display.
//! Crop table ported from `frontend.cpp`.

use slint::{Image, Rgb8Pixel, SharedPixelBuffer};

use crate::capture::frame::{BOT_WIDTH_3DS, Frame, HEIGHT_3DS, HEIGHT_DS, Plane, TOP_WIDTH_3DS, WIDTH_DS};

#[derive(Clone, Copy)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

const fn r(x: usize, y: usize, w: usize, h: usize) -> Rect {
    Rect { x, y, w, h }
}

const HIDDEN: Rect = r(0, 0, 0, 0);

pub struct Crop {
    pub name: &'static str,
    pub top: Rect,
    pub bottom: Rect,
    pub game_specific: bool,
}

const fn centered(outer_w: usize, outer_h: usize, w: usize, h: usize) -> Rect {
    r((outer_w - w) / 2, (outer_h - h) / 2, w, h)
}

const FULL_3DS_BOTTOM: Rect = r(0, 0, BOT_WIDTH_3DS, HEIGHT_3DS);
const NATIVE_DS_BOTTOM_ON_3DS: Rect = r((BOT_WIDTH_3DS - WIDTH_DS) / 2, HEIGHT_3DS - HEIGHT_DS, WIDTH_DS, HEIGHT_DS);

pub const CROPS_3DS: &[Crop] = &[
    Crop { name: "3DS", top: r(0, 0, TOP_WIDTH_3DS, HEIGHT_3DS), bottom: FULL_3DS_BOTTOM, game_specific: false },
    Crop { name: "16:10", top: centered(TOP_WIDTH_3DS, HEIGHT_3DS, 384, HEIGHT_3DS), bottom: FULL_3DS_BOTTOM, game_specific: false },
    Crop { name: "Scaled DS", top: centered(TOP_WIDTH_3DS, HEIGHT_3DS, 320, HEIGHT_3DS), bottom: FULL_3DS_BOTTOM, game_specific: false },
    Crop {
        name: "Native DS",
        top: r((TOP_WIDTH_3DS - WIDTH_DS) / 2, 0, WIDTH_DS, HEIGHT_DS),
        bottom: NATIVE_DS_BOTTOM_ON_3DS,
        game_specific: false,
    },
    Crop { name: "Scaled GBA", top: centered(TOP_WIDTH_3DS, HEIGHT_3DS, 360, 240), bottom: HIDDEN, game_specific: false },
    Crop { name: "Native GBA", top: centered(TOP_WIDTH_3DS, HEIGHT_3DS, 240, 160), bottom: HIDDEN, game_specific: false },
    Crop { name: "Scaled VC GB", top: centered(TOP_WIDTH_3DS, HEIGHT_3DS, 266, 240), bottom: HIDDEN, game_specific: false },
    Crop { name: "VC GB", top: centered(TOP_WIDTH_3DS, HEIGHT_3DS, 160, 144), bottom: HIDDEN, game_specific: false },
    Crop { name: "Scaled SNES", top: centered(TOP_WIDTH_3DS, HEIGHT_3DS, 284, 224), bottom: HIDDEN, game_specific: false },
    Crop { name: "VC SNES", top: centered(TOP_WIDTH_3DS, HEIGHT_3DS, 256, 224), bottom: HIDDEN, game_specific: false },
    Crop { name: "VC NES", top: centered(TOP_WIDTH_3DS, HEIGHT_3DS, 256, 240), bottom: HIDDEN, game_specific: false },
    Crop {
        name: "Scaled Pokémon DS",
        top: r((TOP_WIDTH_3DS - 320 + 6) / 2, 3, 320 - 6, HEIGHT_3DS - 6),
        bottom: FULL_3DS_BOTTOM,
        game_specific: true,
    },
    Crop {
        name: "Native Pokémon DS",
        top: r((TOP_WIDTH_3DS - WIDTH_DS + 2) / 2, 1, WIDTH_DS - 2, HEIGHT_DS - 2),
        bottom: NATIVE_DS_BOTTOM_ON_3DS,
        game_specific: true,
    },
    Crop {
        name: "Scaled PMD:BRT",
        top: centered(TOP_WIDTH_3DS, HEIGHT_3DS, 320, HEIGHT_3DS),
        bottom: r(3, 0, BOT_WIDTH_3DS - 3, HEIGHT_3DS),
        game_specific: true,
    },
    Crop {
        name: "Native PMD:BRT",
        top: r((TOP_WIDTH_3DS - WIDTH_DS) / 2, 0, WIDTH_DS, HEIGHT_DS),
        bottom: r((BOT_WIDTH_3DS - WIDTH_DS + 2) / 2, HEIGHT_3DS - HEIGHT_DS, WIDTH_DS - 1, HEIGHT_DS),
        game_specific: true,
    },
    Crop {
        name: "Scaled PMD:RRT",
        top: r((TOP_WIDTH_3DS - 360 + 6) / 2, 0, 360 - 3, 240),
        bottom: HIDDEN,
        game_specific: true,
    },
    Crop {
        name: "Native PMD:RRT",
        top: r((TOP_WIDTH_3DS - 240 + 2) / 2, (HEIGHT_3DS - 160) / 2, 240 - 1, 160),
        bottom: HIDDEN,
        game_specific: true,
    },
];

pub const CROPS_DS: &[Crop] = &[
    Crop { name: "DS", top: r(0, 0, WIDTH_DS, HEIGHT_DS), bottom: r(0, 0, WIDTH_DS, HEIGHT_DS), game_specific: false },
    Crop { name: "Top GBA", top: centered(WIDTH_DS, HEIGHT_DS, 240, 160), bottom: HIDDEN, game_specific: false },
    Crop { name: "Bottom GBA", top: HIDDEN, bottom: centered(WIDTH_DS, HEIGHT_DS, 240, 160), game_specific: false },
    Crop {
        name: "Pokémon DS",
        top: r(1, 1, WIDTH_DS - 2, HEIGHT_DS - 2),
        bottom: r(0, 0, WIDTH_DS, HEIGHT_DS),
        game_specific: true,
    },
    Crop { name: "PMD:BRT", top: r(0, 0, WIDTH_DS, HEIGHT_DS), bottom: r(1, 0, WIDTH_DS - 1, HEIGHT_DS), game_specific: true },
    Crop {
        name: "Top PMD:RRT",
        top: r((WIDTH_DS - 240 + 2) / 2, (HEIGHT_DS - 160) / 2, 240 - 1, 160),
        bottom: HIDDEN,
        game_specific: true,
    },
    Crop {
        name: "Bottom PMD:RRT",
        top: HIDDEN,
        bottom: r((WIDTH_DS - 240 + 2) / 2, (HEIGHT_DS - 160) / 2, 240 - 1, 160),
        game_specific: true,
    },
];

/// The crops offered for a console, honouring the "game crops" toggle.
pub fn crops(is_3ds: bool, game_crops: bool) -> Vec<&'static Crop> {
    let table = if is_3ds { CROPS_3DS } else { CROPS_DS };
    table.iter().filter(|c| game_crops || !c.game_specific).collect()
}

pub fn crop_for(is_3ds: bool, game_crops: bool, index: i32) -> &'static Crop {
    let list = crops(is_3ds, game_crops);
    list.get(index.max(0) as usize).copied().unwrap_or(list[0])
}

/// Builds a `w`×`h` image (before rotation) from `pixel(x, y)`, rotated
/// clockwise by `rotation` degrees, in one pass with one allocation.
#[inline]
fn build(w: usize, h: usize, rotation: i32, pixel: impl Fn(usize, usize) -> [u8; 3]) -> Plane {
    let rot = rotation.rem_euclid(360) / 90;
    let (out_w, out_h) = if rot % 2 == 1 { (h, w) } else { (w, h) };
    let mut dst = vec![0u8; out_w * out_h * 3];
    if rot == 0 {
        // The common case: rows in order, no index math per pixel.
        for (y, row) in dst.chunks_exact_mut(w * 3).enumerate() {
            for (x, d) in row.chunks_exact_mut(3).enumerate() {
                d.copy_from_slice(&pixel(x, y));
            }
        }
    } else {
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = match rot {
                    1 => (h - 1 - y, x),
                    2 => (w - 1 - x, h - 1 - y),
                    _ => (y, w - 1 - x),
                };
                let d = (dy * out_w + dx) * 3;
                dst[d..d + 3].copy_from_slice(&pixel(x, y));
            }
        }
    }
    Plane { width: out_w, height: out_h, rgb: dst }
}

#[inline]
fn px(plane: &Plane, x: usize, y: usize) -> [u8; 3] {
    let i = (y * plane.width + x) * 3;
    [plane.rgb[i], plane.rgb[i + 1], plane.rgb[i + 2]]
}

/// Crop then rotate (clockwise, in degrees). The rotation test checks `build` with it.
#[cfg(test)]
pub fn transform_plane(plane: &Plane, crop: Rect, rotation: i32) -> Option<Plane> {
    if crop.w == 0 || crop.h == 0 {
        return None;
    }
    Some(build(crop.w, crop.h, rotation, |x, y| px(plane, crop.x + x, crop.y + y)))
}

pub fn plane_to_image(plane: &Plane) -> Image {
    let buf = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(&plane.rgb, plane.width as u32, plane.height as u32);
    Image::from_rgb8(buf)
}

/// Glasses colours for the anaglyph mode (`Settings::anaglyph_style`).
/// The first lens colour goes over the left eye.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Anaglyph {
    RedCyan,
    RedCyanGrey,
    GreenMagenta,
    AmberBlue,
    /// Red/cyan without colour mixing: the left eye's red and the right eye's
    /// green and blue go straight through. Brightest colours, more ghosting.
    RedCyanColour,
}

impl Anaglyph {
    pub fn from_i32(style: i32) -> Self {
        match style {
            1 => Self::RedCyanGrey,
            2 => Self::GreenMagenta,
            3 => Self::AmberBlue,
            4 => Self::RedCyanColour,
            _ => Self::RedCyan,
        }
    }

    /// Left-eye and right-eye matrices. Rows: output R, G, B. Columns:
    /// input R, G, B. Scaled by 1024. The colour ones are Eric Dubois'
    /// least-squares matrices, which ghost less and keep more colour than
    /// copying channels across; the grey one sends each eye's brightness
    /// through its own lens.
    fn matrices(self) -> ([[i32; 3]; 3], [[i32; 3]; 3]) {
        const LUMA: [i32; 3] = [306, 601, 117];
        match self {
            Self::RedCyan => (
                [[467, 512, 180], [-41, -39, -16], [-15, -22, -5]],
                [[-44, -90, -2], [387, 752, -18], [-74, -116, 1255]],
            ),
            Self::RedCyanGrey => ([LUMA, [0; 3], [0; 3]], [[0; 3], LUMA, LUMA]),
            Self::RedCyanColour => ([[1024, 0, 0], [0; 3], [0; 3]], [[0; 3], [0, 1024, 0], [0, 0, 1024]]),
            Self::GreenMagenta => (
                [[-63, -162, -40], [291, 684, 146], [-15, -28, 22]],
                [[542, 722, 25], [-16, -15, -67], [9, 77, 960]],
            ),
            Self::AmberBlue => (
                [[1087, -210, 306], [-27, 930, 70], [-39, -177, 23]],
                [[-16, -126, -17], [6, 63, -17], [96, 189, 933]],
            ),
        }
    }
}

/// One anaglyph pixel from the left and right eye's pixels.
#[inline]
fn anaglyph_px(m: &([[i32; 3]; 3], [[i32; 3]; 3]), l: [u8; 3], r: [u8; 3]) -> [u8; 3] {
    let (ml, mr) = m;
    let (l, r) = ([l[0] as i32, l[1] as i32, l[2] as i32], [r[0] as i32, r[1] as i32, r[2] as i32]);
    let mut out = [0u8; 3];
    for c in 0..3 {
        let v = ml[c][0] * l[0] + ml[c][1] * l[1] + ml[c][2] * l[2] + mr[c][0] * r[0] + mr[c][1] * r[1] + mr[c][2] * r[2];
        out[c] = ((v + 512) >> 10).clamp(0, 255) as u8;
    }
    out
}

/// Colour correction (`Settings::color_correction`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ColorCorrection {
    Off,
    /// The GBA's washed-out LCD, for GBA and Virtual Console games, which the
    /// 3DS shows with the raw, oversaturated colours. Pokefan531's GBA
    /// colour matrix, applied in linear light (gamma 2.2).
    Gba,
}

impl ColorCorrection {
    pub fn from_i32(mode: i32) -> Self {
        if mode == 1 { Self::Gba } else { Self::Off }
    }
}

struct GbaTables {
    to_linear: [f32; 256],
    to_srgb: Vec<u8>,
}

const SRGB_STEPS: usize = 4096;

fn gba_tables() -> &'static GbaTables {
    static TABLES: std::sync::OnceLock<GbaTables> = std::sync::OnceLock::new();
    TABLES.get_or_init(|| GbaTables {
        to_linear: std::array::from_fn(|i| (i as f32 / 255.0).powf(2.2)),
        to_srgb: (0..SRGB_STEPS).map(|i| ((i as f32 / (SRGB_STEPS - 1) as f32).powf(1.0 / 2.2) * 255.0).round() as u8).collect(),
    })
}

#[inline]
fn gba_px(t: &GbaTables, p: [u8; 3]) -> [u8; 3] {
    const M: [[f32; 3]; 3] = [[0.82, 0.24, -0.06], [0.125, 0.665, 0.21], [0.195, 0.075, 0.73]];
    let lin = [t.to_linear[p[0] as usize], t.to_linear[p[1] as usize], t.to_linear[p[2] as usize]];
    let mut out = [0u8; 3];
    for c in 0..3 {
        let v = (M[c][0] * lin[0] + M[c][1] * lin[1] + M[c][2] * lin[2]).clamp(0.0, 1.0);
        out[c] = t.to_srgb[(v * (SRGB_STEPS - 1) as f32).round() as usize];
    }
    out
}

/// How a 3D top screen is shown (`Settings::mode_3d`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode3d {
    LeftEye,
    SideBySide,
    Anaglyph,
    /// Alternate screen rows for each eye, for passive (polarised) 3D
    /// displays. Built at the exact on-screen size so each row lands on one
    /// display row.
    Interleaved,
}

impl Mode3d {
    pub fn from_i32(mode: i32) -> Self {
        match mode {
            1 => Self::SideBySide,
            2 => Self::Anaglyph,
            3 => Self::Interleaved,
            _ => Self::LeftEye,
        }
    }
}

/// Whether the board should send the 3D stream: only when 3D is on and the
/// right eye is actually shown. "Left eye only" gets the 2D stream instead,
/// which is a third smaller and needs no right-eye decoding.
pub fn capture_3d_needed(s: &crate::settings::Settings) -> bool {
    s.enable_3d && (Mode3d::from_i32(s.mode_3d) != Mode3d::LeftEye || s.swap_eyes)
}

/// The top screen's exact size on the display, in physical pixels, for the
/// row-interleaved mode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Interleave {
    pub width: usize,
    pub height: usize,
    /// Whether the image's first row is an even display row, which shows the left eye.
    pub first_row_left: bool,
}

/// Everything about how a frame is turned into the shown screens.
#[derive(Clone, Copy, Debug)]
pub struct RenderOptions {
    pub top_rotation: i32,
    pub bottom_rotation: i32,
    pub mode_3d: Mode3d,
    /// Treat the right eye as the left (cyan/red glasses, or a side-by-side
    /// display that expects the right eye first).
    pub swap_eyes: bool,
    pub anaglyph: Anaglyph,
    /// Source pixels each eye's image moves outwards (positive: further away).
    pub depth_shift: i32,
    /// Side by side squeezed into one normal-width image.
    pub sbs_half: bool,
    /// Side by side with the bottom screen under the top one in each eye.
    pub sbs_bottom: bool,
    /// Gap between the screens in each eye, in source pixels.
    pub gap: usize,
    /// Where the top screen lands on the display. Without it the
    /// row-interleaved mode shows the left eye only.
    pub interleave: Option<Interleave>,
    pub color: ColorCorrection,
}

impl RenderOptions {
    pub fn from_settings(s: &crate::settings::Settings) -> Self {
        Self {
            top_rotation: s.top_rotation + crate::layout::tate_degrees(s),
            bottom_rotation: s.bottom_rotation + crate::layout::tate_degrees(s),
            mode_3d: Mode3d::from_i32(s.mode_3d),
            swap_eyes: s.swap_eyes,
            anaglyph: Anaglyph::from_i32(s.anaglyph_style),
            depth_shift: s.depth_shift,
            sbs_half: s.sbs_half,
            sbs_bottom: s.sbs_bottom,
            gap: s.separator.max(0) as usize,
            interleave: None,
            color: ColorCorrection::from_i32(s.color_correction),
        }
    }
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self::from_settings(&crate::settings::Settings::default())
    }
}

/// The two screens as shown: cropped, rotated, 3D eyes combined.
pub struct Screens {
    pub top: Option<Plane>,
    pub bottom: Option<Plane>,
    /// The top screen's size for layout, when `top` is built at display
    /// resolution (row-interleaved 3D) instead of source resolution.
    pub top_layout_size: Option<(usize, usize)>,
}

/// Scales both eyes to `il`'s size (nearest pixel) and takes alternate rows
/// from each. Rows repeating the one two above are copied instead of rebuilt.
fn interleave(l: &Plane, r: &Plane, il: Interleave) -> Plane {
    let (w, h) = (il.width, il.height);
    let (sw, sh) = (l.width, l.height);
    let xmap: Vec<usize> = (0..w).map(|x| (x * sw / w).min(sw - 1) * 3).collect();
    let mut dst = vec![0u8; w * h * 3];
    let row = w * 3;
    let src_y = |y: usize| (y * sh / h).min(sh - 1);
    for y in 0..h {
        let sy = src_y(y);
        if y >= 2 && src_y(y - 2) == sy {
            dst.copy_within((y - 2) * row..(y - 1) * row, y * row);
            continue;
        }
        let eye = if (y % 2 == 0) == il.first_row_left { l } else { r };
        let src = &eye.rgb[sy * sw * 3..(sy + 1) * sw * 3];
        for (d, &sx) in dst[y * row..(y + 1) * row].chunks_exact_mut(3).zip(&xmap) {
            d.copy_from_slice(&src[sx..sx + 3]);
        }
    }
    Plane { width: w, height: h, rgb: dst }
}

/// Crops, combines the 3D eyes, corrects colour and rotates, in a single
/// pass per screen.
pub fn render(frame: &Frame, crop: &Crop, o: &RenderOptions) -> Screens {
    let gba = (o.color == ColorCorrection::Gba).then(gba_tables);
    let fix = |p: [u8; 3]| match gba {
        Some(t) => gba_px(t, p),
        None => p,
    };
    let screen = |plane: &Plane, c: Rect, rotation: i32| {
        (c.w > 0 && c.h > 0).then(|| build(c.w, c.h, rotation, |x, y| fix(px(plane, c.x + x, c.y + y))))
    };
    let c = crop.top;
    let top = match &frame.top_right {
        Some(right) if o.mode_3d != Mode3d::LeftEye && c.w > 0 && c.h > 0 => {
            let (l, r) = if o.swap_eyes { (right, &frame.top) } else { (&frame.top, right) };
            // Each eye's image moves outwards by the depth shift; the edge
            // column repeats where it runs out.
            let max_x = c.w as i32 - 1;
            let d = o.depth_shift;
            let left = |x: usize, y: usize| px(l, c.x + (x as i32 + d).clamp(0, max_x) as usize, c.y + y);
            let right = |x: usize, y: usize| px(r, c.x + (x as i32 - d).clamp(0, max_x) as usize, c.y + y);
            if o.mode_3d == Mode3d::Interleaved {
                let bottom = screen(&frame.bottom, crop.bottom, o.bottom_rotation);
                let Some(il) = o.interleave.filter(|il| il.width > 0 && il.height > 0 && il.width <= 16384 && il.height <= 16384) else {
                    return Screens { top: screen(l, c, o.top_rotation), bottom, top_layout_size: None };
                };
                let lp = build(c.w, c.h, o.top_rotation, |x, y| fix(left(x, y)));
                let rp = build(c.w, c.h, o.top_rotation, |x, y| fix(right(x, y)));
                let size = (lp.width, lp.height);
                return Screens { top: Some(interleave(&lp, &rp, il)), bottom, top_layout_size: Some(size) };
            }
            if o.mode_3d == Mode3d::SideBySide {
                let cb = crop.bottom;
                let with_bottom = o.sbs_bottom && cb.w > 0 && cb.h > 0;
                // One eye's picture: the top screen, plus the bottom screen
                // under it (flat, identical in both eyes) for VR.
                let (eye_w, eye_h) = if with_bottom { (c.w.max(cb.w), c.h + o.gap + cb.h) } else { (c.w, c.h) };
                let (top_x, bot_x) = ((eye_w - c.w) / 2, (eye_w - cb.w.min(eye_w)) / 2);
                let eye = |is_left: bool, x: usize, y: usize| -> [u8; 3] {
                    if y < c.h {
                        if x < top_x || x >= top_x + c.w {
                            return [0; 3];
                        }
                        fix(if is_left { left(x - top_x, y) } else { right(x - top_x, y) })
                    } else if y >= c.h + o.gap && x >= bot_x && x < bot_x + cb.w {
                        fix(px(&frame.bottom, cb.x + x - bot_x, cb.y + y - c.h - o.gap))
                    } else {
                        [0; 3]
                    }
                };
                let screens = if o.sbs_half {
                    // Each eye squeezed to half width, averaging neighbouring pixels.
                    let half_l = eye_w / 2;
                    let half_r = eye_w - half_l;
                    let squeezed = move |is_left: bool, x: usize, half: usize, y: usize| {
                        let sx = x * eye_w / half;
                        let (a, b) = (eye(is_left, sx, y), eye(is_left, (sx + 1).min(eye_w - 1), y));
                        [0, 1, 2].map(|i| ((a[i] as u16 + b[i] as u16 + 1) / 2) as u8)
                    };
                    build(eye_w, eye_h, o.top_rotation, |x, y| if x < half_l { squeezed(true, x, half_l, y) } else { squeezed(false, x - half_l, half_r, y) })
                } else {
                    build(eye_w * 2, eye_h, o.top_rotation, |x, y| if x < eye_w { eye(true, x, y) } else { eye(false, x - eye_w, y) })
                };
                // The bottom screen is already in each eye.
                let bottom = if with_bottom { None } else { screen(&frame.bottom, cb, o.bottom_rotation) };
                return Screens { top: Some(screens), bottom, top_layout_size: None };
            }
            Some({
                let m = o.anaglyph.matrices();
                build(c.w, c.h, o.top_rotation, |x, y| anaglyph_px(&m, fix(left(x, y)), fix(right(x, y))))
            })
        }
        Some(right) if o.swap_eyes => screen(right, c, o.top_rotation),
        _ => screen(&frame.top, c, o.top_rotation),
    };
    Screens { top, bottom: screen(&frame.bottom, crop.bottom, o.bottom_rotation), top_layout_size: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: usize, h: usize, px: [u8; 3]) -> Plane {
        Plane { width: w, height: h, rgb: px.repeat(w * h) }
    }

    fn frame_3d(left: [u8; 3], right: [u8; 3]) -> Frame {
        Frame {
            is_3ds: true,
            top: solid(TOP_WIDTH_3DS, HEIGHT_3DS, left),
            top_right: Some(solid(TOP_WIDTH_3DS, HEIGHT_3DS, right)),
            bottom: solid(BOT_WIDTH_3DS, HEIGHT_3DS, [0; 3]),
        }
    }

    fn opts(mode_3d: Mode3d, swap_eyes: bool) -> RenderOptions {
        RenderOptions { mode_3d, swap_eyes, ..RenderOptions::default() }
    }

    #[test]
    fn anaglyph_sends_left_eye_to_red_and_right_eye_to_cyan() {
        let m = Anaglyph::RedCyan.matrices();
        assert_eq!(anaglyph_px(&m, [255; 3], [0; 3]), [255, 0, 0]);
        assert_eq!(anaglyph_px(&m, [0; 3], [255; 3]), [0, 255, 255]);
        let out = anaglyph_px(&m, [255, 0, 0], [0; 3]);
        assert!(out[0] > 100 && out[1] == 0 && out[2] == 0, "{out:?}");
    }

    #[test]
    fn other_glasses_send_each_eye_through_its_lens() {
        let grey = Anaglyph::RedCyanGrey.matrices();
        assert_eq!(anaglyph_px(&grey, [255; 3], [0; 3]), [255, 0, 0]);
        assert_eq!(anaglyph_px(&grey, [0; 3], [255; 3]), [0, 255, 255]);
        // Green/magenta: left eye mostly green, right eye red and blue.
        let gm = Anaglyph::GreenMagenta.matrices();
        let l = anaglyph_px(&gm, [255; 3], [0; 3]);
        let r = anaglyph_px(&gm, [0; 3], [255; 3]);
        assert!(l[1] > 200 && l[0] == 0 && l[2] < 10, "{l:?}");
        assert!(r[0] > 200 && r[2] > 200 && r[1] == 0, "{r:?}");
        // Amber/blue: left eye red and green, right eye blue.
        // Full-colour red/cyan passes each eye's channels straight through.
        let full = Anaglyph::RedCyanColour.matrices();
        assert_eq!(anaglyph_px(&full, [200, 10, 20], [30, 150, 90]), [200, 150, 90]);
        assert_eq!(Anaglyph::from_i32(4), Anaglyph::RedCyanColour);
        let ab = Anaglyph::AmberBlue.matrices();
        let l = anaglyph_px(&ab, [255; 3], [0; 3]);
        let r = anaglyph_px(&ab, [0; 3], [255; 3]);
        assert!(l[0] > 200 && l[1] > 200 && l[2] < 10, "{l:?}");
        assert!(r[2] > 200 && r[0] == 0 && r[1] < 20, "{r:?}");
    }

    #[test]
    fn modes_keep_expected_sizes() {
        let frame = frame_3d([10; 3], [20; 3]);
        let o = RenderOptions { top_rotation: 90, ..opts(Mode3d::Anaglyph, false) };
        let top = render(&frame, &CROPS_3DS[0], &o).top.unwrap();
        assert_eq!((top.width, top.height), (HEIGHT_3DS, TOP_WIDTH_3DS));
        let sbs = render(&frame, &CROPS_3DS[0], &opts(Mode3d::SideBySide, false)).top.unwrap();
        assert_eq!(sbs.width, TOP_WIDTH_3DS * 2);
    }

    #[test]
    fn half_sbs_squeezes_both_eyes_into_one_width() {
        let frame = frame_3d([200; 3], [40; 3]);
        let o = RenderOptions { sbs_half: true, ..opts(Mode3d::SideBySide, false) };
        let s = render(&frame, &CROPS_3DS[0], &o);
        let top = s.top.unwrap();
        assert_eq!((top.width, top.height), (TOP_WIDTH_3DS, HEIGHT_3DS));
        assert_eq!(px(&top, 0, 0), [200; 3]);
        assert_eq!(px(&top, TOP_WIDTH_3DS / 2, 0), [40; 3]);
        assert!(s.bottom.is_some());
    }

    #[test]
    fn vr_puts_the_bottom_screen_in_each_eye() {
        let mut frame = frame_3d([200; 3], [40; 3]);
        frame.bottom = solid(BOT_WIDTH_3DS, HEIGHT_3DS, [99; 3]);
        let o = RenderOptions { sbs_bottom: true, gap: 4, ..opts(Mode3d::SideBySide, false) };
        let s = render(&frame, &CROPS_3DS[0], &o);
        assert!(s.bottom.is_none(), "bottom screen is drawn inside each eye");
        let top = s.top.unwrap();
        assert_eq!((top.width, top.height), (TOP_WIDTH_3DS * 2, HEIGHT_3DS * 2 + 4));
        let bx = (TOP_WIDTH_3DS - BOT_WIDTH_3DS) / 2;
        let by = HEIGHT_3DS + 4;
        // Bottom screen centred under each eye, black around it and in the gap.
        assert_eq!(px(&top, bx, by), [99; 3]);
        assert_eq!(px(&top, TOP_WIDTH_3DS + bx, by), [99; 3]);
        assert_eq!(px(&top, bx - 1, by), [0; 3]);
        assert_eq!(px(&top, bx, HEIGHT_3DS + 1), [0; 3]);
        assert_eq!(px(&top, TOP_WIDTH_3DS + 5, 5), [40; 3]);

        let half = RenderOptions { sbs_half: true, ..o };
        let top = render(&frame, &CROPS_3DS[0], &half).top.unwrap();
        assert_eq!((top.width, top.height), (TOP_WIDTH_3DS, HEIGHT_3DS * 2 + 4));
        assert_eq!(px(&top, TOP_WIDTH_3DS / 2 + bx / 2 + 2, by + 2), [99; 3]);
    }

    #[test]
    fn interleaved_alternates_eyes_at_display_size() {
        let frame = frame_3d([200; 3], [40; 3]);
        let il = Interleave { width: 1000, height: 600, first_row_left: true };
        let o = RenderOptions { interleave: Some(il), ..opts(Mode3d::Interleaved, false) };
        let s = render(&frame, &CROPS_3DS[0], &o);
        assert_eq!(s.top_layout_size, Some((TOP_WIDTH_3DS, HEIGHT_3DS)));
        let top = s.top.unwrap();
        assert_eq!((top.width, top.height), (1000, 600));
        for y in 0..600 {
            let want = if y % 2 == 0 { [200; 3] } else { [40; 3] };
            assert_eq!(px(&top, 999, y), want, "row {y}");
        }
        // Odd starting row: the first row is the right eye.
        let o = RenderOptions { interleave: Some(Interleave { first_row_left: false, ..il }), ..o };
        assert_eq!(px(render(&frame, &CROPS_3DS[0], &o).top.as_ref().unwrap(), 0, 0), [40; 3]);
        // Without a display size it falls back to the left eye at source size.
        let o = RenderOptions { interleave: None, ..o };
        let s = render(&frame, &CROPS_3DS[0], &o);
        assert_eq!((s.top.as_ref().unwrap().width, s.top_layout_size), (TOP_WIDTH_3DS, None));
    }

    /// Row-interleave speed; run with `cargo test --release -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_interleave() {
        let frame = frame_3d([200; 3], [40; 3]);
        for (w, h) in [(1800, 1080), (3600, 2160)] {
            let il = Interleave { width: w, height: h, first_row_left: true };
            let o = RenderOptions { interleave: Some(il), ..opts(Mode3d::Interleaved, false) };
            let n = 100;
            let t = std::time::Instant::now();
            for _ in 0..n {
                std::hint::black_box(render(&frame, &CROPS_3DS[0], &o));
            }
            println!("interleave {w}x{h}: {:?}", t.elapsed() / n);
        }
    }

    #[test]
    fn swap_eyes_swaps_sides_and_colours() {
        let frame = frame_3d([255; 3], [0; 3]);
        let sbs = render(&frame, &CROPS_3DS[0], &opts(Mode3d::SideBySide, true)).top.unwrap();
        assert_eq!(px(&sbs, 0, 0), [0; 3]);
        assert_eq!(px(&sbs, TOP_WIDTH_3DS, 0), [255; 3]);
        let ana = render(&frame, &CROPS_3DS[0], &opts(Mode3d::Anaglyph, true)).top.unwrap();
        assert_eq!(px(&ana, 0, 0), [0, 255, 255]);
        let left = render(&frame, &CROPS_3DS[0], &opts(Mode3d::LeftEye, true)).top.unwrap();
        assert_eq!(px(&left, 5, 5), [0; 3]);
    }

    #[test]
    fn depth_shift_moves_eyes_apart() {
        // A one-pixel white column at x = 10 in both eyes.
        let mut frame = frame_3d([0; 3], [0; 3]);
        for plane in [&mut frame.top, frame.top_right.as_mut().unwrap()] {
            for y in 0..HEIGHT_3DS {
                let i = (y * TOP_WIDTH_3DS + 10) * 3;
                plane.rgb[i..i + 3].copy_from_slice(&[255; 3]);
            }
        }
        let o = RenderOptions { depth_shift: 2, ..opts(Mode3d::SideBySide, false) };
        let sbs = render(&frame, &CROPS_3DS[0], &o).top.unwrap();
        // Left eye's column moves left, right eye's moves right.
        assert_eq!(px(&sbs, 8, 0), [255; 3]);
        assert_eq!(px(&sbs, TOP_WIDTH_3DS + 12, 0), [255; 3]);
        assert_eq!(px(&sbs, 10, 0), [0; 3]);
    }

    #[test]
    fn gba_correction_keeps_white_and_desaturates() {
        let t = gba_tables();
        assert_eq!(gba_px(t, [255; 3]), [255; 3]);
        assert_eq!(gba_px(t, [0; 3]), [0; 3]);
        let red = gba_px(t, [255, 0, 0]);
        assert!(red[0] > 200 && red[1] > 50 && red[2] > 80, "{red:?}");
        let frame = frame_3d([255, 0, 0], [0; 3]);
        let o = RenderOptions { color: ColorCorrection::Gba, ..RenderOptions::default() };
        assert_eq!(px(render(&frame, &CROPS_3DS[0], &o).top.as_ref().unwrap(), 0, 0), red);
    }

    /// The fused pass gives the same pixels as cropping, then rotating, step by step.
    #[test]
    fn rotation_matches_reference() {
        let mut plane = solid(5, 3, [0; 3]);
        for (i, b) in plane.rgb.iter_mut().enumerate() {
            *b = i as u8;
        }
        let crop = r(1, 1, 3, 2);
        for rot in [0, 90, 180, 270] {
            let out = transform_plane(&plane, crop, rot).unwrap();
            let (w, h) = (crop.w, crop.h);
            for y in 0..h {
                for x in 0..w {
                    let (dx, dy) = match rot / 90 {
                        0 => (x, y),
                        1 => (h - 1 - y, x),
                        2 => (w - 1 - x, h - 1 - y),
                        _ => (y, w - 1 - x),
                    };
                    assert_eq!(px(&out, dx, dy), px(&plane, crop.x + x, crop.y + y), "rot {rot}");
                }
            }
        }
    }
}
