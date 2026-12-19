//! Clipboard support for input fields.
//!
//! Keyboard shortcuts (Ctrl+C / Ctrl+X / Ctrl+V / Ctrl+A) come from egui with the system clipboard
//! (eframe "clipboard" feature). These helpers add the right-click menus Windows users expect:
//! Cut / Copy / Paste / Select all on text fields, Copy value / Paste value on number fields.

use eframe::egui::{self, emath::Numeric, Response};
use egui::text::{CCursor, CCursorRange};
use egui::text_edit::TextEditState;
use regex::Regex;
use std::ops::RangeInclusive;
use std::sync::OnceLock;

/// Text on the system clipboard, if any.
pub fn read() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok()
}

fn byte_at(s: &str, char_idx: usize) -> usize {
    s.char_indices().nth(char_idx).map(|(b, _)| b).unwrap_or(s.len())
}

/// Replace chars `a..b` of `text` with `with` (single line: line breaks become spaces).
fn splice(text: &mut String, a: usize, b: usize, with: &str) -> usize {
    let with = with.trim_end_matches(['\r', '\n']).replace("\r\n", " ").replace(['\r', '\n'], " ");
    let (ba, bb) = (byte_at(text, a), byte_at(text, b));
    text.replace_range(ba..bb, &with);
    a + with.chars().count()
}

fn set_selection(ctx: &egui::Context, id: egui::Id, a: usize, b: usize) {
    let mut state = TextEditState::load(ctx, id).unwrap_or_default();
    state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(a), CCursor::new(b))));
    state.store(ctx, id);
    ctx.memory_mut(|m| m.request_focus(id));
}

fn item(ui: &mut egui::Ui, enabled: bool, label: &str, shortcut: &str) -> bool {
    ui.add_enabled(enabled, egui::Button::new(label).shortcut_text(shortcut)).clicked()
}

/// Right-click menu for a single-line `TextEdit` response. `secret` fields only offer Paste and Select all.
/// Returns true if `text` changed.
pub fn text_menu(resp: &Response, text: &mut String, secret: bool) -> bool {
    let ctx = resp.ctx.clone();
    let id = resp.id;
    let mut changed = false;
    resp.context_menu(|ui| {
        ui.set_min_width(150.0);
        let n = text.chars().count();
        let (a, b) = TextEditState::load(&ctx, id)
            .and_then(|s| s.cursor.char_range())
            .map(|r| {
                let r = r.as_sorted_char_range();
                (r.start.0.min(n), r.end.0.min(n))
            })
            .unwrap_or((n, n));
        let selected: String = text.chars().skip(a).take(b - a).collect();
        let has_sel = a < b;
        if !secret {
            if item(ui, has_sel, "Cut", "Ctrl+X") {
                ctx.copy_text(selected.clone());
                let at = splice(text, a, b, "");
                set_selection(&ctx, id, at, at);
                changed = true;
            }
            if item(ui, has_sel, "Copy", "Ctrl+C") {
                ctx.copy_text(selected.clone());
            }
        }
        let clip = read().filter(|s| !s.is_empty());
        if item(ui, clip.is_some(), "Paste", "Ctrl+V") {
            if let Some(c) = clip {
                let at = splice(text, a, b, &c);
                set_selection(&ctx, id, at, at);
                changed = true;
            }
        }
        ui.separator();
        if item(ui, n > 0, "Select all", "Ctrl+A") {
            set_selection(&ctx, id, 0, n);
        }
    });
    changed
}

/// First number in `s`, accepting a decimal comma and units ("12,5°", "4000 px", "-3.2").
pub fn parse_number(s: &str) -> Option<f64> {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = R.get_or_init(|| Regex::new(r"[-−]?\d+(?:[.,]\d+)?").unwrap());
    let m = r.find(s.trim())?;
    m.as_str().replace('−', "-").replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Right-click menu for a number field (DragValue or Slider): Copy value / Paste value.
/// The pasted number is clamped to `range`. Returns true if `v` changed.
pub fn number_menu<T: Numeric>(resp: &Response, v: &mut T, range: RangeInclusive<f64>, decimals: usize) -> bool {
    let ctx = resp.ctx.clone();
    let mut changed = false;
    resp.context_menu(|ui| {
        ui.set_min_width(150.0);
        let cur = v.to_f64();
        if item(ui, true, "Copy value", "") {
            ctx.copy_text(format!("{cur:.decimals$}"));
        }
        let pasted = read().and_then(|s| parse_number(&s));
        let label = match pasted {
            Some(p) => format!("Paste {p:.decimals$}", p = p.clamp(*range.start(), *range.end())),
            None => "Paste value".to_string(),
        };
        if item(ui, pasted.is_some(), &label, "") {
            if let Some(p) = pasted {
                let p = p.clamp(*range.start(), *range.end());
                let p = if T::INTEGRAL { p.round() } else { p };
                *v = T::from_f64(p);
                changed = true;
            }
        }
        ui.separator();
        ui.label(egui::RichText::new("Or click the field and use Ctrl+C / Ctrl+V").size(11.5).weak());
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_from_clipboard_text() {
        assert_eq!(parse_number("12,5°"), Some(12.5));
        assert_eq!(parse_number(" 4000 px"), Some(4000.0));
        assert_eq!(parse_number("−3.25"), Some(-3.25));
        assert_eq!(parse_number("heading: 271"), Some(271.0));
        assert_eq!(parse_number("none"), None);
    }

    #[test]
    fn splice_replaces_selection_by_chars() {
        let mut s = "Pano°360.jpg".to_string();
        let at = splice(&mut s, 4, 8, "-x\r\n");
        assert_eq!(s, "Pano-x.jpg");
        assert_eq!(at, 6);
    }
}
