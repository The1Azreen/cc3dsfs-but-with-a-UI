//! HDR output on Linux desktops running Wayland: a subsurface of the main
//! window drawn with Vulkan, in HDR10 (PQ) or scRGB. The compositor learns
//! the colour space through its colour management protocol (Mesa sets it up
//! for the swap chain), and the display's HDR state and peak brightness come
//! from the same protocol.
//!
//! The subsurface takes no input, so keys and clicks reach the main window as
//! usual; it only covers the game (or the menu's live preview). X11 has no
//! HDR, so this is Wayland only.

use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ash::vk;
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::protocol::{wl_compositor, wl_region, wl_registry, wl_subcompositor, wl_subsurface, wl_surface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::wp::color_management::v1::client::{
    wp_color_management_surface_feedback_v1 as feedback, wp_color_manager_v1 as manager, wp_image_description_info_v1 as desc_info,
    wp_image_description_v1 as desc,
};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};

use super::{DisplayInfo, HdrEvent, HdrFrame, Mode, Params, overlay_text_px, rgba_into, shader_params};
use crate::bfi::Bfi;
use crate::settings::Settings;

// ---------------------------------------------------------------------------
// The main window

/// The main window's Wayland connection and surface.
#[derive(Clone, Copy)]
pub struct Parent {
    display: *mut c_void,
    surface: *mut c_void,
}

// SAFETY: libwayland's display and proxies may be used from any thread; each
// user here has its own event queue. The main window outlives the HDR output.
unsafe impl Send for Parent {}

/// The window's Wayland handles, or None on X11 or DRM/KMS.
pub fn parent_of(window: &slint::Window) -> Option<Parent> {
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    let handle = window.window_handle();
    let surface = match handle.window_handle().ok()?.as_raw() {
        RawWindowHandle::Wayland(w) => w.surface.as_ptr(),
        _ => return None,
    };
    let display = match handle.display_handle().ok()?.as_raw() {
        RawDisplayHandle::Wayland(d) => d.display.as_ptr(),
        _ => return None,
    };
    Some(Parent { display, surface })
}

impl Parent {
    /// A connection of our own to the window's display, with its own queue.
    fn connect(&self) -> Result<(Connection, EventQueue<State>, wl_surface::WlSurface), String> {
        // SAFETY: the display pointer comes from the live main window.
        let backend = unsafe { Backend::from_foreign_display(self.display.cast()) };
        let conn = Connection::from_backend(backend);
        // SAFETY: the pointer is the main window's live wl_surface.
        let id = unsafe { ObjectId::from_ptr(wl_surface::WlSurface::interface(), self.surface.cast()) }.map_err(|_| "invalid window surface")?;
        let surface = wl_surface::WlSurface::from_id(&conn, id).map_err(|_| "invalid window surface")?;
        let queue = conn.new_event_queue();
        Ok((conn, queue, surface))
    }
}

/// HDR state of the display showing the window, from the compositor's
/// preferred colour description for it. None without colour management.
pub fn display_info(parent: &Parent) -> Option<DisplayInfo> {
    let (conn, mut queue, surface) = parent.connect().ok()?;
    let mut state = State::default();
    conn.display().get_registry(&queue.handle(), ());
    queue.roundtrip(&mut state).ok()?;
    let manager = state.color_manager.clone()?;
    let feedback = manager.get_surface_feedback(&surface, &queue.handle(), ());
    let info = preferred(&mut queue, &mut state, &feedback).map(|d| d.display_info());
    feedback.destroy();
    manager.destroy();
    let _ = conn.flush();
    info
}

/// The compositor's preferred description for the surface of `feedback`.
fn preferred(queue: &mut EventQueue<State>, state: &mut State, feedback: &feedback::WpColorManagementSurfaceFeedbackV1) -> Option<Description> {
    state.description = Description::default();
    let description = feedback.get_preferred(&queue.handle(), ());
    for _ in 0..4 {
        if state.description.ready || state.description.failed {
            break;
        }
        queue.roundtrip(state).ok()?;
    }
    let mut result = None;
    if state.description.ready {
        description.get_information(&queue.handle(), ());
        for _ in 0..4 {
            if state.description.info_done {
                break;
            }
            if queue.roundtrip(state).is_err() {
                break;
            }
        }
        result = state.description.info_done.then(|| state.description.clone());
    }
    description.destroy();
    result
}

// ---------------------------------------------------------------------------
// Wayland protocol state

#[derive(Default, Clone)]
struct Description {
    ready: bool,
    failed: bool,
    info_done: bool,
    pq: bool,
    /// BT.2020 primaries: the display is driven in HDR (wide gamut) mode.
    bt2020: bool,
    /// cd/m².
    reference: f32,
    target_max: f32,
    max_cll: f32,
}

impl Description {
    /// The display's peak, in cd/m² as the desktop reports it.
    fn peak(&self) -> f32 {
        if self.target_max > 0.0 { self.target_max } else { self.max_cll }
    }

    /// For the Video page.
    fn display_info(&self) -> DisplayInfo {
        // KDE describes an HDR output with BT.2020 primaries and its SDR
        // brightness as the reference; others may use PQ, or at least
        // leave headroom above the reference white.
        let hdr_enabled = self.pq || self.bt2020 || (self.reference > 0.0 && self.peak() > self.reference * 1.25);
        DisplayInfo { hdr_enabled, max_nits: self.peak() }
    }

    /// The peak in the PQ signal's terms, for the highlight roll-off.
    /// Compositors show PQ's reference white (203 cd/m², BT.2408) at the
    /// desktop's own SDR white, `reference`, and scale the rest with it.
    fn signal_peak(&self) -> Option<f32> {
        let reference = if self.reference > 0.0 { self.reference } else { 203.0 };
        (self.peak() > 0.0).then(|| self.peak() * 203.0 / reference)
    }
}

#[derive(Default)]
struct State {
    compositor: Option<wl_compositor::WlCompositor>,
    subcompositor: Option<wl_subcompositor::WlSubcompositor>,
    viewporter: Option<wp_viewporter::WpViewporter>,
    color_manager: Option<manager::WpColorManagerV1>,
    description: Description,
    /// The preferred description changed (the window moved to another display).
    preferred_changed: bool,
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(state: &mut Self, registry: &wl_registry::WlRegistry, event: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_registry::Event::Global { name, interface, version } = event {
            match interface.as_str() {
                "wl_compositor" => state.compositor = Some(registry.bind(name, version.min(4), qh, ())),
                "wl_subcompositor" => state.subcompositor = Some(registry.bind(name, 1, qh, ())),
                "wp_viewporter" => state.viewporter = Some(registry.bind(name, 1, qh, ())),
                "wp_color_manager_v1" => state.color_manager = Some(registry.bind(name, version.min(1), qh, ())),
                _ => {}
            }
        }
    }
}

delegate_noop!(State: wl_compositor::WlCompositor);
delegate_noop!(State: wl_subcompositor::WlSubcompositor);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: wl_subsurface::WlSubsurface);
delegate_noop!(State: wl_region::WlRegion);
delegate_noop!(State: wp_viewporter::WpViewporter);
delegate_noop!(State: wp_viewport::WpViewport);
delegate_noop!(State: ignore manager::WpColorManagerV1);

