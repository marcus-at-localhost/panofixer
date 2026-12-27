//! View panel: lens, direction and aspect ratio of the 360° view.

use super::*;
use crate::widgets as w;

impl App {
    pub(super) fn view_panel(&mut self, ui: &mut Ui) {
        let before = (self.yaw, self.pitch, self.view_roll, self.fov, self.dist, self.settings.aspect);
        w::section(ui, None, |ui| {
            let lenses: Vec<_> =
                LENSES.iter().enumerate().map(|(i, l)| w::Choice { value: i, label: l.name, icon: l.icon, tip: l.tip, blocked: None }).collect();
            if let Some(i) = w::tiles(ui, self.active_lens(), &lenses) {
                self.apply_lens(i);
            }
            w::SliderRow::new("Field of view", FOV_MIN..=FOV_MAX).unit("°").default(90.0).tip("Scroll over the picture to zoom").show(ui, &mut self.fov);
            w::SliderRow::new("Distortion", 0.0..=DIST_MAX).decimals(2).tip("0 straight lines, 1 planet, above 1 crystal ball").show(ui, &mut self.dist);
        });
        w::section(ui, Some("Direction"), |ui| {
            w::SliderRow::new("Pan", -180.0..=180.0).unit("°").decimals(1).show(ui, &mut self.yaw);
            w::SliderRow::new("Tilt", -89.9..=89.9).unit("°").decimals(1).show(ui, &mut self.pitch);
            w::SliderRow::new("Rotate", -180.0..=180.0).unit("°").decimals(1).tip("Only turns the view, not the saved picture").show(ui, &mut self.view_roll);
        });
        w::section(ui, None, |ui| self.aspect_choice(ui));
        if before != (self.yaw, self.pitch, self.view_roll, self.fov, self.dist, self.settings.aspect) {
            self.mode = Mode::Sphere;
            self.velocity = Vec2::ZERO;
            self.last_interaction = ui.input(|i| i.time);
        }
    }

    /// Aspect ratio of the view and of exported photos.
    pub(super) fn aspect_choice(&mut self, ui: &mut Ui) {
        if let Some(a) = w::dropdown(ui, "Aspect ratio", self.settings.aspect, &Aspect::choices()) {
            self.settings.aspect = a;
        }
    }

    /// The same choice in the footer, always in reach. Only the 360° view has a frame, so a choice shows it.
    pub(super) fn aspect_in_footer(&mut self, ui: &mut Ui, blocked: Option<&str>) {
        if let Some(a) = w::bar_dropdown(ui, ic::CROP, "Aspect ratio", self.settings.aspect, &Aspect::choices(), blocked) {
            self.settings.aspect = a;
            self.mode = Mode::Sphere;
        }
    }
}
