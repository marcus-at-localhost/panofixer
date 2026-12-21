//! Retouch card, brush input in the 360° view and the background fixes.

use super::{App, Mode, RenderKey};
use crate::render::{self, Pano};
use crate::retouch::{self, Method, Stamp, Stroke};
use crate::theme::{self, ACCENT, BAD, TEXT, WEAK};
use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, RichText, Stroke as Line, TextureHandle, TextureOptions, Ui, Vec2};
use egui_phosphor::regular as ic;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

/// Brush radius in screen points: default and range.
pub const BRUSH_DEFAULT: f32 = 40.0;
pub const BRUSH_MIN: f32 = 4.0;
pub const BRUSH_MAX: f32 = 250.0;
/// "Mark the nadir" circle: default and range (angular radius in degrees).
pub const NADIR_DEFAULT_DEG: f32 = 20.0;
pub const NADIR_MIN_DEG: f32 = 3.0;
pub const NADIR_MAX_DEG: f32 = 50.0;
/// Field of view of "Look straight down".
pub const LOOK_DOWN_FOV: f32 = 110.0;
/// Brush stamps along a stroke: spacing as a share of the brush radius.
pub const STAMP_SPACING: f32 = 0.3;
/// Overlay color of marked areas.
const MARK_COLOR: Color32 = Color32::from_rgba_premultiplied(120, 30, 30, 120);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Look,
    Mark,
    Clone,
}

/// AI model download in progress.
pub struct ModelDownload {
    done: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    rx: Receiver<Result<(), String>>,
}

/// What a background retouch run finished with.
pub struct Done {
    /// The fix's method and marks (for "Try again with …").
    method: Method,
    strokes: Vec<Stroke>,
    /// Marks of the waiting list this fix used (removed when it succeeds).
    consumed: usize,
    /// Identity of the document's original pixels when the run started.
    base: usize,
    /// A new fix (true) or a rebuild after undo/redo (false).
    fix: bool,
    res: Result<(retouch::Stack, Arc<Pano>), String>,
    secs: f32,
}

pub struct RetouchUi {
    pub tool: Tool,
    pub brush: f32,
    pub nadir_deg: f32,
    /// Marks waiting for "Remove marked area" (source directions).
    pub strokes: Vec<Stroke>,
    /// The clone stroke being painted.
    pub clone_stroke: Option<Stroke>,
    map: retouch::MarkMap,
    marks_gen: u64,
    /// A stroke is being painted (the press started in the view).
    painting: bool,
    last_paint: Option<Pos2>,
    /// Clone: where to copy from, and the target → source rotation fixed by the first stroke.
    pub clone_src: Option<[f32; 3]>,
    pub clone_rot: Option<render::Mat3>,
    pub job: Option<Receiver<Done>>,
    pub job_label: String,
    pub error: Option<String>,
    pub last_secs: f32,
    overlay: Option<TextureHandle>,
    overlay_key: Option<(RenderKey, u64)>,
    /// The last Fill/AI fix (method, marks, the patch) – "Try again with …" redoes it the other way.
    last_fix: Option<(Method, Vec<Stroke>, usize)>,
    /// Run the last fix again with this method once the undo is applied.
    redo_with: Option<Method>,
    /// Marks state at a failed automatic fix (no retry until the marks change).
    failed_at: Option<u64>,
    pub download: Option<ModelDownload>,
    /// Cached "AI model installed" check.
    ai_installed: Option<bool>,
}

impl Default for RetouchUi {
    fn default() -> Self {
        RetouchUi {
            tool: Tool::Look,
            brush: BRUSH_DEFAULT,
            nadir_deg: NADIR_DEFAULT_DEG,
            strokes: Vec::new(),
            clone_stroke: None,
            map: retouch::MarkMap::default(),
            marks_gen: 0,
            painting: false,
            last_paint: None,
            clone_src: None,
            clone_rot: None,
            job: None,
            job_label: String::new(),
            error: None,
            last_secs: 0.0,
            overlay: None,
            overlay_key: None,
            last_fix: None,
            redo_with: None,
            failed_at: None,
            download: None,
            ai_installed: None,
        }
    }
}

impl RetouchUi {
    pub fn clear_marks(&mut self) {
        self.strokes.clear();
        self.clone_stroke = None;
        self.painting = false;
        self.last_paint = None;
        self.remap();
    }

    /// Redraw the overlay map from the remaining marks.
    fn remap(&mut self) {
        self.map.clear();
        for s in self.strokes.iter().chain(self.clone_stroke.iter()).flatten() {
            self.map.stamp(s);
        }
        self.marks_gen += 1;
    }

    fn add(&mut self, s: Stamp) {
        self.map.stamp(&s);
        self.marks_gen += 1;
        match self.tool {
            Tool::Clone => self.clone_stroke.get_or_insert_with(Vec::new).push(s),
            _ => {
                if let Some(last) = self.strokes.last_mut() {
                    last.push(s);
                }
            }
        }
    }

    /// Remove the newest mark (Ctrl+Z while marks are pending).
    pub fn pop_stroke(&mut self) -> bool {
        if self.strokes.pop().is_some() {
            self.remap();
            true
        } else {
            false
        }
    }

