//! Small reusable controls with a clear "this is clickable" look:
//! a segmented control (tabs / modes) and painted icon buttons.

use crate::icons::{self, Icon};
use crate::theme;
use eframe::egui::{self, Color32, Rect, Sense, Stroke, Ui, pos2, vec2};

/// One segment: optional icon, text, and optional trailing marker
/// (an icon + optional text in a colour, e.g. a note icon or a PR number).
pub struct Seg {
    pub icon: Option<Icon>,
    /// A painted glyph instead of an octicon (e.g. the diff layouts).
    pub glyph: Option<Glyph>,
    pub text: String,
    pub marks: Vec<(Icon, Option<String>, Color32)>,
    pub tip: String,
}

impl Seg {
    pub fn new(icon: Option<Icon>, text: impl Into<String>) -> Self {
        Seg { icon, glyph: None, text: text.into(), marks: vec![], tip: String::new() }
    }
    /// An icon-only segment drawn with `glyph`.
    pub fn glyph(glyph: Glyph) -> Self {
        Seg { icon: None, glyph: Some(glyph), text: String::new(), marks: vec![], tip: String::new() }
    }
    pub fn mark(mut self, icon: Icon, text: Option<String>, color: Color32) -> Self {
        self.marks.push((icon, text, color));
        self
    }
    pub fn tip(mut self, tip: impl Into<String>) -> Self {
        self.tip = tip.into();
        self
    }
}

/// A row of segments in a rounded track; the selected one is filled.
/// Returns the index clicked this frame.
pub fn segmented(ui: &mut Ui, segs: &[Seg], selected: Option<usize>) -> Option<usize> {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let isz = (font.size + 1.0).round();
    let h = ui.spacing().interact_size.y + 2.0;
    let pad = 9.0;
    let gap = 5.0;
    // measure
    let widths: Vec<f32> = segs
        .iter()
        .map(|s| {
            let tw = if s.text.is_empty() { 0.0 } else { ui.painter().layout_no_wrap(s.text.clone(), font.clone(), theme::TEXT()).size().x };
            let mut w = pad * 2.0 + tw;
            if s.icon.is_some() || s.glyph.is_some() {
                w += isz + if tw > 0.0 { gap } else { 0.0 };
            }
            for (_, t, _) in &s.marks {
                w += gap + isz;
                if let Some(t) = t {
                    w += 2.0 + ui.painter().layout_no_wrap(t.clone(), font.clone(), theme::TEXT()).size().x;
                }
            }
            w
        })
        .collect();
    let total = widths.iter().sum::<f32>() + 4.0;
    let (track, _) = ui.allocate_exact_size(vec2(total, h), Sense::hover());
    let p = ui.painter();
    p.rect_filled(track, 7.0, theme::BG_DARK());
    p.rect_stroke(track, 7.0, Stroke::new(1.0, theme::HOVER()), egui::StrokeKind::Inside);
    let mut x = track.left() + 2.0;
    let mut clicked = None;
    for (i, (s, w)) in segs.iter().zip(&widths).enumerate() {
        let r = Rect::from_min_size(pos2(x, track.top() + 2.0), vec2(*w, h - 4.0));
        let resp = ui.interact(r, ui.scope_id().with(("seg", i, &s.text)), Sense::click());
        let on = selected == Some(i);
        let p = ui.painter();
        if on {
            p.rect_filled(r, 5.0, theme::SELECTED());
        } else if resp.hovered() {
            p.rect_filled(r, 5.0, theme::HOVER());
        }
        let color = if on || resp.hovered() { theme::TEXT() } else { theme::TEXT_DIM() };
        let mut cx = r.left() + pad;
        let cy = r.center().y;
        if let Some(ic) = s.icon {
            icons::paint(p, ic, Rect::from_center_size(pos2(cx + isz / 2.0, cy), vec2(isz, isz)), color);
            cx += isz + gap;
        } else if let Some(g) = s.glyph {
            paint_glyph(p, g, Rect::from_center_size(pos2(cx + isz / 2.0, cy), vec2(isz, isz)), color);
            cx += isz + gap;
        }
        let g = p.layout_no_wrap(s.text.clone(), font.clone(), color);
        let gw = g.size().x;
        p.galley(pos2(cx, cy - g.size().y / 2.0), g, color);
        cx += gw;
        for (ic, t, c) in &s.marks {
            cx += gap;
            icons::paint(p, *ic, Rect::from_center_size(pos2(cx + isz / 2.0, cy), vec2(isz, isz)), *c);
            cx += isz;
            if let Some(t) = t {
                cx += 2.0;
                let g = p.layout_no_wrap(t.clone(), font.clone(), *c);
                let tw = g.size().x;
                p.galley(pos2(cx, cy - g.size().y / 2.0), g, *c);
                cx += tw;
            }
        }
        let resp = if s.tip.is_empty() { resp } else { resp.on_hover_text(&s.tip) };
        if resp.clicked() {
            clicked = Some(i);
        }
        x += w;
    }
    clicked
}

