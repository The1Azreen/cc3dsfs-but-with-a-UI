//! Persistent settings and profile slots, stored as JSON in %APPDATA%\cc3dsfs
//! (Windows) or ~/.config/cc3dsfs-revamped (Linux).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub const NUM_PROFILES: usize = 4;

/// A window's last size and position, in physical pixels. The position
/// includes the window frame; the size is the inside of the window.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Index into `LAYOUTS` in the UI.
    pub layout: i32,
    /// Bottom screen size relative to the top screen.
    pub bottom_scale: f32,
    /// Where the smaller screen sits along the shared edge (0 = start, 0.5 = centre, 1 = end).
    pub screen_offset: f32,
    /// Gap between screens, in source pixels.
    pub separator: i32,
    pub integer_scaling: bool,
    pub smoothing: bool,
    pub top_rotation: i32,
    pub bottom_rotation: i32,
    /// Tate mode: turns the whole console view (both screens and the layout)
    /// for a monitor on its side or a game held sideways.
    /// 0 off, 1 turned right (90° clockwise), 2 turned left.
    pub tate: i32,
    pub crop_3ds: i32,
    pub crop_ds: i32,
    pub game_crops: bool,
    pub volume: i32,
    pub muted: bool,
    pub audio_device: String,
    pub enable_3d: bool,
    /// How 3D frames are shown: 0 = left eye, 1 = side by side, 2 = anaglyph
    /// glasses, 3 = row interleaved.
    pub mode_3d: i32,
    /// Use the right eye as the left (cyan/red glasses, or right-eye-first displays).
    pub swap_eyes: bool,
    /// Glasses colours for the anaglyph mode: 0 red/cyan, 1 red/cyan grey,
    /// 2 green/magenta, 3 amber/blue, 4 red/cyan full colour.
    pub anaglyph_style: i32,
    /// Moves the two eye images apart (positive, further away) or together
    /// (negative), in source pixels.
    pub depth_shift: i32,
    /// Side by side: squeeze both eyes into one normal-width image (half SBS)
    /// instead of putting two full-width eyes next to each other.
    pub sbs_half: bool,
    /// Side by side: draw the bottom screen under the 3D top screen in each
    /// eye, for VR headsets and 3D TVs that only show one image.
    pub sbs_bottom: bool,
    /// 0 off, 1 GBA screen colours.
    pub color_correction: i32,
    /// fps / bad transfers / capture mode overlay over the game.
    pub show_stats: bool,
    /// Sound delay in milliseconds, to match a display that adds video lag.
    pub audio_delay_ms: i32,
    /// Last size and position of the main and split bottom windows.
    pub window: Option<WindowGeometry>,
    pub bottom_window: Option<WindowGeometry>,
    /// Last size and position of the pop-out menu window.
    pub menu_window_geometry: Option<WindowGeometry>,
    /// Open the HOME Menu and settings in their own window, leaving the
    /// main window to the game.
    pub menu_window: bool,
    pub fullscreen: bool,
    pub split_windows: bool,
    pub auto_connect: bool,
    pub theme: i32,
    /// Screen filter: 0 off, 1 LCD grid, 2 fine grid, 3 scanlines.
    pub filter_style: i32,
    /// Filter strength in percent.
    pub filter_strength: f32,
    /// Windows: show the game in an HDR window (see `hdr.rs`).
    pub hdr_output: bool,
    /// Brightness of SDR white in the HDR window, in nits, before the
    /// filter compensation.
    pub hdr_brightness: f32,
    /// Black frame insertion: 0 off, 1 auto, 2.. = 1.. black frames per
    /// game frame (see `bfi.rs`).
    pub bfi: i32,
    /// Wait for the display's refresh before showing a frame. Off lowers
    /// latency but can tear. BFI keeps it on.
    pub vsync: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            layout: 0,
            bottom_scale: 1.0,
            screen_offset: 0.5,
            separator: 0,
            integer_scaling: false,
            smoothing: false,
            top_rotation: 0,
            bottom_rotation: 0,
            tate: 0,
            crop_3ds: 0,
            crop_ds: 0,
            game_crops: false,
            volume: 100,
            muted: false,
            audio_device: String::new(),
            enable_3d: false,
            mode_3d: 0,
            swap_eyes: false,
            anaglyph_style: 0,
            depth_shift: 0,
            sbs_half: false,
            sbs_bottom: false,
            color_correction: 0,
            show_stats: false,
            audio_delay_ms: 0,
            window: None,
            bottom_window: None,
            menu_window_geometry: None,
            menu_window: false,
            fullscreen: false,
            split_windows: false,
            auto_connect: true,
            theme: 0,
            filter_style: 0,
            filter_strength: 30.0,
            hdr_output: false,
            hdr_brightness: 300.0,
            bfi: 0,
            vsync: true,
        }
    }
}

/// On Linux the original cc3dsfs keeps its settings in ~/.config/cc3dsfs,
/// so this version uses its own folder there.
#[cfg(target_os = "linux")]
const CONFIG_FOLDER: &str = "cc3dsfs-revamped";
#[cfg(not(target_os = "linux"))]
const CONFIG_FOLDER: &str = "cc3dsfs";

fn config_dir() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join(CONFIG_FOLDER);
    #[cfg(target_os = "linux")]
    migrate_linux_settings(&base.join("cc3dsfs"), &dir);
    dir
}

/// Earlier Linux builds (and the Pi kiosk) kept their settings in
/// ~/.config/cc3dsfs: copy them over the first time. The original
/// cc3dsfs's own files there (*.cfg) are left alone.
#[cfg(target_os = "linux")]
fn migrate_linux_settings(old: &std::path::Path, new: &std::path::Path) {
    if new.exists() || !old.join("settings.json").exists() {
        return;
    }
    if std::fs::create_dir_all(new).is_err() {
        return;
    }
    let names = std::iter::once("settings.json".to_string()).chain((1..=NUM_PROFILES).map(|n| format!("profile_{n}.json")));
    for name in names {
        let from = old.join(&name);
        if from.exists() {
            let _ = std::fs::copy(&from, new.join(&name));
        }
    }
}

fn settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

fn profile_path(slot: usize) -> PathBuf {
    config_dir().join(format!("profile_{}.json", slot + 1))
}

fn read(path: PathBuf) -> Option<Settings> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn write(path: PathBuf, settings: &Settings) -> Result<(), String> {
    std::fs::create_dir_all(config_dir()).map_err(|e| e.to_string())?;
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| e.to_string())
}

impl Settings {
    pub fn load() -> Self {
        read(settings_path()).unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        write(settings_path(), self)
    }

    pub fn load_profile(slot: usize) -> Option<Self> {
        read(profile_path(slot))
    }

    pub fn save_profile(&self, slot: usize) -> Result<(), String> {
        write(profile_path(slot), self)
    }

    pub fn profile_exists(slot: usize) -> bool {
        profile_path(slot).exists()
    }
}
