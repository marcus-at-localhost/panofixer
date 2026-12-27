//! Every shared control. Panels, bars and dialogs are built from these and never style anything
//! themselves (docs/DESIGN.md, section 3).

use crate::{clip, theme};
use eframe::egui::{self, emath, Align, Align2, Color32, CornerRadius, Layout, Pos2, Rect, Response, Role, Sense, Stroke, Ui, Vec2, WidgetInfo};
use egui::{RichText, StrokeKind};
use egui_phosphor::regular as ic;
use std::ops::RangeInclusive;
use theme::{ACCENT, ACCENT_HOVER, BAD, BUTTON, DIM, EDGE, FIELD, FOCUS, HOVER, LABEL, LINE, MARGIN, OFF, OK, R_CONTROL, TEXT, TRACK, WARN};

/// Icon size inside a panel.
const ICON: f32 = 16.0;
/// Icon size in the top bar and the footer.
const BAR_ICON: f32 = 19.0;
/// Radius of a slider handle.
const HANDLE: f32 = 7.0;
/// Height that sliders take, for an easy target around the thin track.
const SLIDER_H: f32 = 24.0;

// ---- Values ---------------------------------------------------------------------------------------

/// `+3°`, `−28°`, `44 px`: the number as sliders show it. The sign is only shown for signed ranges.
pub fn format_value(v: f64, decimals: usize, unit: &str, signed: bool) -> String {
    let digits = format!("{:.decimals$}", v.abs());
    let zero = digits.chars().all(|c| c == '0' || c == '.');
    let sign = match v {
        _ if zero => "",
        v if v < 0.0 => "−",
        _ if signed => "+",
        _ => "",
    };
    format!("{sign}{digits}{unit}")
}

/// Reads a typed value: signs, a comma as decimal point and a unit are fine.
pub fn parse_value(text: &str) -> Option<f64> {
    let t = text.trim().replace('−', "-").replace(',', ".");
    let t = t.trim_start_matches('+');
    let end = t.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).unwrap_or(t.len());
    t[..end].parse().ok()
}

// ---- Helpers --------------------------------------------------------------------------------------

/// The accessible name in a tooltip such as `Undo (Ctrl+Z)`.
fn name_of(tip: &str) -> &str {
    tip.split(" (").next().unwrap_or(tip)
}

/// Tooltip, or the reason why the control is disabled.
fn explain(resp: Response, tip: &str, blocked: Option<&str>) -> Response {
    match blocked {
        Some(why) => resp.on_disabled_hover_text(why),
        None if tip.is_empty() => resp,
        None => resp.on_hover_text(tip),
    }
}

fn focus_ring(ui: &Ui, resp: &Response) {
    if resp.has_focus() {
        ui.painter().rect_stroke(resp.rect, CornerRadius::same(R_CONTROL), Stroke::new(1.5, FOCUS), StrokeKind::Inside);
    }
}

/// Focus ring for a line of text, which needs some room around it.
fn focus_ring_wide(ui: &Ui, resp: &Response) {
    if resp.has_focus() {
        ui.painter().rect_stroke(resp.rect.expand2(Vec2::new(6.0, 0.0)), CornerRadius::same(R_CONTROL), Stroke::new(1.5, FOCUS), StrokeKind::Inside);
    }
}

/// The rest of the line, laid out from right to left and reaching `out` points past the edge, so that
/// text or icons line up with the content instead of their hover background. The panel does not grow.
fn right_side(ui: &mut Ui, out: f32, add: impl FnOnce(&mut Ui)) {
    let space = ui.available_rect_before_wrap();
    let wide = Rect::from_min_max(space.min, space.max + Vec2::new(out, 0.0));
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(wide).layout(Layout::right_to_left(Align::Center)));
    add(&mut inner);
    ui.allocate_rect(inner.min_rect().intersect(space), Sense::hover());
}

/// Space that reacts to `sense`. The caller paints it, so a disabled control is not faded twice.
fn pressable(ui: &mut Ui, size: Vec2, sense: Sense, blocked: Option<&str>) -> Response {
    ui.add_enabled_ui(blocked.is_none(), |ui| ui.allocate_response(size, sense)).inner
}

fn rail_color(colors: &[Color32; 3], t: f32) -> Color32 {
    if t < 0.5 { colors[0].lerp_to_gamma(colors[1], t * 2.0) } else { colors[1].lerp_to_gamma(colors[2], t * 2.0 - 1.0) }
}

// ---- Slider row -----------------------------------------------------------------------------------

/// Label left, value right, full-width track below. Double-click resets; the value can be typed.
pub struct SliderRow<'a> {
    label: &'a str,
    range: RangeInclusive<f32>,
    unit: &'a str,
    decimals: usize,
    default: f32,
    logarithmic: bool,
    track: Option<[Color32; 3]>,
    tip: &'a str,
    blocked: Option<&'a str>,
}

impl<'a> SliderRow<'a> {
    pub fn new(label: &'a str, range: RangeInclusive<f32>) -> Self {
        SliderRow { label, range, unit: "", decimals: 0, default: 0.0, logarithmic: false, track: None, tip: "", blocked: None }
    }

    /// Shown right after the number: `"°"`, `" px"`.
    pub fn unit(self, unit: &'a str) -> Self {
        SliderRow { unit, ..self }
    }

    pub fn decimals(self, decimals: usize) -> Self {
        SliderRow { decimals, ..self }
    }

    /// Where a double-click goes.
    pub fn default(self, default: f32) -> Self {
        SliderRow { default, ..self }
    }

    pub fn logarithmic(self) -> Self {
        SliderRow { logarithmic: true, ..self }
    }

    /// Colored track, only for controls that shift color.
    pub fn track(self, colors: [Color32; 3]) -> Self {
        SliderRow { track: Some(colors), ..self }
    }

    pub fn tip(self, tip: &'a str) -> Self {
        SliderRow { tip, ..self }
    }

    /// Disabled, with the reason as tooltip.
    pub fn blocked(self, why: Option<&'a str>) -> Self {
        SliderRow { blocked: why, ..self }
    }

