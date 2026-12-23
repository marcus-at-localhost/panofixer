//! Retouch card, brush input in the 360° view and the background fixes.

use super::{shell::PanelId, App, Mode, RenderKey};
use crate::render::{self, Pano};
use crate::aimodel::Model;
use crate::retouch::{self, Method, Stamp, Stroke};
use crate::theme::{self, ACCENT};
use crate::widgets as w;
use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, Stroke as Line, TextureHandle, TextureOptions, Ui, Vec2};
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Look,
    Mark,
    Erase,
    Clone,
}

/// AI model download in progress.
pub struct ModelDownload {
    model: Model,
    done: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    rx: Receiver<Result<(), String>>,
}

/// What a background retouch run finished with.
pub struct Done {
    base: Arc<Pano>,
    expected: retouch::Stack,
    action: FixAction,
    res: Result<(Fixed, Arc<Pano>), String>,
    secs: f32,
}

/// What a run made.
enum Fixed {
    One(Arc<retouch::Patch>),
    All(retouch::Stack),
}

enum FixAction {
    Apply { method: Method, strokes: Vec<Stroke>, source: Arc<Pano> },
    Compare,
    Rebuild,
}

struct Comparison {
    source: Arc<Pano>,
    strokes: Vec<Stroke>,
    options: Vec<Arc<retouch::Patch>>,
}

pub struct RetouchUi {
    pub tool: Tool,
    pub brush: f32,
    pub nadir_deg: f32,
    /// Marks waiting for "Remove marked area" (source directions).
    pub strokes: Vec<Stroke>,
    /// The clone stroke being painted.
    pub clone_stroke: Option<Vec<Stamp>>,
    map: retouch::MarkMap,
    /// Every version of this photo's fixes, one per development and stitching they were shown on.
    pub(super) versions: Vec<Arc<retouch::Patch>>,
    marks_gen: u64,
    /// A stroke is being painted (the press started in the view).
    painting: bool,
    last_paint: Option<Pos2>,
    /// Clone: where to copy from, and the target → source rotation fixed by the first stroke.
    pub clone_src: Option<[f32; 3]>,
    pub clone_rot: Option<render::Mat3>,
    pub job: Option<Receiver<Done>>,
    pub job_label: String,
    /// The run can be dropped. Rebuilding after undo or redo cannot: it would start again.
    can_cancel: bool,
    pub error: Option<String>,
    pub last_secs: f32,
    overlay: Option<TextureHandle>,
    overlay_key: Option<(RenderKey, u64)>,
    comparison: Option<Comparison>,
    before: bool,
    pub method_choice: Option<Method>,
    pub download: Option<ModelDownload>,
    /// Cached "AI model installed" checks, per model.
    ai_installed: [Option<bool>; 2],
}

/// Button and message name of a retouch method.
pub fn method_label(m: Method) -> &'static str {
    match m {
        Method::Fill => "Texture",
        Method::Clone => "Clone",
        Method::Ai | Method::AiSmall => m.ai_model().map(Model::name).unwrap_or("AI"),
    }
}

/// What the main button of the panel does next.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum RemoveStep {
    MarkFirst,
    Download(Model),
    Downloading(Model),
    Remove,
    Running,
}

pub(super) fn remove_step(method: Method, has_marks: bool, model_ready: bool, downloading: bool, running: bool) -> RemoveStep {
    match method.ai_model().filter(|_| !model_ready) {
        _ if running => RemoveStep::Running,
        Some(m) if downloading => RemoveStep::Downloading(m),
        Some(m) => RemoveStep::Download(m),
        None if has_marks => RemoveStep::Remove,
        None => RemoveStep::MarkFirst,
    }
}

impl Default for RetouchUi {
    fn default() -> Self {
        RetouchUi {
            tool: Tool::Look,
            brush: BRUSH_DEFAULT,
            nadir_deg: NADIR_DEFAULT_DEG,
            strokes: Vec::new(),
            clone_stroke: None,
            versions: Vec::new(),
            map: retouch::MarkMap::default(),
            marks_gen: 0,
            painting: false,
            last_paint: None,
            clone_src: None,
            clone_rot: None,
            job: None,
            job_label: String::new(),
            can_cancel: false,
            error: None,
            last_secs: 0.0,
            overlay: None,
            overlay_key: None,
            comparison: None,
            before: false,
            method_choice: None,
            download: None,
            ai_installed: [None, None],
        }
    }
}

impl RetouchUi {
    pub fn clear_marks(&mut self) {
        self.clear_selection();
        self.comparison = None;
        self.before = false;
    }

    /// Delete key / "Clear all marks": drop every pending mark. Returns whether any were pending.
    pub fn clear_pending_marks(&mut self) -> bool {
        if self.strokes.is_empty() {
            return false;
        }
        self.clear_selection();
        true
    }

    fn clear_selection(&mut self) {
        self.strokes.clear();
        self.clone_stroke = None;
        self.painting = false;
        self.last_paint = None;
        if self.tool == Tool::Erase {
            self.tool = Tool::Mark;
        }
        self.remap();
    }

