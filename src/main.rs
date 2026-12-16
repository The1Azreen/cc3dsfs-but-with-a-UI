#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod bfi;
mod capture;
#[cfg(target_os = "linux")]
mod desktop;
mod gamepad;
#[cfg(any(windows, target_os = "linux"))]
mod hdr;
// The HDR window lays screens out outside Slint; everywhere, tate mode's
// arrangement comes from here.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
mod layout;
mod presets;
mod screenshot;
mod settings;
mod view;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use slint::{CloseRequestResponse, ComponentHandle, Image, ModelRc, SharedString, VecModel};

use audio::AudioOutput;
use capture::frame::Frame;
use capture::{CaptureManager, DeviceInfo, Event};
use settings::{NUM_PROFILES, Settings, WindowGeometry};

slint::include_modules!();

struct App {
    ui: AppWindow,
    /// Second window for split mode. Not created in kiosk mode, where the
    /// display backend drives a single fullscreen output.
    bottom: Option<BottomWindow>,
    /// The pop-out HOME Menu ("Menu in its own window"): a second AppWindow
    /// that only shows the menu. Not created in kiosk mode.
    menu_win: Option<AppWindow>,
    /// Whether the pop-out menu window is open.
    popout_open: Cell<bool>,
    kiosk: bool,
    /// Whether the HOME Menu (or a page) is showing over the capture.
    menu_shown: Cell<bool>,
    #[cfg(any(windows, target_os = "linux"))]
    hdr: RefCell<Option<hdr::HdrOutput>>,
    #[cfg(any(windows, target_os = "linux"))]
    hdr_visible: Cell<bool>,
    /// Where the HDR window sits over the main window: the live preview, or
    /// the game in window mode (None when fullscreen or hidden). On Wayland
    /// it is always over the window, fullscreen too.
    #[cfg(any(windows, target_os = "linux"))]
    hdr_preview: Cell<Option<(hdr::Mode, [i32; 4])>>,
    capture: CaptureManager,
    audio: RefCell<AudioOutput>,
    settings: RefCell<Settings>,
    devices: RefCell<Vec<DeviceInfo>>,
    connected: RefCell<Option<DeviceInfo>>,
    last_frame: RefCell<Option<Frame>>,
    frame_count: Cell<i32>,
    audio_devices: RefCell<Vec<String>>,
    /// Black frame insertion state for the main and bottom windows.
    bfi: RefCell<bfi::Bfi>,
    bfi_bottom: RefCell<bfi::Bfi>,
    /// Whether the renderer lets us run code before each redraw (not the software renderer).
    bfi_supported: Cell<bool>,
    /// Board serial from `--device`: this window only connects to that board,
    /// so two windows can show two boards.
    pinned_device: Option<String>,
    /// Settings are written once changes settle, not on every slider step.
    save_timer: slint::Timer,
    /// Bad transfers since connecting, for the stats overlay.
    bad_total: Cell<u32>,
    /// Holds the screenshot on the clipboard (X11 asks this program for it).
    #[cfg(target_os = "linux")]
    clipboard: RefCell<Option<arboard::Clipboard>>,
}

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

fn with_app(f: impl FnOnce(&Rc<App>)) {
    APP.with(|app| {
        if let Some(app) = app.borrow().as_ref() {
            f(app);
        }
    });
}

fn string_model(items: impl IntoIterator<Item = String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(items.into_iter().map(SharedString::from).collect::<Vec<_>>()))
}

impl App {
    fn is_3ds(&self) -> bool {
        self.connected.borrow().as_ref().is_none_or(|d| d.board.is_3ds())
    }

    /// The main window, and the pop-out menu window if there is one.
    fn windows(&self) -> impl Iterator<Item = &AppWindow> {
        std::iter::once(&self.ui).chain(self.menu_win.as_ref())
    }

    /// Copy settings into the UI properties of every window.
    fn push_settings_to_ui(&self) {
        for ui in self.windows() {
            self.push_settings_to(ui);
        }
        self.refresh_crops();
        self.push_view_layout();
    }

    /// Copy settings into one window's UI properties.
    fn push_settings_to(&self, ui: &AppWindow) {
        let s = self.settings.borrow();
        ui.set_layout(s.layout.clamp(0, 5));
        ui.set_bottom_scale(s.bottom_scale);
        ui.set_screen_offset(s.screen_offset);
        ui.set_separator(s.separator as f32);
        ui.set_integer_scaling(s.integer_scaling);
        ui.set_smoothing(s.smoothing);
        ui.set_top_rotation(s.top_rotation);
        ui.set_bottom_rotation(s.bottom_rotation);
        ui.set_tate(s.tate.clamp(0, 2));
        ui.set_game_crops(s.game_crops);
        ui.set_volume(s.volume as f32);
        ui.set_muted(s.muted);
        ui.set_enable_3d(s.enable_3d);
        ui.set_mode_3d(s.mode_3d.clamp(0, 3));
        ui.set_swap_eyes(s.swap_eyes);
        ui.set_sbs_half(s.sbs_half);
        ui.set_sbs_bottom(s.sbs_bottom);
        ui.set_anaglyph_style(s.anaglyph_style.clamp(0, 4));
        ui.set_depth_shift(s.depth_shift.clamp(-MAX_DEPTH, MAX_DEPTH) as f32);
        ui.set_color_correction(s.color_correction.clamp(0, 1));
        ui.set_show_stats(s.show_stats);
        ui.set_audio_delay(s.audio_delay_ms.clamp(0, audio::MAX_DELAY_MS) as f32);
        ui.set_split_windows(s.split_windows);
        ui.set_menu_window(s.menu_window);
        ui.set_auto_connect(s.auto_connect);
        ui.set_theme(s.theme);
        ui.set_filter_style(s.filter_style.clamp(0, 3));
        ui.set_filter_strength(s.filter_strength.clamp(0.0, 100.0));
        ui.set_hdr_output(s.hdr_output);
        ui.set_hdr_brightness(s.hdr_brightness.clamp(100.0, 1000.0));
        ui.set_bfi(s.bfi.clamp(0, bfi::MAX_BLACK_FRAMES + 1));
        ui.set_vsync(s.vsync);
        ui.global::<Theme>().set_index(s.theme);
        let devices = self.audio_devices.borrow();
        let index = devices.iter().position(|d| *d == s.audio_device).unwrap_or(0);
        ui.set_audio_device_index(index as i32);
    }

    /// The arrangement and offset the screens are drawn with (tate mode turns them).
    fn push_view_layout(&self) {
        let (arrangement, offset) = layout::effective(&self.settings.borrow());
        self.ui.set_view_arrangement(arrangement);
        self.ui.set_view_offset(offset);
    }