    /// Returns true when the person changed the value.
    pub fn show(self, ui: &mut Ui, v: &mut f32) -> bool {
        let before = *v;
        let (lo, hi) = (*self.range.start(), *self.range.end());
        let signed = lo < 0.0 && hi > 0.0;
        let step = 10f64.powi(-(self.decimals as i32));
        let enabled = self.blocked.is_none();
        let mut reset = false;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let (label_color, value_color) = if enabled { (LABEL, TEXT) } else { (OFF, OFF) };
            ui.horizontal(|ui| {
                ui.set_min_height(24.0);
                // The label resets on a double click; it is no stop for the Tab key.
                let text = egui::Label::new(RichText::new(self.label).font(theme::body()).color(label_color)).sense(Sense::CLICK);
                let r = explain(ui.add_enabled(enabled, text), self.tip, self.blocked);
                reset |= r.double_clicked();
                // Line the number up with the end of the track.
                right_side(ui, 4.0, |ui| {
                    let w = &mut ui.visuals_mut().widgets;
                    w.inactive.weak_bg_fill = Color32::TRANSPARENT;
                    w.inactive.fg_stroke.color = value_color;
                    ui.spacing_mut().button_padding = Vec2::new(4.0, 2.0);
                    ui.spacing_mut().interact_size = Vec2::new(18.0, 22.0);
                    let (unit, decimals) = (self.unit, self.decimals);
                    let field = egui::DragValue::new(v)
                        .range(self.range.clone())
                        .clamp_existing_to_range(false)
                        .speed(step)
                        .update_while_editing(false)
                        .custom_formatter(move |n, _| format_value(n, decimals, unit, signed))
                        .custom_parser(parse_value);
                    let r = ui.add_enabled(enabled, field);
                    r.widget_info(|| WidgetInfo { label: Some(self.label.into()), ..WidgetInfo::drag_value(enabled, *v as f64) });
                    clip::number_menu(&r, v, lo as f64..=hi as f64, self.decimals);
                    focus_ring(ui, &r);
                });
            });
            // The toolkit's slider handles the input; it stays invisible, because its track and its
            // handle share one color.
            let r = ui
                .scope(|ui| {
                    ui.set_opacity(0.0);
                    ui.spacing_mut().slider_width = ui.available_width();
                    ui.spacing_mut().interact_size.y = SLIDER_H;
                    let slider = egui::Slider::new(v, self.range.clone())
                        .show_value(false)
                        .step_by(step)
                        .clamping(egui::SliderClamping::Edits)
                        .handle_shape(egui::style::HandleShape::Circle)
                        .logarithmic(self.logarithmic);
                    ui.add_enabled(enabled, slider)
                })
                .inner;
            let r = r.interact(Sense::click());
            r.widget_info(|| WidgetInfo::slider(enabled, *v as f64, self.label));
            reset |= r.double_clicked();
            if reset && enabled {
                *v = self.default;
            }
            let y = r.rect.center().y;
            let p = ui.painter();
            match self.track {
                Some(colors) if enabled => {
                    let mut mesh = egui::Mesh::default();
                    for k in 0..=8u32 {
                        let (t, x) = (k as f32 / 8.0, emath::lerp(r.rect.x_range(), k as f32 / 8.0));
                        mesh.colored_vertex(Pos2::new(x, y - 1.0), rail_color(&colors, t));
                        mesh.colored_vertex(Pos2::new(x, y + 1.0), rail_color(&colors, t));
                        if k > 0 {
                            mesh.add_triangle(2 * k - 2, 2 * k - 1, 2 * k);
                            mesh.add_triangle(2 * k - 1, 2 * k, 2 * k + 1);
                        }
                    }
                    p.add(egui::Shape::mesh(mesh));
                }
                _ => {
                    p.hline(r.rect.x_range(), y, Stroke::new(2.0, if enabled { TRACK } else { LINE }));
                }
            }
            let t = if self.logarithmic { (*v / lo).ln() / (hi / lo).ln() } else { (*v - lo) / (hi - lo) };
            let x = emath::lerp(r.rect.x_range().shrink(HANDLE), t.clamp(0.0, 1.0));
            let ring = match () {
                _ if !enabled => OFF,
                _ if r.has_focus() => FOCUS,
                _ if r.hovered() || r.dragged() => TEXT,
                _ => LABEL,
            };
            p.circle(Pos2::new(x, y), HANDLE - 1.0, theme::CHROME, Stroke::new(2.0, ring));
            explain(r, self.tip, self.blocked);
        });
        *v != before
    }
}

// ---- Choices --------------------------------------------------------------------------------------

/// One entry of a segmented control, a row of tiles or a drop-down.
pub struct Choice<'a, T> {
    pub value: T,
    pub label: &'a str,
    /// Only shown on tiles.
    pub icon: &'a str,
    pub tip: &'a str,
    /// Disabled, with this reason as tooltip.
    pub blocked: Option<&'a str>,
}

/// A row of equal cells. Returns the clicked entry.
fn cells<T: Copy + PartialEq>(ui: &mut Ui, selected: Option<T>, items: &[Choice<T>], height: f32, gap: f32, tile: bool) -> Option<T> {
    let mut picked = None;
    let n = items.len().max(1) as f32;
    let width = (ui.available_width() - gap * (n - 1.0)) / n;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for item in items {
            let on = selected == Some(item.value);
            let r = pressable(ui, Vec2::new(width, height), Sense::click(), item.blocked);
            r.widget_info(|| WidgetInfo::selected(Role::RadioButton, item.blocked.is_none(), on, item.label));
            let (hover, p) = (r.hovered() && item.blocked.is_none(), ui.painter());
            let fill = match (on, hover, tile) {
                (true, ..) => HOVER,
                (_, true, true) => BUTTON,
                (_, _, true) => FIELD,
                _ => Color32::TRANSPARENT,
            };
            p.rect_filled(r.rect, CornerRadius::same(R_CONTROL), fill);
            let color = match () {
                _ if item.blocked.is_some() => OFF,
                _ if on || hover => TEXT,
                _ => LABEL,
            };
            if tile {
                let c = r.rect.center();
                p.text(c - Vec2::new(0.0, 9.0), Align2::CENTER_CENTER, item.icon, theme::icon(BAR_ICON), color);
                p.text(c + Vec2::new(0.0, 14.0), Align2::CENTER_CENTER, item.label, theme::small(), color);
                if on {
                    p.rect_stroke(r.rect, CornerRadius::same(R_CONTROL), Stroke::new(1.5, FOCUS), StrokeKind::Inside);
                }
            } else {
                p.text(r.rect.center(), Align2::CENTER_CENTER, item.label, theme::body(), color);
            }
            focus_ring(ui, &r);
            if explain(r, item.tip, item.blocked).clicked() {
                picked = Some(item.value);
            }
        }
    });
    picked
}

/// 2 to 4 modes with short names. Returns the clicked one.
pub fn segmented<T: Copy + PartialEq>(ui: &mut Ui, value: T, items: &[Choice<T>]) -> Option<T> {
    egui::Frame::new().fill(FIELD).corner_radius(R_CONTROL).inner_margin(2).show(ui, |ui| cells(ui, Some(value), items, 24.0, 0.0, false)).inner
}

/// 2 to 4 tools or looks: icon over label. Returns the clicked one.
pub fn tiles<T: Copy + PartialEq>(ui: &mut Ui, value: Option<T>, items: &[Choice<T>]) -> Option<T> {
    cells(ui, value, items, 54.0, 6.0, true)
}

/// Label left, current choice right; the list opens below. Returns the clicked entry.
pub fn dropdown<T: Copy + PartialEq>(ui: &mut Ui, label: &str, value: T, items: &[Choice<T>]) -> Option<T> {
    let current = items.iter().find(|i| i.value == value).map(|i| i.label).unwrap_or("Custom");
    dropdown_row(ui, label, current, |ui| entries(ui, value, items))
}

fn dropdown_row<T>(ui: &mut Ui, label: &str, current: &str, list: impl FnOnce(&mut Ui) -> Option<T>) -> Option<T> {
    let mut picked = None;
    row(ui, label, |ui| {
        ui.visuals_mut().widgets.inactive.weak_bg_fill = FIELD;
        ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, EDGE);
        ui.visuals_mut().widgets.hovered.bg_stroke = Stroke::new(1.0, EDGE);
        let shown = egui::ComboBox::from_id_salt(label)
            .width(150.0)
            .height(LIST_MAX)
            .truncate()
            .selected_text(RichText::new(current).font(theme::body()))
            .show_ui(ui, |ui| picked = list(ui));
        shown.response.widget_info(|| WidgetInfo { current_text_value: Some(current.into()), ..WidgetInfo::labeled(Role::ComboBox, true, label) });
        focus_ring(ui, &shown.response);
    });
    picked
}

/// Highest list of a drop-down before it scrolls.
const LIST_MAX: f32 = 320.0;

