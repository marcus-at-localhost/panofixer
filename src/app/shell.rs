//! The frame around the picture: icon strip, tool panel, top bar and footer.

use super::*;
use crate::widgets as w;

/// The tools in the icon strip. One panel is open at a time.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum PanelId {
    #[default]
    View,
    Color,
    Level,
    Retouch,
    Metadata,
    StreetView,
    Info,
}

impl PanelId {
    pub const ALL: [PanelId; 7] =
        [PanelId::View, PanelId::Color, PanelId::Level, PanelId::Retouch, PanelId::Metadata, PanelId::StreetView, PanelId::Info];

    pub fn title(self) -> &'static str {
        match self {
            PanelId::View => "View",
            PanelId::Color => "Color",
            PanelId::Level => "Recenter & level",
            PanelId::Retouch => "Retouch",
            PanelId::Metadata => "360° metadata",
            PanelId::StreetView => "Street View",
            PanelId::Info => "File info",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            PanelId::View => ic::CAMERA,
            PanelId::Color => ic::PALETTE,
            PanelId::Level => ic::ARROWS_CLOCKWISE,
            PanelId::Retouch => ic::BANDAIDS,
            PanelId::Metadata => ic::TAG,
            PanelId::StreetView => ic::MAP_TRIFOLD,
            PanelId::Info => ic::INFO,
        }
    }
}

/// Dot on a strip icon.
#[derive(PartialEq, Debug)]
pub(super) enum Dot {
    None,
    Missing,
    Changed,
}

/// What the dots depend on.
pub(super) struct Marks {
    pub meta: Status,
    pub meta_edited: bool,
    pub color: bool,
    pub level: bool,
    pub retouch: bool,
    /// Painted, but not removed yet.
    pub pending_marks: bool,
}

pub(super) fn dot(panel: PanelId, m: &Marks) -> Dot {
    let changed = match panel {
        PanelId::Color => m.color,
        PanelId::Level => m.level,
        PanelId::Retouch => m.retouch || m.pending_marks,
        PanelId::Metadata if !m.meta_edited && m.meta != Status::Ok => return Dot::Missing,
        PanelId::Metadata => m.meta_edited,
        PanelId::View | PanelId::StreetView | PanelId::Info => false,
    };
    if changed { Dot::Changed } else { Dot::None }
}

/// Clicking the active icon closes its panel; any other icon opens its own.
pub(super) fn after_click(open: bool, current: PanelId, clicked: PanelId) -> (bool, PanelId) {
    (!(open && current == clicked), clicked)
}

impl App {
    pub(super) fn open_panel(&mut self, p: PanelId) {
        if self.settings.panel != p {
            self.leave_panel();
        }
        self.settings.panel = p;
        self.settings.show_panel = true;
    }

    /// End what only makes sense while a panel is open: comparisons and paint tools. Pending marks stay.
    fn leave_panel(&mut self) {
        self.compare = false;
        self.compare_balanced = false;
        self.profile_compare = None;
        self.rt.tool = retouch_ui::Tool::Look;
        self.set_retouch_before(false);
    }

    pub(super) fn strip(&mut self, ui: &mut Ui) {
        let marks = self.doc.as_ref().map(|d| Marks {
            meta: d.status(),
            meta_edited: self.meta != MetaChange::Keep,
            color: self.has_grade(),
            level: self.has_geometry_edit(),
            retouch: !self.retouch.is_empty(),
            pending_marks: !self.rt.strokes.is_empty(),
        });
        let mut clicked = None;
        let mut tool = |ui: &mut Ui, p: PanelId| {
            let on = marks.is_some() && self.settings.show_panel && self.settings.panel == p;
            let (color, state) = match marks.as_ref().map(|m| dot(p, m)) {
                Some(Dot::Missing) => (Some(theme::BAD), "missing"),
                Some(Dot::Changed) => (Some(theme::FOCUS), "changed"),
                _ => (None, ""),
            };
            let blocked = marks.is_none().then_some("Open a panorama first");
            if w::strip_icon(ui, p.icon(), p.title(), on, color, state, blocked).clicked() {
                clicked = Some(p);
            }
        };
        ui.add_space(8.0);
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            for p in [PanelId::View, PanelId::Color, PanelId::Level, PanelId::Retouch] {
                tool(ui, p);
            }
            w::strip_line(ui);
            for p in [PanelId::Metadata, PanelId::StreetView] {
                tool(ui, p);
            }
        });
        ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
            ui.add_space(8.0);
            tool(ui, PanelId::Info);
        });
        if let Some(p) = clicked {
            let (open, panel) = after_click(self.settings.show_panel, self.settings.panel, p);
            self.leave_panel();
            self.settings.show_panel = open;
            self.settings.panel = panel;
        }
    }

    pub(super) fn panel_host(&mut self, ui: &mut Ui) {
        let panel = self.settings.panel;
        self.hud.panel = Some(panel);
        egui::Frame::new().inner_margin(Margin { left: theme::MARGIN as i8, right: theme::MARGIN as i8, top: 10, bottom: 0 }).show(ui, |ui| {
            w::header(ui, panel.title(), |_| {});
        });
        // Each panel keeps its own scroll position.
        let mut area = egui::ScrollArea::vertical().id_salt(panel.title()).auto_shrink([false, false]);
        if self.auto.is_some() {
            // Screenshots and self-tests start at the top, whatever the last session scrolled to.
            area = area.vertical_scroll_offset(0.0);
        }
        area.show(ui, |ui| {
            egui::Frame::new().inner_margin(Margin { left: theme::MARGIN as i8, right: theme::MARGIN as i8, top: 6, bottom: 14 }).show(ui, |ui| {
                match panel {
                    PanelId::View => self.view_card(ui),
                    PanelId::Color => {
                        self.raw_card(ui);
                        self.color_card(ui);
                    }
                    PanelId::Level => self.recenter_card(ui),
                    PanelId::Retouch => self.retouch_card(ui),
                    PanelId::Metadata => {
                        self.metadata_card(ui);
                        self.start_view_card(ui);
                    }
                    PanelId::StreetView => self.streetview_card(ui),
                    PanelId::Info => self.info_card(ui),
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicking_the_open_tool_closes_it() {
        assert_eq!(after_click(true, PanelId::Color, PanelId::Color), (false, PanelId::Color));
        assert_eq!(after_click(true, PanelId::Color, PanelId::View), (true, PanelId::View));
        assert_eq!(after_click(false, PanelId::Color, PanelId::Color), (true, PanelId::Color));
    }

    #[test]
    fn dots_show_missing_and_changed() {
        let m = Marks { meta: Status::Missing, meta_edited: false, color: true, level: false, retouch: false, pending_marks: true };
        assert_eq!(dot(PanelId::Metadata, &m), Dot::Missing);
        assert_eq!(dot(PanelId::Color, &m), Dot::Changed);
        assert_eq!(dot(PanelId::Level, &m), Dot::None);
        assert_eq!(dot(PanelId::Retouch, &m), Dot::Changed); // pending marks count
        assert_eq!(dot(PanelId::Metadata, &Marks { meta_edited: true, ..m }), Dot::Changed);
    }

    #[test]
    fn settings_from_0_6_1_still_load() {
        let old = r#"{"keep_backup":false,"quality":88,"show_panel":true,"folds":{"file":true,"color":false}}"#;
        let s: Settings = serde_json::from_str(old).unwrap();
        assert!(!s.keep_backup && s.quality == 88 && s.show_panel && s.panel == PanelId::View);
    }
}