    pub fn mark_count(&self) -> usize {
        self.strokes.iter().filter(|s| !s.is_empty()).count()
    }
}

impl App {
    /// The brush is active in the 360° view.
    pub(super) fn retouch_painting(&self) -> bool {
        self.rt.tool != Tool::Look && self.doc.is_some() && self.mode == Mode::Sphere && self.settings.folds.retouch
    }

    /// Camera: screen point of the 360° view → source direction, and back.
    fn view_dir_at(&self, frame: Rect, p: Pos2) -> Option<[f32; 3]> {
        let tx = (self.fov.to_radians() / 2.0).tan();
        let ty = tx * frame.height() / frame.width().max(1.0);
        let sx = (p.x - frame.min.x) / frame.width() * 2.0 - 1.0;
        let sy = (p.y - frame.min.y) / frame.height() * 2.0 - 1.0;
        let r = render::camera_ray(sx * tx, -sy * ty, self.dist)?;
        let n = (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]).sqrt();
        let m = render::mul(&self.edit_matrix(), &self.view_m());
        Some(render::apply(&m, [r[0] / n, r[1] / n, r[2] / n]))
    }

    fn view_pos_of(&self, frame: Rect, d: [f32; 3]) -> Option<Pos2> {
        let tx = (self.fov.to_radians() / 2.0).tan();
        let ty = tx * frame.height() / frame.width().max(1.0);
        let m = render::mul(&self.edit_matrix(), &self.view_m());
        let c = render::apply(&render::transpose(&m), d);
        let (u, v) = render::project_dir(c, self.dist)?;
        let (sx, sy) = (u / tx, -v / ty);
        Some(Pos2::new(frame.center().x + sx * frame.width() / 2.0, frame.center().y + sy * frame.height() / 2.0))
    }

    /// A brush stamp at a screen point (its radius measured on the sphere there).
    fn stamp_at(&self, frame: Rect, p: Pos2) -> Option<Stamp> {
        let d = self.view_dir_at(frame, p)?;
        let e = self.view_dir_at(frame, p + Vec2::new(self.rt.brush, 0.0)).or_else(|| self.view_dir_at(frame, p - Vec2::new(self.rt.brush, 0.0)))?;
        Some(Stamp { dir: d, r: retouch::angle(d, e).max(1e-4) })
    }

    /// Show the nadir straight on: no lens distortion, a wide view.
    pub(super) fn look_down(&mut self, now: f64) {
        self.apply_lens(0);
        self.fov = LOOK_DOWN_FOV;
        self.pitch = -89.9;
        self.view_roll = 0.0;
        self.velocity = Vec2::ZERO;
        self.last_interaction = now;
    }

    /// Mark a circle around the nadir of the (turned / leveled) panorama.
    pub(super) fn mark_nadir(&mut self) {
        let d = render::apply(&self.edit_matrix(), [0.0, -1.0, 0.0]);
        self.rt.strokes.push(vec![Stamp { dir: d, r: self.rt.nadir_deg.to_radians() }]);
        self.rt.remap();
        self.rt.error = None;
    }

    /// Brush input, marks overlay and brush cursor (360° view, after the picture is drawn).
    pub(super) fn retouch_view(&mut self, ctx: &egui::Context, resp: &egui::Response, painter: &egui::Painter, frame: Rect, key: RenderKey, painting: bool) {
        let (pressed, down, released, hover, alt) = ctx.input(|i| {
            (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.primary_released(), i.pointer.hover_pos(), i.modifiers.alt)
        });
        let inside = hover.map(|p| frame.contains(p)).unwrap_or(false) && resp.hovered();
        // Marks can be painted while a fix runs (they wait their turn); a clone needs current pixels.
        let free = self.job.is_none() && self.develop.is_none() && (self.rt.tool == Tool::Mark || self.rt.job.is_none());
        if painting && free {
            if pressed && inside {
                let p = hover.unwrap();
                if self.rt.tool == Tool::Clone && alt {
                    // Alt+click: where to copy from. The offset is fixed by the next stroke.
                    self.rt.clone_src = self.view_dir_at(frame, p);
                    self.rt.clone_rot = None;
                    self.rt.error = None;
                } else if self.rt.tool == Tool::Clone && self.rt.clone_src.is_none() {
                    self.rt.error = Some("Alt+click where to copy from first, then paint over what should go.".into());
                } else {
                    if self.rt.tool == Tool::Clone {
                        if self.rt.clone_rot.is_none() {
                            if let (Some(t), Some(s)) = (self.view_dir_at(frame, p), self.rt.clone_src) {
                                self.rt.clone_rot = Some(retouch::rotation_between(t, s));
                            }
                        }
                        self.rt.clone_stroke = Some(Vec::new());
                    } else {
                        self.rt.strokes.push(Vec::new());
                    }
                    self.rt.painting = true;
                    self.rt.last_paint = None;
                    self.rt.error = None;
                }
            }
            if self.rt.painting && (down || released) {
                if let Some(p) = hover {
                    let from = self.rt.last_paint.unwrap_or(p);
                    let step = (self.rt.brush * STAMP_SPACING).max(1.0);
                    let len = (p - from).length();
                    let k = (len / step).ceil().max(1.0) as usize;
                    for i in 1..=k {
                        let q = from + (p - from) * (i as f32 / k as f32);
                        if self.rt.last_paint.is_some() || i == k {
                            if let Some(s) = self.stamp_at(frame, q) {
                                self.rt.add(s);
                            }
                        }
                    }
                    self.rt.last_paint = Some(p);
                }
            }
        }
        if released && self.rt.painting {
            self.rt.painting = false;
            self.rt.last_paint = None;
            if self.rt.tool == Tool::Clone {
                if let Some(st) = self.rt.clone_stroke.take().filter(|s| !s.is_empty()) {
                    self.start_fix(ctx, Method::Clone, vec![st], 0);
                }
            } else if self.rt.strokes.last().map(|s| s.is_empty()).unwrap_or(false) {
                self.rt.strokes.pop();
            }
        }

        // Marks overlay (same camera as the picture, re-made when the view or the marks change).
        if self.rt.map_has_marks() {
            let ok = Some((key, self.rt.marks_gen));
            if self.rt.overlay_key != ok {
                let (w, h) = ((key.w / 2).max(8), (key.h / 2).max(8));
                let m = render::mul(&self.edit_matrix(), &self.view_m());
                let px = self.rt.map.overlay(w, h, self.fov, self.dist, &m, MARK_COLOR);
                let img = ColorImage::new([w, h], px);
                match &mut self.rt.overlay {
                    Some(t) => t.set(img, TextureOptions::LINEAR),
                    None => self.rt.overlay = Some(ctx.load_texture("retouch-marks", img, TextureOptions::LINEAR)),
                }
                self.rt.overlay_key = ok;
            }
            if let Some(t) = &self.rt.overlay {
                painter.image(t.id(), frame, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
        }

        // Brush cursor and the clone source.
        if painting && inside {
            let p = hover.unwrap();
            let r = self.rt.brush;
            painter.circle_stroke(p, r, Line::new(2.5, Color32::from_black_alpha(140)));
            painter.circle_stroke(p, r, Line::new(1.2, Color32::WHITE));
            if self.rt.tool == Tool::Clone {
                let src = match (self.rt.clone_rot, self.view_dir_at(frame, p)) {
                    (Some(q), Some(d)) => Some(render::apply(&q, d)),
                    _ => self.rt.clone_src,
                };
                if let Some(sp) = src.and_then(|d| self.view_pos_of(frame, d)) {
                    painter.circle_stroke(sp, r, Line::new(1.2, ACCENT));
                    painter.line_segment([sp - Vec2::new(6.0, 0.0), sp + Vec2::new(6.0, 0.0)], Line::new(1.5, ACCENT));
                    painter.line_segment([sp - Vec2::new(0.0, 6.0), sp + Vec2::new(0.0, 6.0)], Line::new(1.5, ACCENT));
                }
                if alt {
                    painter.text(p + Vec2::new(r + 6.0, 0.0), egui::Align2::LEFT_CENTER, "copy from here", egui::FontId::proportional(13.0), Color32::WHITE);
                }
            }
        }
        if self.rt.job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    /// Start a fix in the background from the current (already retouched) pixels.
    /// `consumed`: how many marks of the waiting list this fix uses (removed when it succeeds).
    pub(super) fn start_fix(&mut self, ctx: &egui::Context, method: Method, strokes: Vec<Stroke>, consumed: usize) {
        let Some(doc) = &self.doc else { return };
        if self.rt.job.is_some() || doc.applied != self.retouch || self.switch.is_some() {
            return;
        }
        let pano = doc.pano.clone();
        let base = Arc::as_ptr(&doc.base) as usize;
        let stack = self.retouch.clone();
        let job = retouch::Job { method, strokes: strokes.clone(), clone_rot: self.rt.clone_rot };
        let (tx, rx) = channel();
        let c = ctx.clone();
        self.rt.job_label = match method {
            Method::Fill => "Removing (texture)…".into(),
            Method::Ai => "Removing (AI)…".into(),
            Method::Clone => "Cloning…".into(),
        };
        self.rt.error = None;
        std::thread::spawn(move || {
            let t0 = std::time::Instant::now();
            let res = retouch::make_patch(&pano, &job).map(|p| {
                let p = Arc::new(p);
                let out = retouch::rebuild(&pano, std::slice::from_ref(&p));
                (stack.with(p), Arc::new(out))
            });
            let _ = tx.send(Done { method, strokes, consumed, base, fix: true, res, secs: t0.elapsed().as_secs_f32() });
            c.request_repaint();
        });
        self.rt.job = Some(rx);
    }

    /// Keep the shown pixels in step with the fixes (after undo/redo) and collect finished runs.
    pub(super) fn retouch_sync(&mut self, ctx: &egui::Context) {
        self.poll_model_download(ctx);
        if let Some(rx) = &self.rt.job {
            match rx.try_recv() {
                Ok(done) => {
                    self.rt.job = None;
                    self.finish_fix(ctx, done);
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.rt.job = None,
            }
        }
        if self.switch.is_some() {
            return;
        }
        let Some(doc) = &mut self.doc else { return };
        if doc.applied == self.retouch {
            // In step: run a waiting "Try again with …" or remove fresh marks right away.
            if self.job.is_some() || self.rt.painting {
                return;
            }
            if let Some(m) = self.rt.redo_with.take() {
                if let Some((_, strokes, _)) = self.rt.last_fix.clone() {
                    self.start_fix(ctx, m, strokes, 0);
                }
            } else if self.settings.retouch_auto && self.rt.tool == Tool::Mark && self.rt.mark_count() > 0 && self.rt.failed_at != Some(self.rt.marks_gen) {
                let strokes = self.rt.strokes.clone();
                let n = strokes.len();
                let m = self.fill_method();
                self.start_fix(ctx, m, strokes, n);
            }
            return;
        }
        if self.retouch.is_empty() {
            doc.pano = doc.base.clone();
            doc.applied = retouch::Stack::default();
            self.doc_serial += 1;
            return;
        }
        let base = doc.base.clone();
        let stack = self.retouch.clone();
        let (tx, rx) = channel();
        let c = ctx.clone();
        self.rt.job_label = "Applying retouch…".into();
        std::thread::spawn(move || {
            let t0 = std::time::Instant::now();
            let out = retouch::rebuild(&base, &stack.0);
            let _ = tx.send(Done { method: Method::Fill, strokes: Vec::new(), consumed: 0, base: Arc::as_ptr(&base) as usize, fix: false, res: Ok((stack, Arc::new(out))), secs: t0.elapsed().as_secs_f32() });
            c.request_repaint();
        });
        self.rt.job = Some(rx);
    }

    fn finish_fix(&mut self, ctx: &egui::Context, done: Done) {
        let same = self.doc.as_ref().map(|d| Arc::as_ptr(&d.base) as usize == done.base).unwrap_or(false);
        if !same {
            return;
        }
        match done.res {
            Ok((stack, pano)) => {
                if done.fix {
                    self.retouch = stack.clone();
                    if done.method != Method::Clone {
                        let k = done.consumed.min(self.rt.strokes.len());
                        self.rt.strokes.drain(..k);
                        let top = stack.0.last().map(|p| Arc::as_ptr(p) as usize).unwrap_or(0);
                        self.rt.last_fix = Some((done.method, done.strokes, top));
                    }
                    self.rt.remap();
                    self.rt.last_secs = done.secs;
                }
                if stack == self.retouch {
                    if let Some(doc) = &mut self.doc {
                        doc.pano = pano;
                        doc.applied = stack;
                    }
                    self.doc_serial += 1;
                }
            }
            Err(e) => {
                self.rt.failed_at = Some(self.rt.marks_gen);
                self.rt.error = Some(e.clone());
                self.toast(ctx, format!("{} {e}", ic::WARNING_CIRCLE), true);
            }
        }
    }

    /// Whether the AI model is installed (checked once, refreshed after a download or removal).
    /// Automated runs never use it, so checks stay repeatable.
    fn ai_ready(&mut self) -> bool {
        if self.auto.is_some() {
            return false;
        }
        *self.rt.ai_installed.get_or_insert_with(crate::aimodel::installed)
    }

    /// The method "Remove" uses now: AI when chosen and installed, else texture.
    fn fill_method(&mut self) -> Method {
        if self.settings.retouch_ai && self.ai_ready() {
            Method::Ai
        } else {
            Method::Fill
        }
    }

    fn start_model_download(&mut self, ctx: &egui::Context) {
        if self.rt.download.is_some() {
            return;
        }
        let done = Arc::new(AtomicU64::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let (d, c, cx) = (done.clone(), cancel.clone(), ctx.clone());
        std::thread::spawn(move || {
            let res = crate::aimodel::install(
                &|n, _| {
                    d.store(n, Ordering::Relaxed);
                    cx.request_repaint();
                },
                &c,
            );
            let _ = tx.send(res);
            cx.request_repaint();
        });
        self.rt.download = Some(ModelDownload { done, cancel, rx });
    }

    fn poll_model_download(&mut self, ctx: &egui::Context) {
        let Some(dl) = &self.rt.download else { return };
        match dl.rx.try_recv() {
            Ok(res) => {
                self.rt.download = None;
                self.rt.ai_installed = None;
                match res {
                    Ok(()) => self.toast(ctx, format!("{} AI model ready", ic::CHECK_CIRCLE), false),
                    Err(e) => {
                        self.rt.error = Some(e.clone());
                        self.toast(ctx, format!("{} {e}", ic::WARNING_CIRCLE), true);
                    }
                }
            }
            Err(TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            Err(TryRecvError::Disconnected) => self.rt.download = None,
        }
    }

    /// "Remove with: Texture / AI", the AI model download and the automatic removal switch.
    fn retouch_method_ui(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Remove with").size(13.0).color(TEXT));
            if ui.selectable_label(!self.settings.retouch_ai, RichText::new(format!("{} Texture", ic::MAGIC_WAND)).size(13.0))
                .on_hover_text("Rebuilds the area from texture around it. Best for ground: sand, gravel, grass, leaves, floors. Built in.")
                .clicked()
            {
                self.settings.retouch_ai = false;
            }
            if ui.selectable_label(self.settings.retouch_ai, RichText::new(format!("{} AI", ic::SPARKLE)).size(13.0))
                .on_hover_text("A small AI model invents what is behind the object. Can continue lines and edges; softer on large areas. Optional download (30 MB), runs on this PC.")
                .clicked()
            {
                self.settings.retouch_ai = true;
            }
        });
        if self.settings.retouch_ai {
            let ready = self.ai_ready();
            if let Some(dl) = &self.rt.download {
                let done = dl.done.load(Ordering::Relaxed);
                let frac = done as f32 / crate::aimodel::MODEL_BYTES as f32;
                ui.horizontal(|ui| {
                    ui.add(egui::ProgressBar::new(frac).desired_width((ui.available_width() - 70.0).max(80.0)).text(format!("{:.0} of {:.0} MB", done as f64 / 1e6, crate::aimodel::MODEL_BYTES as f64 / 1e6)));
                    if ui.button("Cancel").clicked() {
                        dl.cancel.store(true, Ordering::Relaxed);
                    }
                });
            } else if !ready {
                theme::hint(ui, "The AI model is not on this PC yet. Texture is used until it is.");
                let full = ui.available_width();
                if theme::secondary(ui, self.auto.is_none(), format!("{}  Download AI model (30 MB)", ic::DOWNLOAD_SIMPLE), full)
                    .on_hover_text("Downloads the model once from its public page, checks its checksum and keeps it in Pano360's data folder. Photos never leave this PC.")
                    .clicked()
                {
                    self.start_model_download(ctx);
                }
            } else {
                ui.horizontal(|ui| {
                    theme::hint(ui, &format!("{} AI model ready (runs on this PC)", ic::CHECK));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add(egui::Button::new(RichText::new(format!("{} Remove", ic::TRASH)).size(12.0)).frame(false)).on_hover_text("Delete the AI model from this PC").clicked() {
                            if let Err(e) = crate::aimodel::remove() {
                                self.rt.error = Some(e);
                            }
                            self.rt.ai_installed = None;
                        }
                    });
                });
            }
            ui.label(RichText::new(crate::aimodel::MODEL_CREDIT).size(10.5).color(WEAK));
        }
        ui.checkbox(&mut self.settings.retouch_auto, RichText::new("Remove right after painting").size(12.5))
            .on_hover_text("Each brush stroke is removed as soon as you release the mouse. Off: mark several areas, then press Remove.");
    }

    pub(super) fn retouch_card(&mut self, ui: &mut Ui) {
        self.hud.retouch_card = true;
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        let mut open = self.settings.folds.retouch;
        theme::fold_card(
            ui,
            &mut open,
            ic::BANDAIDS,
            "Retouch",
            |ui| theme::badge(ui, ic::IMAGE, "Changes pixels", WEAK),
            |ui| {
                let full = ui.available_width();
                theme::hint(ui, "Remove the tripod, your hand or anything else: paint over it in the 360° view, then remove it.");
                if theme::secondary(ui, true, format!("{}  Look straight down", ic::ARROW_LINE_DOWN), full)
                    .on_hover_text("Show the spot under the camera (nadir) without lens distortion")
                    .clicked()
                {
                    self.look_down(now);
                    self.mode = Mode::Sphere;
                }
                ui.horizontal(|ui| {
                    for (t, icon, label, tip) in [
                        (Tool::Look, ic::HAND_GRABBING, "Look", "Drag to look around"),
                        (Tool::Mark, ic::PAINT_BRUSH, "Mark", "Paint over what should go, then remove it"),
                        (Tool::Clone, ic::STAMP, "Clone", "Alt+click picks where to copy from, then paint"),
                    ] {
                        let r = ui.selectable_label(self.rt.tool == t, RichText::new(format!("{icon} {label}")).size(13.0)).on_hover_text(tip);
                        if r.clicked() {
                            self.rt.tool = t;
                            if t != Tool::Look {
                                self.mode = Mode::Sphere;
                            }
                        }
                    }
                });
                if self.rt.tool != Tool::Look {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(ic::CIRCLE_DASHED).size(16.0).color(WEAK));
                        ui.add_sized(Vec2::new(40.0, 20.0), egui::Label::new(RichText::new("Brush").size(13.0)));
                        ui.spacing_mut().slider_width = (ui.available_width() - 70.0).max(60.0);
                        ui.add(egui::Slider::new(&mut self.rt.brush, BRUSH_MIN..=BRUSH_MAX).logarithmic(true).fixed_decimals(0).suffix(" px"))
                            .on_hover_text("Brush radius on screen. Zoom the view for finer work.");
                    });
                    theme::hint(ui, "Left mouse paints · right mouse looks around · wheel zooms.");
                }
                let can_fix = self.rt.job.is_none() && self.switch.is_none() && self.doc.as_ref().map(|d| d.applied == self.retouch).unwrap_or(false);
                match self.rt.tool {
                    Tool::Clone => {
                        let t = if self.rt.clone_src.is_none() {
                            format!("{} Alt+click where to copy from.", ic::INFO)
                        } else {
                            format!("{} Source set – paint to copy. Each stroke is one fix. Alt+click again for a new source.", ic::CHECK)
                        };
                        theme::hint(ui, &t);
                    }
                    _ => {
                        self.retouch_method_ui(ui, &ctx);
                        ui.horizontal(|ui| {
                            if ui.button(RichText::new(format!("{} Mark the nadir", ic::CIRCLE_DASHED)).size(13.0))
                                .on_hover_text("Mark a circle around the spot under the camera (tripod, stick, shadow)")
                                .clicked()
                            {
                                self.mark_nadir();
                            }
                            ui.spacing_mut().slider_width = (ui.available_width() - 60.0).max(50.0);
                            ui.add(egui::Slider::new(&mut self.rt.nadir_deg, NADIR_MIN_DEG..=NADIR_MAX_DEG).fixed_decimals(0).suffix("°"))
                                .on_hover_text("Size of the nadir circle (angle from straight down)");
                        });
                        let n = self.rt.mark_count();
                        if !self.settings.retouch_auto || self.rt.failed_at == Some(self.rt.marks_gen) {
                            let label = format!("{}  Remove marked area", ic::MAGIC_WAND);
                            if theme::primary(ui, n > 0 && can_fix, label, full).on_hover_text("Remove everything marked now").clicked() {
                                let strokes = self.rt.strokes.clone();
                                let k = strokes.len();
                                let m = self.fill_method();
                                self.rt.failed_at = None;
                                self.start_fix(&ctx, m, strokes, k);
                            }
                        }
                        // The last removal can be tried the other way in one click.
                        let top = self.retouch.0.last().map(|p| Arc::as_ptr(p) as usize);
                        if let Some((m, _, id)) = self.rt.last_fix.clone().filter(|f| Some(f.2) == top) {
                            let _ = id;
                            let other = if m == Method::Ai { Method::Fill } else { Method::Ai };
                            let ai_ok = self.ai_ready();
                            let label = if other == Method::Ai { "Try again with AI" } else { "Try again with Texture" };
                            let enabled = can_fix && (other == Method::Fill || ai_ok);
                            let tip = if other == Method::Ai && !ai_ok { "Download the AI model first (choose AI above)" } else { "Undo the last removal and do it the other way" };
                            if theme::secondary(ui, enabled, format!("{}  {label}", ic::ARROWS_CLOCKWISE), full).on_hover_text(tip).clicked() {
                                self.undo();
                                self.rt.redo_with = Some(other);
                            }
                        }
                        ui.horizontal(|ui| {
                            let t = match n {
                                0 => "Nothing marked yet.".to_string(),
                                1 => "1 mark".to_string(),
                                n => format!("{n} marks"),
                            };
                            theme::hint(ui, &t);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.add_enabled(n > 0, egui::Button::new(RichText::new(format!("{} Clear", ic::ERASER)).size(12.5)).frame(false))
                                    .on_hover_text("Remove all marks (Ctrl+Z removes the last one)")
                                    .clicked()
                                {
                                    self.rt.clear_marks();
                                }
                            });
                        });
                    }
                }
                if self.rt.job.is_some() {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0).color(ACCENT));
                        ui.label(RichText::new(&self.rt.job_label).size(12.5).color(TEXT));
                    });
                }
                if let Some(e) = &self.rt.error {
                    ui.label(RichText::new(format!("{} {e}", ic::WARNING_CIRCLE)).size(12.5).color(BAD));
                }
                if !self.retouch.is_empty() {
                    let fills = self.retouch.0.iter().filter(|p| p.method != Method::Clone).count();
                    let clones = self.retouch.len() - fills;
                    let mut parts = Vec::new();
                    if fills > 0 {
                        parts.push(format!("{fills} removed"));
                    }
                    if clones > 0 {
                        parts.push(format!("{clones} cloned"));
                    }
                    theme::hint(ui, &format!("{} {} · Ctrl+Z undoes the last fix. Saving encodes the JPEG again.", ic::CHECK, parts.join(", ")));
                }
                if self.mode != Mode::Sphere && self.rt.tool != Tool::Look {
                    theme::hint(ui, "Painting works in the 360° view (press F).");
                }
            },
        );
        self.settings.folds.retouch = open;
        if !open {
            self.rt.tool = Tool::Look;
        }
    }
}

