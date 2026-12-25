//! File info panel: facts about the open file, nothing to change.

use super::*;
use crate::widgets as w;
use crate::seam;

impl App {
    pub(super) fn info_panel(&mut self, ui: &mut Ui) {
        let Some(doc) = &self.doc else { return };
        w::section(ui, None, |ui| {
            w::value_row(ui, "Name", &doc.name());
            w::value_row(ui, "Dimensions", &format!("{} × {} px", doc.w, doc.h));
            w::value_row(ui, "Size", &format!("{:.1} MB", doc.file_size as f64 / 1_048_576.0));
            if doc.w.abs_diff(2 * doc.h) <= 2 {
                w::value_row(ui, "Shape", "2:1, full sphere");
            } else {
                w::status(ui, w::State::Warn, "Partial panorama", Some(&format!("The shape is {:.2}:1 instead of 2:1.", doc.w as f32 / doc.h as f32)));
            }
            if doc.raw.is_none() {
                if let Some(q) = doc.src_info.quality {
                    w::value_row(ui, "Quality", &format!("≈{q}, {}", doc.src_info.subsampling_label()));
                }
            }
            let camera = match &doc.raw {
                Some(r) => Some(r.info.camera.to_string()),
                None => exif::camera(&doc.jpeg),
            };
            if let Some(c) = camera {
                w::value_row(ui, "Camera", &c);
            }
            if let Some(t) = &doc.photo.taken {
                w::value_row(ui, "Taken", &t.replace('T', " "));
            }
        });
        let Some(raw) = &doc.raw else {
            if let Some((_, dng)) = self.developed_from.as_ref().filter(|(jpg, _)| *jpg == doc.path) {
                w::section(ui, Some("RAW"), |ui| w::value_row(ui, "Developed from", &file_name(dng)));
            }
            return;
        };
        let i = &raw.info;
        w::section(ui, Some(if i.source_kind == x5::Format::Insp { "Stitching" } else { "RAW" }), |ui| {
            if !raw.full {
                w::status(ui, w::State::Warn, "Quick preview", Some("The full picture is being developed."));
            }
            if i.source_kind != x5::Format::Insp {
                w::value_row(ui, "Developed with", &i.engine);
                w::value_row(ui, "Profile", &i.profile);
                let g = self.effective_grade();
                if let Some(t) = g.balanced_table.filter(|_| g.balanced_active()) {
                    w::value_row(ui, "Balanced", &rawjob::balanced_label(t, g.balanced_amount));
                }
                if g.blue_tint_active() {
                    w::value_row(ui, "Reduce blue tint", &format!("{:.0}%", g.blue_tint));
                }
            }
            let experimental = if i.stitch.starts_with("dual-x5") { ", experimental" } else { "" };
            w::value_row(ui, "Stitched with", &format!("{}{experimental}", i.stitch));
            if i.alignment.requested == seam::Alignment::Flow {
                w::value_row(ui, "Seam alignment", &i.alignment.status());
            }
            if !i.leveled {
                w::status(ui, w::State::Warn, "Horizon may tilt", Some("Fix it under Recenter & level."));
            }
        });
    }
}