/// The open list of a drop-down. Returns the clicked entry.
fn entries<T: Copy + PartialEq>(ui: &mut Ui, value: T, items: &[Choice<T>]) -> Option<T> {
    let mut picked = None;
    for item in items {
        let entry = egui::Button::selectable(item.value == value, RichText::new(item.label).font(theme::body()));
        let r = ui.add_enabled(item.blocked.is_none(), entry);
        if explain(r, item.tip, item.blocked).clicked() {
            picked = Some(item.value);
            // A keyboard choice does not close the list by itself.
            ui.close();
        }
    }
    picked
}

/// One aspect ratio to choose. `ratio` is width / height; `None` follows the window.
#[derive(Clone, Copy)]
pub struct Ratio<T> {
    pub value: T,
    pub label: &'static str,
    pub ratio: Option<f32>,
}

/// Space for the outline of an aspect ratio.
const SHAPE: Vec2 = Vec2::new(16.0, 14.0);

/// Outline with the proportions of `ratio`; dashed when it follows the window.
fn ratio_shape(ui: &Ui, center: Pos2, ratio: Option<f32>, color: Color32) {
    let r = ratio.unwrap_or(SHAPE.x / 11.0);
    let w = SHAPE.x.min(SHAPE.y * r);
    let rect = Rect::from_center_size(center, Vec2::new(w, w / r));
    let stroke = Stroke::new(1.3, color);
    if ratio.is_some() {
        ui.painter().rect_stroke(rect, CornerRadius::same(2), stroke, StrokeKind::Inside);
    } else {
        let corners = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom(), rect.left_top()];
        ui.painter().extend(egui::Shape::dashed_line(&corners, stroke, 3.0, 2.0));
    }
}

/// The list of aspect ratios: check mark, name and shape in each row. Returns the clicked entry.
fn ratio_entries<T: Copy + PartialEq>(ui: &mut Ui, value: T, items: &[Ratio<T>]) -> Option<T> {
    let mut picked = None;
    for item in items {
        let on = item.value == value;
        let r = pressable(ui, Vec2::new(ui.available_width(), 28.0), Sense::click(), None);
        r.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, item.label));
        if on || r.hovered() {
            ui.painter().rect_filled(r.rect, CornerRadius::same(R_CONTROL), HOVER);
        }
        let (left, right) = (r.rect.left_center(), r.rect.right_center());
        if on {
            ui.painter().text(left + Vec2::new(16.0, 0.0), Align2::CENTER_CENTER, ic::CHECK, theme::icon(14.0), TEXT);
        }
        ui.painter().text(left + Vec2::new(32.0, 0.0), Align2::LEFT_CENTER, item.label, theme::body(), TEXT);
        ratio_shape(ui, right - Vec2::new(18.0, 0.0), item.ratio, LABEL);
        focus_ring(ui, &r);
        if r.clicked() {
            picked = Some(item.value);
            ui.close();
        }
    }
    picked
}

/// Drop-down row for the aspect ratio.
pub fn ratio_dropdown<T: Copy + PartialEq>(ui: &mut Ui, label: &str, value: T, items: &[Ratio<T>]) -> Option<T> {
    let current = items.iter().find(|i| i.value == value).map(|i| i.label).unwrap_or_default();
    dropdown_row(ui, label, current, |ui| ratio_entries(ui, value, items))
}

/// Aspect ratio in the footer: the current shape and its name. The tooltip is the control's name.
pub fn bar_ratio<T: Copy + PartialEq>(ui: &mut Ui, tip: &str, value: T, items: &[Ratio<T>], blocked: Option<&str>) -> Option<T> {
    let current = items.iter().find(|i| i.value == value)?;
    let color = if blocked.is_some() { OFF } else { LABEL };
    let text = ui.painter().layout_no_wrap(current.label.into(), theme::body(), color);
    let r = pressable(ui, Vec2::new(text.size().x + 54.0, 32.0), Sense::click(), blocked);
    r.widget_info(|| WidgetInfo { current_text_value: Some(current.label.into()), ..WidgetInfo::labeled(Role::ComboBox, blocked.is_none(), name_of(tip)) });
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&r));
    if (r.hovered() || open) && blocked.is_none() {
        ui.painter().rect_filled(r.rect, CornerRadius::same(R_CONTROL), HOVER);
    }
    ratio_shape(ui, r.rect.left_center() + Vec2::new(16.0, 0.0), current.ratio, color);
    ui.painter().galley(Pos2::new(r.rect.left() + 30.0, r.rect.center().y - text.size().y / 2.0), text, color);
    ui.painter().text(r.rect.right_center() - Vec2::new(12.0, 0.0), Align2::CENTER_CENTER, ic::CARET_DOWN, theme::icon(11.0), color);
    focus_ring(ui, &r);
    let mut picked = None;
    popup(&r, egui::RectAlign::TOP_END, 140.0, 6, |ui| picked = ratio_entries(ui, value, items));
    if !open {
        explain(r, tip, blocked);
    }
    picked
}

pub fn checkbox(ui: &mut Ui, on: &mut bool, label: &str, tip: &str, blocked: Option<&str>) -> Response {
    let r = ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        w.inactive.bg_fill = FIELD;
        w.inactive.bg_stroke = Stroke::new(1.0, TRACK);
        w.hovered.bg_stroke = Stroke::new(1.0, LABEL);
        ui.add_enabled(blocked.is_none(), egui::Checkbox::new(on, RichText::new(label).font(theme::body()).color(TEXT)))
    });
    focus_ring_wide(ui, &r.inner);
    explain(r.inner, tip, blocked)
}

// ---- Buttons --------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// The step to take. At most one per panel or dialog.
    Primary,
    Secondary,
    /// No fill until hovered: reset, clear, remove.
    Quiet,
}

/// Text button. `width` 0 fits the text; a wider button is also taller. `blocked` disables it and
/// says why.
pub fn button(ui: &mut Ui, kind: Kind, text: &str, width: f32, tip: &str, blocked: Option<&str>) -> Response {
    let r = ui.scope(|ui| {
        let (rest, hover, color) = match kind {
            Kind::Primary if blocked.is_none() => (ACCENT, ACCENT_HOVER, Color32::WHITE),
            Kind::Quiet => (Color32::TRANSPARENT, HOVER, LABEL),
            _ => (BUTTON, HOVER, TEXT),
        };
        let w = &mut ui.visuals_mut().widgets;
        w.inactive.weak_bg_fill = rest;
        w.hovered.weak_bg_fill = hover;
        w.active.weak_bg_fill = hover;
        if kind == Kind::Quiet {
            ui.spacing_mut().button_padding.x = 8.0;
        }
        let height = if kind == Kind::Primary || width > 0.0 { 32.0 } else { 28.0 };
        let text = RichText::new(text).font(theme::heading()).color(color);
        // The growing space on both sides centers the text.
        let b = egui::Button::new((egui::Atom::grow(), text, egui::Atom::grow())).gap(0.0).min_size(Vec2::new(width, height));
        ui.add_enabled(blocked.is_none(), b)
    });
    focus_ring(ui, &r.inner);
    explain(r.inner, tip, blocked)
}

fn icon_cell(ui: &mut Ui, icon: &str, tip: &str, on: bool, blocked: Option<&str>, size: f32, icon_size: f32) -> Response {
    sensing_icon(ui, icon, tip, on, blocked, size, icon_size, Sense::click())
}

