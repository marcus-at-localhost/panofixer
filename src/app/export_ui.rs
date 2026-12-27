//! Export window: a flat photo of the current view, or a 360° copy.

use super::*;
use crate::widgets as w;

/// Longest side of an exported view.
const LONG_MAX: u32 = 8000;

impl App {
    pub(super) fn export_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.export.take() else { return };
        let (mut go, mut close) = (false, false);
        let esc = w::dialog(ctx, "export", "Export", 380.0, |ui| {
            let kinds = [
                w::Choice { value: false, label: "Flat photo", icon: "", tip: "What you see now, as a normal photo", blocked: None },
                w::Choice { value: true, label: "360° panorama", icon: "", tip: "The whole panorama with your edits, as a copy", blocked: None },
            ];
            if let Some(p) = w::segmented(ui, d.panorama, &kinds).filter(|&p| p != d.panorama) {
                d.panorama = p;
                // Suggest a matching file name.
                let (old, new) = if p { ("_view.jpg", "_360.jpg") } else { ("_360.jpg", "_view.jpg") };
                if let Some(stem) = d.name.strip_suffix(old) {
                    d.name = format!("{stem}{new}");
                }
            }
            if d.panorama {
                w::note(ui, if self.has_pixel_edit() { "Re-encodes with the quality set next to Save." } else { "The image data is copied unchanged." });
            } else {
                self.view_size(ui, &mut d);
                let mut q = self.settings.export_quality as f32;
                if w::SliderRow::new("JPEG quality", 50.0..=100.0).default(92.0).show(ui, &mut q) {
                    self.settings.export_quality = q as u8;
                }
            }
            w::section(ui, None, |ui| {
                w::text_row(ui, "File name", &mut d.name, false, "");
                w::row(ui, "Folder", |ui| {
                    if w::button(ui, w::Kind::Quiet, "Change…", 0.0, "", None).clicked() {
                        if let Some(p) = rfd::FileDialog::new().set_directory(&d.dir).pick_folder() {
                            d.dir = p;
                        }
                    }
                    w::value(ui, &d.dir.display().to_string());
                });
            });
            let name = d.name.trim();
            let bad_name = name.is_empty() || name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']);
            let target = d.dir.join(with_jpg_ext(name));
            let is_source = self.doc.as_ref().is_some_and(|doc| same_file(&doc.path, &target));
            let mut blocked = self.busy().then_some("Wait until the current job ends");
            if bad_name {
                blocked = Some("Enter a valid file name");
                w::status(ui, w::State::Bad, "This file name does not work", None);
            } else if is_source {
                blocked = Some("Choose another file name");
                w::status(ui, w::State::Bad, "This is the open file", Some("Choose another name, or use Save."));
            } else if target.exists() {
                w::status(ui, w::State::Warn, "Replaces the existing file", None);
            }
            w::actions(ui, |ui| {
                go = w::button(ui, w::Kind::Primary, "Export", 0.0, "", blocked).clicked();
                close = w::button(ui, w::Kind::Secondary, "Cancel", 0.0, "", None).clicked();
            });
        });
        if go {
            let target = d.dir.join(with_jpg_ext(d.name.trim()));
            self.settings.export_dir = Some(d.dir.clone());
            if d.panorama {
                self.start_save(ctx, target);
            } else {
                self.start_flat_export(ctx, target, d.w, d.h);
            }
        } else if !close && !esc {
            self.export = Some(d);
        }
    }

    /// Frame and size of a flat photo. Width and height stay linked to the frame.
    fn view_size(&mut self, ui: &mut Ui, d: &mut ExportDialog) {
        let before = self.settings.aspect;
        self.aspect_choice(ui);
        let ratio = self.export_ratio(d.free_ratio);
        let other = |v: u32, by: f32| ((v as f32 * by).round() as u32).clamp(16, LONG_MAX);
        if self.settings.aspect != before {
            let long = d.w.max(d.h);
            (d.w, d.h) = if ratio >= 1.0 { (long, other(long, 1.0 / ratio)) } else { (other(long, ratio), long) };
        }
        let old = (d.w, d.h);
        w::size_row(ui, "Size", &mut d.w, &mut d.h, 16.0..=LONG_MAX as f64, " px");
        if d.w != old.0 {
            d.h = other(d.w, 1.0 / ratio);
        } else if d.h != old.1 {
            d.w = other(d.h, ratio);
        }
        ui.horizontal(|ui| {
            for (label, tip, short) in [("HD", "Short side 1080 px", 1080), ("4K", "Short side 2160 px", 2160)] {
                if w::button(ui, w::Kind::Quiet, label, 0.0, tip, None).clicked() {
                    (d.w, d.h) = if ratio >= 1.0 { (other(short, ratio), short) } else { (short, other(short, 1.0 / ratio)) };
                    fit_long_side(&mut d.w, &mut d.h, LONG_MAX);
                }
            }
            if w::button(ui, w::Kind::Quiet, "Sharpest", 0.0, "All the detail the panorama has", None).clicked() {
                (d.w, d.h) = (d.native_w, ((d.native_w as f32 / ratio).round() as u32).max(16));
                fit_long_side(&mut d.w, &mut d.h, LONG_MAX);
            }
        });
        if d.w > d.native_w.saturating_mul(5) / 4 {
            let detail = format!("The panorama has detail for about {} px.", d.native_w);
            w::status(ui, w::State::Warn, "Will look soft", Some(&detail));
        }
    }
}