impl Dispatch<feedback::WpColorManagementSurfaceFeedbackV1, ()> for State {
    fn event(state: &mut Self, _: &feedback::WpColorManagementSurfaceFeedbackV1, event: feedback::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let feedback::Event::PreferredChanged { .. } = event {
            state.preferred_changed = true;
        }
    }
}

impl Dispatch<desc::WpImageDescriptionV1, ()> for State {
    fn event(state: &mut Self, _: &desc::WpImageDescriptionV1, event: desc::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            desc::Event::Ready { .. } | desc::Event::Ready2 { .. } => state.description.ready = true,
            desc::Event::Failed { .. } => state.description.failed = true,
            _ => {}
        }
    }
}

impl Dispatch<desc_info::WpImageDescriptionInfoV1, ()> for State {
    fn event(state: &mut Self, _: &desc_info::WpImageDescriptionInfoV1, event: desc_info::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let d = &mut state.description;
        match event {
            desc_info::Event::TfNamed { tf: WEnum::Value(tf) } => d.pq = tf == manager::TransferFunction::St2084Pq,
            desc_info::Event::PrimariesNamed { primaries: WEnum::Value(p) } => d.bt2020 = p == manager::Primaries::Bt2020,
            desc_info::Event::TargetMaxCll { max_cll } => d.max_cll = max_cll as f32,
            desc_info::Event::Luminances { reference_lum, .. } => d.reference = reference_lum as f32,
            desc_info::Event::TargetLuminance { max_lum, .. } => d.target_max = max_lum as f32,
            desc_info::Event::Done => d.info_done = true,
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Public interface, as on Windows

enum Command {
    /// Show over `rect` of the main window (x, y, w, h in physical pixels from
    /// its top-left corner; the whole window when it is fullscreen).
    Place { rect: [i32; 4], scale: f64, mode: Mode },
    Hide,
    Frame(Arc<HdrFrame>),
    Settings(Box<Settings>),
    /// Message and stats text drawn over the game (empty = none), since the
    /// Slint window's own copies are under the HDR surface.
    Overlay { toast: String, stats: String },
    Quit,
}

pub struct HdrOutput {
    tx: Sender<Command>,
    thread: Option<JoinHandle<()>>,
    /// Refresh rate measured by black frame insertion, as f32 bits (0 = unknown).
    refresh_hz: Arc<AtomicU32>,
}

impl HdrOutput {
    pub fn new(parent: Parent, events: impl Fn(HdrEvent) + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        let refresh_hz = Arc::new(AtomicU32::new(0));
        let refresh = refresh_hz.clone();
        let thread = std::thread::Builder::new()
            .name("hdr-output".into())
            .spawn(move || {
                if let Err(e) = run(parent, rx, &events, &refresh) {
                    events(HdrEvent::Error(e));
                }
            })
            .expect("failed to spawn HDR thread");
        Self { tx, thread: Some(thread), refresh_hz }
    }

    pub fn refresh_hz(&self) -> Option<f32> {
        Some(f32::from_bits(self.refresh_hz.load(Ordering::Relaxed))).filter(|&hz| hz > 0.0)
    }

    /// Show over part of the main window: `rect` is x, y, w, h in physical
    /// pixels from its top-left corner, `scale` the window's scale factor.
    pub fn place(&self, rect: [i32; 4], scale: f64, mode: Mode) {
        let _ = self.tx.send(Command::Place { rect, scale, mode });
    }

    pub fn hide(&self) {
        let _ = self.tx.send(Command::Hide);
    }

    pub fn frame(&self, frame: Arc<HdrFrame>) {
        let _ = self.tx.send(Command::Frame(frame));
    }

    pub fn overlay(&self, toast: String, stats: String) {
        let _ = self.tx.send(Command::Overlay { toast, stats });
    }

    pub fn settings(&self, settings: &Settings) {
        let _ = self.tx.send(Command::Settings(Box::new(settings.clone())));
    }
}

impl Drop for HdrOutput {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Quit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

// ---------------------------------------------------------------------------
// Output thread

/// The subsurface while shown.
struct Shown {
    surface: wl_surface::WlSurface,
    subsurface: wl_subsurface::WlSubsurface,
    viewport: Option<wp_viewport::WpViewport>,
    feedback: Option<feedback::WpColorManagementSurfaceFeedbackV1>,
    rect: [i32; 4],
    scale: f64,
    mode: Mode,
}

/// Unmaps and destroys the subsurface. The GPU must have let go of it first.
impl Drop for Shown {
    fn drop(&mut self) {
        if let Some(f) = &self.feedback {
            f.destroy();
        }
        if let Some(v) = &self.viewport {
            v.destroy();
        }
        self.subsurface.destroy();
        self.surface.destroy();
    }
}

const NOT_HDR: &str = "This display is not in HDR mode. Turn on HDR in your desktop's display settings.";

fn run(parent: Parent, rx: Receiver<Command>, events: &dyn Fn(HdrEvent), refresh_hz: &AtomicU32) -> Result<(), String> {
    let (conn, mut queue, parent_surface) = parent.connect()?;
    let qh = queue.handle();
    let mut state = State::default();
    conn.display().get_registry(&qh, ());
    queue.roundtrip(&mut state).map_err(|e| format!("HDR: Wayland error ({e})"))?;
    let compositor = state.compositor.clone().ok_or("HDR: the compositor has no wl_compositor")?;
    let subcompositor = state.subcompositor.clone().ok_or("HDR: the compositor has no subsurfaces")?;
    if state.color_manager.is_none() {
        return Err("HDR output needs a Wayland compositor with colour management (KDE Plasma 6, GNOME 48 or newer)".into());
    }
    // Declared before the GPU so that on any exit the GPU lets go of the
    // surface (dropped first) before the surface is destroyed.
    let mut shown: Option<Shown> = None;
    let mut gpu = Gpu::new(parent.display)?;

    let mut settings = Settings::default();
    let mut frame: Arc<HdrFrame> = Arc::new(HdrFrame::default());
    let mut peak_nits = 1000.0;
    let mut dirty = false;
    let mut bfi = Bfi::default();
    let (mut toast, mut stats) = (String::new(), String::new());
    let mut overlay_dirty = false;
    let mut fonts = Fonts::default();
    let mut last_events = Instant::now();
    // Say once (per display) that it isn't in HDR mode.
    let mut warned = false;

    loop {
        // Watch for the window moving to another display (and its peak).
        if shown.is_some() && last_events.elapsed() > Duration::from_millis(500) {
            last_events = Instant::now();
            // The main window's event loop reads the shared connection, and
            // libwayland puts this queue's events aside for us.
            let _ = conn.flush();
            let _ = queue.dispatch_pending(&mut state);
            if std::mem::take(&mut state.preferred_changed) {
                if let Some(f) = shown.as_ref().and_then(|s| s.feedback.clone()) {
                    match preferred(&mut queue, &mut state, &f) {
                        Some(d) if d.display_info().hdr_enabled => {
                            if let Some(peak) = d.signal_peak() {
                                peak_nits = peak.max(100.0);
                            }
                            dirty = true;
                        }
                        Some(_) => {
                            events(HdrEvent::Notice(NOT_HDR.into()));
                            warned = true;
                        }
                        None => {}
                    }
                }
            }
        }

        let bfi_on = shown.is_some() && settings.bfi != 0;
        let wait = if bfi_on { 0 } else if shown.is_some() { 2 } else { 30 };
        let first = rx.recv_timeout(Duration::from_millis(wait));
        let mut commands: Vec<Command> = match first {
            Ok(c) => vec![c],
            Err(RecvTimeoutError::Timeout) => Vec::new(),
            Err(RecvTimeoutError::Disconnected) => break,
        };
        commands.extend(rx.try_iter());
        let mut quit = false;
        for command in commands {
            match command {
                Command::Place { rect, scale, mode } => {
                    if shown.is_none() {
                        let surface = compositor.create_surface(&qh, ());
                        // Clicks and keys go through to the main window.
                        let region = compositor.create_region(&qh, ());
                        surface.set_input_region(Some(&region));
                        region.destroy();
                        let subsurface = subcompositor.get_subsurface(&surface, &parent_surface, &qh, ());
                        subsurface.set_desync();
                        subsurface.place_above(&parent_surface);
                        let viewport = state.viewporter.as_ref().map(|v| v.get_viewport(&surface, &qh, ()));
                        let feedback = state.color_manager.as_ref().map(|m| m.get_surface_feedback(&parent_surface, &qh, ()));
                        match feedback.as_ref().and_then(|f| preferred(&mut queue, &mut state, f)) {
                            Some(d) if d.display_info().hdr_enabled => {
                                if let Some(peak) = d.signal_peak() {
                                    peak_nits = peak.max(100.0);
                                }
                            }
                            Some(_) if !warned => {
                                events(HdrEvent::Notice(NOT_HDR.into()));
                                warned = true;
                            }
                            _ => {}
                        }
                        gpu.attach(surface.id().as_ptr().cast())?;
                        shown = Some(Shown { surface, subsurface, viewport, feedback, rect: [0; 4], scale: 0.0, mode });
                    }
                    let s = shown.as_mut().unwrap();
                    if s.rect != rect || s.scale != scale {
                        let logical = |v: i32| (v as f64 / scale).round() as i32;
                        s.subsurface.set_position(logical(rect[0]), logical(rect[1]));
                        if let Some(v) = &s.viewport {
                            v.set_destination(logical(rect[2]).max(1), logical(rect[3]).max(1));
                        }
                        (s.rect, s.scale) = (rect, scale);
                        overlay_dirty = true;
                    }
                    s.mode = mode;
                    dirty = true;
                }
                Command::Hide => {
                    if shown.is_some() {
                        gpu.detach();
                        shown = None;
                    }
                }
                Command::Frame(f) => {
                    frame = f;
                    dirty = true;
                }
                Command::Settings(s) => {
                    settings = *s;
                    dirty = true;
                }
                Command::Overlay { toast: t, stats: s } => {
                    if t != toast || s != stats {
                        (toast, stats) = (t, s);
                        overlay_dirty = true;
                    }
                }
                Command::Quit => quit = true,
            }
        }
        let _ = conn.flush();
        if quit {
            break;
        }

        let Some(s) = &shown else {
            bfi.pause();
            continue;
        };
        let (out_w, out_h) = (s.rect[2].max(1) as u32, s.rect[3].max(1) as u32);
        // BFI only works when every refresh is presented, so it keeps vsync on.
        gpu.set_size_and_vsync(out_w, out_h, settings.vsync || settings.bfi != 0);
        if overlay_dirty {
            let sizes = overlay_text_px(out_h as f32);
            gpu.overlays = [fonts.text_image(&toast, sizes[0]), fonts.text_image(&stats, sizes[1])];
            gpu.overlays_changed = true;
            overlay_dirty = false;
            dirty = true;
        }
        let show_overlays = s.mode != Mode::Preview;
        if settings.bfi != 0 {
            let black = bfi.next(settings.bfi, Instant::now());
            refresh_hz.store(bfi.refresh_hz().unwrap_or(0.0).to_bits(), Ordering::Relaxed);
            // Raise the brightness so the game looks as bright as without BFI.
            let gain = bfi.brightness_gain(settings.bfi);
            gpu.render(&frame, &settings, peak_nits, black, gain, show_overlays)?;
            dirty = false;
        } else {
            bfi.pause();
            if dirty {
                gpu.render(&frame, &settings, peak_nits, false, 1.0, show_overlays)?;
                dirty = false;
            }
        }
    }
    gpu.detach();
    drop(shown.take());
    drop(gpu);
    let _ = conn.flush();
    Ok(())
}

// ---------------------------------------------------------------------------
// Overlay text

#[derive(Default)]
struct Fonts {
    font: Option<Option<ab_glyph::FontVec>>,
}

impl Fonts {
    /// The desktop's sans-serif font, semibold where there is one.
    fn font(&mut self) -> Option<&ab_glyph::FontVec> {
        self.font
            .get_or_insert_with(|| {
                let mut db = fontdb::Database::new();
                db.load_system_fonts();
                use fontdb::Family;
                let families = [
                    Family::Name("Noto Sans"),
                    Family::Name("Cantarell"),
                    Family::Name("DejaVu Sans"),
                    Family::Name("Liberation Sans"),
                    Family::Name("Ubuntu"),
                    Family::SansSerif,
                ];
                let id = db
                    .query(&fontdb::Query { families: &families, weight: fontdb::Weight::SEMIBOLD, ..Default::default() })
                    .or_else(|| db.faces().next().map(|f| f.id))?;
                db.with_face_data(id, |data, index| ab_glyph::FontVec::try_from_vec_and_index(data.to_vec(), index).ok()).flatten()
            })
            .as_ref()
    }

    /// `text` in white on a dark box, `px` pixels high, as premultiplied
    /// RGBA (width, height, bytes). Same look as the Windows GDI version.
    fn text_image(&mut self, text: &str, px: i32) -> Option<(usize, usize, Vec<u8>)> {
        use ab_glyph::{Font, ScaleFont};
        const BOX_ALPHA: f32 = 0.75;
        if text.is_empty() {
            return None;
        }
        let font = self.font()?.as_scaled(px as f32);
        let line_height = (font.ascent() - font.descent() + font.line_gap()).ceil();
        let width_of = |line: &str| {
            let mut x = 0.0;
            let mut previous = None;
            for c in line.chars() {
                let id = font.glyph_id(c);
                if let Some(p) = previous {
                    x += font.kern(p, id);
                }
                x += font.h_advance(id);
                previous = Some(id);
            }
            x
        };
        let lines: Vec<&str> = text.lines().collect();
        let text_w = lines.iter().map(|l| width_of(l)).fold(0.0, f32::max).ceil() as i32;
        let text_h = (line_height * lines.len() as f32) as i32;
        let (pad_x, pad_y) = (px * 3 / 4, px * 2 / 5);
        let (w, h) = ((text_w + pad_x * 2) as usize, (text_h + pad_y * 2) as usize);
        let mut coverage = vec![0f32; w * h];
        for (row, line) in lines.iter().enumerate() {
            let baseline = pad_y as f32 + row as f32 * line_height + font.ascent();
            let mut x = pad_x as f32;
            let mut previous = None;
            for c in line.chars() {
                let id = font.glyph_id(c);
                if let Some(p) = previous {
                    x += font.kern(p, id);
                }
                let glyph = id.with_scale_and_position(px as f32, ab_glyph::point(x, baseline));
                x += font.h_advance(id);
                previous = Some(id);
                let Some(outlined) = font.outline_glyph(glyph) else { continue };
                let bounds = outlined.px_bounds();
                outlined.draw(|gx, gy, v| {
                    let (px_x, px_y) = (bounds.min.x as i32 + gx as i32, bounds.min.y as i32 + gy as i32);
                    if px_x >= 0 && px_y >= 0 && (px_x as usize) < w && (px_y as usize) < h {
                        let c = &mut coverage[px_y as usize * w + px_x as usize];
                        *c = (*c + v).min(1.0);
                    }
                });
            }
        }
        let mut rgba = Vec::with_capacity(w * h * 4);
        for c in coverage {
            let alpha = BOX_ALPHA * (1.0 - c) + c;
            let white = (c * 255.0).round() as u8;
            rgba.extend_from_slice(&[white, white, white, (alpha * 255.0).round() as u8]);
        }
        Some((w, h, rgba))
    }
}

// ---------------------------------------------------------------------------
// Vulkan

const VS_SPV: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/hdr_vs.spv"));
const FS_SPV: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/hdr_fs.spv"));

/// Top screen, bottom screen, message text, stats text.
const SLOTS: usize = 4;

fn vk_err(what: &'static str) -> impl Fn(vk::Result) -> String {
    move |e| format!("HDR: {what} failed ({e})")
}

struct Texture {
    image: vk::Image,
    memory: vk::DeviceMemory,
    view: vk::ImageView,
    width: u32,
    height: u32,
}

struct Swapchain {
    swapchain: vk::SwapchainKHR,
    views: Vec<vk::ImageView>,
    framebuffers: Vec<vk::Framebuffer>,
    /// Signalled when each image's rendering is done, for presenting it.
    rendered: Vec<vk::Semaphore>,
    extent: vk::Extent2D,
    vsync: bool,
}

/// The colour space the swap chain uses: HDR10 or scRGB.
#[derive(Clone, Copy, PartialEq)]
struct OutputFormat {
    format: vk::Format,
    color_space: vk::ColorSpaceKHR,
}

impl OutputFormat {
    fn pq(self) -> bool {
        self.color_space == vk::ColorSpaceKHR::HDR10_ST2084_EXT
    }
}

struct Pipeline {
    format: vk::Format,
    render_pass: vk::RenderPass,
    pipeline: vk::Pipeline,
}

struct Gpu {
    _entry: ash::Entry,
    instance: ash::Instance,
    surface_fn: ash::khr::surface::Instance,
    wayland_fn: ash::khr::wayland_surface::Instance,
    physical: vk::PhysicalDevice,
    memory: vk::PhysicalDeviceMemoryProperties,
    device: ash::Device,
    queue: vk::Queue,
    swapchain_fn: ash::khr::swapchain::Device,
    display: *mut c_void,

    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    vertex: vk::ShaderModule,
    fragment: vk::ShaderModule,
    pipeline: Option<Pipeline>,
    sampler: vk::Sampler,
    pool: vk::DescriptorPool,
    set: vk::DescriptorSet,
    commands: vk::CommandPool,
    cmd: vk::CommandBuffer,
    in_flight: vk::Fence,
    acquired: vk::Semaphore,

    textures: [Option<Texture>; SLOTS],
    /// Host-visible upload buffer, reused each frame.
    staging: Option<(vk::Buffer, vk::DeviceMemory, usize, *mut u8)>,
    rgba: Vec<u8>,
    pub overlays: [Option<(usize, usize, Vec<u8>)>; 2],
    pub overlays_changed: bool,

    surface: vk::SurfaceKHR,
    output: Option<OutputFormat>,
    swapchain: Option<Swapchain>,
    want_size: (u32, u32),
    want_vsync: bool,
}

impl Gpu {
    fn new(display: *mut c_void) -> Result<Self, String> {
        // SAFETY: plain Vulkan setup; every handle is destroyed in Drop.
        unsafe {
            let entry = ash::Entry::load().map_err(|e| format!("HDR output needs Vulkan ({e})"))?;
            let app = vk::ApplicationInfo::default().application_name(c"cc3dsfs").api_version(vk::API_VERSION_1_1);
            let extensions = [ash::khr::surface::NAME.as_ptr(), ash::khr::wayland_surface::NAME.as_ptr(), ash::ext::swapchain_colorspace::NAME.as_ptr()];
            let instance = entry
                .create_instance(&vk::InstanceCreateInfo::default().application_info(&app).enabled_extension_names(&extensions), None)
                .map_err(|e| format!("HDR output needs Vulkan with HDR colour spaces ({e})"))?;
            let surface_fn = ash::khr::surface::Instance::new(&entry, &instance);
            let wayland_fn = ash::khr::wayland_surface::Instance::new(&entry, &instance);

            // A GPU (not a software renderer) that can draw and present on this display.
            let mut best = None;
            for physical in instance.enumerate_physical_devices().map_err(vk_err("listing GPUs"))? {
                let props = instance.get_physical_device_properties(physical);
                let rank = match props.device_type {
                    vk::PhysicalDeviceType::DISCRETE_GPU => 3,
                    vk::PhysicalDeviceType::INTEGRATED_GPU => 2,
                    vk::PhysicalDeviceType::CPU => 0,
                    _ => 1,
                };
                for (index, family) in instance.get_physical_device_queue_family_properties(physical).iter().enumerate() {
                    let presents = wayland_fn.get_physical_device_wayland_presentation_support(physical, index as u32, &mut *display.cast());
                    if family.queue_flags.contains(vk::QueueFlags::GRAPHICS) && presents && best.is_none_or(|(r, _, _)| rank > r) {
                        best = Some((rank, physical, index as u32));
                    }
                }
            }
            let Some((_, physical, family)) = best else {
                instance.destroy_instance(None);
                return Err("HDR: no Vulkan GPU can show on this display".into());
            };
            let priorities = [1.0];
            let queue_info = [vk::DeviceQueueCreateInfo::default().queue_family_index(family).queue_priorities(&priorities)];
            let device_extensions = [ash::khr::swapchain::NAME.as_ptr()];
            let device = instance
                .create_device(physical, &vk::DeviceCreateInfo::default().queue_create_infos(&queue_info).enabled_extension_names(&device_extensions), None)
                .map_err(vk_err("creating the Vulkan device"))?;
            let queue = device.get_device_queue(family, 0);
            let swapchain_fn = ash::khr::swapchain::Device::new(&instance, &device);
            let memory = instance.get_physical_device_memory_properties(physical);

            let shader = |code: &[u8]| {
                let words: Vec<u32> = code.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
                device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None).map_err(vk_err("loading the shader"))
            };
            let vertex = shader(VS_SPV)?;
            let fragment = shader(FS_SPV)?;

            let mut bindings: Vec<vk::DescriptorSetLayoutBinding> = (0..SLOTS as u32)
                .map(|b| {
                    vk::DescriptorSetLayoutBinding::default()
                        .binding(b)
                        .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                        .descriptor_count(1)
                        .stage_flags(vk::ShaderStageFlags::FRAGMENT)
                })
                .collect();
            bindings.push(
                vk::DescriptorSetLayoutBinding::default()
                    .binding(SLOTS as u32)
                    .descriptor_type(vk::DescriptorType::SAMPLER)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::FRAGMENT),
            );
            let set_layout = device
                .create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings), None)
                .map_err(vk_err("creating the descriptor layout"))?;
            let push = [vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::FRAGMENT).size(size_of::<Params>() as u32)];
            let set_layouts = [set_layout];
            let layout = device
                .create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&set_layouts).push_constant_ranges(&push), None)
                .map_err(vk_err("creating the pipeline layout"))?;
            let sampler = device
                .create_sampler(
                    &vk::SamplerCreateInfo::default()
                        .mag_filter(vk::Filter::NEAREST)
                        .min_filter(vk::Filter::NEAREST)
                        .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
                        .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                        .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                        .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE),
                    None,
                )
                .map_err(vk_err("creating the sampler"))?;
            let sizes = [
                vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLED_IMAGE, descriptor_count: SLOTS as u32 },
                vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLER, descriptor_count: 1 },
            ];
            let pool = device
                .create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes), None)
                .map_err(vk_err("creating the descriptor pool"))?;
            let set = device
                .allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&set_layouts))
                .map_err(vk_err("allocating descriptors"))?[0];
            let sampler_info = [vk::DescriptorImageInfo::default().sampler(sampler)];
            device.update_descriptor_sets(
                &[vk::WriteDescriptorSet::default()
                    .dst_set(set)
                    .dst_binding(SLOTS as u32)
                    .descriptor_type(vk::DescriptorType::SAMPLER)
                    .image_info(&sampler_info)],
                &[],
            );
            let commands = device
                .create_command_pool(
                    &vk::CommandPoolCreateInfo::default().queue_family_index(family).flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                    None,
                )
                .map_err(vk_err("creating the command pool"))?;
            let cmd = device
                .allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(commands).command_buffer_count(1))
                .map_err(vk_err("allocating a command buffer"))?[0];
            let in_flight = device
                .create_fence(&vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED), None)
                .map_err(vk_err("creating a fence"))?;
            let acquired = device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None).map_err(vk_err("creating a semaphore"))?;

            Ok(Self {
                _entry: entry,
                instance,
                surface_fn,
                wayland_fn,
                physical,
                memory,
                device,
                queue,
                swapchain_fn,
                display,
                set_layout,
                layout,
                vertex,
                fragment,
                pipeline: None,
                sampler,
                pool,
                set,
                commands,
                cmd,
                in_flight,
                acquired,
                textures: [None, None, None, None],
                staging: None,
                rgba: Vec::new(),
                overlays: [None, None],
                overlays_changed: true,
                surface: vk::SurfaceKHR::null(),
                output: None,
                swapchain: None,
                want_size: (1, 1),
                want_vsync: true,
            })
        }
    }

    /// Start drawing to a new Wayland surface.
    fn attach(&mut self, wl_surface: *mut c_void) -> Result<(), String> {
        self.detach();
        // SAFETY: both pointers are live for as long as the surface is shown.
        unsafe {
            let info = vk::WaylandSurfaceCreateInfoKHR::default().display(self.display.cast()).surface(wl_surface.cast());
            self.surface = self.wayland_fn.create_wayland_surface(&info, None).map_err(vk_err("creating the Vulkan surface"))?;
            let formats = self.surface_fn.get_physical_device_surface_formats(self.physical, self.surface).map_err(vk_err("reading surface formats"))?;
            // HDR10 is absolute (PQ); scRGB's white level depends on the compositor.
            let wanted = [
                (vk::Format::A2B10G10R10_UNORM_PACK32, vk::ColorSpaceKHR::HDR10_ST2084_EXT),
                (vk::Format::A2R10G10B10_UNORM_PACK32, vk::ColorSpaceKHR::HDR10_ST2084_EXT),
                (vk::Format::R16G16B16A16_SFLOAT, vk::ColorSpaceKHR::HDR10_ST2084_EXT),
                (vk::Format::R16G16B16A16_SFLOAT, vk::ColorSpaceKHR::EXTENDED_SRGB_LINEAR_EXT),
            ];
            self.output = wanted
                .iter()
                .find(|(f, c)| formats.iter().any(|s| s.format == *f && s.color_space == *c))
                .map(|&(format, color_space)| OutputFormat { format, color_space });
            if self.output.is_none() {
                self.detach();
                return Err("HDR: the compositor offers no HDR colour space (needs Mesa 25.1 or newer and a compositor with colour management)".into());
            }
        }
        Ok(())
    }

    /// Stop drawing to the surface (before it is destroyed).
    fn detach(&mut self) {
        // SAFETY: the device is idle before anything it uses is destroyed.
        unsafe {
            let _ = self.device.device_wait_idle();
            self.destroy_swapchain();
            if self.surface != vk::SurfaceKHR::null() {
                self.surface_fn.destroy_surface(self.surface, None);
                self.surface = vk::SurfaceKHR::null();
            }
        }
    }

    fn set_size_and_vsync(&mut self, width: u32, height: u32, vsync: bool) {
        (self.want_size, self.want_vsync) = ((width, height), vsync);
    }

    unsafe fn destroy_swapchain(&mut self) {
        if let Some(s) = self.swapchain.take() {
            unsafe {
                for &f in &s.framebuffers {
                    self.device.destroy_framebuffer(f, None);
                }
                for &v in &s.views {
                    self.device.destroy_image_view(v, None);
                }
                for &sem in &s.rendered {
                    self.device.destroy_semaphore(sem, None);
                }
                self.swapchain_fn.destroy_swapchain(s.swapchain, None);
            }
        }
    }

    /// (Re)create the swap chain when the size or vsync changed.
    fn ensure_swapchain(&mut self) -> Result<(), String> {
        let output = self.output.ok_or("HDR: no output surface")?;
        let (w, h) = self.want_size;
        if let Some(s) = &self.swapchain {
            if s.extent.width == w && s.extent.height == h && s.vsync == self.want_vsync {
                return Ok(());
            }
        }
        // SAFETY: the device is idle while the old swap chain goes away.
        unsafe {
            let _ = self.device.device_wait_idle();
            self.destroy_swapchain();
            self.ensure_pipeline(output.format)?;
            let caps = self.surface_fn.get_physical_device_surface_capabilities(self.physical, self.surface).map_err(vk_err("reading surface capabilities"))?;
            let modes = self.surface_fn.get_physical_device_surface_present_modes(self.physical, self.surface).map_err(vk_err("reading present modes"))?;
            // With VSync off, present right away (tearing allowed) when possible.
            let mode = if self.want_vsync {
                vk::PresentModeKHR::FIFO
            } else {
                [vk::PresentModeKHR::IMMEDIATE, vk::PresentModeKHR::MAILBOX].into_iter().find(|m| modes.contains(m)).unwrap_or(vk::PresentModeKHR::FIFO)
            };
            let extent = vk::Extent2D {
                width: w.clamp(caps.min_image_extent.width, caps.max_image_extent.width.max(1)),
                height: h.clamp(caps.min_image_extent.height, caps.max_image_extent.height.max(1)),
            };
            let mut count = caps.min_image_count.max(2);
            if caps.max_image_count > 0 {
                count = count.min(caps.max_image_count);
            }
            let info = vk::SwapchainCreateInfoKHR::default()
                .surface(self.surface)
                .min_image_count(count)
                .image_format(output.format)
                .image_color_space(output.color_space)
                .image_extent(extent)
                .image_array_layers(1)
                .image_usage(vk::ImageUsageFlags::COLOR_ATTACHMENT)
                .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
                .pre_transform(vk::SurfaceTransformFlagsKHR::IDENTITY)
                .composite_alpha(if caps.supported_composite_alpha.contains(vk::CompositeAlphaFlagsKHR::OPAQUE) {
                    vk::CompositeAlphaFlagsKHR::OPAQUE
                } else {
                    vk::CompositeAlphaFlagsKHR::INHERIT
                })
                .present_mode(mode)
                .clipped(true);
            let swapchain = self.swapchain_fn.create_swapchain(&info, None).map_err(vk_err("creating the swap chain"))?;
            let images = self.swapchain_fn.get_swapchain_images(swapchain).map_err(vk_err("getting swap chain images"))?;
            let render_pass = self.pipeline.as_ref().unwrap().render_pass;
            let mut views = Vec::new();
            let mut framebuffers = Vec::new();
            let mut rendered = Vec::new();
            for image in images {
                let view = self
                    .device
                    .create_image_view(
                        &vk::ImageViewCreateInfo::default()
                            .image(image)
                            .view_type(vk::ImageViewType::TYPE_2D)
                            .format(output.format)
                            .subresource_range(color_range()),
                        None,
                    )
                    .map_err(vk_err("creating an image view"))?;
                let attachments = [view];
                let framebuffer = self
                    .device
                    .create_framebuffer(
                        &vk::FramebufferCreateInfo::default()
                            .render_pass(render_pass)
                            .attachments(&attachments)
                            .width(extent.width)
                            .height(extent.height)
                            .layers(1),
                        None,
                    )
                    .map_err(vk_err("creating a framebuffer"))?;
                views.push(view);
                framebuffers.push(framebuffer);
                rendered.push(self.device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None).map_err(vk_err("creating a semaphore"))?);
            }
            self.swapchain = Some(Swapchain { swapchain, views, framebuffers, rendered, extent, vsync: self.want_vsync });
        }
        Ok(())
    }

    /// The render pass and pipeline for the swap chain's format.
    unsafe fn ensure_pipeline(&mut self, format: vk::Format) -> Result<(), String> {
        if self.pipeline.as_ref().is_some_and(|p| p.format == format) {
            return Ok(());
        }
        unsafe {
            if let Some(p) = self.pipeline.take() {
                self.device.destroy_pipeline(p.pipeline, None);
                self.device.destroy_render_pass(p.render_pass, None);
            }
            let attachment = [vk::AttachmentDescription::default()
                .format(format)
                .samples(vk::SampleCountFlags::TYPE_1)
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .store_op(vk::AttachmentStoreOp::STORE)
                .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
                .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
                .initial_layout(vk::ImageLayout::UNDEFINED)
                .final_layout(vk::ImageLayout::PRESENT_SRC_KHR)];
            let color_ref = [vk::AttachmentReference { attachment: 0, layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL }];
            let subpass = [vk::SubpassDescription::default().pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS).color_attachments(&color_ref)];
            // Wait for the acquired image before writing to it.
            let dependency = [vk::SubpassDependency::default()
                .src_subpass(vk::SUBPASS_EXTERNAL)
                .dst_subpass(0)
                .src_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
                .dst_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
                .dst_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)];
            let render_pass = self
                .device
                .create_render_pass(&vk::RenderPassCreateInfo::default().attachments(&attachment).subpasses(&subpass).dependencies(&dependency), None)
                .map_err(vk_err("creating the render pass"))?;

            let stages = [
                vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(self.vertex).name(c"vs_main"),
                vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(self.fragment).name(c"fs_main"),
            ];
            let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
            let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST);
            let viewport = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
            let raster = vk::PipelineRasterizationStateCreateInfo::default()
                .polygon_mode(vk::PolygonMode::FILL)
                .cull_mode(vk::CullModeFlags::NONE)
                .line_width(1.0);
            let multisample = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
            let blend_attachment = [vk::PipelineColorBlendAttachmentState::default().color_write_mask(vk::ColorComponentFlags::RGBA)];
            let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&blend_attachment);
            let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
            let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
            let info = [vk::GraphicsPipelineCreateInfo::default()
                .stages(&stages)
                .vertex_input_state(&vertex_input)
                .input_assembly_state(&assembly)
                .viewport_state(&viewport)
                .rasterization_state(&raster)
                .multisample_state(&multisample)
                .color_blend_state(&blend)
                .dynamic_state(&dynamic)
                .layout(self.layout)
                .render_pass(render_pass)];
            let pipeline = self
                .device
                .create_graphics_pipelines(vk::PipelineCache::null(), &info, None)
                .map_err(|(_, e)| format!("HDR: creating the pipeline failed ({e})"))?[0];
            self.pipeline = Some(Pipeline { format, render_pass, pipeline });
        }
        Ok(())
    }

    fn memory_type(&self, bits: u32, flags: vk::MemoryPropertyFlags) -> Result<u32, String> {
        (0..self.memory.memory_type_count)
            .find(|&i| bits & (1 << i) != 0 && self.memory.memory_types[i as usize].property_flags.contains(flags))
            .ok_or_else(|| "HDR: no suitable GPU memory".to_string())
    }

    /// A staging buffer of at least `size` bytes, mapped.
    fn staging(&mut self, size: usize) -> Result<*mut u8, String> {
        if let Some((_, _, capacity, ptr)) = self.staging {
            if capacity >= size {
                return Ok(ptr);
            }
        }
        // SAFETY: the previous frame has finished with the old buffer (fence).
        unsafe {
            if let Some((buffer, memory, _, _)) = self.staging.take() {
                self.device.destroy_buffer(buffer, None);
                self.device.free_memory(memory, None);
            }
            let size = size.next_power_of_two();
            let buffer = self
                .device
                .create_buffer(&vk::BufferCreateInfo::default().size(size as u64).usage(vk::BufferUsageFlags::TRANSFER_SRC), None)
                .map_err(vk_err("creating the upload buffer"))?;
            let req = self.device.get_buffer_memory_requirements(buffer);
            let index = self.memory_type(req.memory_type_bits, vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT)?;
            let memory = self
                .device
                .allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(index), None)
                .map_err(vk_err("allocating upload memory"))?;
            self.device.bind_buffer_memory(buffer, memory, 0).map_err(vk_err("binding upload memory"))?;
            let ptr = self.device.map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()).map_err(vk_err("mapping upload memory"))?;
            self.staging = Some((buffer, memory, size, ptr.cast()));
            Ok(ptr.cast())
        }
    }

    /// Make sure `slot` has a texture of this size, recreating it if needed.
    fn ensure_texture(&mut self, slot: usize, width: u32, height: u32) -> Result<(), String> {
        if self.textures[slot].as_ref().is_some_and(|t| t.width == width && t.height == height) {
            return Ok(());
        }
        // Screens are sRGB, so sampling gives linear light; text is premultiplied as is.
        let format = if slot < 2 { vk::Format::R8G8B8A8_SRGB } else { vk::Format::R8G8B8A8_UNORM };
        // SAFETY: the previous frame has finished (fence), so the old texture is unused.
        unsafe {
            if let Some(t) = self.textures[slot].take() {
                self.device.destroy_image_view(t.view, None);
                self.device.destroy_image(t.image, None);
                self.device.free_memory(t.memory, None);
            }
            let image = self
                .device
                .create_image(
                    &vk::ImageCreateInfo::default()
                        .image_type(vk::ImageType::TYPE_2D)
                        .format(format)
                        .extent(vk::Extent3D { width, height, depth: 1 })
                        .mip_levels(1)
                        .array_layers(1)
                        .samples(vk::SampleCountFlags::TYPE_1)
                        .tiling(vk::ImageTiling::OPTIMAL)
                        .usage(vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED)
                        .initial_layout(vk::ImageLayout::UNDEFINED),
                    None,
                )
                .map_err(vk_err("creating a texture"))?;
            let req = self.device.get_image_memory_requirements(image);
            let index = self.memory_type(req.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL)?;
            let memory = self
                .device
                .allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(index), None)
                .map_err(vk_err("allocating texture memory"))?;
            self.device.bind_image_memory(image, memory, 0).map_err(vk_err("binding texture memory"))?;
            let view = self
                .device
                .create_image_view(
                    &vk::ImageViewCreateInfo::default().image(image).view_type(vk::ImageViewType::TYPE_2D).format(format).subresource_range(color_range()),
                    None,
                )
                .map_err(vk_err("creating a texture view"))?;
            let image_info = [vk::DescriptorImageInfo::default().image_view(view).image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
            self.device.update_descriptor_sets(
                &[vk::WriteDescriptorSet::default()
                    .dst_set(self.set)
                    .dst_binding(slot as u32)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .image_info(&image_info)],
                &[],
            );
            self.textures[slot] = Some(Texture { image, memory, view, width, height });
        }
        Ok(())
    }

    /// `black` presents a black refresh (BFI); `bfi_gain` brightens the game
    /// refreshes to make up for the black ones.
    fn render(&mut self, frame: &HdrFrame, settings: &Settings, peak_nits: f32, black: bool, bfi_gain: f32, show_overlays: bool) -> Result<(), String> {
        // SAFETY: one frame in flight: wait for it before reusing its resources.
        unsafe {
            self.device.wait_for_fences(&[self.in_flight], true, u64::MAX).map_err(vk_err("waiting for the GPU"))?;
        }
        self.ensure_swapchain()?;

        // What to upload this frame: (slot, width, height, RGBA bytes).
        let mut uploads: Vec<(usize, u32, u32, Vec<u8>)> = Vec::new();
        if !black {
            for (slot, plane) in [(0, &frame.top), (1, &frame.bottom)] {
                if let Some(p) = plane {
                    let mut rgba = std::mem::take(&mut self.rgba);
                    rgba_into(&mut rgba, p);
                    uploads.push((slot, p.width as u32, p.height as u32, rgba));
                }
            }
        }
        if self.overlays_changed {
            for (i, overlay) in self.overlays.iter().enumerate() {
                let (w, h, data) = overlay.clone().unwrap_or((1, 1, vec![0; 4]));
                uploads.push((2 + i, w as u32, h as u32, data));
            }
            self.overlays_changed = false;
        }
        // Every texture holds something before it is first sampled.
        for slot in 0..SLOTS {
            if self.textures[slot].is_none() && !uploads.iter().any(|u| u.0 == slot) {
                uploads.push((slot, 1, 1, vec![0; 4]));
            }
        }
        let total: usize = uploads.iter().map(|u| u.3.len()).sum();
        let staging = if total > 0 { self.staging(total)? } else { std::ptr::null_mut() };
        let mut offsets = Vec::new();
        let mut offset = 0;
        for (slot, w, h, data) in &uploads {
            self.ensure_texture(*slot, *w, *h)?;
            // SAFETY: the staging buffer holds `total` bytes.
            unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), staging.add(offset), data.len()) };
            offsets.push(offset);
            offset += data.len();
        }
        // Keep the screen buffer's allocation for next time.
        if let Some(u) = uploads.iter_mut().find(|u| u.0 == 0) {
            self.rgba = std::mem::take(&mut u.3);
        }

        let swap = self.swapchain.as_ref().unwrap();
        let (swapchain, extent) = (swap.swapchain, swap.extent);
        // SAFETY: standard acquire / record / submit / present.
        unsafe {
            let index = match self.swapchain_fn.acquire_next_image(swapchain, 1_000_000_000, self.acquired, vk::Fence::null()) {
                Ok((index, _)) => index,
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) | Err(vk::Result::TIMEOUT) | Err(vk::Result::NOT_READY) => {
                    // Rebuilt on the next frame.
                    let _ = self.device.device_wait_idle();
                    self.destroy_swapchain();
                    return Ok(());
                }
                Err(e) => return Err(format!("HDR: acquiring an image failed ({e})")),
            };
            self.device.reset_fences(&[self.in_flight]).map_err(vk_err("resetting a fence"))?;
            let d = &self.device;
            let cmd = self.cmd;
            d.reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty()).map_err(vk_err("resetting commands"))?;
            d.begin_command_buffer(cmd, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))
                .map_err(vk_err("recording commands"))?;

            // Uploads: buffer -> texture, then ready for the shader.
            for ((slot, w, h, _), &offset) in uploads.iter().zip(&offsets) {
                let image = self.textures[*slot].as_ref().unwrap().image;
                let barrier = |old, new, src_access, dst_access| {
                    vk::ImageMemoryBarrier::default()
                        .old_layout(old)
                        .new_layout(new)
                        .src_access_mask(src_access)
                        .dst_access_mask(dst_access)
                        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .image(image)
                        .subresource_range(color_range())
                };
                d.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::TOP_OF_PIPE | vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[barrier(vk::ImageLayout::UNDEFINED, vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::AccessFlags::empty(), vk::AccessFlags::TRANSFER_WRITE)],
                );
                let region = vk::BufferImageCopy::default()
                    .buffer_offset(offset as u64)
                    .image_subresource(vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 })
                    .image_extent(vk::Extent3D { width: *w, height: *h, depth: 1 });
                d.cmd_copy_buffer_to_image(cmd, self.staging.unwrap().0, image, vk::ImageLayout::TRANSFER_DST_OPTIMAL, &[region]);
                d.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[barrier(
                        vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                        vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                        vk::AccessFlags::TRANSFER_WRITE,
                        vk::AccessFlags::SHADER_READ,
                    )],
                );
            }

            let pipeline = self.pipeline.as_ref().unwrap();
            let swap = self.swapchain.as_ref().unwrap();
            let clear = [vk::ClearValue { color: vk::ClearColorValue { float32: [0.0, 0.0, 0.0, 1.0] } }];
            d.cmd_begin_render_pass(
                cmd,
                &vk::RenderPassBeginInfo::default()
                    .render_pass(pipeline.render_pass)
                    .framebuffer(swap.framebuffers[index as usize])
                    .render_area(vk::Rect2D { offset: vk::Offset2D::default(), extent })
                    .clear_values(&clear),
                vk::SubpassContents::INLINE,
            );
            // PQ black is 0 too, so the clear is black either way.
            if !black {
                let overlays = [0, 1].map(|i| self.overlays[i].as_ref().map(|(w, h, _)| (*w as f32, *h as f32)));
                let pq = self.output.is_some_and(|o| o.pq());
                let params = shader_params(
                    frame,
                    settings,
                    extent.width as f32,
                    extent.height as f32,
                    peak_nits,
                    bfi_gain,
                    overlays,
                    show_overlays,
                    pq,
                );
                d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, pipeline.pipeline);
                d.cmd_set_viewport(
                    cmd,
                    0,
                    &[vk::Viewport { x: 0.0, y: 0.0, width: extent.width as f32, height: extent.height as f32, min_depth: 0.0, max_depth: 1.0 }],
                );
                d.cmd_set_scissor(cmd, 0, &[vk::Rect2D { offset: vk::Offset2D::default(), extent }]);
                d.cmd_bind_descriptor_sets(cmd, vk::PipelineBindPoint::GRAPHICS, self.layout, 0, &[self.set], &[]);
                let bytes = std::slice::from_raw_parts((&params as *const Params).cast::<u8>(), size_of::<Params>());
                d.cmd_push_constants(cmd, self.layout, vk::ShaderStageFlags::FRAGMENT, 0, bytes);
                d.cmd_draw(cmd, 3, 1, 0, 0);
            }
            d.cmd_end_render_pass(cmd);
            d.end_command_buffer(cmd).map_err(vk_err("recording commands"))?;

            let waits = [self.acquired];
            let stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
            let signals = [swap.rendered[index as usize]];
            let cmds = [cmd];
            let submit = vk::SubmitInfo::default().wait_semaphores(&waits).wait_dst_stage_mask(&stages).command_buffers(&cmds).signal_semaphores(&signals);
            d.queue_submit(self.queue, &[submit], self.in_flight).map_err(vk_err("submitting to the GPU"))?;
            let swapchains = [swapchain];
            let indices = [index];
            let present = vk::PresentInfoKHR::default().wait_semaphores(&signals).swapchains(&swapchains).image_indices(&indices);
            match self.swapchain_fn.queue_present(self.queue, &present) {
                Ok(_) => {}
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                    let _ = self.device.device_wait_idle();
                    self.destroy_swapchain();
                }
                Err(e) => return Err(format!("HDR: presenting failed ({e})")),
            }
        }
        Ok(())
    }
}

