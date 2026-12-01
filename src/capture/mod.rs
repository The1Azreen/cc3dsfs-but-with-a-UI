//! Device discovery and the capture thread for Loopy capture boards.

#[cfg(debug_assertions)]
mod demo;
pub mod frame;
mod ftd2;
mod ftd3;
mod ftdi_ffi;
mod legacy_usb;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::audio::AudioQueue;
use frame::{Frame, Spare};

/// Every Loopy board family supported on Windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoardKind {
    /// 2020+ New 3DS XL boards (FTDI FT601).
    New3dsXl,
    /// Older 3DS boards (Cypress, 16D0:06A3).
    Old3ds,
    /// Older DS boards (Cypress, 16D0:0647).
    OldDs,
    /// 2024 DS boards (FTDI FT232H, firmware uploaded on connect).
    NewDs,
}

impl BoardKind {
    pub fn is_3ds(self) -> bool {
        matches!(self, BoardKind::New3dsXl | BoardKind::Old3ds)
    }

    pub fn label(self) -> &'static str {
        match self {
            BoardKind::New3dsXl => "New 3DS XL",
            BoardKind::Old3ds => "3DS",
            BoardKind::OldDs => "DS",
            BoardKind::NewDs => "DS (2024)",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Driver {
    /// FTDI's D3XX driver (Windows only).
    #[cfg_attr(not(windows), allow(dead_code))]
    FtdiD3xx,
    FtdiD2xx,
    /// Direct USB access: WinUSB on Windows, usbfs on Linux.
    Usb,
}

impl Driver {
    pub fn label(self) -> &'static str {
        match self {
            Driver::FtdiD3xx => "FTDI D3XX",
            Driver::FtdiD2xx => "FTDI D2XX",
            Driver::Usb if cfg!(windows) => "WinUSB",
            Driver::Usb => "USB",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DeviceInfo {
    pub board: BoardKind,
    pub driver: Driver,
    pub serial: String,
    /// USB 3 link, required for 3D capture on New 3DS XL boards.
    pub superspeed: bool,
    /// Which FPGA bitstream a new DS board needs (1 or 2).
    pub firmware_id: u8,
}

impl DeviceInfo {
    pub fn display_name(&self) -> String {
        format!("{} · {}", self.board.label(), self.serial)
    }
}

/// Claim a USB interface, detaching any kernel driver first on Linux.
fn claim_interface(device: &nusb::Device, interface: u8) -> Result<nusb::Interface, nusb::Error> {
    use nusb::MaybeFuture;
    if cfg!(target_os = "linux") {
        device.detach_and_claim_interface(interface).wait()
    } else {
        device.claim_interface(interface).wait()
    }
}

pub fn list_devices() -> Vec<DeviceInfo> {
    let mut devices = Vec::new();
    #[cfg(debug_assertions)]
    if std::env::var_os("CC3DSFS_DEMO").is_some() {
        devices.push(demo::info());
    }
    devices.extend(ftd3::list_devices());
    devices.extend(ftd2::list_devices());
    devices.extend(legacy_usb::list_devices());
    devices
}

/// What a running capture session needs from the outside world.
pub struct Output {
    shared: Arc<Shared>,
    audio: Arc<AudioQueue>,
    notify: Arc<dyn Fn() + Send + Sync>,
}

impl Output {
    pub fn keep_running(&self) -> bool {
        self.shared.running.load(Ordering::Relaxed)
    }

    pub fn wants_3d(&self) -> bool {
        self.shared.request_3d.load(Ordering::Relaxed)
    }

    /// A transfer that had to be thrown away (wrong size, out of sync).
    pub fn bad_frame(&self) {
        self.shared.bad.fetch_add(1, Ordering::Relaxed);
    }

    /// Buffers of a frame that is no longer needed, to decode the next one into.
    pub fn spare(&self) -> Spare {
        self.shared.spare.lock().unwrap().take().into()
    }

    pub fn push(&self, frame: Frame, audio: &[i16]) {
        self.shared.captured.fetch_add(1, Ordering::Relaxed);
        if !audio.is_empty() {
            self.audio.push(audio);
        }
        let unshown = self.shared.latest.lock().unwrap().replace(frame);
        if unshown.is_some() {
            *self.shared.spare.lock().unwrap() = unshown;
        }
        if !self.shared.frame_pending.swap(true, Ordering::AcqRel) {
            (self.notify)();
        }
    }
}

/// A connected board. `run` blocks until stopped or the device errors out.
pub trait Session: Send {
    fn run(&mut self, out: &Output) -> Result<(), String>;
    /// Whether this board/link can switch to 3D capture.
    fn can_3d(&self) -> bool {
        false
    }
    /// Whether the board itself can output 3D, whatever the USB link.
    fn board_has_3d(&self) -> bool {
        self.can_3d()
    }
    /// Extra diagnostic details for `--probe`.
    fn details(&self) -> String {
        String::new()
    }
}

fn open(info: &DeviceInfo) -> Result<Box<dyn Session>, String> {
    #[cfg(debug_assertions)]
    if info.serial == demo::SERIAL {
        return Ok(Box::new(demo::DemoSession));
    }
    match info.board {
        BoardKind::New3dsXl => ftd3::open(info),
        BoardKind::NewDs => ftd2::open(info),
        BoardKind::Old3ds | BoardKind::OldDs => legacy_usb::open(info),
    }
}

pub enum Event {
    Devices(Vec<DeviceInfo>),
    Connecting(DeviceInfo),
    Connected { info: DeviceInfo, can_3d: bool, board_3d: bool },
    Disconnected(Option<String>),
    /// A new frame is ready; fetch it with [`CaptureManager::take_frame`].
    Frame,
}

struct Shared {
    running: AtomicBool,
    request_3d: AtomicBool,
    want_connected: AtomicBool,
    wanted_serial: Mutex<Option<String>>,
    latest: Mutex<Option<Frame>>,
    /// A frame the UI is done with; its buffers are reused for the next one.
    spare: Mutex<Option<Frame>>,
    frame_pending: AtomicBool,
    /// Frames received and transfers thrown away, since the last `take_stats`.
    captured: AtomicU32,
    bad: AtomicU32,
}

enum Command {
    Wake,
    Shutdown,
}

pub struct CaptureManager {
    shared: Arc<Shared>,
    tx: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl CaptureManager {
    pub fn new(
        audio: Arc<AudioQueue>,
        auto_connect: bool,
        events: impl Fn(Event) + Send + Sync + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            running: AtomicBool::new(false),
            request_3d: AtomicBool::new(false),
            want_connected: AtomicBool::new(auto_connect),
            wanted_serial: Mutex::new(None),
            latest: Mutex::new(None),
            spare: Mutex::new(None),
            frame_pending: AtomicBool::new(false),
            captured: AtomicU32::new(0),
            bad: AtomicU32::new(0),
        });
        let (tx, rx) = mpsc::channel();
        let events: Arc<dyn Fn(Event) + Send + Sync> = Arc::new(events);
        let worker_shared = shared.clone();
        let thread = std::thread::Builder::new()
            .name("capture".into())
            .spawn(move || worker(worker_shared, rx, audio, events))
            .expect("failed to spawn capture thread");
        Self { shared, tx, thread: Some(thread) }
    }

    /// Connect to `serial`, or to the first board found when `None`.
    /// Keeps retrying (and reconnects after unplugging) until [`Self::disconnect`].
    pub fn connect(&self, serial: Option<String>) {
        *self.shared.wanted_serial.lock().unwrap() = serial;
        self.shared.want_connected.store(true, Ordering::Relaxed);
        self.shared.running.store(false, Ordering::Relaxed);
        let _ = self.tx.send(Command::Wake);
    }

    pub fn disconnect(&self) {
        self.shared.want_connected.store(false, Ordering::Relaxed);
        self.shared.running.store(false, Ordering::Relaxed);
        let _ = self.tx.send(Command::Wake);
    }

    pub fn set_3d(&self, enabled: bool) {
        self.shared.request_3d.store(enabled, Ordering::Relaxed);
    }

    /// Frames received and bad transfers since the last call.
    pub fn take_stats(&self) -> (u32, u32) {
        (self.shared.captured.swap(0, Ordering::Relaxed), self.shared.bad.swap(0, Ordering::Relaxed))
    }

    /// Hand back a frame that is no longer shown, so its buffers get reused.
    pub fn recycle(&self, frame: Frame) {
        *self.shared.spare.lock().unwrap() = Some(frame);
    }

    pub fn take_frame(&self) -> Option<Frame> {
        self.shared.frame_pending.store(false, Ordering::Release);
        self.shared.latest.lock().unwrap().take()
    }
}

impl Drop for CaptureManager {
    fn drop(&mut self) {
        self.shared.want_connected.store(false, Ordering::Relaxed);
        self.shared.running.store(false, Ordering::Relaxed);
        let _ = self.tx.send(Command::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn worker(shared: Arc<Shared>, rx: Receiver<Command>, audio: Arc<AudioQueue>, events: Arc<dyn Fn(Event) + Send + Sync>) {
    let notify_events = events.clone();
    let output = Output { shared: shared.clone(), audio, notify: Arc::new(move || notify_events(Event::Frame)) };
    let mut last_listed: Option<Vec<DeviceInfo>> = None;

    loop {
        let devices = list_devices();
        if last_listed.as_ref() != Some(&devices) {
            events(Event::Devices(devices.clone()));
            last_listed = Some(devices.clone());
        }

        if shared.want_connected.load(Ordering::Relaxed) {
            let wanted = shared.wanted_serial.lock().unwrap().clone();
            // A chosen board, or any board: a board another cc3dsfs window
            // is already using fails to open, so the next one is tried.
            let candidates: Vec<&DeviceInfo> = devices.iter().filter(|d| wanted.as_ref().is_none_or(|s| &d.serial == s)).collect();
            let mut errors = Vec::new();
            let mut opened = None;
            for info in &candidates {
                events(Event::Connecting((*info).clone()));
                match open(info) {
                    Ok(session) => {
                        opened = Some(((*info).clone(), session));
                        break;
                    }
                    Err(err) => errors.push(format!("{}: {err}", info.display_name())),
                }
            }
            if let Some((info, mut session)) = opened {
                shared.running.store(true, Ordering::Relaxed);
                events(Event::Connected { info, can_3d: session.can_3d(), board_3d: session.board_has_3d() });
                let result = session.run(&output);
                shared.running.store(false, Ordering::Relaxed);
                drop(session);
                output.audio.clear();
                events(Event::Disconnected(result.err()));
                // Re-list right away so the UI reflects unplugged boards.
                last_listed = None;
                continue;
            }
            match errors.len() {
                0 => {}
                1 => events(Event::Disconnected(errors.pop())),
                n => events(Event::Disconnected(Some(format!("None of the {n} boards could be opened (in use by another window?). {}", errors.join("; "))))),
            }
        }

        match rx.recv_timeout(Duration::from_millis(1500)) {
            Ok(Command::Shutdown) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(Command::Wake) | Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

/// `--probe`: connect to every board, report its link and 3D support, then
/// capture a few seconds in 2D and in 3D, counting good and bad frames.
pub fn probe(seconds_per_mode: f32) -> String {
    use std::fmt::Write;
    let mut report = String::new();
    let devices = list_devices();
    if devices.is_empty() {
        return "No capture boards found.\n".into();
    }
    for info in devices {
        let _ = writeln!(report, "{} via {}", info.display_name(), info.driver.label());
        let _ = writeln!(report, "  Link: {}", if info.superspeed { "USB 3 (SuperSpeed)" } else { "USB 2 (High-Speed)" });
        let mut session = match open(&info) {
            Ok(s) => s,
            Err(e) => {
                let _ = writeln!(report, "  Could not open: {e}");
                continue;
            }
        };
        let _ = writeln!(report, "  Board reports 3D support: {}", if session.board_has_3d() { "yes" } else { "no" });
        let _ = writeln!(report, "  3D capture available: {}", if session.can_3d() { "yes" } else { "no" });
        let details = session.details();
        if !details.is_empty() {
            let _ = writeln!(report, "  {details}");
        }

        let shared = Arc::new(Shared {
            running: AtomicBool::new(true),
            request_3d: AtomicBool::new(false),
            want_connected: AtomicBool::new(true),
            wanted_serial: Mutex::new(None),
            latest: Mutex::new(None),
            spare: Mutex::new(None),
            frame_pending: AtomicBool::new(false),
            captured: AtomicU32::new(0),
            bad: AtomicU32::new(0),
        });
        let frames_3d = Arc::new(AtomicU32::new(0));
        let notify = {
            let shared = shared.clone();
            let frames_3d = frames_3d.clone();
            move || {
                shared.frame_pending.store(false, Ordering::Release);
                if shared.latest.lock().unwrap().take().is_some_and(|f| f.top_right.is_some()) {
                    frames_3d.fetch_add(1, Ordering::Relaxed);
                }
            }
        };
        let output = Output { shared: shared.clone(), audio: Arc::new(AudioQueue::default()), notify: Arc::new(notify) };
        let modes: &[bool] = if session.can_3d() { &[false, true] } else { &[false] };
        let timer = {
            let shared = shared.clone();
            let modes = modes.to_vec();
            let frames_3d = frames_3d.clone();
            std::thread::spawn(move || {
                let mut lines = Vec::new();
                for is_3d in modes {
                    shared.request_3d.store(is_3d, Ordering::Relaxed);
                    // Let the mode switch settle before counting.
                    std::thread::sleep(Duration::from_millis(700));
                    shared.captured.store(0, Ordering::Relaxed);
                    shared.bad.store(0, Ordering::Relaxed);
                    frames_3d.store(0, Ordering::Relaxed);
                    std::thread::sleep(Duration::from_secs_f32(seconds_per_mode));
                    let secs = seconds_per_mode.max(0.001);
                    let good = shared.captured.load(Ordering::Relaxed);
                    let bad = shared.bad.load(Ordering::Relaxed);
                    let in_3d = frames_3d.load(Ordering::Relaxed);
                    lines.push(format!(
                        "  {} capture: {:.1} fps good ({} of them 3D), {:.1}/s bad transfers",
                        if is_3d { "3D" } else { "2D" },
                        good as f32 / secs,
                        in_3d,
                        bad as f32 / secs,
                    ));
                }
                shared.running.store(false, Ordering::Relaxed);
                lines
            })
        };
        let result = session.run(&output);
        shared.running.store(false, Ordering::Relaxed);
        for line in timer.join().unwrap_or_default() {
            let _ = writeln!(report, "{line}");
        }
        if let Err(e) = result {
            let _ = writeln!(report, "  Capture ended with: {e}");
        }
    }
    report
}
