//! The frame around the picture: icon strip, tool panel, top bar and footer.

use super::*;
use crate::widgets as w;

/// The tools in the icon strip. One panel is open at a time.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum PanelId {
    #[default]
    View,
    Stitching,
    Color,
    Level,
    Retouch,
    Metadata,
    StreetView,
    Info,
}

impl PanelId {
    pub const ALL: [PanelId; 8] =
        [PanelId::View, PanelId::Stitching, PanelId::Color, PanelId::Level, PanelId::Retouch, PanelId::Metadata, PanelId::StreetView, PanelId::Info];

    pub fn title(self) -> &'static str {
        match self {
            PanelId::View => "View",
            PanelId::Stitching => "Stitching",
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
            PanelId::Stitching => ic::UNITE,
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
    pub stitching: bool,
    pub color: bool,
    pub level: bool,
    pub retouch: bool,
    /// Painted, but not removed yet.
    pub pending_marks: bool,
    /// Another app dropped metadata.
    pub lost: bool,
}

pub(super) fn dot(panel: PanelId, m: &Marks) -> Dot {
    let changed = match panel {
        PanelId::Stitching => m.stitching,
        PanelId::Color => m.color,
        PanelId::Level => m.level,
        PanelId::Retouch => m.retouch || m.pending_marks,
        PanelId::Metadata if m.lost => return Dot::Missing,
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
        self.profile_compare = None;
        self.rt.tool = retouch_ui::Tool::Look;
        self.set_retouch_before(false);
    }

    pub(super) fn strip(&mut self, ui: &mut Ui) {
        let marks = self.doc.as_ref().map(|d| Marks {
            meta: d.status(),
            meta_edited: self.meta != MetaChange::Keep,
            stitching: self.stitch_changed(),
            color: self.grade_changed(),
            level: self.has_geometry_edit(),
            retouch: !self.retouch.is_empty(),
            pending_marks: !self.rt.strokes.is_empty(),
            lost: !self.lost.is_empty(),
        });
        let stitched = self.doc.as_ref().and_then(|d| d.raw.as_ref()).is_some_and(|r| r.info.layout.is_some());
        let mut clicked = None;
        let mut tool = |ui: &mut Ui, p: PanelId| {
            let on = marks.is_some() && self.settings.show_panel && self.settings.panel == p;
            let (color, state) = match marks.as_ref().map(|m| dot(p, m)) {
                Some(Dot::Missing) => (Some(theme::BAD), "missing"),
                Some(Dot::Changed) => (Some(theme::FOCUS), "changed"),
                _ => (None, ""),
            };
            let blocked = marks.is_none().then_some("Open a panorama first");
            let blocked = blocked.or((p == PanelId::Stitching && !stitched).then_some("Only for RAW and INSP photos"));
            if w::strip_icon(ui, p.icon(), p.title(), on, color, state, blocked).clicked() {
                clicked = Some(p);
            }
        };
        ui.add_space(8.0);
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            for p in [PanelId::View, PanelId::Stitching, PanelId::Color, PanelId::Level, PanelId::Retouch] {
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

    /// Icon buttons in the header of a panel.
    fn panel_actions(&mut self, ui: &mut Ui, panel: PanelId) {
        match panel {
            PanelId::Retouch => {
                let blocked = self.rt.strokes.is_empty().then_some("No marks yet");
                if w::icon_button(ui, ic::TRASH, "Clear marks (Delete)", false, blocked).clicked() {
                    self.rt.clear_pending_marks();
                }
            }
            PanelId::View => {
                if w::icon_button(ui, ic::ARROW_COUNTER_CLOCKWISE, "Reset view (R)", false, None).clicked() {
                    self.reset_view();
                }
            }
            PanelId::Stitching => self.stitch_actions(ui),
            PanelId::Color => self.color_actions(ui),
            PanelId::Level => {
                let blocked = (!self.has_geometry_edit()).then_some("No changes yet");
                if w::icon_button(ui, ic::ARROW_COUNTER_CLOCKWISE, "Reset", false, blocked).clicked() {
                    (self.e_yaw, self.e_pitch, self.e_roll) = (0.0, 0.0, 0.0);
                }
            }
            _ => {}
        }
    }

    pub(super) fn panel_host(&mut self, ui: &mut Ui) {
        let panel = self.settings.panel;
        self.hud.panel = Some(panel);
        egui::Frame::new().inner_margin(Margin { left: theme::MARGIN as i8, right: theme::MARGIN as i8, top: 10, bottom: 0 }).show(ui, |ui| {
            w::header(ui, panel.title(), |ui| self.panel_actions(ui, panel));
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
                    PanelId::View => self.view_panel(ui),
                    PanelId::Stitching => self.stitch_panel(ui),
                    PanelId::Color => self.color_panel(ui),
                    PanelId::Level => self.level_panel(ui),
                    PanelId::Retouch => self.retouch_panel(ui),
                    PanelId::Metadata => self.meta_panel(ui),
                    PanelId::StreetView => self.street_panel(ui),
                    PanelId::Info => self.info_panel(ui),
                }
            });
        });
    }
}