#[allow(clippy::too_many_arguments)]
fn sensing_icon(ui: &mut Ui, icon: &str, tip: &str, on: bool, blocked: Option<&str>, size: f32, icon_size: f32, sense: Sense) -> Response {
    let r = pressable(ui, Vec2::splat(size), sense, blocked);
    r.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::Button, blocked.is_none(), name_of(tip));
        info.selected = on.then_some(true);
        info
    });
    let hover = r.hovered() && blocked.is_none();
    if on || hover {
        ui.painter().rect_filled(r.rect, CornerRadius::same(R_CONTROL), HOVER);
    }
    let color = match () {
        _ if blocked.is_some() => OFF,
        _ if on || hover => Color32::WHITE,
        _ => LABEL,
    };
    ui.painter().text(r.rect.center(), Align2::CENTER_CENTER, icon, theme::icon(icon_size), color);
    focus_ring(ui, &r);
    explain(r, tip, blocked)
}

/// Icon button in a panel. The tooltip starts with the button's name.
pub fn icon_button(ui: &mut Ui, icon: &str, tip: &str, on: bool, blocked: Option<&str>) -> Response {
    icon_cell(ui, icon, tip, on, blocked, 32.0, ICON)
}

/// Icon button that acts while it is held down, with the mouse or Space. Returns whether it is held.
pub fn hold_button(ui: &mut Ui, icon: &str, tip: &str, on: bool, blocked: Option<&str>) -> bool {
    // A press that only senses clicks ends after a moment or when the pointer moves.
    let r = sensing_icon(ui, icon, tip, on, blocked, 32.0, ICON, Sense::click_and_drag());
    let (focused, space) = ui.input(|i| (i.focused, i.key_down(egui::Key::Space)));
    blocked.is_none() && focused && (r.is_pointer_button_down_on() || (r.has_focus() && space))
}

/// Icon at the end of a row, as high as the row.
pub fn row_icon(ui: &mut Ui, icon: &str, tip: &str) -> Response {
    icon_cell(ui, icon, tip, false, None, 28.0, ICON)
}

/// Icon button in the top bar and the footer.
pub fn bar_icon(ui: &mut Ui, icon: &str, tip: &str, on: bool, blocked: Option<&str>) -> Response {
    icon_cell(ui, icon, tip, on, blocked, 32.0, BAR_ICON)
}

/// Tool in the icon strip, with an optional dot. `state` completes the accessible name.
pub fn strip_icon(ui: &mut Ui, icon: &str, name: &str, on: bool, dot: Option<Color32>, state: &str, blocked: Option<&str>) -> Response {
    let r = icon_cell(ui, icon, name, on, blocked, 36.0, 21.0);
    if !state.is_empty() {
        r.widget_info(|| WidgetInfo { selected: on.then_some(true), ..WidgetInfo::labeled(Role::Button, blocked.is_none(), format!("{name}, {state}")) });
    }
    if let Some(color) = dot {
        ui.painter().circle(r.rect.right_top() + Vec2::new(-8.0, 8.0), 4.0, color, Stroke::new(1.5, theme::CHROME));
    }
    r
}

/// The Save button with its options arrow. Returns both.
pub fn split_button(ui: &mut Ui, text: &str, tip: &str, blocked: Option<&str>, more: &str, more_blocked: Option<&str>) -> (Response, Response) {
    let r = R_CONTROL;
    let part = |ui: &mut Ui, text: &str, width: f32, corners: CornerRadius, blocked: Option<&str>| {
        ui.scope(|ui| {
            let v = &mut ui.visuals_mut().widgets;
            v.inactive.weak_bg_fill = if blocked.is_none() { ACCENT } else { BUTTON };
            v.hovered.weak_bg_fill = ACCENT_HOVER;
            v.active.weak_bg_fill = ACCENT_HOVER;
            ui.spacing_mut().button_padding.x = if width < 30.0 { 5.0 } else { 14.0 };
            let color = if blocked.is_none() { Color32::WHITE } else { TEXT };
            let b = egui::Button::new(RichText::new(text).font(theme::heading()).color(color)).corner_radius(corners).min_size(Vec2::new(width, 28.0));
            ui.add_enabled(blocked.is_none(), b)
        })
        .inner
    };
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 1.0;
        // The bar runs from right to left.
        let arrow = part(ui, ic::CARET_DOWN, 26.0, CornerRadius { nw: 0, sw: 0, ne: r, se: r }, blocked.or(more_blocked));
        let arrow = if more_blocked.is_none() && blocked.is_some() {
            // Options stay reachable while there is nothing to save.
            let live = ui.interact(arrow.rect, arrow.id.with("live"), Sense::click());
            if live.hovered() {
                ui.painter().rect_filled(live.rect, CornerRadius { nw: 0, sw: 0, ne: r, se: r }, HOVER);
            }
            ui.painter().text(live.rect.center(), Align2::CENTER_CENTER, ic::CARET_DOWN, theme::heading(), TEXT);
            live
        } else {
            arrow
        };
        arrow.widget_info(|| WidgetInfo::labeled(Role::Button, more_blocked.is_none(), more));
        focus_ring(ui, &arrow);
        let save = part(ui, text, 60.0, CornerRadius { nw: r, sw: r, ne: 0, se: 0 }, blocked);
        focus_ring(ui, &save);
        (explain(save, tip, blocked), explain(arrow, more, more_blocked))
    })
    .inner
}

/// File name in the top bar; the tooltip has the full name.
pub fn bar_name(ui: &mut Ui, short: &str, full: &str) {
    let r = ui.add(egui::Label::new(RichText::new(short).font(theme::body()).color(TEXT)).truncate());
    if short != full {
        r.on_hover_text(full);
    }
}

/// State in the bars: position in the folder, heading, save mode.
pub fn bar_text(ui: &mut Ui, text: &str) {
    if !text.is_empty() {
        ui.label(RichText::new(text).font(theme::small()).color(DIM));
    }
}

pub fn bar_line(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(9.0, 20.0), Sense::hover());
    ui.painter().vline(r.center().x, r.y_range(), Stroke::new(1.0, EDGE));
}

/// Popup below a button. Esc or a click outside closes it.
pub fn menu(button: &Response, width: f32, add: impl FnOnce(&mut Ui)) {
    popup(button, egui::RectAlign::BOTTOM_END, width, 14, add);
}

fn popup(button: &Response, align: egui::RectAlign, width: f32, margin: i8, add: impl FnOnce(&mut Ui)) {
    egui::Popup::menu(button)
        .align(align)
        .gap(6.0)
        .width(width)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .frame(egui::Frame::new().fill(theme::CHROME).stroke(Stroke::new(1.0, EDGE)).corner_radius(theme::R_POPUP).inner_margin(margin))
        .show(|ui| {
            ui.set_width(width - 2.0 * margin as f32);
            ui.spacing_mut().item_spacing.y = 4.0;
            add(ui);
        });
}

pub fn menu_line(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 13.0), Sense::hover());
    ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0, EDGE));
}