impl RetouchUi {
    fn map_has_marks(&self) -> bool {
        !self.strokes.is_empty() || self.clone_stroke.as_ref().map(|s| !s.is_empty()).unwrap_or(false)
    }
}

/// Share of the panorama's nadir rows (below 85° down) that are as dark as the demo's tripod spot.
fn dark_share(p: &Pano) -> f32 {
    let l = &p.levels[0];
    let y0 = (l.h as f32 * (1.0 - 5.0 / 180.0)) as usize;
    let (mut dark, mut n) = (0u32, 0u32);
    for y in y0..l.h {
        for x in 0..l.w {
            let i = (y * l.w + x) * 3;
            if l.rgb[i] < 70 && l.rgb[i + 1] < 70 {
                dark += 1;
            }
            n += 1;
        }
    }
    dark as f32 / n.max(1) as f32
}

impl App {
    /// `--self-test`: mark the demo's tripod spot with the brush (removed on release) and the nadir
    /// circle (removed right away), clone with Alt+click and a stroke, undo the clone, save a copy
    /// and check it.
    pub(super) fn self_test_retouch(&mut self, ctx: &egui::Context, a: &mut crate::auto::Auto) {
        let frame = self.frame_rect(self.viewer_rect);
        let c = frame.center();
        let synced = self.rt.job.is_none() && self.doc.as_ref().map(|d| d.applied == self.retouch).unwrap_or(false);
        match a.phase {
            40 => {
                if a.phase_frame >= 2 && self.job.is_none() {
                    self.settings.folds.retouch = true;
                    // The built-in texture method, removing each mark right after painting.
                    self.settings.retouch_auto = true;
                    self.settings.retouch_ai = false;
                    self.look_down(ctx.input(|i| i.time));
                    self.rt.tool = Tool::Mark;
                    a.next_phase();
                }
            }
            41 => {
                if a.phase_frame >= 3 {
                    let before = self.doc.as_ref().map(|d| dark_share(&d.pano)).unwrap_or(0.0);
                    a.raw_notes.push(format!("{before:.3}"));
                    a.pointer_move(c);
                    a.pointer_button(c, true);
                    a.next_phase();
                }
            }
            42 => {
                let p = c + Vec2::new(6.0 * a.phase_frame.min(10) as f32, 0.0);
                a.pointer_move(p);
                if a.phase_frame >= 10 {
                    a.pointer_button(p, false);
                    a.next_phase();
                }
            }
            43 => {
                // Releasing the brush removes the stroke on its own (no button press).
                if let Some(e) = self.rt.error.clone() {
                    a.record("retouch", false, format!("removing the brush stroke failed: {e}"));
                    self.retouch_test_done(a);
                } else if synced && self.retouch.len() == 1 {
                    let stamps: usize = self.rt.last_fix.as_ref().map(|f| f.1.iter().map(|s| s.len()).sum()).unwrap_or(0);
                    a.mark = stamps as f32;
                    if !self.rt.strokes.is_empty() || self.retouch.0[0].method != Method::Fill {
                        a.record("retouch", false, format!("the brush stroke was not removed on release ({} marks left)", self.rt.strokes.len()));
                        self.retouch_test_done(a);
                        return;
                    }
                    a.raw_notes.push(format!("brush stroke removed on release in {:.1} s", self.rt.last_secs));
                    // "Mark the nadir" is removed right away too.
                    self.mark_nadir();
                    a.next_phase();
                } else if a.phase_frame > 2400 {
                    a.record("retouch", false, "the brush stroke was not removed in time");
                    self.retouch_test_done(a);
                }
            }
            44 => {
                if let Some(e) = self.rt.error.clone() {
                    a.record("retouch", false, format!("removing failed: {e}"));
                    self.retouch_test_done(a);
                } else if synced && self.retouch.len() == 2 {
                    let before: f32 = a.raw_notes.first().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                    a.raw_notes.remove(0);
                    let doc = self.doc.as_ref().unwrap();
                    let after = dark_share(&doc.pano);
                    let l = &doc.pano.levels[0];
                    // Rows above 55° down are far from the fix and must be untouched.
                    let cut = (l.h as f32 * (0.5 + 55.0 / 180.0)) as usize * l.w * 3;
                    let untouched = l.rgb[..cut] == doc.base.levels[0].rgb[..cut];
                    let brushed = a.mark >= 2.0;
                    let ok = before > 0.9 && after < 0.05 && untouched && brushed && self.rt.strokes.is_empty();
                    a.raw_notes.push(format!(
                        "brush stroke of {} stamps and the 20° nadir circle removed without a button (nadir in {:.1} s): dark nadir pixels {:.0} % → {:.1} %, rows above 55° down byte-identical",
                        a.mark, self.rt.last_secs, before * 100.0, after * 100.0
                    ));
                    if !ok {
                        a.record("retouch", false, format!("{} (untouched {untouched}, marks left {})", a.raw_notes.join("; "), self.rt.strokes.len()));
                        self.retouch_test_done(a);
                        return;
                    }
                    a.scratch = l.rgb.clone();
                    // Clone: Alt+click a source above the nadir, then paint a short stroke.
                    self.rt.tool = Tool::Clone;
                    let src = c + Vec2::new(0.0, -frame.height() * 0.3);
                    a.alt = true;
                    a.pointer_move(src);
                    a.next_phase();
                } else if a.phase_frame > 2400 {
                    a.record("retouch", false, "the fix did not finish in time");
                    self.retouch_test_done(a);
                }
            }
            45 => {
                let src = c + Vec2::new(0.0, -frame.height() * 0.3);
                if a.phase_frame == 1 {
                    a.pointer_button(src, true);
                } else if a.phase_frame == 2 {
                    a.pointer_button(src, false);
                } else if a.phase_frame >= 4 {
                    a.alt = false;
                    a.next_phase();
                }
            }
            46 => {
                if a.phase_frame >= 2 {
                    let t = c + Vec2::new(frame.width() * 0.25, 0.0);
                    a.pointer_move(t);
                    a.pointer_button(t, true);
                    a.next_phase();
                }
            }
            47 => {
                let t = c + Vec2::new(frame.width() * 0.25, 4.0 * a.phase_frame.min(8) as f32);
                a.pointer_move(t);
                if a.phase_frame >= 8 {
                    a.pointer_button(t, false);
                    a.next_phase();
                }
            }
            48 => {
                if self.rt.error.is_some() || (self.rt.clone_src.is_none() && a.phase_frame > 4) {
                    a.record("retouch", false, format!("clone failed: {}", self.rt.error.clone().unwrap_or("no source picked with Alt+click".into())));
                    self.retouch_test_done(a);
                } else if synced && self.retouch.len() == 3 {
                    let l = &self.doc.as_ref().unwrap().pano.levels[0].rgb;
                    let changed = l.iter().zip(&a.scratch).filter(|(x, y)| x != y).count();
                    if changed == 0 || self.retouch.0[2].method != Method::Clone {
                        a.record("retouch", false, "the clone stroke changed no pixels");
                        self.retouch_test_done(a);
                        return;
                    }
                    a.raw_notes.push(format!("Alt+click source and one clone stroke changed {} values", changed));
                    a.tap_ctrl(egui::Key::Z);
                    a.next_phase();
                } else if a.phase_frame > 2400 {
                    a.record("retouch", false, "the clone did not finish in time");
                    self.retouch_test_done(a);
                }
            }
            49 => {
                if a.phase_frame >= 2 && synced {
                    if self.retouch.len() != 2 {
                        a.record("retouch", false, format!("Ctrl+Z left {} fixes instead of 2", self.retouch.len()));
                        self.retouch_test_done(a);
                        return;
                    }
                    a.raw_notes.push("Ctrl+Z took the clone back".into());
                    self.settings.same_as_original = true;
                    let _ = std::fs::create_dir_all(&a.work_dir);
                    self.start_save(ctx, a.work_dir.join("selftest-retouched.jpg"));
                    a.next_phase();
                } else if a.phase_frame > 2400 {
                    a.record("retouch", false, "undo did not finish in time");
                    self.retouch_test_done(a);
                }
            }
            50 => {
                if self.job.is_none() && self.last_save.is_some() {
                    let doc = self.doc.as_ref().unwrap();
                    let res = match &self.last_save {
                        Some(Ok(p)) => super::verify_copy(p, doc).and_then(|s| {
                            let dark = dark_share(&s.pano);
                            if dark > 0.05 {
                                return Err(format!("the saved copy still has {:.0} % dark nadir pixels", dark * 100.0));
                            }
                            if s.src_info.luma != doc.src_info.luma {
                                return Err("compression differs from the original".into());
                            }
                            let (a0, b0) = (&doc.base.levels[0].rgb, &s.pano.levels[0].rgb);
                            let cut = (doc.h as f32 * 0.5) as usize * doc.w as usize * 3;
                            let mean = a0[..cut].iter().zip(&b0[..cut]).map(|(x, y)| x.abs_diff(*y) as u64).sum::<u64>() as f64 / cut as f64;
                            if mean > 3.0 {
                                return Err(format!("the sky half changed by {mean:.1} levels on average"));
                            }
                            Ok(format!("saved with the original's tables: nadir clean ({:.1} % dark), upper half within {mean:.1} levels after JPEG, rating and comment kept", dark * 100.0))
                        }),
                        Some(Err(e)) => Err(e.clone()),
                        None => Err("no result".into()),
                    };
                    let ok = res.is_ok();
                    a.raw_notes.push(res.unwrap_or_else(|e| e));
                    a.record("retouch", ok, a.raw_notes.join("; "));
                    self.retouch_test_done(a);
                }
            }
            _ => self.retouch_test_done(a),
        }
    }

    /// Leave the retouch check: clean state, then the optional DNG check or the INSP check.
    fn retouch_test_done(&mut self, a: &mut crate::auto::Auto) {
        a.alt = false;
        a.raw_notes.clear();
        a.scratch = Vec::new();
        self.rt.tool = Tool::Look;
        self.reset_edits();
        self.clear_history();
        self.reset_view();
        // Optional: a real ONE X2 or X5 DNG with the configured RAW engine.
        match std::env::var_os("PANO360_SELFTEST_DNG").map(std::path::PathBuf::from).filter(|p| p.is_file()) {
            Some(p) => {
                a.raw = Some((p, String::new(), false));
                a.phase = 19;
            }
            // No DNG given: the photo check (INSP) follows directly.
            None => a.phase = 30,
        }
        a.phase_frame = 0;
    }
}