/// What saving would do now. The two modes for existing files stay distinct: metadata-only saves copy
/// the image data byte for byte, pixel changes encode it again.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum SaveKind {
    Nothing,
    /// Developed from RAW or stitched: exists only in memory.
    NewFile,
    Metadata,
    Pixels,
}

/// Footer width that fits every readout beside every view tool.
const FOOTER_ROOMY: f32 = 700.0;

pub(super) fn save_text(k: SaveKind) -> &'static str {
    match k {
        SaveKind::Nothing => "",
        SaveKind::NewFile => "Unsaved: writes a new JPEG",
        SaveKind::Metadata => "Unsaved: metadata only, lossless",
        SaveKind::Pixels => "Unsaved: re-encodes JPEG",
    }
}

/// Shortens a file name in the middle, so that the extension stays readable.
pub(super) fn short_name(name: &str, max_chars: usize) -> String {
    let n = name.chars().count();
    if n <= max_chars {
        return name.into();
    }
    let ext = name.rfind('.').map(|i| &name[i..]).filter(|e| e.chars().count() + 2 < max_chars).unwrap_or("");
    let keep = max_chars.saturating_sub(ext.chars().count() + 1);
    format!("{}…{ext}", name.chars().take(keep).collect::<String>())
}

const SHORTCUTS: [(&str, &[(&str, &str)]); 3] = [
    (
        "View",
        &[
            ("Look around", "Drag, arrow keys"),
            ("Zoom", "Scroll, + −"),
            ("Lens", "1 2 3 4"),
            ("360° or flat", "F"),
            ("Horizon guides", "G"),
            ("Lens seams", "S"),
            ("Reset view", "R"),
            ("Full screen", "F11"),
        ],
    ),
    (
        "File",
        &[
            ("Open", "Ctrl+O"),
            ("Previous, next", "Page Up, Page Down"),
            ("Save", "Ctrl+S"),
            ("Export", "Ctrl+E"),
            ("Open in another app", "Ctrl+Shift+E"),
            ("Undo, redo", "Ctrl+Z, Ctrl+Y"),
        ],
    ),
    (
        "Retouch",
        &[
            ("Look around while painting", "Space or right-drag"),
            ("Pick what to clone", "Alt+click"),
            ("Clear marks", "Delete"),
            ("Put the tool away", "Esc"),
        ],
    ),
];

impl App {
    pub(super) fn save_kind(&self) -> SaveKind {
        match () {
            _ if self.is_raw_doc() => SaveKind::NewFile,
            _ if !self.dirty() => SaveKind::Nothing,
            _ if self.has_pixel_edit() => SaveKind::Pixels,
            _ => SaveKind::Metadata,
        }
    }

    pub(super) fn top_bar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let has = self.doc.is_some();
        let busy = self.busy().then_some("Wait until the current job ends");
        let no_doc = (!has).then_some("Open a panorama first");
        let bar = ui.max_rect();
        // The view switch sits in the middle of the window; both sides end before it.
        let switch = Rect::from_center_size(bar.center(), Vec2::new(132.0, 28.0));
        let side = |x: std::ops::RangeInclusive<f32>, layout: Layout| {
            egui::UiBuilder::new().max_rect(Rect::from_x_y_ranges(x, bar.y_range())).layout(layout)
        };