/// Shapes for `icon_button`.
#[derive(Clone, Copy)]
pub enum Glyph {
    /// ▾ / ▸
    Chevron { open: bool },
    /// A panel moving to the left / right.
    Dock { to_right: bool },
    /// Diff layouts: three full lines / two columns of lines.
    Inline,
    SideBySide,
    /// Visible whitespace: dots over a space bracket (ignore whitespace).
    Whitespace,
    /// A broom (clean up branches).
    Broom,
    /// Focus mode: corner brackets out (off) / in (on).
    Focus { on: bool },
    ArrowUp,
    ArrowDown,
    /// Fold (chevrons pointing together) / unfold (pointing apart).
    Fold { fold: bool },
    /// A magnifying glass.
    Search,
    /// ×
    Close,
}

/// A square icon button (full button height, centred), with a hover background.
pub fn icon_button(ui: &mut Ui, glyph: Glyph, tip: &str) -> egui::Response {
    let s = ui.spacing().interact_size.y + 2.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(s, s), Sense::click());
    let hot = resp.hovered();
    let p = ui.painter();
    if hot {
        p.rect_filled(rect, 5.0, theme::HOVER());
    }
    let c = match glyph {
        _ if hot => theme::TEXT(),
        _ => theme::TEXT_DIM(),
    };
    paint_glyph(p, glyph, rect, c);
    resp.on_hover_text(tip)
}

/// A filled accent button for the main action in a spot ("Write note").
pub fn primary_button(ui: &mut Ui, text: &str) -> egui::Response {
    let fg = if theme::cur().dark { theme::BG_DARK() } else { Color32::WHITE };
    ui.add(egui::Button::new(egui::RichText::new(text).color(fg).strong()).fill(theme::ACCENT()).corner_radius(5.0))
}

