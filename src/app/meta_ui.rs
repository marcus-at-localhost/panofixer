//! 360° metadata panel: state of the tags, starting view and the tag editor.

use super::*;
use crate::widgets as w;

impl App {
    pub(super) fn meta_panel(&mut self, ui: &mut Ui) {
        let Some(doc) = &self.doc else { return };
        let (status, tagged) = (doc.status(), doc.found.any());
        let problems = gpano::problems(&doc.found, doc.w, doc.h).join("\n");
        w::section(ui, None, |ui| {
            let width = ui.available_width();
            let mut add = None;
            match (&self.meta, status) {
                (MetaChange::Set(_), _) => w::status(ui, w::State::Ok, "Added on save", None),
                (MetaChange::Remove, _) => w::status(ui, w::State::Warn, "Removed on save", None),
                (_, Status::Ok) => w::status(ui, w::State::Ok, "Ready", None),
                (_, Status::Missing) => {
                    w::status(ui, w::State::Bad, "Missing", Some("Viewers show this as a flat photo."));
                    add = Some("Add 360° metadata");
                }
                (_, Status::Incomplete) => {
                    w::status(ui, w::State::Warn, "Incomplete", Some(&problems));
                    add = Some("Repair 360° metadata");
                }
            }
            if let Some(text) = add {
                if w::button(ui, w::Kind::Primary, text, width, "", None).clicked() {
                    self.add_or_repair();
                }
            } else if self.meta != MetaChange::Keep && w::button(ui, w::Kind::Secondary, "Revert", width, "Undo all tag changes", None).clicked() {
                self.meta = MetaChange::Keep;
            }
        });
        self.lost_section(ui);
        w::section(ui, Some("Starting view"), |ui| self.starting_view(ui));
        if let Some(mut g) = self.working_gpano() {
            let before = g.clone();
            let mut open = self.settings.sections.all_tags;
            w::fold_section(ui, &mut open, "All tags", |ui| {
                tag_editor(ui, &mut g);
                if tagged && w::button(ui, w::Kind::Quiet, "Remove 360° tags", 0.0, "Takes effect when you save", None).clicked() {
                    self.meta = MetaChange::Remove;
                }
            });
            self.settings.sections.all_tags = open;
            if g != before {
                self.meta = MetaChange::Set(g);
            }
        }
    }

    fn starting_view(&mut self, ui: &mut Ui) {
        let tags = self.working_gpano();
        let start = tags.as_ref().and_then(|g| g.init_heading.map(|h| (h, g.init_pitch.unwrap_or(0.0), g.init_fov)));
        match start {
            Some((heading, tilt, _)) => {
                w::value_row(ui, "Heading", &w::format_value(heading, 0, "°", false));
                w::value_row(ui, "Tilt", &w::format_value(tilt, 0, "°", true));
            }
            None => w::value_row(ui, "Heading", "Image center"),
        }
        ui.horizontal(|ui| {
            let icons = if start.is_some() { 2.0 * (32.0 + ui.spacing().item_spacing.x) } else { 0.0 };
            let width = ui.available_width() - icons;
            if w::button(ui, w::Kind::Secondary, "Use current view", width, "Viewers open the photo looking this way", None).clicked() {
                self.use_current_view();
            }
            let Some((heading, tilt, fov)) = start else { return };
            if w::icon_button(ui, ic::EYE, "Show starting view", false, None).clicked() {
                let pose = tags.as_ref().and_then(|g| g.pose_heading).unwrap_or(0.0);
                self.yaw = wrap180((heading - pose) as f32 - self.e_yaw);
                self.pitch = (tilt as f32).clamp(-89.9, 89.9);
                if let Some(f) = fov {
                    self.fov = (f as f32).clamp(20.0, 120.0);
                }
                self.mode = Mode::Sphere;
            }
            if w::icon_button(ui, ic::X, "Clear starting view", false, None).clicked() {
                if let Some(mut g) = tags.clone() {
                    (g.init_heading, g.init_pitch, g.init_fov) = (None, None, None);
                    self.meta = MetaChange::Set(g);
                }
            }
        });
    }
}

/// Every GPano tag. The tooltips have the names used in the file.
fn tag_editor(ui: &mut Ui, g: &mut GPano) {
    w::value_row(ui, "Projection", &g.projection);
    w::checkbox(ui, &mut g.use_viewer, "Panorama viewer", "UsePanoramaViewer", None);
    for (label, tip, v) in [
        ("Full width", "FullPanoWidthPixels", &mut g.full_w),
        ("Full height", "FullPanoHeightPixels", &mut g.full_h),
        ("Image width", "CroppedAreaImageWidthPixels", &mut g.crop_w),
        ("Image height", "CroppedAreaImageHeightPixels", &mut g.crop_h),
        ("Crop left", "CroppedAreaLeftPixels", &mut g.crop_left),
        ("Crop top", "CroppedAreaTopPixels", &mut g.crop_top),
    ] {
        w::number_row(ui, label, tip, v, 0.0..=200_000.0, " px");
    }
    for (label, tip, v, range) in [
        ("Compass heading", "PoseHeadingDegrees: direction of the image center", &mut g.pose_heading, 0.0..=359.9),
        ("Pose pitch", "PosePitchDegrees", &mut g.pose_pitch, -90.0..=90.0),
        ("Pose roll", "PoseRollDegrees", &mut g.pose_roll, -180.0..=180.0),
        ("Start heading", "InitialViewHeadingDegrees", &mut g.init_heading, 0.0..=359.0),
        ("Start tilt", "InitialViewPitchDegrees", &mut g.init_pitch, -90.0..=90.0),
        ("Start zoom", "InitialHorizontalFOVDegrees", &mut g.init_fov, 10.0..=150.0),
    ] {
        w::optional_row(ui, label, tip, v, range, "°");
    }
}