    /// Read a window's UI properties back into settings.
    fn pull_settings_from_ui(&self, ui: &AppWindow) {
        let mut s = self.settings.borrow_mut();
        s.layout = ui.get_layout();
        s.bottom_scale = ui.get_bottom_scale();
        s.screen_offset = ui.get_screen_offset();
        s.separator = ui.get_separator() as i32;
        s.integer_scaling = ui.get_integer_scaling();
        s.smoothing = ui.get_smoothing();
        s.top_rotation = ui.get_top_rotation();
        s.bottom_rotation = ui.get_bottom_rotation();
        s.tate = ui.get_tate();
        s.game_crops = ui.get_game_crops();
        s.menu_window = ui.get_menu_window() && !self.kiosk;
        if self.is_3ds() {
            s.crop_3ds = ui.get_crop_index();
        } else {
            s.crop_ds = ui.get_crop_index();
        }
        s.volume = ui.get_volume().round() as i32;
        s.muted = ui.get_muted();
        s.enable_3d = ui.get_enable_3d();
        s.mode_3d = ui.get_mode_3d();
        s.swap_eyes = ui.get_swap_eyes();
        s.sbs_half = ui.get_sbs_half();
        s.sbs_bottom = ui.get_sbs_bottom();
        s.anaglyph_style = ui.get_anaglyph_style();
        s.depth_shift = ui.get_depth_shift().round() as i32;
        s.color_correction = ui.get_color_correction();
        s.show_stats = ui.get_show_stats();
        s.audio_delay_ms = ui.get_audio_delay().round() as i32;
        s.split_windows = ui.get_split_windows();
        s.auto_connect = ui.get_auto_connect();
        s.theme = ui.get_theme();
        s.filter_style = ui.get_filter_style();
        s.filter_strength = ui.get_filter_strength();
        s.hdr_output = ui.get_hdr_output();
        s.hdr_brightness = ui.get_hdr_brightness();
        s.bfi = ui.get_bfi();
        s.vsync = ui.get_vsync();
        let index = ui.get_audio_device_index().max(0) as usize;
        s.audio_device = if index == 0 { String::new() } else { self.audio_devices.borrow().get(index).cloned().unwrap_or_default() };
    }

    /// Which profile slots have a saved profile, in every window.
    fn refresh_profiles(&self) {
        let exists = ModelRc::new(VecModel::from((0..NUM_PROFILES).map(Settings::profile_exists).collect::<Vec<_>>()));
        for ui in self.windows() {
            ui.set_profile_exists(exists.clone());
        }
    }

    fn refresh_crops(&self) {
        let s = self.settings.borrow();
        let is_3ds = self.is_3ds();
        let names: Vec<String> = view::crops(is_3ds, s.game_crops).iter().map(|c| c.name.to_string()).collect();
        let saved = if is_3ds { s.crop_3ds } else { s.crop_ds };
        let index = saved.clamp(0, names.len() as i32 - 1);
        let names = string_model(names);
        for ui in self.windows() {
            ui.set_crop_names(names.clone());
            ui.set_crop_index(index);
        }
    }

    /// Apply settings that need more than a property change.
    fn apply_settings(&self, previous: &Settings) {
        let s = self.settings.borrow().clone();
        self.schedule_save();
        {
            let audio = self.audio.borrow();
            audio.settings.set_volume(s.volume as f32 / 100.0);
            audio.settings.set_muted(s.muted);
            audio.queue.set_delay_ms(s.audio_delay_ms);
        }
        if s.show_stats != previous.show_stats {
            self.refresh_stats(0, 0);
            self.sync_hdr_overlay();
        }
        if s.audio_device != previous.audio_device {
            self.open_audio();
        }
        self.capture.set_3d(view::capture_3d_needed(&s));
        self.push_view_layout();
        if s.game_crops != previous.game_crops {
            self.refresh_crops();
        }
        if s.split_windows != previous.split_windows {
            self.update_split_window();
        }
        if s.menu_window != previous.menu_window {
            self.switch_menu_window(s.menu_window);
        }
        self.sync_bottom_window();
        self.update_hdr();
        if s.auto_connect && !previous.auto_connect && self.connected.borrow().is_none() {
            self.capture.connect(self.pinned_device.clone());
        }
        self.render_last_frame();
    }

    /// Save settings 500 ms after the last change (restarts on each change).
    fn schedule_save(&self) {
        self.save_timer.start(slint::TimerMode::SingleShot, Duration::from_millis(500), || with_app(|app| app.save_now()));
    }

    fn save_now(&self) {
        self.save_timer.stop();
        if let Err(e) = self.settings.borrow().save() {
            self.toast(&format!("Could not save settings: {e}"));
        }
    }

    fn open_audio(&self) {
        let name = self.settings.borrow().audio_device.clone();
        let result = self.audio.borrow_mut().open((!name.is_empty()).then_some(name.as_str()));
        if let Err(e) = result {
            self.toast(&format!("Audio: {e}"));
        }
    }

    /// Centre of the main window, in desktop pixels.
    #[cfg(windows)]
    fn window_centre(&self) -> (i32, i32) {
        let window = self.ui.window();
        let (pos, size) = (window.position(), window.size());
        (pos.x + size.width as i32 / 2, pos.y + size.height as i32 / 2)
    }

    /// Text for the Video page about the display's HDR state.
    fn refresh_hdr_status(&self) {
        #[cfg(windows)]
        {
            let (x, y) = self.window_centre();
            let status = match hdr::display_at(x, y) {
                Some(d) if d.hdr_enabled => format!("HDR display, {:.0} nits peak. Also shown in this preview", d.max_nits),
                Some(_) => "Turn on \"Use HDR\" in Windows display settings first".to_string(),
                None => "No display information".to_string(),
            };
            self.ui.set_hdr_status(status.into());
        }
        #[cfg(target_os = "linux")]
        {
            let info = hdr::parent_of(self.ui.window()).and_then(|p| hdr::display_info(&p));
            let status = match info {
                Some(d) if d.hdr_enabled && d.max_nits > 0.0 => format!("HDR display, {:.0} nits peak. Also shown in this preview", d.max_nits),
                Some(d) if d.hdr_enabled => "HDR display. Also shown in this preview".to_string(),
                Some(_) => "Turn on HDR for this display in your desktop's display settings first".to_string(),
                None => "Needs a Wayland desktop with colour management (KDE Plasma 6, GNOME 48 or newer)".to_string(),
            };
            self.ui.set_hdr_status(status.into());
        }
    }

    /// Show, hide, create or drop the HDR window to match the settings and menu.
    fn update_hdr(&self) {
        #[cfg(any(windows, target_os = "linux"))]
        {
            let s = self.settings.borrow();
            if !s.hdr_output || self.kiosk {
                self.hdr.replace(None);
                self.hdr_visible.set(false);
                self.hdr_preview.set(None);
                return;
            }
            let events = |event| {
                let _ = slint::invoke_from_event_loop(move || with_app(|app| app.handle_hdr_event(event)));
            };
            let mut output = self.hdr.borrow_mut();
            if output.is_none() {
                #[cfg(windows)]
                {
                    *output = Some(hdr::HdrOutput::new(events));
                }
                // A subsurface of the main window, so Wayland only.
                #[cfg(target_os = "linux")]
                {
                    *output = hdr::parent_of(self.ui.window()).map(|parent| hdr::HdrOutput::new(parent, events));
                }
            }
            if let Some(output) = output.as_ref() {
                output.settings(&s);
            }
        }
        self.place_hdr();
    }