/// An action in a menu. A click closes the menu.
pub fn menu_item(ui: &mut Ui, text: &str, blocked: Option<&str>) -> bool {
    let r = pressable(ui, Vec2::new(ui.available_width(), 28.0), Sense::click(), blocked);
    r.widget_info(|| WidgetInfo::labeled(Role::MenuItem, blocked.is_none(), text));
    let hover = r.hovered() && blocked.is_none();
    if hover {
        ui.painter().rect_filled(r.rect.expand2(Vec2::new(8.0, 0.0)), CornerRadius::same(R_CONTROL), HOVER);
    }
    let color = if blocked.is_some() { OFF } else { TEXT };
    ui.painter().text(r.rect.left_center(), Align2::LEFT_CENTER, text, theme::body(), color);
    focus_ring_wide(ui, &r);
    let clicked = explain(r, "", blocked).clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// One of two or three long choices below each other, with an optional value on the right.
pub fn radio(ui: &mut Ui, on: bool, label: &str, value: &str, tip: &str, blocked: Option<&str>) -> bool {
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        let v = &mut ui.visuals_mut().widgets;
        v.inactive.bg_fill = FIELD;
        v.inactive.bg_stroke = Stroke::new(1.0, TRACK);
        v.hovered.bg_stroke = Stroke::new(1.0, LABEL);
        let r = ui.add_enabled(blocked.is_none(), egui::RadioButton::new(on, RichText::new(label).font(theme::body()).color(TEXT)));
        focus_ring_wide(ui, &r);
        clicked = explain(r, tip, blocked).clicked();
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| bar_text(ui, value));
    });
    clicked
}

pub fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(theme::heading()).color(TEXT));
}

/// Short line between two groups in the icon strip.
pub fn strip_line(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(26.0, 9.0), Sense::hover());
    ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0, EDGE));
}

// ---- Panel structure ------------------------------------------------------------------------------

fn first_section() -> egui::Id {
    egui::Id::unique("widgets-first-section")
}

/// Panel title with icon buttons on the right (`right` runs from right to left).
pub fn header(ui: &mut Ui, title: &str, right: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(32.0);
        ui.label(RichText::new(title).font(theme::title()).color(TEXT));
        right_side(ui, 8.0, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            right(ui);
        });
    });
    ui.data_mut(|d| d.insert_temp(first_section(), true));
}

/// The line between two sections, over the full width of the panel.
pub fn line(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(r.x_range().expand(MARGIN), r.center().y, Stroke::new(1.0, LINE));
}

fn section_line(ui: &mut Ui) {
    let first = ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or(first_section(), false), false));
    let gap = 14.0 - ui.spacing().item_spacing.y;
    if !first {
        ui.add_space(gap);
        line(ui);
        ui.add_space(gap);
    }
}

/// A group of controls, separated from the one before by a line.
pub fn section(ui: &mut Ui, title: Option<&str>, add: impl FnOnce(&mut Ui)) {
    section_line(ui);
    if let Some(t) = title {
        heading(ui, t);
    }
    add(ui);
}

/// A section for rarely used controls, opened and closed by its title.
pub fn fold_section(ui: &mut Ui, open: &mut bool, title: &str, add: impl FnOnce(&mut Ui)) {
    section_line(ui);
    let r = ui.allocate_response(Vec2::new(ui.available_width(), 24.0), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::DisclosureTriangle, true, *open, title));
    let color = if r.hovered() { Color32::WHITE } else { TEXT };
    ui.painter().text(r.rect.left_center(), Align2::LEFT_CENTER, title, theme::heading(), color);
    let caret = if *open { ic::CARET_DOWN } else { ic::CARET_RIGHT };
    ui.painter().text(r.rect.right_center(), Align2::RIGHT_CENTER, caret, theme::icon(ICON), LABEL);
    focus_ring(ui, &r);
    if r.clicked() {
        *open = !*open;
    }
    if *open {
        add(ui);
    }
}

/// A label with `right` at the end of the line (laid out from right to left).
pub fn row(ui: &mut Ui, label: &str, right: impl FnOnce(&mut Ui)) {
    tip_row(ui, label, "", right);
}

fn tip_row(ui: &mut Ui, label: &str, tip: &str, right: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        explain(ui.label(RichText::new(label).font(theme::body()).color(LABEL)), tip, None);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            right(ui);
        });
    });
}

/// The value in a row. If it does not fit, it is shortened and its tooltip has all of it.
pub fn value(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).font(theme::body()).color(TEXT)).truncate());
}

/// A fact: label left, value right.
pub fn value_row(ui: &mut Ui, label: &str, text: &str) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        row(ui, label, |ui| value(ui, text));
    });
}

fn number<N: emath::Numeric>(ui: &mut Ui, label: &str, v: &mut N, range: RangeInclusive<f64>, unit: &str) {
    let decimals = if N::INTEGRAL { 0 } else { 1 };
    let r = ui.add(egui::DragValue::new(v).range(range.clone()).speed(0.5).fixed_decimals(decimals).suffix(unit));
    r.widget_info(|| WidgetInfo { label: Some(label.into()), ..WidgetInfo::drag_value(true, v.to_f64()) });
    clip::number_menu(&r, v, range, decimals);
    focus_ring(ui, &r);
}

/// A number to drag or type, for exact values without a useful slider range.
pub fn number_row<N: emath::Numeric>(ui: &mut Ui, label: &str, tip: &str, v: &mut N, range: RangeInclusive<f64>, unit: &str) {
    tip_row(ui, label, tip, |ui| number(ui, label, v, range, unit));
}

/// Like `number_row`, for a value that can be missing: the checkbox adds or removes it.
pub fn optional_row(ui: &mut Ui, label: &str, tip: &str, v: &mut Option<f64>, range: RangeInclusive<f64>, unit: &str) {
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        let mut on = v.is_some();
        if checkbox(ui, &mut on, label, tip, None).changed() {
            *v = on.then_some(0f64.clamp(*range.start(), *range.end()));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(x) = v {
                number(ui, label, x, range, unit);
            }
        });
    });
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    Ok,
    Warn,
    Bad,
}

/// Colored icon and plain text, with an optional second line that says what to do.
pub fn status(ui: &mut Ui, state: State, text: &str, detail: Option<&str>) {
    let (icon, color) = match state {
        State::Ok => (ic::CHECK_CIRCLE, OK),
        State::Warn => (ic::WARNING, WARN),
        State::Bad => (ic::WARNING_CIRCLE, BAD),
    };
    ui.horizontal_top(|ui| {
        ui.label(RichText::new(icon).font(theme::icon(ICON)).color(color));
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add(egui::Label::new(RichText::new(text).font(theme::body()).color(TEXT)).wrap());
            if let Some(d) = detail {
                ui.add(egui::Label::new(RichText::new(d).font(theme::small()).color(DIM)).wrap());
            }
        });
    });
}

/// One sentence for a consequence or an empty state (docs/DESIGN.md, section 1). Use it sparingly.
pub fn note(ui: &mut Ui, text: &str) {
    debug_assert!(text.chars().count() <= 60, "note is too long: {text}");
    ui.add(egui::Label::new(RichText::new(text).font(theme::small()).color(DIM)).wrap());
}

/// License text that has to be shown in full. Settings only.
pub fn credit(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).font(theme::small()).color(DIM)).wrap());
}

/// Running work: what happens, a bar, and Cancel. Returns true when Cancel was clicked.
pub fn progress(ui: &mut Ui, text: &str, fraction: Option<f32>, can_cancel: bool) -> bool {
    let mut cancel = false;
    // Cancel first, so that a long text is shortened instead of pushing it away.
    ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), 28.0), Layout::right_to_left(Align::Center), |ui| {
        if can_cancel {
            cancel = button(ui, Kind::Quiet, "Cancel", 0.0, "", None).clicked();
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.add(egui::Label::new(RichText::new(text).font(theme::body()).color(LABEL)).truncate());
        });
    });
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 4.0), Sense::hover());
    resp.widget_info(|| WidgetInfo { value: fraction.map(|f| f as f64), ..WidgetInfo::labeled(Role::ProgressIndicator, true, text) });
    ui.painter().rect_filled(r, CornerRadius::same(2), FIELD);
    let (from, to) = match fraction {
        Some(f) => (0.0, f.clamp(0.0, 1.0)),
        None => {
            ui.request_repaint();
            let t = (ui.input(|i| i.time) * 0.6).fract() as f32 * 1.3 - 0.3;
            (t.max(0.0), (t + 0.3).min(1.0))
        }
    };
    let bar = Rect::from_x_y_ranges(emath::lerp(r.x_range(), from)..=emath::lerp(r.x_range(), to), r.y_range());
    ui.painter().rect_filled(bar, CornerRadius::same(2), ACCENT);
    cancel
}

