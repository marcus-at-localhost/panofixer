//! Recenter & level panel: turn, tilt and roll the panorama itself.

use super::*;
use crate::widgets as w;

impl App {
    pub(super) fn level_panel(&mut self, ui: &mut Ui) {
        let Some(shape) = self.doc.as_ref().map(|d| d.repaired()) else { return };
        let turn = (!shape.is_full_horizontal()).then_some("Needs a full 360° panorama");
        let level = (!shape.is_full_sphere()).then_some("Needs a full 360 × 180° panorama");
        let mut changed = false;
        w::section(ui, None, |ui| {
            changed |= w::SliderRow::new("Turn", -180.0..=180.0).unit("°").decimals(1).tip("Moves the image center").blocked(turn).show(ui, &mut self.e_yaw);
            changed |= w::SliderRow::new("Tilt", -45.0..=45.0).unit("°").decimals(1).tip("Tips the horizon forward or back").blocked(level).show(ui, &mut self.e_pitch);
            let top = ui.cursor().top();
            changed |= w::SliderRow::new("Roll", -45.0..=45.0).unit("°").decimals(1).tip("Levels a crooked horizon").blocked(level).show(ui, &mut self.e_roll);
            self.hud.roll_slider = Some(Rect::from_min_max(Pos2::new(ui.min_rect().left(), top), ui.min_rect().max));
            let width = ui.available_width();
            if w::button(ui, w::Kind::Secondary, "Center on current view", width, "Make this direction the image center", turn).clicked() {
                let (lon, _) = self.view_dir_source();
                self.e_yaw = (lon * 10.0).round() / 10.0;
                self.yaw = 0.0;
                self.last_interaction = ui.input(|i| i.time);
            }
        });
        if changed {
            self.last_interaction = ui.input(|i| i.time);
            if self.e_pitch.abs() > 1e-3 || self.e_roll.abs() > 1e-3 {
                self.settings.show_grid = true;
            }
        }
    }
}