fn color_range() -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        // SAFETY: waits for the GPU, then destroys everything created in `new`.
        unsafe {
            self.detach();
            let d = &self.device;
            for t in self.textures.iter_mut().filter_map(Option::take) {
                d.destroy_image_view(t.view, None);
                d.destroy_image(t.image, None);
                d.free_memory(t.memory, None);
            }
            if let Some((buffer, memory, _, _)) = self.staging.take() {
                d.destroy_buffer(buffer, None);
                d.free_memory(memory, None);
            }
            if let Some(p) = self.pipeline.take() {
                d.destroy_pipeline(p.pipeline, None);
                d.destroy_render_pass(p.render_pass, None);
            }
            d.destroy_semaphore(self.acquired, None);
            d.destroy_fence(self.in_flight, None);
            d.destroy_command_pool(self.commands, None);
            d.destroy_descriptor_pool(self.pool, None);
            d.destroy_sampler(self.sampler, None);
            d.destroy_pipeline_layout(self.layout, None);
            d.destroy_descriptor_set_layout(self.set_layout, None);
            d.destroy_shader_module(self.vertex, None);
            d.destroy_shader_module(self.fragment, None);
            d.destroy_device(None);
            self.instance.destroy_instance(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shaders_are_spirv() {
        for code in [VS_SPV, FS_SPV] {
            assert_eq!(code.len() % 4, 0);
            assert_eq!(&code[..4], &0x0723_0203u32.to_le_bytes());
        }
    }

    #[test]
    fn hdr_modes_are_recognised() {
        // KDE Plasma, SDR output.
        let sdr = Description { reference: 200.0, target_max: 200.0, max_cll: 200.0, ..Default::default() };
        assert!(!sdr.display_info().hdr_enabled);
        // KDE Plasma, HDR output with its SDR brightness at the display's peak.
        let kde = Description { bt2020: true, reference: 351.0, target_max: 351.0, max_cll: 351.0, ..Default::default() };
        let info = kde.display_info();
        assert!(info.hdr_enabled);
        assert_eq!(info.max_nits, 351.0);
        // No headroom above the desktop's white: the peak is PQ's reference white.
        assert_eq!(kde.signal_peak(), Some(203.0));
        // Headroom without BT.2020, and a PQ description.
        let bright = Description { reference: 203.0, target_max: 800.0, ..Default::default() };
        assert!(bright.display_info().hdr_enabled);
        assert_eq!(bright.signal_peak(), Some(800.0));
        let pq = Description { pq: true, max_cll: 600.0, ..Default::default() };
        assert!(pq.display_info().hdr_enabled);
        assert_eq!(pq.signal_peak(), Some(600.0));
    }

    #[test]
    fn text_has_a_box() {
        let mut fonts = Fonts::default();
        // No system fonts in some build containers; nothing to check then.
        if fonts.font().is_none() {
            return;
        }
        let (w, h, rgba) = fonts.text_image("Stats 60 fps\nUSB 3", 20).unwrap();
        assert_eq!(rgba.len(), w * h * 4);
        assert!(h > 40 && w > 60);
        // Corner: the dark box, no text.
        assert_eq!(&rgba[..4], &[0, 0, 0, 191]);
        // Some text pixel is white and opaque.
        assert!(rgba.chunks_exact(4).any(|p| p[0] > 200 && p[3] > 240));
        assert!(fonts.text_image("", 20).is_none());
    }
}
