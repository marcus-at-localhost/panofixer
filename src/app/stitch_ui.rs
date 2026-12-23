//! Stitching panel: method and seam alignment of the open photo, applied without opening it again.

use super::*;
use crate::seam::{Alignment, Wish};
use crate::widgets as w;
use crate::x5::{GeometryKind, StitchChoice};
use raw_ui::Change;

/// The method that made this geometry, if it can be chosen.
fn choice_of(kind: GeometryKind) -> Option<StitchChoice> {
    [StitchChoice::Camera, StitchChoice::Classic].into_iter().find(|c| c.kind() == kind)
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

    /// After a change: the next photos open the same way.
    pub(super) fn keep_stitch_choice(&mut self, choice: StitchChoice, align: bool) {
        let Some((kind, ..)) = self.stitch_state() else { return };
        if kind != GeometryKind::Shared {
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
        let (mut new_choice, mut on) = match self.switch.as_ref().map(|j| j.change) {
            Some(Change::Stitch(c, a)) => (c, a),
            _ => (choice_of(kind).unwrap_or(choice), align),
        };
        let mut start = false;
        w::section(ui, None, |ui| {
            // The other cameras have one method.
            if kind != GeometryKind::Shared {
                let no_record = (choice == StitchChoice::Camera && kind != GeometryKind::Factory).then_some("No lens calibration in this photo");
                let items = [
                    w::Choice { value: StitchChoice::Camera, label: "Camera-matched", icon: "", tip: "Uses the lens calibration in the photo", blocked: blocked.or(no_record) },
                    w::Choice { value: StitchChoice::Classic, label: "Classic", icon: "", tip: "The earlier method", blocked },
                ];
                if let Some(c) = w::segmented(ui, new_choice, &items).filter(|c| *c != new_choice) {
                    // Each method keeps its own alignment setting.
                    on = self.align_wish().on(c.kind());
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
    /// Phases 33 to 35: change the stitching of the open photo, then go back to the kept one. A DNG
    /// (X5) changes the method, an INSP only the alignment.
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
        let Some((kind, choice, align)) = self.stitch_state() else {
            a.record(name, false, "the open photo has no stitching");
            a.finished = true;
            return;
        };
        // View, edits, then method and alignment.
        let kept = vec![self.yaw, self.pitch, self.fov, self.grade.enhance, self.grade.balanced_amount, self.can_undo() as u8 as f32];
        let state = [(choice == StitchChoice::Camera) as u8 as f32, align as u8 as f32];
        match a.phase {
            33 => {
                a.scratch_f = [kept, state.to_vec()].concat();
                a.raw_base = self.base_hash();
                self.open_panel(PanelId::Stitching);
                let other = if choice == StitchChoice::Camera { StitchChoice::Classic } else { StitchChoice::Camera };
                if kind == GeometryKind::Shared { self.start_restitch(ctx, choice, !align) } else { self.start_restitch(ctx, other, align) }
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
                let right = if back { same_state && same_pixels } else { !same_state && (insp || !same_pixels) };
                let ok = right && kept == old_kept && self.prev_is_stitch();
                if !ok {
                    let t = self.toast.as_ref().map(|t| t.text.clone()).unwrap_or_default();
                    a.record(name, false, format!("wrong result ({}): {t}", if back { "back" } else { "changed" }));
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
                a.record(name, true, format!("the open photo was stitched another way ({took}) and back to identical pixels; view, edits and undo stayed"));
                if insp {
                    let _ = std::fs::create_dir_all(&a.work_dir);
                    self.last_save = None;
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
        // The ONE X2 has one method; alignment is off by default.
        assert!(!changed(GeometryKind::Shared, StitchChoice::Camera, false));
        assert!(changed(GeometryKind::Shared, StitchChoice::Camera, true));
        assert_eq!(choice_of(GeometryKind::Shared), None);
    }
}
