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

/// Crop then rotate (clockwise, in degrees).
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

/// One red/cyan anaglyph pixel, red lens over the left eye. Uses Eric
/// Dubois' least-squares matrices, which ghost less and keep more colour
/// than putting the left eye's red next to the right eye's green and blue.
#[inline]
fn anaglyph_px(l: [u8; 3], r: [u8; 3]) -> [u8; 3] {
    // Rows: output R, G, B. Columns: input R, G, B. Scaled by 1024.
    const L: [[i32; 3]; 3] = [[467, 512, 180], [-41, -39, -16], [-15, -22, -5]];
    const R: [[i32; 3]; 3] = [[-44, -90, -2], [387, 752, -18], [-74, -116, 1255]];
    let (l, r) = ([l[0] as i32, l[1] as i32, l[2] as i32], [r[0] as i32, r[1] as i32, r[2] as i32]);
    let mut out = [0u8; 3];
    for c in 0..3 {
        let v = L[c][0] * l[0] + L[c][1] * l[1] + L[c][2] * l[2] + R[c][0] * r[0] + R[c][1] * r[1] + R[c][2] * r[2];
        out[c] = ((v + 512) >> 10).clamp(0, 255) as u8;
    }
    out
}

/// How a 3D top screen is shown (`Settings::mode_3d`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode3d {
    LeftEye,
    SideBySide,
    Anaglyph,
}

impl Mode3d {
    pub fn from_i32(mode: i32) -> Self {
        match mode {
            1 => Self::SideBySide,
            2 => Self::Anaglyph,
            _ => Self::LeftEye,
        }
    }
}

/// The two screens as shown: cropped, rotated, 3D eyes combined.
pub struct Screens {
    pub top: Option<Plane>,
    pub bottom: Option<Plane>,
}

/// Crops, combines the 3D eyes and rotates in a single pass per screen.
/// `swap_eyes` treats the right eye as the left (for cyan/red glasses, or a
/// side-by-side display that expects right eye first).
pub fn render(frame: &Frame, crop: &Crop, top_rotation: i32, bottom_rotation: i32, mode_3d: Mode3d, swap_eyes: bool) -> Screens {
    let c = crop.top;
    let top = match &frame.top_right {
        Some(right) if c.w > 0 && c.h > 0 => {
            let (l, r) = if swap_eyes { (right, &frame.top) } else { (&frame.top, right) };
            Some(match mode_3d {
                Mode3d::LeftEye => build(c.w, c.h, top_rotation, |x, y| px(l, c.x + x, c.y + y)),
                Mode3d::SideBySide => build(c.w * 2, c.h, top_rotation, |x, y| {
                    if x < c.w { px(l, c.x + x, c.y + y) } else { px(r, c.x + x - c.w, c.y + y) }
                }),
                Mode3d::Anaglyph => {
                    build(c.w, c.h, top_rotation, |x, y| anaglyph_px(px(l, c.x + x, c.y + y), px(r, c.x + x, c.y + y)))
                }
            })
        }
        _ => transform_plane(&frame.top, c, top_rotation),
    };
    Screens { top, bottom: transform_plane(&frame.bottom, crop.bottom, bottom_rotation) }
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

    #[test]
    fn anaglyph_sends_left_eye_to_red_and_right_eye_to_cyan() {
        assert_eq!(anaglyph_px([255; 3], [0; 3]), [255, 0, 0]);
        assert_eq!(anaglyph_px([0; 3], [255; 3]), [0, 255, 255]);
        let out = anaglyph_px([255, 0, 0], [0; 3]);
        assert!(out[0] > 100 && out[1] == 0 && out[2] == 0, "{out:?}");
    }

    #[test]
    fn modes_keep_expected_sizes() {
        let frame = frame_3d([10; 3], [20; 3]);
        let top = render(&frame, &CROPS_3DS[0], 90, 0, Mode3d::Anaglyph, false).top.unwrap();
        assert_eq!((top.width, top.height), (HEIGHT_3DS, TOP_WIDTH_3DS));
        let sbs = render(&frame, &CROPS_3DS[0], 0, 0, Mode3d::SideBySide, false).top.unwrap();
        assert_eq!(sbs.width, TOP_WIDTH_3DS * 2);
    }

    #[test]
    fn swap_eyes_swaps_sides_and_colours() {
        let frame = frame_3d([255; 3], [0; 3]);
        let sbs = render(&frame, &CROPS_3DS[0], 0, 0, Mode3d::SideBySide, true).top.unwrap();
        assert_eq!(px(&sbs, 0, 0), [0; 3]);
        assert_eq!(px(&sbs, TOP_WIDTH_3DS, 0), [255; 3]);
        let ana = render(&frame, &CROPS_3DS[0], 0, 0, Mode3d::Anaglyph, true).top.unwrap();
        assert_eq!(px(&ana, 0, 0), [0, 255, 255]);
        let left = render(&frame, &CROPS_3DS[0], 0, 0, Mode3d::LeftEye, true).top.unwrap();
        assert_eq!(px(&left, 5, 5), [0; 3]);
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