    /// Redraw the overlay map from the remaining marks.
    fn remap(&mut self) {
        self.map.clear();
        for stroke in &self.strokes {
            for s in &stroke.stamps {
                self.map.stamp(s, stroke.erase);
            }
        }
        for s in self.clone_stroke.iter().flatten() {
            self.map.stamp(s, false);
        }
        self.marks_gen += 1;
    }

    fn add(&mut self, s: Stamp) {
        self.marks_gen += 1;
        match self.tool {
            Tool::Clone => {
                self.map.stamp(&s, false);
                self.clone_stroke.get_or_insert_with(Vec::new).push(s);
            }
            _ => {
                if let Some(last) = self.strokes.last_mut() {
                    self.map.stamp(&s, last.erase);
                    last.stamps.push(s);
                }
            }
        }
    }

    /// Remove the newest mark (Ctrl+Z while marks are pending).
    pub fn pop_stroke(&mut self) -> bool {
        if self.strokes.pop().is_some() {
            if self.strokes.is_empty() && self.tool == Tool::Erase {
                self.tool = Tool::Mark;
            }
            self.remap();
            true
        } else {
            false
        }
    }

    fn has_selection(&self) -> bool {
        !self.strokes.is_empty() && !self.map.is_empty()
    }
}

impl App {
    /// The brush is active in the 360° view. While a job runs (or a RAW switch is pending) the
    /// left button moves the view again instead of being locked by the brush.
    pub(super) fn retouch_painting(&self) -> bool {
        self.rt.tool != Tool::Look
            && self.doc.is_some()
            && self.mode == Mode::Sphere
            && self.settings.show_panel
            && self.settings.panel == PanelId::Retouch
            && !self.busy()
            && self.switch.is_none()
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
        self.rt.strokes.push(vec![Stamp { dir: d, r: self.rt.nadir_deg.to_radians() }].into());
        self.rt.remap();
        self.rt.error = None;
    }

    /// Brush input, marks overlay and brush cursor (360° view, after the picture is drawn).
    pub(super) fn retouch_view(&mut self, ctx: &egui::Context, resp: &egui::Response, painter: &egui::Painter, frame: Rect, key: RenderKey, painting: bool) {
        let (pressed, down, released, hover, alt) = ctx.input(|i| {
            (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.primary_released(), i.pointer.hover_pos(), i.modifiers.alt)
        });
        let inside = hover.map(|p| frame.contains(p)).unwrap_or(false) && resp.hovered();
        let free = self.job.is_none() && self.develop.is_none() && self.rt.job.is_none();
        if painting && free {
            if pressed && inside {
                let p = hover.unwrap();
                if self.rt.tool == Tool::Clone && alt {
                    // Alt+click: where to copy from. The offset is fixed by the next stroke.
                    self.rt.clone_src = self.view_dir_at(frame, p);
                    self.rt.clone_rot = None;
                    self.rt.error = None;
                } else if self.rt.tool == Tool::Clone && self.rt.clone_src.is_none() {
                    self.rt.error = Some("Alt+click the area to copy from first.".into());
                } else {
                    if self.rt.tool == Tool::Clone {
                        if self.rt.clone_rot.is_none() {
                            if let (Some(t), Some(s)) = (self.view_dir_at(frame, p), self.rt.clone_src) {
                                self.rt.clone_rot = Some(retouch::rotation_between(t, s));
                            }
                        }
                        self.rt.clone_stroke = Some(Vec::new());
                    } else {
                        self.rt.strokes.push(Stroke { erase: self.rt.tool == Tool::Erase, ..Stroke::default() });
                    }
                    self.set_retouch_before(false);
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
                    self.rt.remap();
                    self.start_fix(ctx, Method::Clone, vec![st.into()]);
                }
            } else if self.rt.strokes.last().is_some_and(|s| s.stamps.is_empty()) {
                self.rt.strokes.pop();
            }
        }

        // Marks overlay (same camera as the picture, re-made when the view or the marks change).
        if !self.rt.map.is_empty() {
            let ok = Some((key, self.rt.marks_gen));
            if self.rt.overlay_key != ok {
                let (w, h) = ((key.w / 2).max(8), (key.h / 2).max(8));
                let m = render::mul(&self.edit_matrix(), &self.view_m());
                let px = self.rt.map.overlay(w, h, self.fov, self.dist, &m, theme::MARK);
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
                    painter.text(p + Vec2::new(r + 6.0, 0.0), egui::Align2::LEFT_CENTER, "Copy from here", theme::body(), Color32::WHITE);
                }
            }
        }
        if self.rt.job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    pub(super) fn retouch_before(&self) -> Option<Arc<Pano>> {
        self.rt.before.then(|| self.active_comparison().map(|c| c.source.clone())).flatten()
    }

    pub(super) fn set_retouch_before(&mut self, before: bool) {
        if self.rt.before != before {
            self.rt.before = before;
            self.doc_serial += 1;
        }
    }

