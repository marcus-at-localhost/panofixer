//! Color panel: RAW profile, Reduce blue tint and Balanced, presets, adjustments and the look.

use super::*;
use crate::rawjob::Profile;
use crate::widgets as w;

/// Moving a slider of a group that is switched off turns the group on again.
fn turn_on_moved(before: &Grade, g: &mut Grade) {
    if g.enhance != before.enhance {
        g.enhance_on = true;
    }
    let mut old = *before;
    if grade::ADJUST_FIELDS.iter().any(|(_, _, field)| *field(g) != *field(&mut old)) {
        g.adjust_on = true;
    }
    if g.look_amount != before.look_amount {
        g.look_on = true;
    }
}

impl App {
    /// Header of the panel: compare while held, and reset.
    pub(super) fn color_actions(&mut self, ui: &mut Ui) {
        let unchanged = (self.grade == self.opened_grade()).then_some("No color changes yet");
        if w::icon_button(ui, ic::ARROW_COUNTER_CLOCKWISE, "Reset color", false, unchanged).clicked() {
            self.grade = self.opened_grade();
        }
        let blocked = (!self.has_grade()).then_some("No color changes yet");
        self.compare = w::hold_button(ui, ic::EYE, "Hold to compare", self.compare, blocked);
    }

    pub(super) fn color_panel(&mut self, ui: &mut Ui) {
        let before = self.grade;
        self.raw_controls(ui);
        w::section(ui, None, |ui| {
            let presets = grade::presets();
            let current = presets.iter().position(|p| self.grade.same_sliders(&p.grade)).unwrap_or(usize::MAX);
            let items: Vec<_> =
                presets.iter().enumerate().map(|(i, p)| w::Choice { value: i, label: p.name, icon: "", tip: p.tip, blocked: None }).collect();
            if let Some(i) = w::dropdown(ui, "Preset", current, &items) {
                self.grade = self.grade.with_sliders_of(&presets[i].grade);
            }
            w::SliderRow::new("Enhance", 0.0..=100.0).tip("Lifts shadows, calms highlights, adds color").show(ui, &mut self.grade.enhance);
        });
        let mut open = self.settings.sections;
        w::fold_section(ui, &mut open.adjust, "Adjust", |ui| {
            for (label, tip, field) in grade::ADJUST_FIELDS {
                let row = w::SliderRow::new(label, -100.0..=100.0).tip(tip);
                let row = match label {
                    "Temperature" => row.track(theme::TRACK_TEMPERATURE),
                    "Tint" => row.track(theme::TRACK_TINT),
                    "Saturation" => row.track(theme::TRACK_SATURATION),
                    _ => row,
                };
                row.show(ui, field(&mut self.grade));
            }
        });
        w::fold_section(ui, &mut open.look, "Look", |ui| self.look_controls(ui));
        self.settings.sections = open;
        if self.grade != before {
            turn_on_moved(&before, &mut self.grade);
            // Fast preview while dragging a slider, full quality when it settles.
            self.last_interaction = ui.input(|i| i.time);
        }
    }

    fn look_controls(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let look = self.grade.look.and_then(lut::get);
        if let Some(l) = &look {
            w::value_row(ui, "File", &l.title);
            w::SliderRow::new("Amount", 0.0..=100.0).unit("%").default(100.0).show(ui, &mut self.grade.look_amount);
        }
        ui.horizontal(|ui| {
            let width = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
            if w::button(ui, w::Kind::Secondary, "Load…", width, "Use a .cube file as the look", None).clicked() {
                self.load_lut(&ctx);
            }
            let blocked = (!self.has_grade()).then_some("No color changes yet");
            if w::button(ui, w::Kind::Secondary, "Save…", width, "Save these colors as a .cube file", blocked).clicked() {
                self.save_lut(&ctx);
            }
        });
        if look.is_some() && w::button(ui, w::Kind::Quiet, "Remove", 0.0, "", None).clicked() {
            self.grade.look = None;
            self.grade.look_amount = 100.0;
        }
    }