    #[cfg(windows)]
    fn main_hwnd(&self) -> Option<isize> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let handle = self.ui.window().window_handle();
        match handle.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
            _ => None,
        }
    }

    /// Main window handle and desktop rect of the menu's live preview, when shown.
    #[cfg(windows)]
    fn hdr_preview_target(&self) -> Option<(isize, [i32; 4])> {
        if !self.ui.get_hdr_preview() {
            return None;
        }
        let hwnd = self.main_hwnd()?;
        let (x, y) = hdr::client_origin(hwnd);
        let scale = self.ui.window().scale_factor();
        let w = (self.ui.get_preview_width() * scale).round() as i32;
        let h = (self.ui.get_preview_height() * scale).round() as i32;
        (w > 0 && h > 0).then_some((hwnd, [x, y, w, h]))
    }

    /// Main window handle and desktop rect of its whole client area, unless minimized.
    #[cfg(windows)]
    fn hdr_window_target(&self) -> Option<(isize, [i32; 4])> {
        let window = self.ui.window();
        if window.is_minimized() || !window.is_visible() {
            return None;
        }
        let hwnd = self.main_hwnd()?;
        let (x, y) = hdr::client_origin(hwnd);
        let size = window.size();
        (size.width > 0 && size.height > 0).then_some((hwnd, [x, y, size.width as i32, size.height as i32]))
    }

    /// Put the HDR window fullscreen (menu closed, main window fullscreen),
    /// over the main window (menu closed, window mode), over the live preview
    /// (a page with a preview open), or hide it. Cheap when nothing changed,
    /// so it also runs on a timer to follow page changes and window moves.
    fn place_hdr(&self) {
        #[cfg(windows)]
        {
            let hdr = self.hdr.borrow();
            let Some(output) = hdr.as_ref() else { return };
            let connected = self.connected.borrow().is_some();
            let game = connected && !self.menu_shown.get();
            let fullscreen = game && self.ui.window().is_fullscreen();
            let preview = if !connected || fullscreen {
                None
            } else if game {
                self.hdr_window_target().map(|(owner, rect)| (owner, hdr::Mode::Windowed, rect))
            } else {
                self.hdr_preview_target().map(|(owner, rect)| (owner, hdr::Mode::Preview, rect))
            };
            let previous = self.hdr_preview.get();
            if fullscreen {
                if !self.hdr_visible.get() || previous.is_some() {
                    let (x, y) = self.window_centre();
                    output.show(x, y);
                }
            } else if let Some((owner, mode, rect)) = preview {
                if !self.hdr_visible.get() || previous != Some((mode, rect)) {
                    output.preview(owner, rect, mode);
                }
            } else if self.hdr_visible.get() {
                output.hide();
            }
            self.hdr_visible.set(fullscreen || preview.is_some());
            self.hdr_preview.set(preview.map(|(_, mode, rect)| (mode, rect)));
        }
        // On Wayland the HDR surface is part of the main window: over all of
        // it while the game shows (fullscreen or not), or over the preview.
        #[cfg(target_os = "linux")]
        {
            let hdr = self.hdr.borrow();
            let Some(output) = hdr.as_ref() else { return };
            let window = self.ui.window();
            let connected = self.connected.borrow().is_some();
            let game = connected && !self.menu_shown.get();
            let placement = if !connected || window.is_minimized() || !window.is_visible() {
                None
            } else if game {
                let size = window.size();
                let mode = if window.is_fullscreen() { hdr::Mode::Fullscreen } else { hdr::Mode::Windowed };
                Some((mode, [0, 0, size.width as i32, size.height as i32]))
            } else if self.ui.get_hdr_preview() {
                let scale = window.scale_factor();
                let w = (self.ui.get_preview_width() * scale).round() as i32;
                let h = (self.ui.get_preview_height() * scale).round() as i32;
                Some((hdr::Mode::Preview, [0, 0, w, h]))
            } else {
                None
            }
            .filter(|(_, r)| r[2] > 0 && r[3] > 0);
            let previous = self.hdr_preview.get();
            if let Some((mode, rect)) = placement {
                if !self.hdr_visible.get() || previous != Some((mode, rect)) {
                    output.place(rect, window.scale_factor() as f64, mode);
                    // A subsurface moves with the main window's next commit.
                    window.request_redraw();
                }
            } else if self.hdr_visible.get() {
                output.hide();
                window.request_redraw();
            }
            self.hdr_visible.set(placement.is_some());
            self.hdr_preview.set(placement);
        }
    }

    /// Switch the main window between fullscreen and window mode.
    fn toggle_fullscreen(&self) {
        if self.kiosk {
            return;
        }
        let window = self.ui.window();
        let fullscreen = !window.is_fullscreen();
        window.set_fullscreen(fullscreen);
        self.ui.set_fullscreen(fullscreen);
        self.settings.borrow_mut().fullscreen = fullscreen;
        self.schedule_save();
        // The HDR window follows: fullscreen, or over the window.
        self.place_hdr();
    }

    #[cfg(any(windows, target_os = "linux"))]
    fn handle_hdr_event(&self, event: hdr::HdrEvent) {
        match event {
            hdr::HdrEvent::OpenMenu => {
                self.ui.set_menu_open(true);
                let _ = self.ui.show();
                // Take the focus back from the HDR window, or Windows shows
                // the taskbar over the fullscreen menu.
                #[cfg(windows)]
                if let Some(hwnd) = self.main_hwnd() {
                    hdr::activate(hwnd);
                }
            }
            hdr::HdrEvent::Closed => {
                self.ui.set_hdr_output(false);
                self.ui.invoke_settings_changed();
            }
            hdr::HdrEvent::Screenshot => self.take_screenshot(),
            hdr::HdrEvent::Key(text) => {
                self.ui.invoke_hotkey(text.into());
            }
            hdr::HdrEvent::ToggleFullscreen => self.toggle_fullscreen(),
            hdr::HdrEvent::Notice(message) => self.toast(&message),
            hdr::HdrEvent::Error(e) => {
                self.toast(&e);
                // On Wayland the output has stopped: turn the setting off, so
                // the game shows in the normal window and the switch says so.
                #[cfg(target_os = "linux")]
                {
                    self.ui.set_hdr_output(false);
                    self.ui.invoke_settings_changed();
                }
            }
        }
    }

    /// Whether a window should be inserting black frames: only while the game
    /// is shown, and not under the HDR window (which does its own).
    fn bfi_active(&self, bottom: bool) -> bool {
        let s = self.settings.borrow();
        if s.bfi == 0 || self.connected.borrow().is_none() {
            return false;
        }
        if bottom {
            s.split_windows
        } else {
            #[cfg(any(windows, target_os = "linux"))]
            if self.hdr_visible.get() {
                return false;
            }
            !self.menu_shown.get()
        }
    }

    /// Called just before a window redraws: whether this refresh is black.
    fn bfi_frame(&self, bottom: bool) -> bool {
        let state = if bottom { &self.bfi_bottom } else { &self.bfi };
        if self.bfi_active(bottom) {
            state.borrow_mut().next(self.settings.borrow().bfi, std::time::Instant::now())
        } else {
            state.borrow_mut().pause();
            false
        }
    }

    fn refresh_bfi_status(&self) {
        #[allow(unused_mut)]
        let (mut hz, mut supported) = (self.bfi.borrow().refresh_hz(), self.bfi_supported.get());
        // With HDR output on, the game is shown (and measured) by the HDR
        // window, which is hidden while this page is open.
        #[cfg(any(windows, target_os = "linux"))]
        if let Some(output) = self.hdr.borrow().as_ref() {
            (hz, supported) = (output.refresh_hz(), true);
        }
        self.ui.set_bfi_status(bfi::status(self.settings.borrow().bfi, hz, supported).into());
    }

    /// The split-screen window has its own copy of the display settings.
    fn sync_bottom_window(&self) {
        let Some(bottom) = &self.bottom else { return };
        let s = self.settings.borrow();
        bottom.set_integer_scaling(s.integer_scaling);
        bottom.set_smoothing(s.smoothing);
        bottom.set_filter_style(s.filter_style);
        bottom.set_filter_strength(s.filter_strength);
    }

    fn update_split_window(&self) {
        let Some(bottom) = &self.bottom else { return };
        let split = self.settings.borrow().split_windows;
        let result = if split { bottom.show() } else { bottom.hide() };
        if let Err(e) = result {
            self.toast(&format!("Window error: {e}"));
        }
        #[cfg(target_os = "linux")]
        if split {
            let weak = bottom.as_weak();
            desktop::when_created(
                {
                    let weak = weak.clone();
                    move || weak.upgrade().is_some_and(|b| desktop::protocol(b.window()).is_some())
                },
                move || {
                    if let Some(bottom) = weak.upgrade() {
                        desktop::bring_onscreen(bottom.window());
                    }
                },
            );
        }
    }

    /// Press and release `key` in the window with the menu (the pop-out
    /// menu window while it is open), as if typed.
    fn send_key(&self, key: slint::platform::Key) {
        self.send_key_to(self.menu_ui(), key);
    }

    fn send_key_to(&self, ui: &AppWindow, key: slint::platform::Key) {
        use slint::platform::WindowEvent;
        let text = SharedString::from(key);
        let window = ui.window();
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
    }

    /// The window showing the menu: the pop-out one while it is open.
    fn menu_ui(&self) -> &AppWindow {
        match &self.menu_win {
            Some(menu) if self.popout_open.get() => menu,
            _ => &self.ui,
        }
    }

    /// Open or close the pop-out menu window. Both windows' `menu-open`
    /// follow it, so Esc and the HOME button in either one toggle it. Slint
    /// reports `menu-open` changes later (`popout-menu`), so they must always
    /// agree with this state, or a late report would undo it.
    fn set_popout_open(&self, open: bool) {
        let Some(menu) = &self.menu_win else { return };
        if self.popout_open.get() == open {
            return;
        }
        self.popout_open.set(open);
        self.ui.set_menu_open(open);
        menu.set_menu_open(open);
        if open {
            self.sync_menu_window();
            let saved = self.settings.borrow().menu_window_geometry.filter(|g| g.width >= 200 && g.height >= 150);
            if saved.is_none() && !menu.window().is_visible() && self.settings.borrow().menu_window_geometry.is_none() {
                // First time: smaller than the game window, so the game
                // stays in view beside it.
                menu.window().set_size(slint::LogicalSize::new(600.0, 660.0));
            }
            if let Some(g) = saved {
                menu.window().set_size(slint::PhysicalSize::new(g.width, g.height));
                #[cfg(target_os = "linux")]
                let place = desktop::positions_work(self.ui.window());
                #[cfg(not(target_os = "linux"))]
                let place = true;
                if place {
                    menu.window().set_position(slint::PhysicalPosition::new(g.x, g.y));
                }
            }
            if let Err(e) = menu.show() {
                self.toast(&format!("Window error: {e}"));
            }
            #[cfg(target_os = "linux")]
            {
                let weak = menu.as_weak();
                desktop::when_created(
                    {
                        let weak = weak.clone();
                        move || weak.upgrade().is_some_and(|m| desktop::protocol(m.window()).is_some())
                    },
                    move || {
                        if let Some(menu) = weak.upgrade() {
                            desktop::bring_onscreen(menu.window());
                        }
                    },
                );
            }
            self.refresh_hdr_status();
            self.sync_menu_window();
        } else {
            self.remember_geometry();
            let _ = menu.hide();
            menu.set_page(SharedString::new());
            self.schedule_save();
        }
    }

    /// "Menu in its own window" was switched on or off: move the open menu
    /// (and its page) to the other window.
    fn switch_menu_window(&self, on: bool) {
        let Some(menu) = &self.menu_win else { return };
        // Both windows know first, so neither reports its own menu-open
        // change below as opening or closing the pop-out.
        for ui in self.windows() {
            ui.set_menu_window(on);
        }
        if on {
            let page = self.ui.get_page();
            let was_open = self.ui.get_menu_open() || self.connected.borrow().is_none();
            self.ui.set_page(SharedString::new());
            self.ui.set_menu_open(false);
            if was_open {
                menu.set_page(page);
                self.set_popout_open(true);
            }
        } else {
            let page = menu.get_page();
            let was_open = self.popout_open.get();
            self.set_popout_open(false);
            if was_open {
                self.ui.set_menu_open(true);
                self.ui.set_page(page);
                let _ = self.ui.show();
            }
        }
    }

    /// Copy what the main window knows (connection, devices, clock, status
    /// texts…) to the pop-out menu window. Settings go through
    /// `push_settings_to`.
    fn sync_menu_window(&self) {
        let (Some(menu), ui) = (&self.menu_win, &self.ui) else { return };
        if !self.popout_open.get() {
            return;
        }
        menu.set_connected(ui.get_connected());
        menu.set_connecting(ui.get_connecting());
        menu.set_is_3ds(ui.get_is_3ds());
        menu.set_can_3d(ui.get_can_3d());
        menu.set_no_3d_reason(ui.get_no_3d_reason());
        menu.set_device_name(ui.get_device_name());
        menu.set_device_driver(ui.get_device_driver());
        menu.set_status_message(ui.get_status_message());
        menu.set_clock(ui.get_clock());
        menu.set_fps(ui.get_fps());
        menu.set_devices(ui.get_devices());
        menu.set_audio_devices(ui.get_audio_devices());
        menu.set_profile_exists(ui.get_profile_exists());
        menu.set_toast(ui.get_toast());
        menu.set_presets(ui.get_presets());
        menu.set_hdr_supported(ui.get_hdr_supported());
        menu.set_hdr_status(ui.get_hdr_status());
        menu.set_bfi_status(ui.get_bfi_status());
        menu.set_vsync_supported(ui.get_vsync_supported());
        menu.set_fullscreen(ui.get_fullscreen());
    }

    /// A controller button: the same keys as the keyboard, see `gamepad.rs`.
    fn pad_action(&self, action: gamepad::Action) {
        use gamepad::Action;
        use slint::platform::Key;
        // From now on, the menu and pages open with their first item focused.
        self.menu_ui().set_nav_used(true);
        match action {
            Action::Up => self.send_key(Key::UpArrow),
            Action::Down => self.send_key(Key::DownArrow),
            Action::Left => self.send_key(Key::LeftArrow),
            Action::Right => self.send_key(Key::RightArrow),
            Action::Accept => self.send_key(Key::Return),
            Action::Back => self.send_key(Key::Escape),
            Action::Previous => self.send_key(Key::Backtab),
            Action::Next => self.send_key(Key::Tab),
            Action::Menu if self.settings.borrow().menu_window && self.menu_win.is_some() => self.set_popout_open(!self.popout_open.get()),
            Action::Menu => self.ui.invoke_menu_button(),
            Action::Screenshot => self.take_screenshot(),
        }
    }

    fn toast(&self, message: &str) {
        self.ui.set_toast(message.into());
        if let Some(menu) = &self.menu_win {
            menu.set_toast(message.into());
        }
        self.sync_hdr_overlay();
        let weak = self.ui.as_weak();
        let message = SharedString::from(message);
        slint::Timer::single_shot(Duration::from_millis(2500), move || {
            if let Some(ui) = weak.upgrade() {
                if ui.get_toast() == message {
                    ui.set_toast(SharedString::new());
                    with_app(|app| {
                        if let Some(menu) = &app.menu_win {
                            menu.set_toast(SharedString::new());
                        }
                        app.sync_hdr_overlay();
                    });
                }
            }
        });
    }

    /// The HDR window covers the Slint window's message and stats, so it
    /// draws its own copies.
    fn sync_hdr_overlay(&self) {
        #[cfg(any(windows, target_os = "linux"))]
        if let Some(output) = self.hdr.borrow().as_ref() {
            let stats = if self.settings.borrow().show_stats && self.connected.borrow().is_some() { self.ui.get_stats().to_string() } else { String::new() };
            output.overlay(self.ui.get_toast().to_string(), stats);
        }
    }

    /// The last captured frame as currently shown, or None before the first frame.
    fn current_screens(&self) -> Option<view::Screens> {
        let frame = self.last_frame.borrow();
        let frame = frame.as_ref()?;
        let s = self.settings.borrow();
        let crop_index = if frame.is_3ds { s.crop_3ds } else { s.crop_ds };
        let crop = view::crop_for(frame.is_3ds, s.game_crops, crop_index);
        let mut options = view::RenderOptions::from_settings(&s);
        // Row-interleaved 3D is built at the top screen's size in the main
        // window. The HDR window lays screens out itself, so it gets the left eye.
        #[cfg(any(windows, target_os = "linux"))]
        let hdr = self.hdr_visible.get();
        #[cfg(not(any(windows, target_os = "linux")))]
        let hdr = false;
        if options.mode_3d == view::Mode3d::Interleaved && !hdr {
            let ui = &self.ui;
            options.interleave = Some(view::Interleave {
                width: ui.get_top_px_w().max(0) as usize,
                height: ui.get_top_px_h().max(0) as usize,
                first_row_left: ui.get_top_px_y().rem_euclid(2) == 0,
            });
        }
        Some(view::render(frame, crop, &options))
    }

    /// Save the shown screens as PNGs (F12 or the Screenshot button).
    fn take_screenshot(&self) {
        let Some(mut screens) = self.current_screens() else {
            self.toast("Nothing to capture yet");
            return;
        };
        // Only the screens that are shown: "Top screen only" hides the bottom
        // screen (unless it has its own split window), "Bottom screen only" the top.
        let (layout, split) = {
            let s = self.settings.borrow();
            (s.layout, s.split_windows)
        };
        match layout {
            4 if !split => screens.bottom = None,
            5 => screens.top = None,
            _ => {}
        }
        let dir = match screenshot::save(screens.top.as_ref(), screens.bottom.as_ref()) {
            Ok(dir) => dir,
            Err(e) => return self.toast(&format!("Could not save screenshot: {e}")),
        };
        // The kiosk has no desktop, so no clipboard.
        if !self.kiosk {
            if let Some(image) = screenshot::stacked(screens.top.as_ref(), screens.bottom.as_ref()) {
                #[cfg(windows)]
                let copied = screenshot::copy_to_clipboard(&image);
                #[cfg(target_os = "linux")]
                let copied = screenshot::copy_to_clipboard(&mut self.clipboard.borrow_mut(), &image);
                #[cfg(not(any(windows, target_os = "linux")))]
                let copied: Result<(), String> = Err("not supported".into());
                if let Err(e) = copied {
                    return self.toast(&format!("Screenshot saved to {}, but not copied: {e}", dir.display()));
                }
                return self.toast(&format!("Screenshot saved to {} and copied", dir.display()));
            }
        }
        self.toast(&format!("Screenshot saved to {}", dir.display()));
    }

    /// Text for the stats overlay, from the last second's counts.
    fn refresh_stats(&self, captured: u32, bad: u32) {
        if !self.settings.borrow().show_stats {
            return;
        }
        let connected = self.connected.borrow();
        let Some(info) = connected.as_ref() else {
            self.ui.set_stats(SharedString::new());
            return;
        };
        let mode = match self.last_frame.borrow().as_ref() {
            Some(f) if f.top_right.is_some() => "3D",
            Some(_) => "2D",
            None => "no frames",
        };
        let link = if info.superspeed { "USB 3" } else { "USB 2" };
        let text = format!(
            "Capture {captured} fps · Shown {} fps · Bad transfers {bad}/s ({} total)\n{} · {mode} · {link} · {}",
            self.ui.get_fps(),
            self.bad_total.get(),
            info.display_name(),
            info.driver.label(),
        );
        self.ui.set_stats(text.into());
        self.sync_hdr_overlay();
    }

    /// Remember where the windows are, for the next launch. Called before
    /// they close (afterwards their position is no longer reliable).
    fn remember_geometry(&self) {
        if self.kiosk {
            return;
        }
        fn geometry(window: &slint::Window, previous: Option<WindowGeometry>) -> Option<WindowGeometry> {
            if window.is_fullscreen() || window.is_minimized() {
                return previous;
            }
            if window.is_maximized() {
                // Keep the normal size to go back to, and reopen maximized.
                return previous.map(|g| WindowGeometry { maximized: true, ..g });
            }
            let size = window.size();
            // Wayland doesn't tell windows where they are: keep the size only.
            #[cfg(target_os = "linux")]
            let pos = if desktop::positions_work(window) {
                window.position()
            } else {
                previous.map(|g| slint::PhysicalPosition::new(g.x, g.y)).unwrap_or_default()
            };
            #[cfg(not(target_os = "linux"))]
            let pos = window.position();
            Some(WindowGeometry { x: pos.x, y: pos.y, width: size.width, height: size.height, maximized: false })
        }
        let mut s = self.settings.borrow_mut();
        s.window = geometry(self.ui.window(), s.window);
        if let Some(bottom) = &self.bottom {
            if s.split_windows && bottom.window().is_visible() {
                s.bottom_window = geometry(bottom.window(), s.bottom_window);
            }
        }
        if let Some(menu) = &self.menu_win {
            if self.popout_open.get() && menu.window().is_visible() {
                s.menu_window_geometry = geometry(menu.window(), s.menu_window_geometry);
            }
        }
    }

    fn render_last_frame(&self) {
        let Some(screens) = self.current_screens() else { return };
        let (src_w, src_h) = screens.top_layout_size.unwrap_or((0, 0));
        self.ui.set_top_src_w(src_w as f32);
        self.ui.set_top_src_h(src_h as f32);
        let top = screens.top.as_ref().map(view::plane_to_image).unwrap_or_default();
        let bottom = screens.bottom.as_ref().map(view::plane_to_image).unwrap_or_default();
        #[cfg(any(windows, target_os = "linux"))]
        if self.hdr_visible.get() {
            if let Some(output) = self.hdr.borrow().as_ref() {
                output.frame(std::sync::Arc::new(hdr::HdrFrame { top: screens.top, bottom: screens.bottom }));
            }
        }
        self.ui.set_top_image(top);
        if let Some(window) = &self.bottom {
            window.set_bottom_image(bottom.clone());
        }
        self.ui.set_bottom_image(bottom);
    }

    fn clear_screens(&self) {
        self.last_frame.replace(None);
        self.ui.set_top_image(Image::default());
        self.ui.set_bottom_image(Image::default());
        if let Some(window) = &self.bottom {
            window.set_bottom_image(Image::default());
        }
    }

    fn handle_event(&self, event: Event) {
        let ui = &self.ui;
        match event {
            Event::Frame => {
                if let Some(frame) = self.capture.take_frame() {
                    if let Some(old) = self.last_frame.replace(Some(frame)) {
                        self.capture.recycle(old);
                    }
                    self.frame_count.set(self.frame_count.get() + 1);
                    self.render_last_frame();
                }
            }
            Event::Devices(devices) => {
                let items: Vec<DeviceItem> = devices
                    .iter()
                    .map(|d| DeviceItem {
                        name: d.display_name().into(),
                        detail: format!("{}{}", d.driver.label(), if d.superspeed { " · USB 3" } else { "" }).into(),
                    })
                    .collect();
                ui.set_devices(ModelRc::new(VecModel::from(items)));
                self.devices.replace(devices);
            }
            Event::Connecting(info) => {
                ui.set_connecting(true);
                ui.set_status_message(format!("Connecting to {}…", info.display_name()).into());
            }
            Event::Connected { info, can_3d, board_3d } => {
                ui.set_connecting(false);
                ui.set_connected(true);
                ui.set_can_3d(can_3d);
                ui.set_no_3d_reason(no_3d_reason(&info, can_3d, board_3d).into());
                ui.set_is_3ds(info.board.is_3ds());
                ui.set_device_name(info.display_name().into());
                ui.set_device_driver(info.driver.label().into());
                ui.set_status_message(SharedString::new());
                ui.set_menu_open(false);
                self.bad_total.set(0);
                ui.set_page(SharedString::new());
                self.connected.replace(Some(info));
                self.refresh_crops();
                self.update_hdr();
            }
            Event::Disconnected(reason) => {
                let was_connected = self.connected.replace(None).is_some();
                ui.set_connected(false);
                ui.set_connecting(false);
                ui.set_can_3d(false);
                ui.set_no_3d_reason("Needs a New 3DS XL board with 3D support on a USB 3 port".into());
                ui.set_fps(0);
                if let Some(reason) = &reason {
                    ui.set_status_message(reason.as_str().into());
                } else if was_connected {
                    ui.set_status_message("Disconnected".into());
                } else {
                    // An open cancelled by Disconnect: don't leave "Connecting to…".
                    ui.set_status_message(SharedString::new());
                }
                self.clear_screens();
                self.update_hdr();
            }
        }
    }
}

