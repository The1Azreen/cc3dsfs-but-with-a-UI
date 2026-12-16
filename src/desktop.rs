//! Linux desktop (X11 and Wayland) helpers for the winit windows: which
//! display protocol a window uses, where the monitors are, and the OpenGL
//! swap interval for the VSync setting. Not used by the kiosk (DRM/KMS).

use std::ffi::{CStr, c_void};

use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::window::Window as WinitWindow;

/// The display protocol of a desktop window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    X11,
    Wayland,
}

/// Which protocol the window is on, or None on DRM/KMS or before it exists.
pub fn protocol(window: &slint::Window) -> Option<Protocol> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = window.window_handle();
    match handle.window_handle().ok()?.as_raw() {
        RawWindowHandle::Wayland(_) => Some(Protocol::Wayland),
        RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_) => Some(Protocol::X11),
        _ => None,
    }
}

/// Run `then` once `ready` says the native window exists. Slint creates it
/// once the event loop runs, after `show()` has returned, and until then
/// there are no handles, monitors or position to work with. Gives up after
/// about 10 seconds.
pub fn when_created(ready: impl Fn() -> bool + 'static, then: impl FnOnce() + 'static) {
    fn attempt(left: u32, ready: impl Fn() -> bool + 'static, then: impl FnOnce() + 'static) {
        if ready() {
            then();
        } else if left > 0 {
            slint::Timer::single_shot(std::time::Duration::from_millis(50), move || attempt(left - 1, ready, then));
        }
    }
    attempt(200, ready, then);
}

/// Whether windows can be placed by position. Wayland compositors place
/// windows themselves and don't tell clients where they are.
pub fn positions_work(window: &slint::Window) -> bool {
    protocol(window) != Some(Protocol::Wayland)
}

/// Monitor rectangles (x, y, width, height) in desktop pixels.
fn monitors(window: &WinitWindow) -> Vec<[i32; 4]> {
    window
        .available_monitors()
        .map(|m| {
            let (pos, size) = (m.position(), m.size());
            [pos.x, pos.y, size.width as i32, size.height as i32]
        })
        .collect()
}

/// If an X11 window ended up with no part of its title bar on a monitor
/// (its saved monitor is gone), centre it on the primary monitor instead.
pub fn bring_onscreen(window: &slint::Window) {
    if protocol(window) != Some(Protocol::X11) {
        return;
    }
    let (pos, size) = (window.position(), window.size());
    let target = window.with_winit_window(|w| {
        let monitors = monitors(w);
        if monitors.is_empty() || title_bar_visible(&monitors, pos.x, pos.y, size.width as i32) {
            return None;
        }
        let primary = w.primary_monitor().map(|m| {
            let (p, s) = (m.position(), m.size());
            [p.x, p.y, s.width as i32, s.height as i32]
        });
        let [mx, my, mw, mh] = primary.unwrap_or(monitors[0]);
        Some((mx + (mw - size.width as i32).max(0) / 2, my + (mh - size.height as i32).max(0) / 2))
    });
    if let Some(Some((x, y))) = target {
        window.set_position(slint::PhysicalPosition::new(x, y));
    }
}

/// Somewhere along the title bar must be on a monitor (as on Windows).
fn title_bar_visible(monitors: &[[i32; 4]], x: i32, y: i32, width: i32) -> bool {
    let y = y + 16;
    [x + 40, x + width / 2, x + width - 40]
        .into_iter()
        .any(|px| monitors.iter().any(|&[mx, my, mw, mh]| px >= mx && px < mx + mw && y >= my && y < my + mh))
}

/// Set the swap interval (1 = vsync, 0 = off) of the OpenGL context that is
/// current, which Slint's renderer has made current for the rendering
/// notifier: EGL (Wayland, and X11 on some drivers) or GLX (X11).
/// Returns whether it was applied.
pub fn set_swap_interval(get_proc_address: &dyn Fn(&CStr) -> *const c_void, interval: i32) -> bool {
    let get = |name: &CStr| {
        let f = get_proc_address(name);
        (!f.is_null()).then_some(f)
    };
    // SAFETY: each pointer comes from the GL loader for the named function,
    // and is called with that function's C signature.
    unsafe {
        if let (Some(context), Some(display), Some(swap)) =
            (get(c"eglGetCurrentContext"), get(c"eglGetCurrentDisplay"), get(c"eglSwapInterval"))
        {
            let context: extern "C" fn() -> *mut c_void = std::mem::transmute(context);
            if !context().is_null() {
                let display: extern "C" fn() -> *mut c_void = std::mem::transmute(display);
                let swap: extern "C" fn(*mut c_void, i32) -> u32 = std::mem::transmute(swap);
                return swap(display(), interval) != 0;
            }
        }
        if let Some(context) = get(c"glXGetCurrentContext") {
            let context: extern "C" fn() -> *mut c_void = std::mem::transmute(context);
            if context().is_null() {
                return false;
            }
            if let (Some(swap), Some(display), Some(drawable)) =
                (get(c"glXSwapIntervalEXT"), get(c"glXGetCurrentDisplay"), get(c"glXGetCurrentDrawable"))
            {
                let display: extern "C" fn() -> *mut c_void = std::mem::transmute(display);
                let drawable: extern "C" fn() -> std::ffi::c_ulong = std::mem::transmute(drawable);
                let swap: extern "C" fn(*mut c_void, std::ffi::c_ulong, i32) = std::mem::transmute(swap);
                swap(display(), drawable(), interval);
                return true;
            }
            if let Some(swap) = get(c"glXSwapIntervalMESA") {
                let swap: extern "C" fn(u32) -> i32 = std::mem::transmute(swap);
                return swap(interval as u32) == 0;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_bar_on_a_monitor() {
        let monitors = [[0, 0, 1920, 1080], [1920, 0, 2560, 1440]];
        assert!(title_bar_visible(&monitors, 100, 100, 800));
        // Straddling the two monitors.
        assert!(title_bar_visible(&monitors, 1800, 100, 800));
        // On a monitor that was unplugged.
        assert!(!title_bar_visible(&monitors, 5000, 100, 800));
        // Title bar above the top of the desktop.
        assert!(!title_bar_visible(&monitors, 100, -200, 800));
    }
}