    fn active_comparison(&self) -> Option<&Comparison> {
        let comparison = self.rt.comparison.as_ref()?;
        let top = self.retouch.0.last()?;
        comparison.options.iter().any(|patch| Arc::ptr_eq(patch, top)).then_some(comparison)
    }

    fn can_fix(&self) -> bool {
        !self.busy() && !self.rt.painting && self.switch.is_none() && self.doc.as_ref().is_some_and(|d| d.applied == self.retouch)
    }

    fn remove_selection(&mut self, ctx: &egui::Context) {
        if !self.rt.has_selection() {
            return;
        }
        let method = self.fill_method();
        if method.ai_model().is_some_and(|m| !self.ai_ready(m)) {
            return;
        }
        self.start_fix(ctx, method, self.rt.strokes.clone());
    }

    fn start_fix(&mut self, ctx: &egui::Context, method: Method, strokes: Vec<Stroke>) {
        if !self.can_fix() {
            return;
        }
        let doc = self.doc.as_ref().unwrap();
        let base = doc.base.clone();
        let made_on = doc.made_on();
        let source = doc.pano.clone();
        let job = retouch::Job { method, strokes: strokes.clone(), clone_rot: self.rt.clone_rot };
        let build_from = source.clone();
        let action = FixAction::Apply { method, strokes, source };
        let label = match method {
            Method::Clone => "Cloning…".to_string(),
            m => format!("Removing with {}…", method_label(m)),
        };
        self.set_retouch_before(false);
        self.run_fix(ctx, &label, base, action, move || {
            let patch = Arc::new(retouch::make_patch(&build_from, &job, made_on)?);
            let pano = retouch::rebuild(&build_from, std::slice::from_ref(&patch));
            Ok((Fixed::One(patch), Arc::new(pano)))
        });
    }

    fn compare_fix(&mut self, ctx: &egui::Context, method: Method) {
        if !self.can_fix() {
            return;
        }
        let Some(comparison) = self.active_comparison() else { return };
        let cached = comparison.options.iter().find(|p| p.method == method).cloned();
        if cached.is_none() && method.ai_model().is_some_and(|m| !self.ai_ready(m)) {
            // Point the method selector at that model so its download button is right there.
            self.rt.method_choice = Some(method);
            return;
        }
        let comparison = self.active_comparison().unwrap();
        let (base, made_on) = self.doc.as_ref().map(|d| (d.base.clone(), d.made_on())).unwrap();
        let source = comparison.source.clone();
        let job = retouch::Job { method, strokes: comparison.strokes.clone(), clone_rot: None };
        self.set_retouch_before(false);
        let label = format!("Showing {}…", method_label(method));
        self.run_fix(ctx, &label, base, FixAction::Compare, move || {
            let patch = match cached {
                Some(patch) => patch,
                None => Arc::new(retouch::make_patch(&source, &job, made_on)?),
            };
            let pano = retouch::rebuild(&source, std::slice::from_ref(&patch));
            Ok((Fixed::One(patch), Arc::new(pano)))
        });
    }

    fn run_fix(
        &mut self,
        ctx: &egui::Context,
        label: &str,
        base: Arc<Pano>,
        action: FixAction,
        run: impl FnOnce() -> Result<(Fixed, Arc<Pano>), String> + Send + 'static,
    ) {
        let expected = self.retouch.clone();
        let (tx, rx) = channel();
        let c = ctx.clone();
        self.rt.job_label = label.into();
        self.rt.can_cancel = !matches!(action, FixAction::Rebuild);
        self.rt.error = None;
        std::thread::spawn(move || {
            let t0 = std::time::Instant::now();
            let res = run();
            let _ = tx.send(Done { base, expected, action, res, secs: t0.elapsed().as_secs_f32() });
            c.request_repaint();
        });
        self.rt.job = Some(rx);
    }

    /// Forget the running repair and keep the marks. Its thread ends by itself; the result is dropped.
    fn cancel_fix(&mut self) {
        if self.rt.can_cancel {
            self.rt.job = None;
        }
    }

    /// Keep the shown pixels in step with the fixes after undo/redo and collect finished runs.
    pub(super) fn retouch_sync(&mut self, ctx: &egui::Context) {
        self.poll_model_download(ctx);
        if let Some(rx) = &self.rt.job {
            match rx.try_recv() {
                Ok(done) => {
                    self.rt.job = None;
                    self.finish_fix(ctx, done);
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.rt.job = None;
                    self.rt.error = Some("The repair worker stopped. You can try again.".into());
                }
            }
        }
        if self.switch.is_some() {
            return;
        }
        let Some(doc) = &mut self.doc else { return };
        if doc.applied == self.retouch {
            return;
        }
        if self.retouch.is_empty() {
            doc.pano = doc.base.clone();
            doc.applied = retouch::Stack::default();
            self.doc_serial += 1;
            return;
        }
        let base = doc.base.clone();
        let made_on = doc.made_on();
        let known = self.rt.versions.clone();
        let source = base.clone();
        let stack = self.retouch.clone();
        self.run_fix(ctx, "Applying retouch…", base, FixAction::Rebuild, move || {
            let (pano, stack) = retouch::renew(&source, &stack, &known, made_on, &Default::default()).ok_or("Canceled.")?;
            Ok((Fixed::All(stack), Arc::new(pano)))
        });
    }

