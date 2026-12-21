//! Colors, fonts and small reusable widgets.

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Margin, Response, RichText, Stroke, TextStyle, Ui, Vec2,
};

// Colors by role; see docs/DESIGN.md, section 4. Neutral grays, so that they do not affect how the
// photo's colors look.
/// Around the picture.
pub const CANVAS: Color32 = Color32::from_rgb(0x12, 0x12, 0x13);
/// Bars, panels and the icon strip.
pub const CHROME: Color32 = Color32::from_rgb(0x1E, 0x1E, 0x1F);
/// Inputs, segmented controls and tiles.
pub const FIELD: Color32 = Color32::from_rgb(0x16, 0x16, 0x17);
pub const BUTTON: Color32 = Color32::from_rgb(0x30, 0x30, 0x32);
/// Hovered, and the selected tool or segment.
pub const HOVER: Color32 = Color32::from_rgb(0x3B, 0x3B, 0x3E);
/// Lines between sections.
pub const LINE: Color32 = Color32::from_rgb(0x2D, 0x2D, 0x2F);
/// Outline of drop-downs and popups.
pub const EDGE: Color32 = Color32::from_rgb(0x4A, 0x4A, 0x4D);
pub const TRACK: Color32 = Color32::from_rgb(0x70, 0x70, 0x74);
/// Titles, values and button text.
pub const TEXT: Color32 = Color32::from_rgb(0xE4, 0xE4, 0xE5);
/// Control labels and icons.
pub const LABEL: Color32 = Color32::from_rgb(0xBD, 0xBD, 0xC0);
/// Notes and the footer; not on `HOVER`.
pub const DIM: Color32 = Color32::from_rgb(0xA0, 0xA0, 0xA4);
/// Disabled.
pub const OFF: Color32 = Color32::from_rgb(0x63, 0x63, 0x67);
/// Primary button, with white text.
pub const ACCENT: Color32 = Color32::from_rgb(0x2F, 0x6F, 0xE4);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(0x2A, 0x66, 0xD6);
/// Focus ring, selected tile and the "changed" dot.
pub const FOCUS: Color32 = Color32::from_rgb(0x6E, 0xA3, 0xFF);
// Status icons and dots only.
pub const OK: Color32 = Color32::from_rgb(0x5F, 0xBF, 0x8A);
pub const WARN: Color32 = Color32::from_rgb(0xE3, 0xA8, 0x3C);
pub const BAD: Color32 = Color32::from_rgb(0xF0, 0x70, 0x6A);

// Names used by the cards that are not converted yet.
pub const BG: Color32 = CANVAS;
pub const PANEL: Color32 = CHROME;
pub const CARD: Color32 = CHROME;
pub const BORDER: Color32 = LINE;
pub const WEAK: Color32 = DIM;
pub const ACCENT_DIM: Color32 = HOVER;

pub const TOP_H: f32 = 44.0;
pub const FOOT_H: f32 = 36.0;
pub const PANEL_W: f32 = 280.0;
pub const STRIP_W: f32 = 48.0;
/// Side margin inside a panel.
pub const MARGIN: f32 = 20.0;
/// Corner radius of controls.
pub const R_CONTROL: u8 = 6;
/// Corner radius of popups and dialogs.
pub const R_POPUP: u8 = 8;

/// Font family for titles, headings and button text.
pub const SEMIBOLD: &str = "semibold";

fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

/// Panel and dialog titles.
pub fn title() -> FontId {
    semibold(15.0)
}

/// Section headings and button text.
pub fn heading() -> FontId {
    semibold(13.0)
}

pub fn body() -> FontId {
    FontId::proportional(13.0)
}

/// Notes, footer, tile labels and tooltips.
pub fn small() -> FontId {
    FontId::proportional(12.0)
}

/// Phosphor icon: 19 in bars, 21 in the strip, 16 inside a panel.
pub fn icon(size: f32) -> FontId {
    FontId::proportional(size)
}

