//! Colours, fonts and small reusable widgets.

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Margin, Response, RichText, Stroke, TextStyle, Ui, Vec2,
};

pub const BG: Color32 = Color32::from_rgb(20, 22, 27);
pub const PANEL: Color32 = Color32::from_rgb(27, 30, 36);
pub const CARD: Color32 = Color32::from_rgb(34, 38, 46);
pub const BORDER: Color32 = Color32::from_rgb(46, 51, 61);
pub const FIELD: Color32 = Color32::from_rgb(19, 21, 26);
pub const TEXT: Color32 = Color32::from_rgb(230, 233, 237);
pub const WEAK: Color32 = Color32::from_rgb(150, 158, 170);
pub const ACCENT: Color32 = Color32::from_rgb(79, 140, 255);
pub const ACCENT_DIM: Color32 = Color32::from_rgb(52, 92, 170);
pub const OK: Color32 = Color32::from_rgb(63, 185, 120);
pub const WARN: Color32 = Color32::from_rgb(230, 170, 60);
pub const BAD: Color32 = Color32::from_rgb(240, 95, 90);

pub fn apply(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    ctx.set_fonts(fonts);

    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, FontId::new(11.5, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Heading, FontId::new(19.0, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
        ]
        .into();
        let s = &mut style.spacing;
        s.item_spacing = Vec2::new(8.0, 7.0);
        s.button_padding = Vec2::new(10.0, 5.0);
        s.interact_size = Vec2::new(36.0, 26.0);
        s.slider_width = 150.0;
        s.window_margin = Margin::same(16);

        // Desktop-app behaviour: labels and headings are not selectable text, and everything
        // clickable shows the pointing hand.
        style.interaction.selectable_labels = false;
        style.visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);

        let v = &mut style.visuals;
        *v = egui::Visuals::dark();
        v.panel_fill = PANEL;
        v.window_fill = CARD;
        v.window_stroke = Stroke::new(1.0, BORDER);
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = CornerRadius::same(8);
        v.extreme_bg_color = FIELD;
        v.faint_bg_color = CARD;
        v.hyperlink_color = ACCENT;
        v.slider_trailing_fill = true;
        v.selection.bg_fill = ACCENT_DIM;
        v.selection.stroke = Stroke::new(1.0, Color32::WHITE);

        let r = CornerRadius::same(7);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = CARD;
        w.noninteractive.weak_bg_fill = CARD;
        w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        w.noninteractive.corner_radius = r;

        w.inactive.bg_fill = Color32::from_rgb(44, 49, 59);
        w.inactive.weak_bg_fill = Color32::from_rgb(44, 49, 59);
        w.inactive.bg_stroke = Stroke::NONE;
        w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
        w.inactive.corner_radius = r;

        w.hovered.bg_fill = Color32::from_rgb(56, 63, 76);
        w.hovered.weak_bg_fill = Color32::from_rgb(56, 63, 76);
        w.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(78, 88, 106));
        w.hovered.fg_stroke = Stroke::new(1.5, Color32::WHITE);
        w.hovered.corner_radius = r;
        w.hovered.expansion = 0.0;

        w.active.bg_fill = Color32::from_rgb(66, 74, 90);
        w.active.weak_bg_fill = Color32::from_rgb(66, 74, 90);
        w.active.bg_stroke = Stroke::new(1.0, ACCENT);
        w.active.fg_stroke = Stroke::new(1.5, Color32::WHITE);
        w.active.corner_radius = r;
        w.active.expansion = 0.0;

        w.open = w.active;
    });
}

/// A rounded card with a title row (icon + title + optional right content).
pub fn card<R>(ui: &mut Ui, icon: &str, title: &str, right: impl FnOnce(&mut Ui), body: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(10)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon).size(17.0).color(ACCENT));
                ui.label(RichText::new(title).size(15.0).strong().color(TEXT));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), right);
            });
            ui.add_space(2.0);
            body(ui)
        })
        .inner
}