/// Runs a power command in kiosk mode. The kiosk installer grants the
/// service user passwordless sudo for exactly these commands.
fn power_command(action: &str) -> Result<(), String> {
    let args: &[&str] = match action {
        "poweroff" => &["-n", "/usr/bin/systemctl", "poweroff"],
        "reboot" => &["-n", "/usr/bin/systemctl", "reboot"],
        _ => return Err(format!("unknown power action {action}")),
    };
    let status = std::process::Command::new("sudo").args(args).status().map_err(|e| e.to_string())?;
    if status.success() { Ok(()) } else { Err(format!("sudo exited with {status}")) }
}

/// Turn vsync on or off for the window being drawn. Slint's OpenGL renderer
/// always asks for vsync, but the context is current during the rendering
/// notifier, so its swap interval can be changed there (WGL on Windows,
/// EGL or GLX on a Linux desktop).
#[cfg(any(windows, target_os = "linux"))]
fn apply_vsync(api: &slint::GraphicsAPI<'_>, applied: &mut Option<bool>, vsync: bool) {
    if *applied == Some(vsync) {
        return;
    }
    if let slint::GraphicsAPI::NativeOpenGL { get_proc_address } = api {
        #[cfg(windows)]
        {
            let f = get_proc_address(c"wglSwapIntervalEXT");
            if !f.is_null() {
                // SAFETY: wglSwapIntervalEXT is BOOL WINAPI (int interval).
                let swap_interval: extern "system" fn(i32) -> i32 = unsafe { std::mem::transmute(f) };
                swap_interval(vsync as i32);
            }
        }
        #[cfg(target_os = "linux")]
        desktop::set_swap_interval(get_proc_address, vsync as i32);
    }
    *applied = Some(vsync);
}