fn fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    // Phosphor goes second in `Proportional`, before the default fallbacks: some of those have
    // glyphs of their own in the private-use area that holds the icons.
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    for (name, bytes) in [
        ("inter", &include_bytes!("../assets/fonts/Inter-Regular.ttf")[..]),
        ("inter-semibold", &include_bytes!("../assets/fonts/Inter-SemiBold.ttf")[..]),
    ] {
        fonts.font_data.insert(name.into(), std::sync::Arc::new(egui::FontData::from_static(bytes)));
    }
    let mut fallbacks = fonts.families[&FontFamily::Proportional].clone();
    if let Some(i) = fallbacks.iter().position(|n| n == "phosphor") {
        let phosphor = fallbacks.remove(i);
        fallbacks.insert(0, phosphor);
    }
    let with = |first: &str| std::iter::once(first.to_owned()).chain(fallbacks.iter().cloned()).collect::<Vec<_>>();
    fonts.families.insert(FontFamily::Proportional, with("inter"));
    fonts.families.insert(FontFamily::Name(SEMIBOLD.into()), with("inter-semibold"));
    fonts
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts());

    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, small()),
            (TextStyle::Body, body()),
            (TextStyle::Button, heading()),
            (TextStyle::Heading, title()),
            (TextStyle::Monospace, FontId::new(12.0, FontFamily::Monospace)),
        ]
        .into();
        style.drag_value_text_style = TextStyle::Body;
        let s = &mut style.spacing;
        s.item_spacing = Vec2::new(8.0, 8.0);
        s.button_padding = Vec2::new(12.0, 4.0);
        s.interact_size = Vec2::new(28.0, 28.0);
        s.slider_width = 150.0;
        s.slider_rail_height = 2.0;
        s.window_margin = Margin::same(16);

        // Desktop-app behavior: labels and headings are not selectable text, and everything
        // clickable shows the pointing hand.
        style.interaction.selectable_labels = false;

        let v = &mut style.visuals;
        *v = egui::Visuals::dark();
        v.interact_cursor = Some(egui::CursorIcon::PointingHand);
        v.panel_fill = CHROME;
        v.window_fill = CHROME;
        v.window_stroke = Stroke::new(1.0, EDGE);
        v.window_corner_radius = CornerRadius::same(R_POPUP);
        v.menu_corner_radius = CornerRadius::same(R_POPUP);
        v.extreme_bg_color = FIELD;
        v.faint_bg_color = CHROME;
        v.hyperlink_color = FOCUS;
        v.slider_trailing_fill = false;
        v.selection.bg_fill = HOVER;
        v.selection.stroke = Stroke::new(1.0, FOCUS);

        let w = &mut v.widgets;
        for (state, fill, text) in [
            (&mut w.noninteractive, CHROME, TEXT),
            (&mut w.inactive, BUTTON, TEXT),
            (&mut w.hovered, HOVER, Color32::WHITE),
            (&mut w.active, HOVER, Color32::WHITE),
            (&mut w.open, HOVER, TEXT),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::NONE;
            state.fg_stroke = Stroke::new(1.0, text);
            state.corner_radius = CornerRadius::same(R_CONTROL);
            state.expansion = 0.0;
        }
        w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG 2 contrast ratio.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let lum = |c: Color32| {
            let v = [c.r(), c.g(), c.b()].map(|v| {
                let v = v as f32 / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            });
            0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2]
        };
        let (a, b) = (lum(a), lum(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_and_controls_have_enough_contrast() {
        for (fg, bg) in [
            (TEXT, CHROME), (TEXT, BUTTON), (TEXT, HOVER), (LABEL, CHROME), (LABEL, FIELD), (LABEL, HOVER),
            (DIM, CHROME), (Color32::WHITE, ACCENT), (Color32::WHITE, ACCENT_HOVER),
        ] {
            assert!(contrast(fg, bg) >= 4.5, "{fg:?} on {bg:?}");
        }
        for fg in [TRACK, FOCUS, OK, WARN, BAD] {
            assert!(contrast(fg, CHROME) >= 3.0, "{fg:?}");
        }
    }

    #[test]
    fn semibold_and_icons_are_installed() {
        let ctx = egui::Context::default();
        apply(&ctx);
        // Fonts are available from the first frame on.
        ctx.run_ui(egui::RawInput::default(), |ui| {
            let width = |t: &str, f: FontId| ui.painter().layout_no_wrap(t.into(), f, TEXT).size().x;
            assert!(width("Retouch", heading()) > width("Retouch", body()));
            // Icons must come from the icon font, not from a text font that uses the same code points.
            let icons = FontFamily::Name("phosphor".into());
            for c in ('\u{e000}'..='\u{f8ff}').map(String::from) {
                let expected = width(&c, FontId::new(13.0, icons.clone()));
                if expected > 0.0 && ui.fonts_mut(|f| f.has_glyph(&FontId::new(13.0, icons.clone()), c.chars().next().unwrap())) {
                    for font in [heading(), body()] {
                        assert_eq!(width(&c, font.clone()), expected, "{:x} in {font:?}", c.chars().next().unwrap() as u32);
                    }
                }
            }
        })
        .drop_without_applying_deltas();
    }
}
