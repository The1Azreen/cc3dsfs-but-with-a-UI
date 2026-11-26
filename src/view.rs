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

/// Crop then rotate (clockwise, in degrees).
pub fn transform_plane(plane: &Plane, crop: Rect, rotation: i32) -> Option<Plane> {
    if crop.w == 0 || crop.h == 0 {
        return None;
    }
    let rot = rotation.rem_euclid(360) / 90;
    let (out_w, out_h) = if rot % 2 == 1 { (crop.h, crop.w) } else { (crop.w, crop.h) };
    let mut dst = vec![0u8; out_w * out_h * 3];
    for y in 0..crop.h {
        let src_row = ((crop.y + y) * plane.width + crop.x) * 3;
        for x in 0..crop.w {
            let (dx, dy) = match rot {
                0 => (x, y),
                1 => (crop.h - 1 - y, x),
                2 => (crop.w - 1 - x, crop.h - 1 - y),
                _ => (y, crop.w - 1 - x),
            };
            let s = src_row + x * 3;
            let d = (dy * out_w + dx) * 3;
            dst[d..d + 3].copy_from_slice(&plane.rgb[s..s + 3]);
        }
    }
    Some(Plane { width: out_w, height: out_h, rgb: dst })
}

pub fn plane_to_image(plane: &Plane) -> Image {
    let buf = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(&plane.rgb, plane.width as u32, plane.height as u32);
    Image::from_rgb8(buf)
}

/// Left and right eye next to each other, for side-by-side 3D output.
pub fn side_by_side(left: &Plane, right: &Plane) -> Plane {
    let w = left.width + right.width;
    let mut rgb = vec![0u8; w * left.height * 3];
    for y in 0..left.height {
        let row = y * w * 3;
        rgb[row..row + left.width * 3].copy_from_slice(&left.rgb[y * left.width * 3..(y + 1) * left.width * 3]);
        rgb[row + left.width * 3..row + w * 3].copy_from_slice(&right.rgb[y * right.width * 3..(y + 1) * right.width * 3]);
    }
    Plane { width: w, height: left.height, rgb }
}

/// Red/cyan anaglyph: both eyes merged into one image for red/cyan
/// (red/blue) glasses, red lens over the left eye. Uses Eric Dubois'
/// least-squares matrices, which ghost less and keep more colour than
/// putting the left eye's red next to the right eye's green and blue.
pub fn anaglyph(left: &Plane, right: &Plane) -> Plane {
    // Rows: output R, G, B. Columns: input R, G, B. Scaled by 1024.
    const L: [[i32; 3]; 3] = [[467, 512, 180], [-41, -39, -16], [-15, -22, -5]];
    const R: [[i32; 3]; 3] = [[-44, -90, -2], [387, 752, -18], [-74, -116, 1255]];
    let mut rgb = vec![0u8; left.rgb.len()];
    for ((out, l), r) in rgb.chunks_exact_mut(3).zip(left.rgb.chunks_exact(3)).zip(right.rgb.chunks_exact(3)) {
        let (l, r) = ([l[0] as i32, l[1] as i32, l[2] as i32], [r[0] as i32, r[1] as i32, r[2] as i32]);
        for c in 0..3 {
            let v = L[c][0] * l[0] + L[c][1] * l[1] + L[c][2] * l[2] + R[c][0] * r[0] + R[c][1] * r[1] + R[c][2] * r[2];
            out[c] = ((v + 512) >> 10).clamp(0, 255) as u8;
        }
    }
    Plane { width: left.width, height: left.height, rgb }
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

pub fn render(frame: &Frame, crop: &Crop, top_rotation: i32, bottom_rotation: i32, mode_3d: Mode3d) -> Screens {
    let top = match &frame.top_right {
        Some(right) if mode_3d != Mode3d::LeftEye && crop.top.w > 0 => {
            let (left, right) = (crop_plane(&frame.top, crop.top), crop_plane(right, crop.top));
            let combined = if mode_3d == Mode3d::SideBySide { side_by_side(&left, &right) } else { anaglyph(&left, &right) };
            let full = r(0, 0, combined.width, combined.height);
            transform_plane(&combined, full, top_rotation)
        }
        _ => transform_plane(&frame.top, crop.top, top_rotation),
    };
    Screens { top, bottom: transform_plane(&frame.bottom, crop.bottom, bottom_rotation) }
}

fn crop_plane(plane: &Plane, crop: Rect) -> Plane {
    let mut rgb = Vec::with_capacity(crop.w * crop.h * 3);
    for y in crop.y..crop.y + crop.h {
        let s = (y * plane.width + crop.x) * 3;
        rgb.extend_from_slice(&plane.rgb[s..s + crop.w * 3]);
    }
    Plane { width: crop.w, height: crop.h, rgb }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: usize, h: usize, px: [u8; 3]) -> Plane {
        Plane { width: w, height: h, rgb: px.repeat(w * h) }
    }

    #[test]
    fn anaglyph_sends_left_eye_to_red_and_right_eye_to_cyan() {
        let (white, black) = (solid(4, 2, [255; 3]), solid(4, 2, [0; 3]));
        let left_only = anaglyph(&white, &black);
        assert_eq!((left_only.width, left_only.height, left_only.rgb.len()), (4, 2, 24));
        assert_eq!(&left_only.rgb[..3], &[255, 0, 0]);
        let right_only = anaglyph(&black, &white);
        assert_eq!(&right_only.rgb[..3], &[0, 255, 255]);
    }

    #[test]
    fn anaglyph_keeps_red_in_red_channel() {
        let out = anaglyph(&solid(1, 1, [255, 0, 0]), &solid(1, 1, [0; 3]));
        assert!(out.rgb[0] > 100 && out.rgb[1] == 0 && out.rgb[2] == 0, "{:?}", out.rgb);
    }

    #[test]
    fn anaglyph_mode_keeps_top_screen_size() {
        let frame = Frame {
            is_3ds: true,
            top: solid(TOP_WIDTH_3DS, HEIGHT_3DS, [10; 3]),
            top_right: Some(solid(TOP_WIDTH_3DS, HEIGHT_3DS, [20; 3])),
            bottom: solid(BOT_WIDTH_3DS, HEIGHT_3DS, [0; 3]),
        };
        let top = render(&frame, &CROPS_3DS[0], 90, 0, Mode3d::Anaglyph).top.unwrap();
        assert_eq!((top.width, top.height), (HEIGHT_3DS, TOP_WIDTH_3DS));
        let sbs = render(&frame, &CROPS_3DS[0], 0, 0, Mode3d::SideBySide).top.unwrap();
        assert_eq!(sbs.width, TOP_WIDTH_3DS * 2);
    }
}
