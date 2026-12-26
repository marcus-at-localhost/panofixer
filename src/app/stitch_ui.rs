//! Stitching panel: method and seam alignment of the open photo, applied without opening it again.

use super::*;
use crate::seam::{Alignment, Wish};
use crate::widgets as w;
use crate::x5::{self, GeometryKind, StitchChoice};
use raw_ui::Change;

/// The method that made this geometry, if it can be chosen for the camera.
fn choice_of(kind: GeometryKind, layout: &x5::Layout) -> Option<StitchChoice> {
    [StitchChoice::Camera, StitchChoice::Classic].into_iter().find(|c| c.kind(layout) == kind)
}

/// Whether the photo was stitched differently from what a new installation does.
fn changed(kind: GeometryKind, choice: StitchChoice, align: bool) -> bool {
    choice != StitchChoice::default() || align != Wish::default().on(kind)
}

impl App {
    /// Method and alignment of the open photo; those of a running change while it runs.
    fn stitch_state(&self) -> Option<(GeometryKind, StitchChoice, bool)> {
        let info = &self.doc.as_ref()?.raw.as_ref()?.info;
        let kind = info.geometry?;
        Some((kind, info.stitch_choice, info.alignment.requested == Alignment::Flow))
    }

    pub(super) fn stitch_changed(&self) -> bool {
        self.stitch_state().is_some_and(|(kind, choice, align)| changed(kind, choice, align))
    }

    /// The open photo's method, when its camera has more than one that fits the photo.
    fn stitch_method(&self) -> Option<StitchChoice> {
        let info = &self.doc.as_ref()?.raw.as_ref()?.info;
        choice_of(info.geometry?, info.layout?)
    }

    /// After a change: the next photos open the same way.
    pub(super) fn keep_stitch_choice(&mut self, choice: StitchChoice, align: bool) {
        let Some((kind, ..)) = self.stitch_state() else { return };
        if self.stitch_method().is_some() {
            self.settings.stitch = choice;
        }
        if kind == GeometryKind::Factory {
            self.settings.align_camera = align;
        } else {
            self.settings.seam_flow = align;
        }
    }

    /// Header: the stitching before, while held.
    pub(super) fn stitch_actions(&mut self, ui: &mut Ui) {
        let blocked = (!self.prev_is_stitch()).then_some("Change the stitching first");
        let held = self.profile_compare == Some(true) && blocked.is_none();
        self.profile_compare = w::hold_button(ui, ic::EYE, "Hold to compare", held, blocked).then_some(true);
    }

    pub(super) fn stitch_panel(&mut self, ui: &mut Ui) {
        let Some((kind, choice, align)) = self.stitch_state() else {
            w::note(ui, "Only for RAW and INSP photos");
            return;
        };
        let blocked = self.restitch_blocked();
        let method = self.stitch_method();
        let (mut new_choice, mut on) = match self.switch.as_ref().map(|j| j.change) {
            Some(Change::Stitch(c, a)) => (c, a),
            _ => (method.unwrap_or(choice), align),
        };
        let mut start = false;
        w::section(ui, None, |ui| {
            // An X5 photo without usable records has only the last resort.
            if let (Some(_), Some(layout)) = (method, self.doc.as_ref().and_then(|d| d.raw.as_ref()?.info.layout)) {
                let no_record = (choice == StitchChoice::Camera && kind != GeometryKind::Factory).then_some("No lens calibration in this photo");
                let items = [
                    w::Choice { value: StitchChoice::Camera, label: "Camera-matched", icon: "", tip: "Uses the lens calibration in the photo", blocked: blocked.or(no_record) },
                    w::Choice { value: StitchChoice::Classic, label: "Classic", icon: "", tip: "The earlier method", blocked },
                ];
                if let Some(c) = w::segmented(ui, new_choice, &items).filter(|c| *c != new_choice) {
                    // Each method keeps its own alignment setting.
                    on = self.align_wish().on(c.kind(layout));
                    new_choice = c;
                    start = true;
                }
            }
            start |= w::checkbox(ui, &mut on, "Align seams", "Matches detail across the seam", blocked).clicked();
        });
        let info = self.doc.as_ref().and_then(|d| d.raw.as_ref()).map(|r| &r.info);
        if let Some(why) = info.filter(|i| i.alignment.result == "fallback").and_then(|i| i.alignment.reason.as_deref()) {
            w::status(ui, w::State::Warn, "Seams not aligned", Some(why));
        }
        if start {
            let ctx = ui.ctx().clone();
            self.start_restitch(&ctx, new_choice, on);
        }
    }
}

// ---- Self-test: stitching the open photo again ----------------------------------------------------