/// Draw `glyph` centred in `rect` in colour `c`.
pub fn paint_glyph(p: &egui::Painter, glyph: Glyph, rect: Rect, c: Color32) {
    let st = Stroke::new(1.5, c);
    let m = rect.center();
    match glyph {
        Glyph::Search => {
            let c0 = m + vec2(-1.5, -1.5);
            p.circle_stroke(c0, 4.0, st);
            p.line_segment([c0 + vec2(2.9, 2.9), m + vec2(5.0, 5.0)], st);
        }
        Glyph::Close => {
            let s = 4.0;
            p.line_segment([m - vec2(s, s), m + vec2(s, s)], st);
            p.line_segment([m + vec2(-s, s), m + vec2(s, -s)], st);
        }
        Glyph::Chevron { open } => {
            let pts = if open {
                vec![m + vec2(-4.5, -2.0), m + vec2(0.0, 2.5), m + vec2(4.5, -2.0)]
            } else {
                vec![m + vec2(-2.0, -4.5), m + vec2(2.5, 0.0), m + vec2(-2.0, 4.5)]
            };
            p.add(egui::Shape::line(pts, st));
        }
        Glyph::Dock { to_right } => {
            // a window with a bar on one side, and an arrow towards the other
            let b = Rect::from_center_size(m, vec2(14.0, 11.0));
            p.rect_stroke(b, 2.0, Stroke::new(1.2, c), egui::StrokeKind::Inside);
            let bar_x = if to_right { b.right() - 4.0 } else { b.left() + 4.0 };
            p.line_segment([pos2(bar_x, b.top()), pos2(bar_x, b.bottom())], Stroke::new(1.2, c));
            let (from, to) = if to_right { (b.left() + 2.5, bar_x - 2.0) } else { (b.right() - 2.5, bar_x + 2.0) };
            let y = m.y;
            p.line_segment([pos2(from, y), pos2(to, y)], Stroke::new(1.2, c));
            let d = if to_right { -2.5 } else { 2.5 };
            p.line_segment([pos2(to, y), pos2(to + d, y - 2.5)], Stroke::new(1.2, c));
            p.line_segment([pos2(to, y), pos2(to + d, y + 2.5)], Stroke::new(1.2, c));
        }
        Glyph::Inline | Glyph::SideBySide => {
            let b = Rect::from_center_size(m, vec2(14.0, 11.0));
            let thin = Stroke::new(1.0, c);
            p.rect_stroke(b, 1.5, Stroke::new(1.2, c), egui::StrokeKind::Inside);
            let ys = [b.top() + 3.5, b.center().y, b.bottom() - 3.5];
            if matches!(glyph, Glyph::SideBySide) {
                p.line_segment([pos2(b.center().x, b.top()), pos2(b.center().x, b.bottom())], Stroke::new(1.2, c));
                for y in ys {
                    p.line_segment([pos2(b.left() + 2.5, y), pos2(b.center().x - 2.0, y)], thin);
                    p.line_segment([pos2(b.center().x + 2.0, y), pos2(b.right() - 2.5, y)], thin);
                }
            } else {
                for y in ys {
                    p.line_segment([pos2(b.left() + 2.5, y), pos2(b.right() - 2.5, y)], thin);
                }
            }
        }
        Glyph::Whitespace => {
            let y = m.y + 2.0;
            p.add(egui::Shape::line(vec![pos2(m.x - 6.0, y), pos2(m.x - 6.0, y + 3.0), pos2(m.x + 6.0, y + 3.0), pos2(m.x + 6.0, y)], st));
            for dx in [-4.0, 0.0, 4.0] {
                p.circle_filled(pos2(m.x + dx, m.y - 3.0), 1.2, c);
            }
        }
        Glyph::Broom => {
            // handle, then the head (a trapezoid) with bristles
            p.line_segment([m + vec2(4.5, -6.5), m + vec2(0.8, -0.5)], st);
            let head = vec![m + vec2(-3.5, -0.5), m + vec2(4.0, -0.5), m + vec2(5.5, 6.0), m + vec2(-5.5, 6.0)];
            p.add(egui::Shape::closed_line(head, st));
            for dx in [-2.0, 0.6] {
                p.line_segment([m + vec2(dx, 2.0), m + vec2(dx - 0.6, 6.0)], Stroke::new(1.0, c));
            }
        }
        Glyph::Focus { on } => {
            let b = Rect::from_center_size(m, vec2(12.0, 10.0));
            let l = 3.5;
            for (pt, dx, dy) in [(b.left_top(), 1.0, 1.0), (b.right_top(), -1.0, 1.0), (b.left_bottom(), 1.0, -1.0), (b.right_bottom(), -1.0, -1.0)] {
                let pt = if on { pt + vec2(dx * 3.0, dy * 2.5) } else { pt };
                let (hx, vy) = if on { (-dx, -dy) } else { (dx, dy) };
                p.line_segment([pt, pt + vec2(hx * l, 0.0)], st);
                p.line_segment([pt, pt + vec2(0.0, vy * l)], st);
            }
        }
        Glyph::Fold { fold } => {
            // two chevrons: towards the middle line (fold) or away from it (unfold)
            let d = if fold { 1.0 } else { -1.0 };
            p.add(egui::Shape::line(vec![m + vec2(-4.0, -5.5 + 1.5 * (1.0 - d)), m + vec2(0.0, -5.5 + 1.5 * (1.0 + d)), m + vec2(4.0, -5.5 + 1.5 * (1.0 - d))], st));
            p.add(egui::Shape::line(vec![m + vec2(-4.0, 5.5 - 1.5 * (1.0 - d)), m + vec2(0.0, 5.5 - 1.5 * (1.0 + d)), m + vec2(4.0, 5.5 - 1.5 * (1.0 - d))], st));
        }
        Glyph::ArrowUp | Glyph::ArrowDown => {
            let d = if matches!(glyph, Glyph::ArrowUp) { -1.0 } else { 1.0 };
            p.line_segment([m + vec2(0.0, -5.0 * d), m + vec2(0.0, 5.0 * d)], st);
            p.add(egui::Shape::line(vec![m + vec2(-4.0, 1.0 * d), m + vec2(0.0, 5.0 * d), m + vec2(4.0, 1.0 * d)], st));
        }
    }
}