        ui.scope_builder(side(bar.left()..=switch.left() - 12.0, Layout::left_to_right(Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if w::bar_icon(ui, ic::FOLDER_OPEN, "Open (Ctrl+O)", false, busy).clicked() {
                self.request(&ctx, Action::OpenDialog);
            }
            let step = busy.or(no_doc).or((self.list.len() < 2).then_some("No other photo in this folder"));
            if w::bar_icon(ui, ic::CARET_LEFT, "Previous photo (Page Up)", false, step).clicked() {
                self.step(&ctx, -1);
            }
            if w::bar_icon(ui, ic::CARET_RIGHT, "Next photo (Page Down)", false, step).clicked() {
                self.step(&ctx, 1);
            }
            if let Some(doc) = &self.doc {
                let name = doc.name();
                let count = match self.list.iter().position(|p| p == &doc.path) {
                    Some(i) if self.list.len() > 1 => format!("{} / {}", i + 1, self.list.len()),
                    _ => String::new(),
                };
                // About 7.5 points per character, minus the counter.
                let room = ui.available_width() - 8.0 - 8.0 * count.len() as f32;
                ui.add_space(4.0);
                w::bar_name(ui, &short_name(&name, (room / 7.5).max(8.0) as usize), &name);
                w::bar_text(ui, &count);
                self.hud.file_name = true;
            }
        });

        ui.scope_builder(egui::UiBuilder::new().max_rect(switch), |ui| {
            let modes = [
                w::Choice { value: Mode::Sphere, label: "360°", icon: "", tip: "Look around in 360° (F)", blocked: no_doc },
                w::Choice { value: Mode::Flat, label: "Flat", icon: "", tip: "Whole panorama as a flat picture (F)", blocked: no_doc },
            ];
            if let Some(m) = w::segmented(ui, self.mode, &modes) {
                self.mode = m;
            }
        });

        ui.scope_builder(side(switch.right() + 12.0..=bar.right(), Layout::right_to_left(Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let kind = self.save_kind();
            let (label, tip) = match kind {
                SaveKind::NewFile => ("Save as…", "Save as a new JPEG (Ctrl+S)"),
                _ => ("Save", "Save (Ctrl+S)"),
            };
            let blocked = match kind {
                _ if !has => no_doc,
                SaveKind::Nothing => Some("Nothing to save"),
                _ => (!self.can_write()).then_some("Wait until the current job ends"),
            };
            let (save, arrow) = w::split_button(ui, label, tip, blocked, "Save options", no_doc);
            self.hud.save_section = true;
            self.hud.save_rect = Some(save.rect.union(arrow.rect));
            if save.clicked() {
                self.save_now(&ctx);
            }
            w::menu(&arrow, 270.0, |ui| self.save_menu(ui, kind));
            ui.add_space(4.0);
            if w::bar_icon(ui, ic::GEAR_SIX, "Settings", false, None).clicked() {
                self.settings_open = true;
            }
            let keys = w::bar_icon(ui, ic::KEYBOARD, "Keyboard shortcuts", false, None);
            w::menu(&keys, 300.0, |ui| {
                for (i, (title, rows)) in SHORTCUTS.iter().enumerate() {
                    if i > 0 {
                        w::menu_line(ui);
                    }
                    w::heading(ui, title);
                    for (what, key) in *rows {
                        w::value_row(ui, what, key);
                    }
                }
            });
            let wait = (!self.can_write()).then_some("Wait until the current job ends");
            let open_in = w::bar_icon(ui, ic::ARROW_SQUARE_OUT, "Open in another app (Ctrl+Shift+E)", false, no_doc.or(wait));
            w::menu(&open_in, 270.0, |ui| self.open_in_menu(ui));
            if w::bar_icon(ui, ic::EXPORT, "Export (Ctrl+E)", false, no_doc.or(busy)).clicked() {
                self.open_export_dialog();
            }
            w::bar_line(ui);
            let redo = busy.or((!self.can_redo()).then_some("Nothing to redo"));
            if w::bar_icon(ui, ic::ARROW_U_UP_RIGHT, "Redo (Ctrl+Y)", false, redo).clicked() {
                self.redo();
            }
            let undo = busy.or((!self.can_undo()).then_some("Nothing to undo"));
            if w::bar_icon(ui, ic::ARROW_U_UP_LEFT, "Undo (Ctrl+Z)", false, undo).clicked() {
                self.undo();
            }
        });
    }

    /// Save button and Ctrl+S: into the open file, or as a new file for RAW and INSP photos and for a
    /// photo that another app changed in the meantime.
    pub(super) fn save_now(&mut self, ctx: &egui::Context) {
        if self.saves_as_new() {
            self.save_as(ctx);
        } else if let Some(p) = self.doc.as_ref().map(|d| d.path.clone()) {
            self.start_save(ctx, p);
        }
    }

    fn save_menu(&mut self, ui: &mut Ui, kind: SaveKind) {
        let Some(src) = self.doc.as_ref().map(|d| d.src_info.clone()) else { return };
        quality_choice(ui, &mut self.settings, &src);
        if !matches!(kind, SaveKind::Pixels | SaveKind::NewFile) {
            w::note(ui, "Only used when the picture changes.");
        }
        w::menu_line(ui);
        w::checkbox(ui, &mut self.settings.keep_backup, "Keep .bak backup", "Copy the original before the first overwrite", None);
        w::menu_line(ui);
        let busy = (!self.can_write()).then_some("Wait until the current job ends");
        let edited = self.has_geometry_edit() || self.grade_changed() || !self.retouch.is_empty() || self.meta != MetaChange::Keep;
        if kind != SaveKind::NewFile {
            let why = busy.or((!edited).then_some("Nothing to save"));
            if w::menu_item(ui, "Save as copy…", why) {
                let ctx = ui.ctx().clone();
                self.save_as(&ctx);
            }
        }
        if w::menu_item(ui, "Discard changes", busy.or((!edited).then_some("No changes"))) {
            self.reset_edits();
        }
    }

    pub(super) fn footer(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let has = self.doc.is_some();
        let full = ui.available_width();
        ui.horizontal_centered(|ui| {
            if has {
                ui.add_space(6.0);
                ui.spacing_mut().item_spacing.x = 16.0;
                let heading = wrap360(self.yaw as f64).round() % 360.0;
                w::bar_text(ui, &format!("Heading {heading:.0}°"));
                w::bar_text(ui, &format!("Tilt {}", w::format_value(self.pitch as f64, 0, "°", true)));
                let save = save_text(self.save_kind());
                // In a small window the save state matters more than the field of view.
                if save.is_empty() || full >= FOOTER_ROOMY {
                    w::bar_text(ui, &format!("View {:.0}°", self.fov));
                }
                self.hud.view_readout = true;
                w::bar_text(ui, save);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let no_doc = (!has).then_some("Open a panorama first");
                let (icon, tip) = if self.fullscreen { (ic::CORNERS_IN, "Leave full screen (F11)") } else { (ic::CORNERS_OUT, "Full screen (F11)") };
                if w::bar_icon(ui, icon, tip, self.fullscreen, None).clicked() {
                    self.toggle_fullscreen(&ctx);
                }
                if w::bar_icon(ui, ic::ARROW_COUNTER_CLOCKWISE, "Reset view (R)", false, no_doc).clicked() {
                    self.reset_view();
                }
                if w::bar_icon(ui, ic::GRID_FOUR, "Horizon guides (G)", self.settings.show_grid, no_doc).clicked() {
                    self.settings.show_grid = !self.settings.show_grid;
                }
                // Only photos stitched here have a known seam.
                if self.seam_frame().is_some() && w::bar_icon(ui, ic::INTERSECT, "Lens seams (S)", self.settings.show_seams, None).clicked() {
                    self.settings.show_seams = !self.settings.show_seams;
                }
                self.aspect_in_footer(ui, no_doc);
            });
        });
    }
}