    /// Profile, Reduce blue tint, Balanced and the comparison with the development before. Developed DNGs only: a photo
    /// stitched from an INSP has neither.
    fn raw_controls(&mut self, ui: &mut Ui) {
        let Some(doc) = &self.doc else { return };
        let Some(raw) = doc.raw.as_ref().filter(|r| r.info.source_kind == x5::Format::Dng) else { return };
        // Profiles only apply to a full development from a known DNG layout.
        let Some(layout) = raw.info.layout else { return };
        let (active, full, table) = (raw.profile(), raw.full, raw.balanced_table());
        let blue_tint = raw.blue_tint();
        let eligible: Vec<(&'static Profile, Option<String>)> =
            rawjob::PROFILES.iter().map(|p| (p, p.eligible(layout, &raw.embedded).err())).collect();
        // The engine lookup reads files: only when a previous development is kept, at most once a second.
        let engine = if self.prev.is_some() { self.engine_cached(ui.input(|i| i.time)) } else { None };
        let Some(doc) = &self.doc else { return };
        let kept = self.prev.as_ref().filter(|p| p.profile.id != active.id).map(|p| (p.profile, p.usable_for(p.profile, doc, engine.as_ref())));
        let waiting = (!full || self.switch.is_some() || self.busy()).then_some("Wait until the current job ends");
        let mut start = None;
        w::section(ui, Some("RAW"), |ui| {
            let shown = self.profile_pick.unwrap_or(active);
            let items: Vec<_> = eligible
                .iter()
                .map(|(p, why)| w::Choice { value: p.id, label: p.name, icon: "", tip: p.help, blocked: waiting.or(why.as_deref()) })
                .collect();
            if let Some(id) = w::dropdown(ui, "Profile", shown.id, &items) {
                self.profile_pick = rawjob::profile(id).filter(|p| p.id != active.id);
            }
            if let Some(p) = self.profile_pick.filter(|p| p.id != active.id) {
                let instant = kept.is_some_and(|(k, usable)| usable && k.id == p.id);
                let text = if instant { "Switch back" } else { "Develop again" };
                let width = ui.available_width();
                if w::button(ui, w::Kind::Secondary, text, width, "Keeps your edits and the framing", waiting).clicked() {
                    start = Some(p);
                }
                if !instant {
                    w::note(ui, "Takes as long as opening the photo.");
                }
            }
            if let Some(state) = blue_tint {
                w::SliderRow::new("Reduce blue tint", 0.0..=100.0)
                    .unit("%")
                    .default(bluetint::DEFAULT_AMOUNT)
                    .tip("Less blue on white and gray, not in blue sky")
                    .blocked(state.err())
                    .show(ui, &mut self.grade.blue_tint);
            }
            let mut on = self.grade.balanced_on && table.is_ok();
            let blocked = if full { table.as_ref().err().map(|e| e.as_str()) } else { waiting };
            if w::checkbox(ui, &mut on, "Balanced", "Adjusts hues for this camera", blocked).clicked() {
                self.set_balanced(on);
            }
            if on {
                w::SliderRow::new("Amount", 0.0..=100.0).unit("%").default(balanced::DEFAULT_AMOUNT).show(ui, &mut self.grade.balanced_amount);
                let g = self.effective_grade();
                if !g.balanced_active() && g.balanced_amount > 0.0 && g.look_on && g.look.is_some() {
                    w::note(ui, "The look already contains Balanced.");
                }
            }
            if let Some((prev, _)) = kept {
                w::heading(ui, "Compare");
                let items = [(false, active), (true, prev)]
                    .map(|(old, p)| w::Choice { value: Some(old), label: p.name, icon: "", tip: "Without Balanced. Click again to end", blocked: None });
                if let Some(c) = w::segmented(ui, self.profile_compare, &items) {
                    self.profile_compare = if self.profile_compare == c { None } else { c };
                }
            }
        });
        if self.grade.balanced_amount > 0.0 {
            self.balanced_last = self.grade.balanced_amount;
        }
        if let Some(p) = start {
            let ctx = ui.ctx().clone();
            self.start_profile_switch(&ctx, p);
        }
    }

    fn lut_dir(&self) -> Option<PathBuf> {
        self.doc.as_ref().and_then(|d| d.path.parent().map(|p| p.to_path_buf()))
    }

    /// Pick a `.cube` file and use it as the look.
    fn load_lut(&mut self, ctx: &egui::Context) {
        let mut dlg = rfd::FileDialog::new().add_filter("3D LUT", &["cube", "CUBE"]);
        if let Some(d) = self.lut_dir() {
            dlg = dlg.set_directory(d);
        }
        let Some(p) = dlg.pick_file() else { return };
        match self.load_lut_file(&p) {
            Ok(name) if name.contains("Balanced is now on") => self.toast(ctx, "This look is Balanced, which is now on", false),
            Ok(name) => self.toast(ctx, format!("Look loaded: {name}"), false),
            Err(e) => self.toast(ctx, format!("Could not load {}: {e}", file_name(&p)), true),
        }
    }

    pub(super) fn load_lut_file(&mut self, p: &Path) -> Result<String, String> {
        let text = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
        let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let l = lut::Lut::parse(&text, &stem)?;
        let name = format!("{} ({})", l.title, l.describe());
        // The built-in Balanced table of this camera (under any name) is not stacked as a look:
        // it switches Balanced on at full strength instead, and the look slot stays as it was.
        if let Some(t) = balanced::Table::matching(&l) {
            if self.doc_balanced_table() == Some(t) {
                self.grade.balanced_on = true;
                self.grade.balanced_amount = 100.0;
                return Ok(format!("{name} is this camera's Balanced table: Balanced is now on at 100 % instead of a second copy as a look."));
            }
        }
        self.grade.look = Some(lut::register(l));
        self.grade.look_on = true;
        self.grade.look_amount = 100.0;
        Ok(name)
    }

    /// Save the current grade as a `.cube` file.
    fn save_lut(&mut self, ctx: &egui::Context) {
        let Some(prep) = self.effective_grade().prepare() else { return };
        let stem = self.doc.as_ref().and_then(|d| d.path.file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "pano360".into());
        let mut dlg = rfd::FileDialog::new().add_filter("3D LUT", &["cube"]).set_file_name(format!("{stem}_grade.cube"));
        if let Some(d) = self.lut_dir() {
            dlg = dlg.set_directory(d);
        }
        let Some(p) = dlg.save_file() else { return };
        let title = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        match std::fs::write(&p, prep.to_cube(&title)) {
            Ok(()) => self.toast(ctx, format!("Saved {}", file_name(&p)), false),
            Err(e) => self.toast(ctx, format!("Could not save {}: {e}", file_name(&p)), true),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_a_slider_turns_its_group_on() {
        let off = Grade { enhance_on: false, adjust_on: false, look_on: false, ..Grade::default() };
        let moved = |change: fn(&mut Grade)| {
            let mut g = off;
            change(&mut g);
            turn_on_moved(&off, &mut g);
            (g.enhance_on, g.adjust_on, g.look_on)
        };
        assert_eq!(moved(|g| g.enhance = 40.0), (true, false, false));
        assert_eq!(moved(|g| g.tint = -3.0), (false, true, false));
        assert_eq!(moved(|g| g.look_amount = 50.0), (false, false, true));
        assert_eq!(moved(|_| {}), (false, false, false));
    }
}