// ---- Windows and messages over the picture -------------------------------------------------------

/// A window in front of everything: title, content, `actions` last. Returns true when Esc was pressed.
pub fn dialog(ctx: &egui::Context, id: &str, title: &str, width: f32, add: impl FnOnce(&mut Ui)) -> bool {
    // Esc closes an open list first.
    let list_open = egui::Popup::is_any_open(ctx);
    let frame = egui::Frame::new().fill(theme::CHROME).stroke(Stroke::new(1.0, EDGE)).corner_radius(theme::R_POPUP).inner_margin(MARGIN);
    egui::Modal::new(egui::Id::unique(id)).frame(frame).show(ctx, |ui| {
        ui.set_width(width);
        ui.label(RichText::new(title).font(theme::title()).color(TEXT));
        ui.add_space(4.0);
        ui.data_mut(|d| d.insert_temp(first_section(), true));
        add(ui);
    });
    !list_open && ctx.input(|i| i.key_pressed(egui::Key::Escape))
}

/// Content of a dialog that can be taller than the window.
pub fn scroll(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let height = ui.content_rect().height() - 180.0;
    egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

/// The buttons at the bottom right of a dialog, laid out from right to left: the main one first.
pub fn actions(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.add_space(12.0);
    ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), add);
}

/// A sentence or two in a dialog.
pub fn text(ui: &mut Ui, text: &str) {
    // A section after a text gets its line.
    ui.data_mut(|d| d.insert_temp(first_section(), false));
    ui.add(egui::Label::new(RichText::new(text).font(theme::body()).color(LABEL)).wrap());
}

pub fn link(ui: &mut Ui, text: &str, url: &str) {
    ui.hyperlink_to(RichText::new(text).font(theme::body()), url);
}

/// Label left, text field right. `secret` hides what is typed.
pub fn text_row(ui: &mut Ui, label: &str, v: &mut String, secret: bool, hint: &str) {
    row(ui, label, |ui| {
        ui.visuals_mut().extreme_bg_color = FIELD;
        let field = egui::TextEdit::singleline(v).password(secret).hint_text(hint).font(theme::body()).desired_width(ui.available_width().min(260.0));
        let r = ui.add(field);
        r.widget_info(|| WidgetInfo { label: Some(label.into()), ..WidgetInfo::text_edit(true, "", if secret { "" } else { v.as_str() }, hint) });
        clip::text_menu(&r, v, secret);
        focus_ring(ui, &r);
    });
}

/// An entry of a list with a name to edit. Returns true when its remove icon was clicked.
pub fn name_row(ui: &mut Ui, v: &mut String, tip: &str) -> bool {
    let mut remove = false;
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            remove = row_icon(ui, ic::TRASH, "Remove").clicked();
            ui.visuals_mut().extreme_bg_color = FIELD;
            let r = ui.add(egui::TextEdit::singleline(v).font(theme::body()).desired_width(ui.available_width()));
            r.widget_info(|| WidgetInfo { label: Some("App name".into()), ..WidgetInfo::text_edit(true, "", v.as_str(), "") });
            clip::text_menu(&r, v, false);
            focus_ring(ui, &r);
            explain(r, tip, None);
        });
    });
    remove
}

/// Two numbers that belong together, such as width × height.
pub fn size_row(ui: &mut Ui, label: &str, a: &mut u32, b: &mut u32, range: RangeInclusive<f64>, unit: &str) {
    row(ui, label, |ui| {
        number(ui, "Height", b, range.clone(), unit);
        value(ui, "×");
        number(ui, "Width", a, range, unit);
    });
}

/// One step of a guide, with a button that opens its page. Returns true when it was clicked.
pub fn step(ui: &mut Ui, n: usize, what: &str, open: &str) -> bool {
    let mut clicked = false;
    ui.horizontal_top(|ui| {
        let room = ui.available_width() - 64.0;
        ui.allocate_ui_with_layout(Vec2::new(room, 28.0), Layout::left_to_right(Align::Center), |ui| {
            ui.set_width(room);
            ui.label(RichText::new(format!("{n}.")).font(theme::heading()).color(TEXT));
            text(ui, what);
        });
        clicked = button(ui, Kind::Quiet, "Open", 0.0, open, None).clicked();
    });
    clicked
}

/// Box over the picture for running work, centered on `at`.
pub fn float(ui: &mut Ui, at: Pos2, add: impl FnOnce(&mut Ui)) {
    let rect = Rect::from_center_size(at, Vec2::new(340.0, 64.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        let frame = egui::Frame::new().fill(theme::CHROME).stroke(Stroke::new(1.0, EDGE)).corner_radius(theme::R_POPUP);
        frame.inner_margin(egui::Margin::symmetric(16, 10)).show(ui, |ui| {
            ui.set_width(rect.width() - 32.0);
            add(ui);
        });
    });
}

/// Short message above the bottom edge of the picture. Errors can be clicked away; returns true then.
pub fn toast(ctx: &egui::Context, at: Pos2, text: &str, error: bool) -> bool {
    let area = egui::Area::new(egui::Id::unique("toast")).order(egui::Order::Foreground).pivot(Align2::CENTER_BOTTOM).fixed_pos(at);
    let shown = area.interactable(error).show(ctx, |ui| {
        let edge = if error { BAD } else { EDGE };
        let frame = egui::Frame::new().fill(theme::CHROME).stroke(Stroke::new(1.0, edge)).corner_radius(theme::R_POPUP);
        let r = frame.inner_margin(egui::Margin::symmetric(16, 10)).show(ui, |ui| {
            ui.set_max_width(440.0);
            ui.add(egui::Label::new(RichText::new(text).font(theme::body()).color(TEXT)).selectable(false).wrap());
        });
        error && ui.interact(r.response.rect, ui.scope_id().with("close"), Sense::CLICK).on_hover_text("Click to close").clicked()
    });
    shown.inner
}