/// An on/off icon button in the segmented style (filled when on).
pub fn toggle_icon(ui: &mut Ui, on: bool, glyph: Glyph, tip: &str) -> egui::Response {
    let h = ui.spacing().interact_size.y + 2.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(h + 6.0, h), Sense::click());
    let p = ui.painter();
    p.rect_filled(rect, 7.0, theme::BG_DARK());
    p.rect_stroke(rect, 7.0, Stroke::new(1.0, theme::HOVER()), egui::StrokeKind::Inside);
    let inner = rect.shrink(2.0);
    if on {
        p.rect_filled(inner, 5.0, theme::SELECTED());
    } else if resp.hovered() {
        p.rect_filled(inner, 5.0, theme::HOVER());
    }
    let color = if on || resp.hovered() { theme::TEXT() } else { theme::TEXT_DIM() };
    paint_glyph(p, glyph, inner, color);
    resp.on_hover_text(tip)
}

/// Resizable panels keep their size across restarts: the sizes from
/// state.json live in the context (set at start), panels read their start
/// size here and report their size after showing; the app saves changes.
#[derive(Clone, Default, PartialEq)]
pub struct PanelSizes(pub std::collections::BTreeMap<String, f32>);

fn panel_sizes_id() -> egui::Id {
    egui::Id::unique("margin_panel_sizes")
}

pub fn set_panel_sizes(ctx: &egui::Context, sizes: PanelSizes) {
    ctx.data_mut(|d| d.insert_temp(panel_sizes_id(), sizes));
}

pub fn panel_sizes(ctx: &egui::Context) -> PanelSizes {
    ctx.data(|d| d.get_temp::<PanelSizes>(panel_sizes_id())).unwrap_or_default()
}

/// The size saved for panel `key`, else `default` (used as the panel's
/// default size: it only applies until the panel has a size of its own).
pub fn panel_size(ui: &egui::Ui, key: &str, default: f32) -> f32 {
    ui.ctx().data(|d| d.get_temp::<PanelSizes>(panel_sizes_id()).and_then(|m| m.0.get(key).copied())).unwrap_or(default)
}

/// The largest size panel `key` may take: `max`, except in the first frames,
/// where it also lets the saved size through. (The window's first frames
/// can be smaller than the real window, before its scale factor applies;
/// clamping then would shrink the saved size for good.)
pub fn panel_max(ui: &egui::Ui, key: &str, max: f32) -> f32 {
    if ui.ctx().cumulative_frame_nr() < 30 { max.max(panel_size(ui, key, 0.0)) } else { max }
}

/// Note panel `key`'s current size (its width, or height for top/bottom
/// panels) while the mouse button is down, i.e. while its edge is dragged: a
/// panel squeezed by a small window keeps the size the user chose.
pub fn remember_panel(ui: &egui::Ui, key: &str, size: f32) {
    let size = size.round();
    if !size.is_finite() || size <= 0.0 {
        return;
    }
    let held = ui.ctx().input(|i| i.pointer.primary_down());
    ui.ctx().data_mut(|d| {
        // only a size that changes while the button is held (its edge is
        // being dragged), not one the window squeezed or a click elsewhere
        let last = d.get_temp_mut_or_default::<PanelSizes>(egui::Id::unique("margin_panel_last"));
        let before = last.0.insert(key.to_string(), size);
        if held && before.is_some_and(|b| b != size) {
            d.get_temp_mut_or_default::<PanelSizes>(panel_sizes_id()).0.insert(key.to_string(), size);
        }
    });
}