    /// Fixes were made again for other pixels: the edit state and every history step follow.
    pub(super) fn fixes_renewed(&mut self, old: &retouch::Stack, new: &retouch::Stack) {
        if old != new {
            self.history.renew_retouch(old, new);
            self.retouch = self.retouch.remapped(old, new);
            for p in old.0.iter().chain(new.0.iter()) {
                if !self.rt.versions.iter().any(|v| Arc::ptr_eq(v, p)) {
                    self.rt.versions.push(p.clone());
                }
            }
            // Its other results belong to the old pixels.
            self.rt.comparison = None;
        }
    }

    fn finish_fix(&mut self, ctx: &egui::Context, done: Done) {
        if !self.doc.as_ref().is_some_and(|d| Arc::ptr_eq(&d.base, &done.base)) || self.retouch != done.expected {
            return;
        }
        match done.res {
            Ok((patch, pano)) => {
                match (done.action, patch) {
                    (FixAction::Apply { method, strokes, source }, Fixed::One(patch)) => {
                        self.retouch = self.retouch.with(patch.clone());
                        self.rt.comparison = (method != Method::Clone).then(|| Comparison {
                            source, strokes, options: vec![patch],
                        });
                        if method != Method::Clone {
                            self.settings.retouch_ai = method.ai_model().is_some();
                            if self.settings.retouch_ai {
                                self.settings.retouch_ai_small = method == Method::AiSmall;
                            }
                            self.rt.clear_selection();
                        }
                        // Back to Move so the finished result can be dragged and inspected right away.
                        self.rt.tool = Tool::Look;
                        self.rt.last_secs = done.secs;
                    }
                    (FixAction::Compare, Fixed::One(patch)) => {
                        let old = self.retouch.clone();
                        let new = old.replacing_last(patch.clone());
                        self.history.replace_retouch(&old, &new);
                        self.retouch = new;
                        self.rt.last_secs = done.secs;
                        if let Some(comparison) = self.rt.comparison.as_mut() {
                            if !comparison.options.iter().any(|p| Arc::ptr_eq(p, &patch)) {
                                comparison.options.push(patch);
                            }
                        }
                    }
                    (FixAction::Rebuild, Fixed::All(stack)) => self.fixes_renewed(&done.expected, &stack),
                    _ => return,
                }
                let doc = self.doc.as_mut().unwrap();
                doc.pano = pano;
                doc.applied = self.retouch.clone();
                self.doc_serial += 1;
            }
            Err(e) => {
                self.rt.error = Some(e.clone());
                self.toast(ctx, e, true);
            }
        }
    }

    /// Whether the AI model is installed (checked once, refreshed after a download or removal).
    /// Automated runs never use it, so checks stay repeatable.
    fn ai_ready(&mut self, model: Model) -> bool {
        if self.automated && !ai_self_test() {
            return false;
        }
        *self.rt.ai_installed[model as usize].get_or_insert_with(|| crate::aimodel::installed(model))
    }

    fn fill_method(&self) -> Method {
        // Automated runs use Texture unless a screenshot scene explicitly selects AI (never downloads).
        if self.automated {
            self.rt.method_choice.unwrap_or(Method::Fill)
        } else {
            self.rt.method_choice.unwrap_or(match (self.settings.retouch_ai, self.settings.retouch_ai_small) {
                (false, _) => Method::Fill,
                (true, false) => Method::Ai,
                (true, true) => Method::AiSmall,
            })
        }
    }