/// JPEG quality for saves that encode the picture again.
fn quality_choice(ui: &mut Ui, s: &mut Settings, src: &SourceInfo) {
    // A file that cannot be matched uses the custom quality; the setting stays for the next photo.
    let same = s.same_as_original && src.reusable();
    w::heading(ui, "JPEG quality");
    let original = src.quality.map(|q| format!("≈{q}, {}", src.subsampling_label())).unwrap_or_default();
    let blocked = (!src.reusable()).then_some("Not possible for this file");
    if w::radio(ui, same, "Same as original", &original, "Closest to the original in quality and size", blocked) {
        s.same_as_original = true;
    }
    if w::radio(ui, !same, "Custom", "", "", None) && src.reusable() {
        s.same_as_original = false;
    }
    if !same {
        let mut q = s.quality as f32;
        if w::SliderRow::new("Quality", 50.0..=100.0).default(92.0).tip("90 to 95 looks the same as the original").show(ui, &mut q) {
            s.quality = q as u8;
        }
        if src.components != 1 {
            w::checkbox(ui, &mut s.full_color, "Full color detail (4:4:4)", "Sharper color edges, larger file", None);
        }
        if let Some(q) = src.quality.filter(|&q| s.quality < q) {
            w::status(ui, w::State::Warn, &format!("Lower than the original (≈{q})"), None);
        }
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
        let m = Marks { meta: Status::Missing, meta_edited: false, stitching: false, color: true, level: false, retouch: false, pending_marks: true, lost: false };
        assert_eq!(dot(PanelId::Metadata, &m), Dot::Missing);
        assert_eq!(dot(PanelId::Color, &m), Dot::Changed);
        assert_eq!(dot(PanelId::Level, &m), Dot::None);
        assert_eq!(dot(PanelId::Stitching, &m), Dot::None);
        assert_eq!(dot(PanelId::Retouch, &m), Dot::Changed); // pending marks count
        assert_eq!(dot(PanelId::Metadata, &Marks { meta_edited: true, ..m }), Dot::Changed);
        let lost = Marks { meta: Status::Ok, meta_edited: true, lost: true, stitching: false, color: false, level: false, retouch: false, pending_marks: false };
        assert_eq!(dot(PanelId::Metadata, &lost), Dot::Missing);
    }

    #[test]
    fn footer_names_the_save_mode() {
        assert_eq!(save_text(SaveKind::Nothing), "");
        assert_eq!(save_text(SaveKind::NewFile), "Unsaved: writes a new JPEG");
        assert_eq!(save_text(SaveKind::Metadata), "Unsaved: metadata only, lossless");
        assert_eq!(save_text(SaveKind::Pixels), "Unsaved: re-encodes JPEG");
    }

    #[test]
    fn long_names_keep_their_extension() {
        assert_eq!(short_name("short.jpg", 20), "short.jpg");
        let s = short_name("a_very_long_panorama_file_name.jpg", 20);
        assert!(s.chars().count() <= 20 && s.ends_with(".jpg") && s.contains('…'));
    }

    #[test]
    fn settings_from_0_6_1_still_load() {
        let old = r#"{"keep_backup":false,"quality":88,"show_panel":true,"folds":{"file":true,"color":false}}"#;
        let s: Settings = serde_json::from_str(old).unwrap();
        assert!(!s.keep_backup && s.quality == 88 && s.show_panel && s.panel == PanelId::View);
        assert!(s.other_apps.is_empty() && s.last_app.is_none());
    }

    /// Settings from before the camera-matched method: the old choice does not carry over.
    #[test]
    fn old_stitch_choices_move_to_the_new_default() {
        for old in ["Classic", "Shared"] {
            let s: Settings = serde_json::from_str(&format!(r#"{{"x5_stitch":"{old}","seam_flow":true,"quality":88}}"#)).unwrap();
            assert_eq!((s.stitch, s.align_camera, s.seam_flow, s.quality), (crate::x5::StitchChoice::Camera, true, true, 88));
        }
    }

    #[test]
    fn looking_at_the_quality_changes_no_setting() {
        // A file whose compression cannot be reused.
        let (ctx, src) = (egui::Context::default(), SourceInfo::default());
        theme::apply(&ctx);
        assert!(!src.reusable());
        let mut s = Settings::default();
        assert!(s.same_as_original);
        ctx.run_ui(Default::default(), |ui| quality_choice(ui, &mut s, &src)).drop_without_applying_deltas();
        assert!(s.same_as_original);
    }
}