/// Per-frame hook for a window: applies the VSync setting, and for black
/// frame insertion decides whether each refresh shows the game or black,
/// asking for the next redraw right away so the window redraws on every
/// vsync. Returns false when the renderer does not support hooks (software
/// renderer).
fn install_frame_hook(window: &slint::Window, bottom: bool, set_black: impl Fn(bool) + 'static) -> bool {
    #[cfg(any(windows, target_os = "linux"))]
    let mut applied_vsync = None;
    window
        .set_rendering_notifier(move |state, _api| match state {
            slint::RenderingState::BeforeRendering => {
                let mut black = false;
                with_app(|app| {
                    black = app.bfi_frame(bottom);
                    // BFI needs every refresh, so it keeps vsync on. The
                    // kiosk always flips on vsync (DRM/KMS).
                    #[cfg(any(windows, target_os = "linux"))]
                    if !app.kiosk {
                        apply_vsync(_api, &mut applied_vsync, app.settings.borrow().vsync || app.bfi_active(bottom));
                    }
                });
                set_black(black);
            }
            slint::RenderingState::AfterRendering => with_app(|app| {
                if app.bfi_active(bottom) {
                    let window = if bottom { app.bottom.as_ref().map(|b| b.window()) } else { Some(app.ui.window()) };
                    if let Some(window) = window {
                        window.request_redraw();
                    }
                }
            }),
            _ => {}
        })
        .is_ok()
}

