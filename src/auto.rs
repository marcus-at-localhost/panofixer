//! Automated runs for checks: `--screenshot <file.png>` and `--self-test <file.json>`.
//! The scripted steps themselves live in `app.rs` (they drive the real app state).

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug)]
pub enum Kind {
    Screenshot(PathBuf),
    SelfTest(PathBuf),
}

#[derive(Serialize, Clone, Debug)]
pub struct Step {
    pub step: String,
    pub passed: bool,
    pub detail: String,
}

#[derive(Serialize)]
struct Report<'a> {
    version: u32,
    steps: &'a [Step],
}

pub struct Auto {
    pub kind: Kind,
    /// Frames drawn so far.
    pub frame: u32,
    /// Frames since the current phase started.
    pub phase_frame: u32,
    pub phase: u32,
    /// Input events to feed into the next frame.
    pub events: Vec<Event>,
    pub steps: Vec<Step>,
    pub shot_requested: bool,
    pub shot_done: Arc<AtomicBool>,
    pub shot_error: Arc<Mutex<Option<String>>>,
    pub finished: bool,
    /// Scratch values carried between phases.
    pub mark: f32,
    /// Hold Ctrl for the next frame (keyboard shortcuts).
    pub ctrl: bool,
    /// Release Ctrl again in the frame after a shortcut.
    pub release_ctrl: bool,
    pub work_dir: PathBuf,
    /// Optional RAW check (`PANO360_SELFTEST_DNG`): the DNG, its SHA-256 before, preview seen.
    pub raw: Option<(PathBuf, String, bool)>,
    /// RAW profile checks: SHA-256 of the Natural base pixels and notes for the report.
    pub raw_base: String,
    pub raw_notes: Vec<String>,
    /// Expected pixels of the RAW save (Natural + Balanced applied once).
    pub raw_expected: Vec<u8>,
    /// Pixels kept between phases (retouch check).
    pub scratch: Vec<u8>,
    /// Numbers kept between phases (retouch view check).
    pub scratch_f: Vec<f32>,
    /// The open file's real path while a check shows another name.
    pub path: Option<PathBuf>,
    /// Hold Alt (Alt+click).
    pub alt: bool,
    pub alt_sent: bool,
}

impl Auto {
    pub fn new(kind: Kind) -> Auto {
        Auto {
            kind,
            frame: 0,
            phase_frame: 0,
            phase: 0,
            events: Vec::new(),
            steps: Vec::new(),
            shot_requested: false,
            shot_done: Arc::new(AtomicBool::new(false)),
            shot_error: Arc::new(Mutex::new(None)),
            finished: false,
            mark: 0.0,
            ctrl: false,
            release_ctrl: false,
            // Saved copies go next to, not into, the demo folder so browsing stays at one image.
            work_dir: std::env::temp_dir().join("pano360-auto-out"),
            raw: None,
            raw_base: String::new(),
            raw_notes: Vec::new(),
            raw_expected: Vec::new(),
            scratch: Vec::new(),
            scratch_f: Vec::new(),
            path: None,
            alt: false,
            alt_sent: false,
        }
    }

    pub fn next_phase(&mut self) {
        self.phase += 1;
        self.phase_frame = 0;
    }

    pub fn key(&mut self, key: Key, pressed: bool) {
        self.events.push(Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Modifiers::NONE });
    }

    pub fn tap(&mut self, key: Key) {
        self.key(key, true);
        self.key(key, false);
    }

    /// Ctrl + key, as one shortcut press in the next frame.
    pub fn tap_ctrl(&mut self, key: Key) {
        let m = Modifiers::CTRL | Modifiers::COMMAND;
        self.ctrl = true;
        self.events.push(Event::ModifiersChanged(m));
        self.events.push(Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers: m });
        self.events.push(Event::Key { key, physical_key: Some(key), pressed: false, repeat: false, modifiers: m });
    }

    pub fn pointer_move(&mut self, pos: Pos2) {
        self.events.push(Event::PointerMoved(pos));
    }

    pub fn pointer_button(&mut self, pos: Pos2, pressed: bool) {
        self.pointer_button_with(pos, PointerButton::Primary, pressed);
    }

    pub fn pointer_button_with(&mut self, pos: Pos2, button: PointerButton, pressed: bool) {
        self.events.push(Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE });
    }

    pub fn record(&mut self, step: &str, passed: bool, detail: impl Into<String>) {
        self.steps.push(Step { step: step.into(), passed, detail: detail.into() });
    }

    pub fn write_report(&self, path: &Path) {
        let json = serde_json::to_string_pretty(&Report { version: 1, steps: &self.steps }).unwrap_or_default();
        if let Err(e) = std::fs::write(path, json) {
            eprintln!("could not write {}: {e}", path.display());
        }
    }

    /// Ask the integration for the window's picture and save it as PNG.
    pub fn request_screenshot(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.shot_requested = true;
        let done = self.shot_done.clone();
        let err = self.shot_error.clone();
        ctx.request_screenshot(move |img| {
            let [w, h] = img.resolution();
            let mut rgba = Vec::with_capacity(w * h * 4);
            for c in img.pixels() {
                rgba.extend_from_slice(&[c.r(), c.g(), c.b(), 255]);
            }
            let res = image::RgbaImage::from_raw(w as u32, h as u32, rgba)
                .ok_or_else(|| "bad screenshot size".to_string())
                .and_then(|im| {
                    if let Some(dir) = path.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    im.save_with_format(&path, image::ImageFormat::Png).map_err(|e| e.to_string())
                });
            if let Err(e) = res {
                *err.lock().unwrap() = Some(e);
            }
            done.store(true, Ordering::SeqCst);
        });
    }

    pub fn shot_finished(&self) -> bool {
        self.shot_done.load(Ordering::SeqCst)
    }
}