/// Start screen: title, one line, the main button and what went wrong. Returns true on a click.
pub fn start(ui: &mut Ui, area: Rect, title: &str, line: &str, action: &str, error: Option<&str>) -> bool {
    let inner = Rect::from_center_size(area.center(), Vec2::new(320.0, 150.0));
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(Layout::top_down(Align::Center)));
    ui.label(RichText::new(title).font(theme::title()).color(TEXT));
    ui.label(RichText::new(line).font(theme::body()).color(DIM));
    ui.add_space(8.0);
    let clicked = button(&mut ui, Kind::Primary, action, 160.0, "", None).clicked();
    if let Some(e) = error {
        ui.add_space(8.0);
        status(&mut ui, State::Bad, e, None);
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{accesskit, Event, Key, Modifiers, PointerButton, RawInput};

    /// Files whose interface uses only shared widgets and theme constants (docs/DESIGN.md, section 4).
    const CONVERTED: &[(&str, &str)] =
        &[("shell.rs", include_str!("app/shell.rs")), ("retouch_ui.rs", include_str!("app/retouch_ui.rs")),
          ("view_ui.rs", include_str!("app/view_ui.rs")), ("level_ui.rs", include_str!("app/level_ui.rs")), ("color_ui.rs", include_str!("app/color_ui.rs")),
          ("meta_ui.rs", include_str!("app/meta_ui.rs")), ("street_ui.rs", include_str!("app/street_ui.rs")), ("info_ui.rs", include_str!("app/info_ui.rs")),
          ("export_ui.rs", include_str!("app/export_ui.rs")), ("raw_ui.rs", include_str!("app/raw_ui.rs")), ("stitch_ui.rs", include_str!("app/stitch_ui.rs")),
          ("open_in_ui.rs", include_str!("app/open_in_ui.rs"))];

    #[test]
    fn converted_files_do_not_style_by_hand() {
        for (name, src) in CONVERTED {
            let code = src.split("#[cfg(test)]").next().unwrap();
            for banned in [
                "RichText", "Color32::from_rgb(", "FontId::", "egui::Slider", "egui::Button", "corner_radius(", ".small_button(",
            ] {
                assert!(!code.contains(banned), "{name} uses {banned}; add a widget to src/widgets.rs instead");
            }
        }
        // The viewer paints over the picture, with the fonts and colors of the theme.
        for banned in ["RichText", "Color32::from_rgb(", "FontId", "egui::Slider", "egui::Button"] {
            assert!(!include_str!("app.rs").contains(banned), "app.rs uses {banned}");
        }
    }

    /// Draws a small interface frame by frame and finds its controls by accessible name.
    struct Rig {
        ctx: egui::Context,
        time: f64,
        nodes: Vec<(Role, String, Rect)>,
    }

    impl Rig {
        fn new() -> Rig {
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            ctx.enable_accesskit();
            Rig { ctx, time: 0.0, nodes: Vec::new() }
        }

        fn frame(&mut self, events: Vec<Event>, ui: &mut dyn FnMut(&mut Ui)) {
            self.time += 0.02;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(240.0, 600.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let mut out = self.ctx.run_ui(input, |u| ui(u));
            if let Some(update) = out.platform_output.accesskit_update.take() {
                self.nodes = update
                    .nodes
                    .iter()
                    .filter_map(|(_, n)| {
                        let b = n.bounds()?;
                        let name = n.label().or(n.value()).unwrap_or_default().to_owned();
                        Some((n.role(), name, Rect::from_min_max(Pos2::new(b.x0 as f32, b.y0 as f32), Pos2::new(b.x1 as f32, b.y1 as f32))))
                    })
                    .collect();
            }
            out.drop_without_applying_deltas();
        }

        fn rect(&self, role: accesskit::Role, name: &str) -> Rect {
            let found = self.nodes.iter().find(|(r, n, _)| *r == role && n == name);
            found.unwrap_or_else(|| panic!("no {role:?} named {name:?} in {:?}", self.nodes)).2
        }

        fn click(&mut self, at: Pos2, times: usize, ui: &mut dyn FnMut(&mut Ui)) {
            self.frame(vec![Event::PointerMoved(at)], ui);
            for _ in 0..times {
                for pressed in [true, false] {
                    self.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }], ui);
                }
            }
        }
    }

    #[test]
    fn values_show_sign_and_unit() {
        assert_eq!(format_value(3.0, 0, "°", true), "+3°");
        assert_eq!(format_value(-28.0, 0, "°", true), "−28°");
        assert_eq!(format_value(0.0, 0, "°", true), "0°");
        assert_eq!(format_value(-0.04, 1, "°", true), "0.0°");
        assert_eq!(format_value(44.0, 0, " px", false), "44 px");
    }

    #[test]
    fn typed_values_are_understood() {
        assert_eq!(parse_value("−28°"), Some(-28.0));
        assert_eq!(parse_value("+1,5"), Some(1.5));
        assert_eq!(parse_value("44 px"), Some(44.0));
        assert_eq!(parse_value("abc"), None);
    }

    fn size_slider(v: &mut f32) -> impl FnMut(&mut Ui) + '_ {
        |ui| {
            SliderRow::new("Size", 0.0..=100.0).default(14.0).show(ui, v);
        }
    }

    #[test]
    fn widgets_stay_within_their_width() {
        let (mut rig, mut v, mut width) = (Rig::new(), 5.0, Vec::new());
        rig.frame(vec![], &mut |ui| {
            let max = ui.max_rect().right();
            let mut check = |name: &str, add: &mut dyn FnMut(&mut Ui)| {
                let r = ui.scope(|ui| add(ui)).response.rect;
                width.push((name.to_string(), r.right(), max));
            };
            let cells = [1, 2, 3].map(|value| Choice { value, label: "One", icon: ic::EYE, tip: "", blocked: None });
            check("header", &mut |ui| header(ui, "Title", |ui| {
                icon_button(ui, ic::TRASH, "Clear", false, None);
            }));
            check("slider", &mut |ui| {
                SliderRow::new("Size", 0.0..=10.0).show(ui, &mut v);
            });
            check("segmented", &mut |ui| {
                segmented(ui, 1, &cells);
            });
            check("tiles", &mut |ui| {
                tiles(ui, Some(1), &cells);
            });
            check("progress", &mut |ui| {
                progress(ui, "Waiting for you to allow access in the browser…", None, true);
            });
        });
        for (name, w, max) in width {
            assert!(w <= max + 0.1, "{name} reaches {w}, the panel ends at {max}");
        }
    }

    #[test]
    fn a_name_row_can_be_removed() {
        let (mut rig, mut name, mut removed) = (Rig::new(), String::from("Editor"), false);
        let mut ui = |ui: &mut Ui| removed |= name_row(ui, &mut name, "C:\\edit.exe");
        rig.frame(vec![], &mut ui);
        rig.rect(accesskit::Role::TextInput, "App name");
        let at = rig.rect(accesskit::Role::Button, "Remove").center();
        rig.click(at, 1, &mut ui);
        assert!(removed);
    }

    #[test]
    fn double_click_on_a_slider_restores_its_default() {
        let (mut rig, mut v) = (Rig::new(), 60.0);
        let mut ui = size_slider(&mut v);
        rig.frame(vec![], &mut ui);
        let at = rig.rect(accesskit::Role::Slider, "Size").center() + Vec2::new(20.0, 0.0);
        rig.click(at, 2, &mut ui);
        drop(ui);
        assert_eq!(v, 14.0);
    }

    #[test]
    fn dragging_a_slider_changes_its_value() {
        let (mut rig, mut v) = (Rig::new(), 60.0);
        let mut ui = size_slider(&mut v);
        rig.frame(vec![], &mut ui);
        let r = rig.rect(accesskit::Role::Slider, "Size");
        rig.click(r.right_center() - Vec2::new(1.0, 0.0), 1, &mut ui);
        drop(ui);
        assert_eq!(v, 100.0);
    }

    #[test]
    fn double_click_on_the_label_restores_the_default() {
        let (mut rig, mut v) = (Rig::new(), 60.0);
        let mut ui = size_slider(&mut v);
        rig.frame(vec![], &mut ui);
        let at = rig.rect(accesskit::Role::Label, "Size").center();
        rig.click(at, 2, &mut ui);
        drop(ui);
        assert_eq!(v, 14.0);
    }

    #[test]
    fn typed_value_is_clamped_to_the_range() {
        let (mut rig, mut v) = (Rig::new(), 60.0);
        let mut ui = size_slider(&mut v);
        rig.frame(vec![], &mut ui);
        let at = rig.rect(accesskit::Role::SpinButton, "Size").center();
        rig.click(at, 1, &mut ui);
        rig.frame(vec![], &mut ui);
        rig.frame(vec![Event::Text("999".into())], &mut ui);
        let enter = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        rig.frame(vec![enter(true)], &mut ui);
        rig.frame(vec![enter(false)], &mut ui);
        drop(ui);
        assert_eq!(v, 100.0);
    }

    #[test]
    fn blocked_button_ignores_clicks() {
        for (blocked, expected) in [(None, 1), (Some("Why"), 0)] {
            let (mut rig, mut clicks) = (Rig::new(), 0);
            let mut ui = |ui: &mut Ui| clicks += button(ui, Kind::Primary, "Go", 0.0, "", blocked).clicked() as i32;
            rig.frame(vec![], &mut ui);
            let at = rig.rect(accesskit::Role::Button, "Go").center();
            rig.click(at, 1, &mut ui);
            assert_eq!(clicks, expected);
        }
    }

    #[test]
    fn blocked_choice_is_not_returned() {
        let items = [
            Choice { value: 1, label: "One", icon: "", tip: "", blocked: None },
            Choice { value: 2, label: "Two", icon: "", tip: "", blocked: Some("Why") },
            Choice { value: 3, label: "Three", icon: "", tip: "", blocked: None },
        ];
        for (name, expected) in [("Two", None), ("Three", Some(3))] {
            let (mut rig, mut got) = (Rig::new(), None);
            let mut ui = |ui: &mut Ui| got = segmented(ui, 1, &items).or(got);
            rig.frame(vec![], &mut ui);
            let at = rig.rect(accesskit::Role::RadioButton, name).center();
            rig.click(at, 1, &mut ui);
            assert_eq!(got, expected, "{name}");
        }
    }

    #[test]
    fn a_choice_in_the_footer_drop_down_is_returned() {
        let items = [("Free", None), ("1:1", Some(1.0)), ("16:9", Some(16.0 / 9.0))].map(|(label, ratio)| Ratio { value: label, label, ratio });
        for (blocked, expected) in [(None, Some("16:9")), (Some("Why"), None)] {
            let (mut rig, mut got) = (Rig::new(), None);
            let mut ui = |ui: &mut Ui| got = bar_ratio(ui, "Aspect ratio", "Free", &items, blocked).or(got);
            rig.frame(vec![], &mut ui);
            let at = rig.rect(accesskit::Role::ComboBox, "Aspect ratio").center();
            rig.click(at, 1, &mut ui);
            rig.frame(vec![], &mut ui);
            if blocked.is_none() {
                let at = rig.rect(accesskit::Role::RadioButton, "16:9").center();
                rig.click(at, 1, &mut ui);
            }
            assert_eq!(got, expected);
        }
    }

    #[test]
    fn four_tiles_fit_the_panel_width() {
        let names = ["Move", "Brush", "Eraser", "Clone"];
        let items = names.map(|label| Choice { value: label, label, icon: "", tip: "", blocked: None });
        let mut rig = Rig::new();
        rig.frame(vec![], &mut |ui| {
            tiles(ui, Some("Move"), &items);
        });
        let rects = names.map(|n| rig.rect(accesskit::Role::RadioButton, n));
        assert!(rects.windows(2).all(|r| r[0].right() < r[1].left() && r[0].top() == r[1].top()), "{rects:?}");
        assert!(rects[0].left() >= 0.0 && rects[3].right() <= 240.0, "{rects:?}");
    }

    #[test]
    fn icon_button_name_drops_the_shortcut() {
        let mut rig = Rig::new();
        rig.frame(vec![], &mut |ui| {
            icon_button(ui, "x", "Undo (Ctrl+Z)", false, None);
        });
        rig.rect(accesskit::Role::Button, "Undo");
    }

    #[test]
    fn dialog_reports_esc_and_its_buttons() {
        let mut rig = Rig::new();
        let (mut esc, mut clicked) = (false, false);
        let mut ui = |ui: &mut Ui| {
            esc |= dialog(ui.ctx(), "d", "Export", 200.0, |ui| actions(ui, |ui| clicked |= button(ui, Kind::Primary, "Export", 0.0, "", None).clicked()));
        };
        rig.frame(vec![], &mut ui);
        rig.frame(vec![], &mut ui);
        let at = rig.rect(Role::Button, "Export").center();
        rig.click(at, 1, &mut ui);
        let key = Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        rig.frame(vec![key], &mut ui);
        assert!(clicked && esc);
    }

    #[test]
    fn only_an_error_can_be_clicked_away() {
        for error in [true, false] {
            let mut rig = Rig::new();
            let mut closed = false;
            let at = Pos2::new(120.0, 500.0);
            let mut ui = |ui: &mut Ui| closed |= toast(ui.ctx(), at, "Could not save", error);
            rig.frame(vec![], &mut ui);
            rig.frame(vec![], &mut ui);
            rig.click(at - Vec2::new(0.0, 12.0), 1, &mut ui);
            assert_eq!(closed, error);
        }
    }

    #[test]
    fn unlike_a_note_a_long_error_wraps_inside_its_width() {
        let mut rig = Rig::new();
        let mut size = Vec2::ZERO;
        let mut ui = |ui: &mut Ui| {
            ui.set_width(240.0);
            size = ui.scope(|ui| status(ui, State::Bad, &"The disk is full. ".repeat(12), None)).response.rect.size();
        };
        rig.frame(vec![], &mut ui);
        rig.frame(vec![], &mut ui);
        assert!(size.x <= 240.5 && size.y > 40.0, "{size:?}");
    }

    #[test]
    fn a_slider_label_is_no_keyboard_stop() {
        let mut rig = Rig::new();
        let mut v = 0.0;
        let mut ui = |ui: &mut Ui| {
            SliderRow::new("Tilt", -45.0..=45.0).show(ui, &mut v);
        };
        rig.frame(vec![], &mut ui);
        let tab = Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        rig.frame(vec![tab], &mut ui);
        rig.frame(vec![], &mut ui);
        let focused = rig.ctx.memory(|m| m.focused()).and_then(|id| rig.ctx.read_response(id)).expect("focus").rect;
        assert!(focused.center().x > 120.0, "focus is on the label at {focused:?}");
    }

    #[test]
    fn a_hold_button_stays_on_until_it_is_released() {
        let (mut rig, mut held) = (Rig::new(), false);
        let mut ui = |ui: &mut Ui| held = hold_button(ui, ic::EYE, "Hold to compare", false, None);
        rig.frame(vec![], &mut ui);
        let at = rig.rect(Role::Button, "Hold to compare").center();
        let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        rig.frame(vec![Event::PointerMoved(at)], &mut ui);
        rig.frame(vec![press(true)], &mut ui);
        for i in 0..150 {
            // Three seconds, with a hand that is not quite still.
            rig.frame(vec![Event::PointerMoved(at + Vec2::new((i % 12) as f32, 0.0))], &mut ui);
        }
        assert!(held_now(&mut rig, at), "the comparison ended while the button was held");
        let mut ui = |ui: &mut Ui| held = hold_button(ui, ic::EYE, "Hold to compare", false, None);
        rig.frame(vec![press(false)], &mut ui);
        rig.frame(vec![], &mut ui);
        assert!(!held);
    }

    fn held_now(rig: &mut Rig, at: Pos2) -> bool {
        let mut held = false;
        rig.frame(vec![Event::PointerMoved(at)], &mut |ui| held = hold_button(ui, ic::EYE, "Hold to compare", false, None));
        held
    }
}