/// Depth slider range on the 3D page, in source pixels.
const MAX_DEPTH: i32 = 10;

/// Put the windows back where they were last time, if that is still on a
/// connected monitor.
fn restore_geometry(app: &App) {
    if app.kiosk {
        return;
    }
    let visible = |g: &WindowGeometry| {
        #[cfg(windows)]
        {
            // Somewhere along the title bar must be on a monitor.
            let y = g.y + 16;
            [g.x + 40, g.x + g.width as i32 / 2, g.x + g.width as i32 - 40].into_iter().any(|x| hdr::on_a_monitor(x, y))
        }
        // On X11 the monitors are only known once the window is shown;
        // see `desktop::bring_onscreen`.
        #[cfg(not(windows))]
        {
            let _ = g;
            true
        }
    };
    let s = app.settings.borrow();
    let place = |window: &slint::Window, g: Option<WindowGeometry>| {
        if let Some(g) = g.filter(|g| g.width >= 200 && g.height >= 150 && visible(g)) {
            window.set_size(slint::PhysicalSize::new(g.width, g.height));
            window.set_position(slint::PhysicalPosition::new(g.x, g.y));
        }
    };
    place(app.ui.window(), s.window);
    if let Some(bottom) = &app.bottom {
        place(bottom.window(), s.bottom_window);
    }
}