/// A card whose body folds away when its title row is clicked. The chevron and
/// the hover highlight make the title row read as a button.
pub fn fold_card(
    ui: &mut Ui,
    open: &mut bool,
    icon: &str,
    title: &str,
    right: impl FnOnce(&mut Ui),
    body: impl FnOnce(&mut Ui),
) {
    let id = ui.scope_id().with(("fold_card", title));
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(10)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Registered before the row's widgets so buttons inside `right` stay on top and keep their clicks.
            let row = egui::Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), 26.0));
            let resp = ui.interact(row, id, egui::Sense::click());
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                ui.painter().rect_filled(row.expand(4.0), CornerRadius::same(6), Color32::from_white_alpha(6));
            }
            ui.allocate_ui_with_layout(row.size(), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let chevron = if *open { egui_phosphor::regular::CARET_DOWN } else { egui_phosphor::regular::CARET_RIGHT };
                ui.label(RichText::new(chevron).size(13.0).color(WEAK));
                ui.label(RichText::new(icon).size(17.0).color(ACCENT));
                ui.label(RichText::new(title).size(15.0).strong().color(TEXT));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), right);
            });
            let resp = resp.on_hover_text(if *open { "Fold this section" } else { "Unfold this section" });
            if resp.clicked() {
                *open = !*open;
            }
            if *open {
                ui.add_space(2.0);
                body(ui);
            }
        });
}

pub fn badge(ui: &mut Ui, icon: &str, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.16))
        .corner_radius(99)
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(format!("{icon} {text}")).size(12.5).color(color));
        });
}

pub fn primary(ui: &mut Ui, enabled: bool, text: impl Into<String>, width: f32) -> Response {
    let btn = egui::Button::new(RichText::new(text.into()).color(Color32::WHITE).strong())
        .fill(if enabled { ACCENT } else { ACCENT_DIM.gamma_multiply(0.5) })
        .corner_radius(8)
        .min_size(Vec2::new(width, 34.0));
    ui.add_enabled(enabled, btn)
}

pub fn secondary(ui: &mut Ui, enabled: bool, text: impl Into<String>, width: f32) -> Response {
    let btn = egui::Button::new(RichText::new(text.into()).color(TEXT)).corner_radius(8).min_size(Vec2::new(width, 34.0));
    ui.add_enabled(enabled, btn)
}

/// Height of every toolbar control (icon buttons, toggles, drop-downs), so rows line up.
pub const TOOL_H: f32 = 30.0;

/// Borderless icon button with tooltip; shows a background only on hover.
pub fn icon_button(ui: &mut Ui, enabled: bool, icon: &str, tip: &str) -> Response {
    tool_toggle(ui, enabled, icon, false, tip)
}

/// Icon button that can be switched on: when on, the icon turns accent blue on a faint
/// accent background (same size and shape as the plain icon buttons).
pub fn tool_toggle(ui: &mut Ui, enabled: bool, icon: &str, on: bool, tip: &str) -> Response {
    let btn = egui::Button::new(RichText::new(icon).size(17.0).color(if on { ACCENT } else { TEXT }))
        .fill(if on { ACCENT.gamma_multiply(0.18) } else { Color32::TRANSPARENT })
        .frame_when_inactive(on)
        .corner_radius(7)
        .min_size(Vec2::new(TOOL_H, TOOL_H));
    ui.add_enabled(enabled, btn).on_hover_text(tip)
}

/// Text button styled like the icon buttons, for drop-downs in toolbars.
pub fn tool_text(ui: &mut Ui, enabled: bool, text: &str, tip: &str) -> Response {
    let btn = egui::Button::new(RichText::new(text).size(13.0).color(TEXT))
        .fill(Color32::TRANSPARENT)
        .frame_when_inactive(false)
        .corner_radius(7)
        .min_size(Vec2::new(0.0, TOOL_H));
    ui.add_enabled(enabled, btn).on_hover_text(tip)
}

/// Framed text button for the top bar, same height as the icon buttons next to it.
pub fn bar_button(ui: &mut Ui, enabled: bool, text: &str) -> Response {
    let btn = egui::Button::new(RichText::new(text).size(13.5).color(TEXT)).corner_radius(7).min_size(Vec2::new(0.0, TOOL_H));
    ui.add_enabled(enabled, btn)
}

/// Thin vertical divider between toolbar groups.
pub fn tool_divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(9.0, TOOL_H), egui::Sense::hover());
    ui.painter().line_segment(
        [egui::pos2(rect.center().x, rect.top() + 7.0), egui::pos2(rect.center().x, rect.bottom() - 7.0)],
        Stroke::new(1.0, BORDER),
    );
}

pub fn hint(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(12.5).color(WEAK));
}