    fn start_model_download(&mut self, ctx: &egui::Context, model: Model) {
        if self.rt.download.is_some() {
            return;
        }
        let done = Arc::new(AtomicU64::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let (d, c, cx) = (done.clone(), cancel.clone(), ctx.clone());
        std::thread::spawn(move || {
            let res = crate::aimodel::install(
                model,
                &|n, _| {
                    d.store(n, Ordering::Relaxed);
                    cx.request_repaint();
                },
                &c,
            );
            let _ = tx.send(res);
            cx.request_repaint();
        });
        self.rt.download = Some(ModelDownload { model, done, cancel, rx });
    }

    fn poll_model_download(&mut self, ctx: &egui::Context) {
        let Some(dl) = &self.rt.download else { return };
        match dl.rx.try_recv() {
            Ok(res) => {
                let model = dl.model;
                self.rt.download = None;
                self.rt.ai_installed[model as usize] = None;
                match res {
                    Ok(()) => {
                        self.toast(ctx, format!("{} is ready", model.name()), false);
                    }
                    Err(e) if is_failure(&e) => {
                        self.rt.error = Some(e.clone());
                        self.toast(ctx, e, true);
                    }
                    Err(_) => {}
                }
            }
            Err(TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            Err(TryRecvError::Disconnected) => self.rt.download = None,
        }
    }

    pub(super) fn retouch_panel(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let ready = self.can_fix();
        let running = (!ready).then_some("Wait until the current job ends");
        let has_marks = !self.rt.strokes.is_empty();
        w::section(ui, None, |ui| {
            let erase = running.or((!has_marks).then_some("Mark an area first"));
            let tools = [
                w::Choice { value: Tool::Look, label: "Move", icon: ic::HAND, tip: "Look around (hold Space)", blocked: None },
                w::Choice { value: Tool::Mark, label: "Brush", icon: ic::PAINT_BRUSH, tip: "Mark what to remove", blocked: running },
                w::Choice { value: Tool::Erase, label: "Eraser", icon: ic::ERASER, tip: "Take marks back", blocked: erase },
                w::Choice { value: Tool::Clone, label: "Clone", icon: ic::STAMP, tip: "Alt+click picks what to copy", blocked: running },
            ];
            if let Some(t) = w::tiles(ui, Some(self.rt.tool), &tools) {
                self.rt.tool = t;
                self.mode = Mode::Sphere;
            }
            if self.rt.tool != Tool::Look {
                w::SliderRow::new("Size", BRUSH_MIN..=BRUSH_MAX).unit(" px").default(BRUSH_DEFAULT).logarithmic().show(ui, &mut self.rt.brush);
            }
            if self.retouch.is_empty() {
                match self.rt.tool {
                    Tool::Look if !has_marks => w::note(ui, "Pick Brush, then paint over what to remove."),
                    Tool::Mark if !has_marks => w::note(ui, "Paint over what you want to remove."),
                    Tool::Clone if self.rt.clone_src.is_none() => w::note(ui, "Alt+click the area to copy from."),
                    _ => {}
                }
            }
        });
        w::section(ui, Some("Tripod"), |ui| {
            w::SliderRow::new("Radius", NADIR_MIN_DEG..=NADIR_MAX_DEG).unit("°").default(NADIR_DEFAULT_DEG).show(ui, &mut self.rt.nadir_deg);
            let width = ui.available_width();
            if w::button(ui, w::Kind::Secondary, "Mark tripod", width, "Look down and mark the ground below", running).clicked() {
                self.set_retouch_before(false);
                self.look_down(ctx.input(|i| i.time));
                self.mark_nadir();
                self.rt.tool = Tool::Look;
            }
        });
        w::section(ui, Some("Remove with"), |ui| self.remove_controls(ui, &ctx, running));
        if !has_marks && self.active_comparison().is_some() {
            w::section(ui, Some("Compare"), |ui| self.compare_controls(ui, &ctx, running));
        }
    }

    fn remove_controls(&mut self, ui: &mut Ui, ctx: &egui::Context, running: Option<&str>) {
        let methods = [
            (Method::Fill, "Instant. Best for grass, sand and water"),
            (Method::Ai, "Slower. Best for lines and edges"),
            (Method::AiSmall, "A few seconds. Softer on lines"),
        ]
        .map(|(value, tip)| w::Choice { value, label: method_label(value), icon: "", tip, blocked: None });
        if let Some(m) = w::segmented(ui, self.fill_method(), &methods) {
            self.rt.method_choice = Some(m);
        }
        let method = self.fill_method();
        let model_ready = method.ai_model().is_some_and(|m| self.ai_ready(m));
        let downloading = self.rt.download.as_ref().is_some_and(|dl| method.ai_model() == Some(dl.model));
        let width = ui.available_width();
        let step = remove_step(method, self.rt.has_selection(), model_ready, downloading, self.rt.job.is_some());
        match step {
            RemoveStep::Running => {
                if w::progress(ui, &self.rt.job_label, None, self.rt.can_cancel) {
                    self.cancel_fix();
                }
            }
            RemoveStep::Downloading(model) => {
                if let Some(dl) = &self.rt.download {
                    let done = dl.done.load(Ordering::Relaxed) as f64;
                    let text = format!("{:.0} of {} MB", done / 1e6, model.mb());
                    if w::progress(ui, &text, Some((done / model.bytes() as f64) as f32), true) {
                        dl.cancel.store(true, Ordering::Relaxed);
                    }
                }
            }
            RemoveStep::Download(model) => {
                let blocked = self.rt.download.is_some().then_some("Wait for the other download").or(running);
                let label = format!("Download ({} MB)", model.mb());
                if w::button(ui, w::Kind::Primary, &label, width, "Needed once. Your photos stay on this PC", blocked).clicked() {
                    self.start_model_download(ctx, model);
                }
            }
            RemoveStep::Remove | RemoveStep::MarkFirst => {
                let blocked = running.or((step == RemoveStep::MarkFirst).then_some("Mark an area first"));
                if w::button(ui, w::Kind::Primary, "Remove", width, "", blocked).clicked() {
                    self.remove_selection(ctx);
                }
            }
        }
        if let Some(e) = &self.rt.error {
            w::status(ui, w::State::Bad, e, None);
        }
    }

    /// The area before the repair, and the same marks removed with each method. Results that were
    /// computed before show at once.
    fn compare_controls(&mut self, ui: &mut Ui, ctx: &egui::Context, running: Option<&str>) {
        let Some(done) = self.active_comparison().map(|c| c.options.iter().map(|p| p.method).collect::<Vec<_>>()) else { return };
        let shown = self.retouch.0.last().map(|p| p.method).filter(|_| !self.rt.before);
        let mut items = vec![w::Choice { value: None, label: "Before", icon: "", tip: "The picture before the repair", blocked: None }];
        for m in Method::REMOVE {
            let missing = !done.contains(&m) && m.ai_model().is_some_and(|m| !self.ai_ready(m));
            let blocked = running.or(missing.then_some("Download its model first"));
            items.push(w::Choice { value: Some(m), label: method_label(m), icon: "", tip: "The same area, removed with this method", blocked });
        }
        match w::segmented(ui, shown, &items) {
            Some(None) => self.set_retouch_before(!self.rt.before),
            Some(Some(m)) => {
                self.set_retouch_before(false);
                if self.retouch.0.last().map(|p| p.method) != Some(m) {
                    self.compare_fix(ctx, m);
                }
            }
            None => {}
        }
    }

    /// Settings: the AI models on this PC.
    pub(super) fn model_settings(&mut self, ui: &mut Ui) {
        for model in [Model::Lama, Model::Small] {
            let installed = self.ai_ready(model);
            w::row(ui, model.name(), |ui| {
                if !installed {
                    w::value(ui, &format!("Not downloaded ({} MB)", model.mb()));
                    return;
                }
                if w::button(ui, w::Kind::Quiet, "Remove", 0.0, "Delete this model from this PC", None).clicked() {
                    if let Err(e) = crate::aimodel::remove(model) {
                        self.rt.error = Some(e);
                    }
                    self.rt.ai_installed[model as usize] = None;
                }
                w::value(ui, &format!("{} MB", model.mb()));
            });
        }
    }
}

/// `--self-test` with `PANO360_SELFTEST_AI` set: also compare the installed AI models on the
/// same marks (off by default so automated checks never need a download).
fn ai_self_test() -> bool {
    std::env::var_os("PANO360_SELFTEST_AI").is_some_and(|v| !v.is_empty())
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
    /// `--self-test`: stage, erase, and remove marks, clone, undo the clone, and verify a saved copy.
    /// `--self-test`: after the removal checks, remember the pixels and start the clone check
    /// (Alt+click a source above the nadir, then paint a short stroke in phases 45–48).
    fn start_clone_check(&mut self, a: &mut crate::auto::Auto, c: Pos2, frame: Rect) {
        if let Some(doc) = &self.doc {
            a.scratch = doc.pano.levels[0].rgb.clone();
        }
        self.rt.tool = Tool::Clone;
        let src = c + Vec2::new(0.0, -frame.height() * 0.3);
        a.alt = true;
        a.pointer_move(src);
        a.phase = 45;
        a.phase_frame = 0;
    }

    pub(super) fn self_test_retouch(&mut self, ctx: &egui::Context, a: &mut crate::auto::Auto) {
        let frame = self.frame_rect(self.viewer_rect);
        let c = frame.center();
        let synced = self.rt.job.is_none() && self.doc.as_ref().map(|d| d.applied == self.retouch).unwrap_or(false);
        match a.phase {
            40 => {
                if a.phase_frame >= 2 && self.job.is_none() {
                    self.open_panel(PanelId::Retouch);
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
                let p = c + Vec2::new(48.0, 0.0);
                if a.phase_frame == 2 {
                    let stamps = self.rt.strokes.iter().map(|s| s.stamps.len()).sum::<usize>();
                    if stamps < 2 || !synced || !self.retouch.is_empty() {
                        a.record("retouch", false, "the brush did not stage a selection on release");
                        self.retouch_test_done(a);
                        return;
                    }
                    a.mark = stamps as f32;
                    self.rt.tool = Tool::Erase;
                    a.pointer_move(p);
                    a.pointer_button(p, true);
                } else if a.phase_frame == 4 {
                    a.pointer_button(p, false);
                } else if a.phase_frame >= 6 {
                    let erased = self.rt.strokes.last().is_some_and(|s| s.erase && !s.stamps.is_empty());
                    if !erased || !self.rt.pop_stroke() || self.rt.strokes.len() != 1 {
                        a.record("retouch", false, "erase did not leave an undoable selection stroke");
                        self.retouch_test_done(a);
                        return;
                    }
                    self.rt.tool = Tool::Mark;
                    // Next: verify the view can still be dragged while Brush is selected.
                    a.phase = 51;
                    a.phase_frame = 0;
                }
            }
            // Brush selected: Space+drag with the left button moves the view without painting.
            51 => {
                if a.phase_frame == 1 {
                    a.scratch_f = vec![self.yaw, self.rt.strokes.len() as f32];
                    a.key(egui::Key::Space, true);
                    a.pointer_move(c);
                } else if a.phase_frame == 2 {
                    a.pointer_button(c, true);
                } else if (3..=8).contains(&a.phase_frame) {
                    a.pointer_move(c + Vec2::new(15.0 * (a.phase_frame - 2) as f32, 0.0));
                } else if a.phase_frame == 9 {
                    let p = c + Vec2::new(90.0, 0.0);
                    a.pointer_button(p, false);
                    a.key(egui::Key::Space, false);
                } else if a.phase_frame >= 12 {
                    if self.rt.strokes.len() as f32 != a.scratch_f[1] {
                        a.record("retouch: move with brush", false, "Space+drag with Brush active painted marks");
                        self.retouch_test_done(a);
                        return;
                    }
                    a.scratch_f.push(self.yaw);
                    a.phase = 52;
                    a.phase_frame = 0;
                }
            }
            // Brush selected: right-drag moves the view without painting.
            52 => {
                if a.phase_frame == 1 {
                    a.pointer_move(c);
                } else if a.phase_frame == 2 {
                    a.pointer_button_with(c, egui::PointerButton::Secondary, true);
                } else if (3..=8).contains(&a.phase_frame) {
                    a.pointer_move(c + Vec2::new(12.0 * (a.phase_frame - 2) as f32, 0.0));
                } else if a.phase_frame == 9 {
                    let p = c + Vec2::new(72.0, 0.0);
                    a.pointer_button_with(p, egui::PointerButton::Secondary, false);
                } else if a.phase_frame >= 12 {
                    let space_turn = (a.scratch_f[2] - a.scratch_f[0]).abs();
                    let right_turn = (self.yaw - a.scratch_f[2]).abs();
                    let same = self.rt.strokes.len() as f32 == a.scratch_f[1];
                    if space_turn < 1.0 || right_turn < 1.0 || !same {
                        a.record(
                            "retouch: move with brush",
                            false,
                            format!("Space+drag turned {space_turn:.1}°, right-drag turned {right_turn:.1}°, marks unchanged: {same}"),
                        );
                        self.retouch_test_done(a);
                        return;
                    }
                    a.record(
                        "retouch: move with brush",
                        true,
                        format!("with Brush selected, Space+drag turned the view {space_turn:.1}° and right-drag {right_turn:.1}° without adding marks"),
                    );
                    self.look_down(ctx.input(|i| i.time));
                    self.mark_nadir();
                    // An AI method without its model (automated runs never see one) keeps the marks
                    // and starts nothing; the download is offered instead.
                    if !ai_self_test() {
                        let (marks, busy, fixes) = (self.rt.strokes.len(), self.rt.job.is_some(), self.retouch.len());
                        self.rt.method_choice = Some(Method::AiSmall);
                        self.remove_selection(ctx);
                        let kept = self.rt.strokes.len() == marks && self.rt.job.is_some() == busy && self.retouch.len() == fixes;
                        self.rt.method_choice = None;
                        if !kept {
                            a.record(
                                "retouch",
                                false,
                                format!("Remove with a missing AI model changed the marks ({marks} → {}) or started a repair (job {busy} → {})", self.rt.strokes.len(), self.rt.job.is_some()),
                            );
                            self.retouch_test_done(a);
                            return;
                        }
                    }
                    self.rt.method_choice = Some(Method::Fill);
                    self.remove_selection(ctx);
                    a.phase = 44;
                    a.phase_frame = 0;
                }
            }
            44 => {
                if let Some(e) = self.rt.error.clone() {
                    a.record("retouch", false, format!("removing failed: {e}"));
                    self.retouch_test_done(a);
                } else if synced && self.retouch.len() == 1 {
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
                        "staged {} stamps, erased and undid the erase, then removed the brush marks and nadir circle ({:.1} s): dark nadir pixels {:.0} % → {:.1} %, rows above 55° down byte-identical",
                        a.mark, self.rt.last_secs, before * 100.0, after * 100.0
                    ));
                    if !ok {
                        a.record("retouch", false, format!("{} (untouched {untouched}, marks left {})", a.raw_notes.join("; "), self.rt.strokes.len()));
                        self.retouch_test_done(a);
                        return;
                    }
                    // Canceling a repair keeps the fixes and the marks.
                    self.mark_nadir();
                    self.remove_selection(ctx);
                    let started = self.rt.job.is_some();
                    self.cancel_fix();
                    let kept = self.rt.job.is_none() && self.retouch.len() == 1 && self.rt.strokes.len() == 1;
                    self.rt.clear_pending_marks();
                    if !started || !kept {
                        a.record("retouch", false, format!("canceling a repair (started {started}) lost fixes or marks"));
                        self.retouch_test_done(a);
                        return;
                    }
                    a.raw_notes.push("canceling a second repair kept its marks".into());
                    if ai_self_test() {
                        a.scratch_f.resize(6, 0.0);
                        a.scratch_f[3] = 0.0; // index into the method queue
                        a.scratch_f[4] = 0.0; // 1 = switch requested
                        a.scratch_f[5] = self.history.undo.len() as f32;
                        a.phase = 53;
                        a.phase_frame = 0;
                        return;
                    }
                    self.start_clone_check(a, c, frame);
                } else if a.phase_frame > 2400 {
                    a.record("retouch", false, "the fix did not finish in time");
                    self.retouch_test_done(a);
                }
            }
            53 => {
                // Switch the result to each installed AI model and back to Texture on the same marks.
                let queue: Vec<Method> = [Method::Ai, Method::AiSmall]
                    .into_iter()
                    .filter(|m| m.ai_model().is_some_and(crate::aimodel::installed))
                    .chain([Method::Fill])
                    .collect();
                if queue.len() == 1 {
                    a.record("retouch: ai models", false, "PANO360_SELFTEST_AI is set but no AI model is installed");
                    self.retouch_test_done(a);
                    return;
                }
                if let Some(e) = self.rt.error.clone() {
                    a.record("retouch: ai models", false, format!("switching failed: {e}"));
                    self.retouch_test_done(a);
                    return;
                }
                let idx = a.scratch_f[3] as usize;
                let Some(&target) = queue.get(idx) else {
                    let notes = a.raw_notes.split_off(1).join("; ");
                    a.record("retouch: ai models", true, format!("same marks switched between the results: {notes}; each switch kept one undo step"));
                    self.start_clone_check(a, c, frame);
                    return;
                };
                if !synced {
                    if a.phase_frame > 12000 {
                        a.record("retouch: ai models", false, format!("{} did not finish in time", method_label(target)));
                        self.retouch_test_done(a);
                    }
                    return;
                }
                if a.scratch_f[4] == 0.0 {
                    self.compare_fix(ctx, target);
                    a.scratch_f[4] = 1.0;
                    a.phase_frame = 0;
                    return;
                }
                let top = self.retouch.0.last().map(|p| p.method);
                if top != Some(target) {
                    return;
                }
                let doc = self.doc.as_ref().unwrap();
                let l = &doc.pano.levels[0];
                let cut = (l.h as f32 * (0.5 + 55.0 / 180.0)) as usize * l.w * 3;
                let untouched = l.rgb[..cut] == doc.base.levels[0].rgb[..cut];
                // The AI models paint over the demo's synthetic dark spot less cleanly than Texture
                // (the small one leaves a darker core), so they only have to remove most of it.
                let after = dark_share(&doc.pano);
                let limit = if target == Method::Fill { 0.05 } else { 0.2 };
                let one_step = self.retouch.len() == 1 && self.history.undo.len() as f32 == a.scratch_f[5];
                if !untouched || after > limit || !one_step {
                    a.record(
                        "retouch: ai models",
                        false,
                        format!("{}: untouched {untouched}, dark nadir {:.1} %, one undo step {one_step}", method_label(target), after * 100.0),
                    );
                    self.retouch_test_done(a);
                    return;
                }
                a.raw_notes.push(format!("{} {:.1} s (dark nadir {:.1} %)", method_label(target), self.rt.last_secs, after * 100.0));
                a.scratch_f[3] += 1.0;
                a.scratch_f[4] = 0.0;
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
                } else if synced && self.retouch.len() == 2 {
                    let l = &self.doc.as_ref().unwrap().pano.levels[0].rgb;
                    let changed = l.iter().zip(&a.scratch).filter(|(x, y)| x != y).count();
                    if changed == 0 || self.retouch.0[1].method != Method::Clone {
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
                    if self.retouch.len() != 1 {
                        a.record("retouch", false, format!("Ctrl+Z left {} fixes instead of 1", self.retouch.len()));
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
        a.scratch_f = Vec::new();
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

/// Whether a download ended with an error, not because the person canceled it.
fn is_failure(error: &str) -> bool {
    error != "Canceled."
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_main_button_follows_the_state() {
        use RemoveStep::*;
        // method, marks, model ready, downloading, running
        assert_eq!(remove_step(Method::Ai, true, false, true, true), Running);
        assert_eq!(remove_step(Method::Ai, false, false, false, false), Download(Model::Lama));
        assert_eq!(remove_step(Method::AiSmall, true, false, true, false), Downloading(Model::Small));
        assert_eq!(remove_step(Method::Fill, true, false, false, false), Remove);
        assert_eq!(remove_step(Method::Fill, false, false, false, false), MarkFirst);
        assert_eq!(remove_step(Method::Ai, false, true, false, false), MarkFirst);
        assert_eq!(remove_step(Method::Ai, true, true, false, false), Remove);
    }

    #[test]
    fn canceling_a_download_is_no_error() {
        assert!(!is_failure("Canceled."));
        assert!(is_failure("The connection was lost."));
    }
}
