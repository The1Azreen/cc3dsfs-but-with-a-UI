//! Where the screens go on an output, in physical pixels.
//! Same maths as the `Screens` component in `ui/app.slint`, for outputs
//! that are not drawn by Slint (the HDR window).

use crate::settings::Settings;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Layout {
    pub top: Option<Placement>,
    pub bottom: Option<Placement>,
}

/// Degrees clockwise that tate mode turns everything by.
pub fn tate_degrees(s: &Settings) -> i32 {
    match s.tate {
        1 => 90,
        2 => 270,
        _ => 0,
    }
}

/// The arrangement (0 top above bottom, 1 bottom above top, 2 side by side,
/// 3 side by side with the bottom screen first) and screen offset actually
/// drawn, after tate mode turns the chosen layout. Offsets run left to right
/// for stacked screens and top to bottom for side-by-side ones.
pub fn effective(s: &Settings) -> (i32, f32) {
    let layout = s.layout.clamp(0, 5);
    let arrangement = if layout >= 4 { 0 } else { layout };
    let offset = s.screen_offset;
    let vertical = arrangement <= 1;
    match tate_degrees(s) {
        // Turned right: the console's top goes to the right, its left to the top.
        90 => ([3, 2, 0, 1][arrangement as usize], if vertical { offset } else { 1.0 - offset }),
        // Turned left: the console's top goes to the left, its left to the bottom.
        270 => ([2, 3, 1, 0][arrangement as usize], if vertical { 1.0 - offset } else { offset }),
        _ => (arrangement, offset),
    }
}

/// `top` / `bottom` are the shown screen sizes in source pixels (after crop
/// and rotation), or `None` when that screen is hidden or empty.
pub fn compute(s: &Settings, out_w: f32, out_h: f32, top: Option<(f32, f32)>, bottom: Option<(f32, f32)>, split: bool) -> Layout {
    let layout = s.layout.clamp(0, 5);
    let top = top.filter(|_| layout != 5);
    let bottom = bottom.filter(|_| layout != 4 && !split);
    let (arrangement, offset) = effective(s);

    let (tw, th) = top.unwrap_or((0.0, 0.0));
    let (bw, bh) = bottom.map(|(w, h)| (w * s.bottom_scale, h * s.bottom_scale)).unwrap_or((0.0, 0.0));
    let sep = if top.is_some() && bottom.is_some() { s.separator as f32 } else { 0.0 };
    let vertical = arrangement <= 1;
    let nat_w = (if vertical { tw.max(bw) } else { tw + bw + sep }).max(1.0);
    let nat_h = (if vertical { th + bh + sep } else { th.max(bh) }).max(1.0);
    let fit = (out_w / nat_w).min(out_h / nat_h);
    let scale = if s.integer_scaling && fit >= 1.0 { fit.floor() } else { fit };
    let ox = (out_w - nat_w * scale) / 2.0;
    let oy = (out_h - nat_h * scale) / 2.0;
    let top_first = arrangement == 0 || arrangement == 2;

    let place = |x: f32, y: f32, w: f32, h: f32| Placement { x: ox + x * scale, y: oy + y * scale, w: w * scale, h: h * scale };
    let top_rect = top.map(|_| {
        let x = if vertical { (nat_w - tw) * offset } else if top_first { 0.0 } else { bw + sep };
        let y = if vertical { if top_first { 0.0 } else { bh + sep } } else { (nat_h - th) * offset };
        place(x, y, tw, th)
    });
    let bottom_rect = bottom.map(|_| {
        let x = if vertical { (nat_w - bw) * offset } else if top_first { tw + sep } else { 0.0 };
        let y = if vertical { if top_first { th + sep } else { 0.0 } } else { (nat_h - bh) * offset };
        place(x, y, bw, bh)
    });
    Layout { top: top_rect, bottom: bottom_rect }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::PRESETS;

    fn layout_for(preset: usize) -> Layout {
        let mut s = Settings::default();
        PRESETS[preset].apply(&mut s);
        compute(&s, 3840.0, 2160.0, Some((400.0, 240.0)), Some((320.0, 240.0)), false)
    }

    /// Positions measured from Game Sack's 4K footage and from cc3dsfs fullscreen at 4K.
    #[test]
    fn game_sack_positions_on_4k() {
        let top = layout_for(0).top.unwrap();
        assert_eq!((top.x, top.y, top.w, top.h), (120.0, 0.0, 3600.0, 2160.0));
        let bottom = layout_for(1).bottom.unwrap();
        assert_eq!((bottom.x, bottom.w), (480.0, 2880.0));
        let both = layout_for(2);
        assert_eq!((both.top.unwrap().x, both.top.unwrap().w), (1020.0, 1800.0));
        assert_eq!((both.bottom.unwrap().x, both.bottom.unwrap().y), (1200.0, 1080.0));
    }

    /// Tate mode turns the whole console: stacked screens end up side by side
    /// with the top screen on the side the console's top was turned to.
    #[test]
    fn tate_turns_the_layout() {
        // Screens as rendered after the 90° turn: 240×400 and 240×320.
        let sizes = (Some((240.0, 400.0)), Some((240.0, 320.0)));
        let s = Settings { tate: 1, screen_offset: 0.0, ..Settings::default() };
        assert_eq!(effective(&s), (3, 0.0));
        let l = compute(&s, 1000.0, 500.0, sizes.0, sizes.1, false);
        assert!(l.top.unwrap().x > l.bottom.unwrap().x, "top screen on the right");
        // Offset 0 (console left) is now the window's top.
        assert_eq!(l.bottom.unwrap().y, l.top.unwrap().y);

        let s = Settings { tate: 2, ..s };
        assert_eq!(effective(&s), (2, 1.0));
        let l = compute(&s, 1000.0, 500.0, sizes.0, sizes.1, false);
        assert!(l.top.unwrap().x < l.bottom.unwrap().x, "top screen on the left");
        // Console left is now the window's bottom.
        assert!(l.bottom.unwrap().y > l.top.unwrap().y);

        // Side by side turned right: top screen (console left) goes to the top.
        let s = Settings { tate: 1, layout: 2, ..Settings::default() };
        assert_eq!(effective(&s).0, 0);
        // Single-screen layouts are unaffected apart from the turn itself.
        let s = Settings { tate: 2, layout: 4, ..Settings::default() };
        assert_eq!(effective(&s).0, 2);
    }
}