impl App {
    /// Phases 33 to 35: stitch the open photo with the other method, then go back to the kept one.
    pub(super) fn self_test_restitch(&mut self, ctx: &egui::Context, a: &mut Auto) {
        let insp = self.doc.as_ref().and_then(|d| d.raw.as_ref()).is_some_and(|r| r.info.source_kind == x5::Format::Insp);
        let name = if insp { "stitch again (insp)" } else { "stitch again (dng)" };
        if self.switch.is_some() {
            if a.phase_frame > 9000 {
                a.record(name, false, "stitching again did not end");
                a.finished = true;
            }
            return;
        }
        let Some((_, choice, align)) = self.stitch_state() else {
            a.record(name, false, "the open photo has no stitching");
            a.finished = true;
            return;
        };
        // A retouch fix (straight down) must come along.
        if a.phase == 33 && self.retouch.is_empty() {
            let doc = self.doc.as_ref().expect("checked above");
            let strokes = vec![vec![retouch::Stamp { dir: [0.0, -1.0, 0.0], r: 8.0f32.to_radians() }].into()];
            match retouch::make_patch(&doc.pano, &retouch::Job { method: retouch::Method::Fill, strokes, clone_rot: None }, doc.made_on()) {
                Ok(p) => self.retouch = self.retouch.with(Arc::new(p)),
                Err(e) => {
                    a.record(name, false, e);
                    a.finished = true;
                }
            }
            a.phase_frame = 0;
            return;
        }
        let doc = self.doc.as_ref().expect("checked above");
        if self.busy() || doc.applied != self.retouch || a.phase_frame < 4 {
            return;
        }
        let fixed = self.retouch.len() == 1 && self.retouch.0[0].made_on == doc.made_on() && doc.pano.levels[0].rgb != doc.base.levels[0].rgb;
        // View, edits, then method and alignment.
        let kept = vec![self.yaw, self.pitch, self.fov, self.grade.enhance, self.grade.balanced_amount, self.grade.blue_tint, self.can_undo() as u8 as f32];
        let state = [(choice == StitchChoice::Camera) as u8 as f32, align as u8 as f32];
        match a.phase {
            33 => {
                a.scratch_f = [kept, state.to_vec()].concat();
                a.raw_base = self.base_hash();
                self.open_panel(PanelId::Stitching);
                let other = if choice == StitchChoice::Camera { StitchChoice::Classic } else { StitchChoice::Camera };
                self.start_restitch(ctx, other, align);
                if self.switch.is_none() {
                    a.record(name, false, "stitching again did not start");
                    a.finished = true;
                    return;
                }
                a.next_phase();
            }
            34 | 35 => {
                let back = a.phase == 35;
                let (old_kept, old_state) = a.scratch_f.split_at(kept.len());
                let (same_state, same_pixels) = (state == old_state, self.base_hash() == a.raw_base);
                let right = if back { same_state && same_pixels } else { !same_state && !same_pixels };
                let ok = right && fixed && kept == old_kept && self.prev_is_stitch();
                if !ok {
                    let t = self.toast.as_ref().map(|t| t.text.clone()).unwrap_or_default();
                    a.record(name, false, format!("wrong result ({}; same settings {same_state}, same pixels {same_pixels}, fix {fixed}, edits {}, previous {}): {t}", if back { "back" } else { "changed" }, kept == old_kept, self.prev_is_stitch()));
                    a.finished = true;
                    return;
                }
                if !back {
                    a.raw_notes = vec![self.toast.as_ref().map(|t| t.text.clone()).unwrap_or_default()];
                    let choice = if old_state[0] == 1.0 { StitchChoice::Camera } else { StitchChoice::Classic };
                    let align = old_state[1] == 1.0;
                    self.start_restitch(ctx, choice, align);
                    if !self.switch.as_ref().is_some_and(|j| j.restoring) {
                        a.record(name, false, "going back did not use the kept stitching");
                        a.finished = true;
                        return;
                    }
                    a.next_phase();
                    return;
                }
                let took = std::mem::take(&mut a.raw_notes).join("");
                a.record(name, true, format!("the open photo was stitched another way ({took}) and back to identical pixels, its retouch fix made again each time; view, edits and undo stayed"));
                // Without the fix for the checks that follow.
                self.undo();
                self.retouch = retouch::Stack::default();
                if let Some(doc) = &mut self.doc {
                    (doc.pano, doc.applied) = (doc.base.clone(), retouch::Stack::default());
                }
                self.doc_serial += 1;
                if insp {
                    let _ = std::fs::create_dir_all(&a.work_dir);
                    self.last_save = None;
                    // Saved for another app: it gets the new JPEG, never the camera's photo.
                    self.after_save = Some(Action::OpenIn(open_in_ui::sample_app()));
                    self.start_save(ctx, a.work_dir.join("selftest-insp.jpg"));
                    a.phase = 32;
                    a.phase_frame = 0;
                } else {
                    self.self_test_raw_save(ctx, a);
                }
            }
            _ => a.finished = true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dot_shows_a_change_from_the_default_of_each_camera() {
        assert!(!changed(GeometryKind::Factory, StitchChoice::Camera, true));
        assert!(changed(GeometryKind::Factory, StitchChoice::Camera, false));
        assert!(changed(GeometryKind::Classic, StitchChoice::Classic, false));
        // Both cameras offer both methods; the X5's last resort is none of them.
        assert_eq!(choice_of(GeometryKind::Shared, &x5::ONE_X2), Some(StitchChoice::Classic));
        assert_eq!(choice_of(GeometryKind::Factory, &x5::ONE_X2_INSP), Some(StitchChoice::Camera));
        assert_eq!(choice_of(GeometryKind::Classic, &x5::X5), Some(StitchChoice::Classic));
        assert_eq!(choice_of(GeometryKind::Shared, &x5::X5), None);
    }
}