/// Why 3D capture is unavailable on this board, for the 3D page.
fn no_3d_reason(info: &DeviceInfo, can_3d: bool, board_3d: bool) -> &'static str {
    use capture::BoardKind;
    match info.board {
        _ if can_3d => "",
        BoardKind::OldDs | BoardKind::NewDs => "DS boards have no 3D screen to capture",
        BoardKind::Old3ds => "Older 3DS boards can only capture in 2D",
        BoardKind::New3dsXl if !board_3d => "The board's firmware doesn't enable 3D. Newer Loopy firmware (2024) can turn it on",
        BoardKind::New3dsXl => "The board supports 3D but is on a USB 2 link. Use a USB 3 port on the PC itself, with a USB 3 cable and no hub",
    }
}

fn main() -> Result<(), slint::PlatformError> {
    // `--probe`: report each board's link and 3D support, test capture, and exit.
    if std::env::args().any(|a| a == "--probe") {
        print!("{}", capture::probe(3.0));
        return Ok(());
    }
    // Kiosk mode: fullscreen on a single output, power controls instead of Quit.
    let kiosk = std::env::args().any(|a| a == "--kiosk");
    // `--device <serial>`: only use that board (one per window when running two).
    let pinned_device = std::env::args().skip_while(|a| a != "--device").nth(1);
    let ui = AppWindow::new()?;
    // Matches cc3dsfs-revamped.desktop, so desktops show the app's name and
    // icon (Wayland has no other way to set a window's icon). Distinct from
    // the original cc3dsfs, which may be installed too.
    #[cfg(target_os = "linux")]
    if !kiosk {
        let _ = slint::set_xdg_app_id("cc3dsfs-revamped");
    }
    let bottom = if kiosk { None } else { Some(BottomWindow::new()?) };
    // The pop-out menu: the same window component, showing only the menu.
    let menu_win = if kiosk {
        None
    } else {
        let menu = AppWindow::new()?;
        menu.set_menu_only(true);
        Some(menu)
    };
    let mut settings = Settings::load();
    if kiosk {
        settings.split_windows = false;
        settings.menu_window = false;
    }
    ui.set_kiosk(kiosk);
    ui.set_hdr_supported(cfg!(windows) && !kiosk);

    let audio = AudioOutput::new();
    let mut audio_devices = vec!["Default".to_string()];
    audio_devices.extend(audio::output_device_names());
    ui.set_audio_devices(string_model(audio_devices.clone()));

    let weak = ui.as_weak();
    // A pinned board is connected below, so the worker never tries another one first.
    let capture = CaptureManager::new(audio.queue.clone(), settings.auto_connect && pinned_device.is_none(), move |event| {
        let _ = weak.upgrade_in_event_loop(move |_| with_app(|app| app.handle_event(event)));
    });
    if pinned_device.is_some() {
        capture.connect(pinned_device.clone());
    }
    capture.set_3d(view::capture_3d_needed(&settings));
    audio.settings.set_volume(settings.volume as f32 / 100.0);
    audio.settings.set_muted(settings.muted);
    audio.queue.set_delay_ms(settings.audio_delay_ms);

    let app = Rc::new(App {
        ui: ui.clone_strong(),
        bottom: bottom.as_ref().map(|b| b.clone_strong()),
        menu_win: menu_win.as_ref().map(|m| m.clone_strong()),
        popout_open: Cell::new(false),
        kiosk,
        // With the menu in its own window, the main window shows the game
        // from the start (and never reports a menu over it).
        menu_shown: Cell::new(!settings.menu_window),
        #[cfg(any(windows, target_os = "linux"))]
        hdr: RefCell::new(None),
        #[cfg(any(windows, target_os = "linux"))]
        hdr_visible: Cell::new(false),
        #[cfg(any(windows, target_os = "linux"))]
        hdr_preview: Cell::new(None),
        capture,
        audio: RefCell::new(audio),
        settings: RefCell::new(settings),
        devices: RefCell::new(Vec::new()),
        connected: RefCell::new(None),
        last_frame: RefCell::new(None),
        frame_count: Cell::new(0),
        audio_devices: RefCell::new(audio_devices),
        bfi: RefCell::new(bfi::Bfi::default()),
        bfi_bottom: RefCell::new(bfi::Bfi::default()),
        bfi_supported: Cell::new(false),
        pinned_device,
        save_timer: slint::Timer::default(),
        bad_total: Cell::new(0),
        #[cfg(target_os = "linux")]
        clipboard: RefCell::new(None),
    });
    APP.with(|a| *a.borrow_mut() = Some(app.clone()));

    let weak = ui.as_weak();
    let supported = install_frame_hook(ui.window(), false, move |black| {
        if let Some(ui) = weak.upgrade() {
            if ui.get_bfi_black() != black {
                ui.set_bfi_black(black);
            }
        }
    });
    app.bfi_supported.set(supported);
    // The Pi kiosk always flips on vsync (DRM/KMS), so it has no toggle.
    ui.set_vsync_supported(cfg!(any(windows, target_os = "linux")) && !kiosk && supported);
    if let Some(bottom) = &bottom {
        let weak = bottom.as_weak();
        install_frame_hook(bottom.window(), true, move |black| {
            if let Some(bottom) = weak.upgrade() {
                if bottom.get_bfi_black() != black {
                    bottom.set_bfi_black(black);
                }
            }
        });
    }

    app.push_settings_to_ui();
    app.sync_bottom_window();
    app.open_audio();
    ui.set_presets(ModelRc::new(VecModel::from(
        presets::PRESETS.iter().map(|p| DeviceItem { name: p.name.into(), detail: p.hint.into() }).collect::<Vec<_>>(),
    )));
    app.refresh_profiles();

    let load_settings = |mut new: Settings, message: String| {
        with_app(|app| {
            // Where the windows are, and whether the menu has its own
            // window, are not part of a profile or a reset.
            {
                let current = app.settings.borrow();
                (new.window, new.bottom_window, new.menu_window_geometry, new.fullscreen, new.menu_window) =
                    (current.window, current.bottom_window, current.menu_window_geometry, current.fullscreen, current.menu_window);
            }
            // The kiosk has no second window: a profile saved on a PC with
            // split windows would otherwise hide the bottom screen.
            if app.kiosk {
                new.split_windows = false;
            }
            let previous = app.settings.replace(new);
            app.push_settings_to_ui();
            app.apply_settings(&previous);
            app.toast(&message);
        })
    };

    // The main window and the pop-out menu window run the same menu, so
    // they get the same handlers.
    for (ui, is_menu) in std::iter::once((&ui, false)).chain(menu_win.as_ref().map(|m| (m, true))) {
        let weak = ui.as_weak();
        ui.on_settings_changed(move || {
            let Some(source) = weak.upgrade() else { return };
            with_app(|app| {
                let previous = app.settings.borrow().clone();
                app.pull_settings_from_ui(&source);
                app.apply_settings(&previous);
                // The other window shows the same settings.
                let other = if is_menu { Some(&app.ui) } else { app.menu_win.as_ref() };
                if let Some(other) = other {
                    app.push_settings_to(other);
                }
                app.refresh_crops();
            })
        });

        ui.on_connect_device(|index| {
            with_app(|app| {
                let serial = app.devices.borrow().get(index as usize).map(|d| d.serial.clone());
                app.capture.connect(serial);
            })
        });

        ui.on_disconnect(|| with_app(|app| app.capture.disconnect()));

        // Only the main window's menu covers the game.
        if !is_menu {
            ui.on_menu_visibility_changed(|shown| {
                with_app(|app| {
                    // Opened while the HDR window had the screen (a controller, or a
                    // shortcut typed there): take the focus back, or Windows shows the
                    // taskbar over the fullscreen menu.
                    #[cfg(windows)]
                    if shown && !app.menu_shown.get() && app.hdr_visible.get() && app.hdr_preview.get().is_none() {
                        let _ = app.ui.show();
                        if let Some(hwnd) = app.main_hwnd() {
                            hdr::activate(hwnd);
                        }
                    }
                    app.menu_shown.set(shown);
                    if shown {
                        app.refresh_hdr_status();
                    }
                    app.update_hdr();
                })
            });
        }

        ui.on_popout_menu(|open| with_app(|app| app.set_popout_open(open)));

        ui.on_toggle_fullscreen(|| with_app(|app| app.toggle_fullscreen()));

        ui.on_save_profile(|slot| {
            with_app(|app| {
                let slot = slot as usize;
                match app.settings.borrow().save_profile(slot) {
                    Ok(()) => app.toast(&format!("Profile {} saved", slot + 1)),
                    Err(e) => app.toast(&format!("Could not save profile: {e}")),
                }
                app.refresh_profiles();
            })
        });

        ui.on_load_profile(move |slot| {
            if let Some(profile) = Settings::load_profile(slot as usize) {
                load_settings(profile, format!("Profile {} loaded", slot + 1));
            }
        });

        ui.on_reset_settings(move || load_settings(Settings::default(), "Settings reset".into()));

        ui.on_apply_preset(move |index| {
            let Some(preset) = presets::PRESETS.get(index as usize) else { return };
            let mut settings = None;
            with_app(|app| settings = Some(app.settings.borrow().clone()));
            if let Some(mut s) = settings {
                preset.apply(&mut s);
                load_settings(s, format!("{} applied", preset.name));
            }
        });

        ui.on_screenshot(|| with_app(|app| app.take_screenshot()));
        ui.on_notify(|message| with_app(|app| app.toast(&message)));
        // Arrow keys and the D-pad move the focus with Tab / Shift+Tab, after
        // the key that asked for it has been handled.
        let weak = ui.as_weak();
        ui.on_nav_move(move |direction| {
            let weak = weak.clone();
            slint::Timer::single_shot(Duration::ZERO, move || {
                let Some(ui) = weak.upgrade() else { return };
                let key = if direction < 0 { slint::platform::Key::Backtab } else { slint::platform::Key::Tab };
                with_app(|app| app.send_key_to(&ui, key))
            });
        });

        ui.on_quit(|| {
            with_app(|app| app.remember_geometry());
            let _ = slint::quit_event_loop();
        });

        ui.on_power(|action| {
            with_app(|app| {
                // Don't lose a change made just before powering off.
                app.save_now();
                if let Err(e) = power_command(action.as_str()) {
                    app.toast(&format!("Could not {action}: {e}"));
                }
            })
        });
    }

    if let Some(menu) = &menu_win {
        // Closing the menu window closes the menu, like Resume.
        menu.window().on_close_requested(|| {
            with_app(|app| app.set_popout_open(false));
            CloseRequestResponse::HideWindow
        });
    }

    ui.window().on_close_requested(|| {
        with_app(|app| app.remember_geometry());
        let _ = slint::quit_event_loop();
        CloseRequestResponse::HideWindow
    });

    if let Some(bottom) = &bottom {
        bottom.window().on_close_requested(|| {
            with_app(|app| {
                app.remember_geometry();
                app.ui.set_split_windows(false);
                app.ui.invoke_settings_changed();
            });
            CloseRequestResponse::HideWindow
        });

        let f11 = SharedString::from(slint::platform::Key::F11);
        let escape = SharedString::from(slint::platform::Key::Escape);
        bottom.on_key(move |text| {
            with_app(|app| {
                if text == f11 {
                    if let Some(bottom) = &app.bottom {
                        let window = bottom.window();
                        window.set_fullscreen(!window.is_fullscreen());
                    }
                } else if text == escape {
                    app.ui.set_menu_open(true);
                    let _ = app.ui.show();
                } else {
                    // Same shortcuts as the main window (F12, 1-4, Tab…).
                    app.ui.invoke_hotkey(text);
                }
            })
        });
    }

    // Clock and frame-rate counter.
    let clock_timer = slint::Timer::default();
    let update_clock = || {
        with_app(|app| {
            app.ui.set_clock(chrono::Local::now().format("%H:%M").to_string().into());
            app.ui.set_fps(app.frame_count.replace(0));
            let (captured, bad) = app.capture.take_stats();
            app.bad_total.set(app.bad_total.get() + bad);
            app.refresh_stats(captured, bad);
            app.refresh_bfi_status();
        })
    };
    update_clock();
    clock_timer.start(slint::TimerMode::Repeated, Duration::from_secs(1), update_clock);

    // Controllers, polled about once a frame.
    let pad_timer = slint::Timer::default();
    let pads = RefCell::new(gamepad::Gamepads::new());
    pad_timer.start(slint::TimerMode::Repeated, Duration::from_millis(16), move || {
        let actions = pads.borrow_mut().poll(std::time::Instant::now());
        for action in actions {
            with_app(|app| app.pad_action(action));
        }
    });

    // Keep the pop-out menu window's status (connection, clock, devices…)
    // in step with the main window while it is open.
    let menu_sync_timer = slint::Timer::default();
    if menu_win.is_some() {
        menu_sync_timer.start(slint::TimerMode::Repeated, Duration::from_millis(200), || with_app(|app| app.sync_menu_window()));
    }

    // Keep the HDR window over the live preview or the game as pages open and
    // close and the window moves, resizes or changes mode.
    let hdr_timer = slint::Timer::default();
    if cfg!(any(windows, target_os = "linux")) && !kiosk {
        hdr_timer.start(slint::TimerMode::Repeated, Duration::from_millis(100), || {
            with_app(|app| app.place_hdr())
        });
    }

    restore_geometry(&app);
    ui.show()?;
    #[cfg(target_os = "linux")]
    if !kiosk {
        let weak = ui.as_weak();
        desktop::when_created(
            move || weak.upgrade().is_some_and(|ui| desktop::protocol(ui.window()).is_some()),
            || {
                with_app(|app| {
                    desktop::bring_onscreen(app.ui.window());
                    // HDR draws into the window's Wayland surface; X11 has no HDR.
                    app.ui.set_hdr_supported(hdr::parent_of(app.ui.window()).is_some());
                    app.update_hdr();
                })
            },
        );
    }
    if !kiosk && app.settings.borrow().window.is_some_and(|g| g.maximized) {
        ui.window().set_maximized(true);
    }
    app.update_split_window();
    if kiosk || app.settings.borrow().fullscreen {
        ui.window().set_fullscreen(true);
        ui.set_fullscreen(true);
    }
    slint::run_event_loop()?;

    // Remember fullscreen state for next launch (kiosk is always fullscreen).
    with_app(|app| {
        if !app.kiosk {
            app.settings.borrow_mut().fullscreen = app.ui.window().is_fullscreen();
        }
        app.save_now();
    });
    APP.with(|a| a.borrow_mut().take());
    drop(app);
    Ok(())
}
