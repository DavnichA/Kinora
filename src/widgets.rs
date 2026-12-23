//! Drawing helpers shared with Wavelet, the companion music player: same look, same feel.

use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{
    self, epaint::Mesh, vec2, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Pos2, Rect,
    Sense, Shape, Stroke, StrokeKind, Ui,
};

pub const ACCENT: Color32 = Color32::from_rgb(139, 123, 255);
pub const BG: Color32 = Color32::from_rgb(14, 16, 20);
pub const SURFACE: Color32 = Color32::from_rgb(24, 27, 34);
pub const SURFACE_HI: Color32 = Color32::from_rgb(34, 38, 48);
pub const TEXT: Color32 = Color32::from_rgb(236, 238, 243);
pub const DIM: Color32 = Color32::from_rgb(160, 167, 182);

pub fn setup_style(ctx: &egui::Context) {
    load_fallback_fonts(ctx);
    let mut v = egui::Visuals::dark();
    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = SURFACE;
    v.extreme_bg_color = SURFACE;
    v.override_text_color = Some(TEXT);
    v.widgets.noninteractive.bg_fill = SURFACE;
    v.widgets.inactive.bg_fill = SURFACE_HI;
    v.widgets.inactive.weak_bg_fill = SURFACE_HI;
    v.widgets.hovered.bg_fill = Color32::from_rgb(46, 51, 64);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(46, 51, 64);
    v.widgets.active.bg_fill = Color32::from_rgb(56, 62, 78);
    v.widgets.active.weak_bg_fill = Color32::from_rgb(56, 62, 78);
    v.selection.bg_fill = ACCENT.gamma_multiply(0.5);
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| s.spacing.item_spacing = vec2(8.0, 8.0));
}

pub fn fmt_time(s: f64) -> String {
    let s = s.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

pub fn text_width(ui: &Ui, s: &str, size: f32) -> f32 {
    ui.painter().layout_no_wrap(s.to_owned(), FontId::proportional(size), TEXT).size().x
}

/// Frosted dark panel.
pub fn glass(p: &egui::Painter, rect: Rect, radius: u8, opacity: f32) {
    let r = CornerRadius::same(radius);
    let shadow = egui::Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha((110.0 * opacity) as u8) };
    p.add(shadow.as_shape(rect, r));
    p.rect_filled(rect, r, Color32::from_rgba_unmultiplied(18, 20, 27, (226.0 * opacity) as u8));
    p.rect_stroke(rect, r, Stroke::new(1.0, Color32::from_white_alpha((26.0 * opacity) as u8)), StrokeKind::Inside);
}

/// Rounded rectangle with a horizontal colour gradient.
pub fn gradient_pill(p: &egui::Painter, rect: Rect, a: Color32, b: Color32) {
    let r = rect.height() * 0.32;
    let mut m = Mesh::default();
    let at = |x: f32| {
        let t = ((x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        let f = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t) as u8;
        Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
    };
    m.colored_vertex(rect.center(), at(rect.center().x));
    let corners = [
        (rect.right() - r, rect.bottom() - r, 0.0f32),
        (rect.left() + r, rect.bottom() - r, 90.0),
        (rect.left() + r, rect.top() + r, 180.0),
        (rect.right() - r, rect.top() + r, 270.0),
    ];
    for (cx, cy, a0) in corners {
        for k in 0..=6 {
            let a = (a0 + k as f32 * 15.0).to_radians();
            let v = Pos2::new(cx + a.cos() * r, cy + a.sin() * r);
            m.colored_vertex(v, at(v.x));
        }
    }
    let n = m.vertices.len() as u32 - 1;
    for i in 0..n {
        m.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    p.add(Shape::mesh(m));
}

/// iOS-style switch with a label. Returns true when toggled.
pub fn switch_row(ui: &mut Ui, id: &str, label: &str, on: &mut bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    let _ = id;
    scroll_text(ui, Rect::from_min_max(r.min, Pos2::new(r.right() - 52.0, r.bottom())), label, FontId::proportional(13.5), TEXT, false, resp.hovered());
    let k = Rect::from_center_size(Pos2::new(r.right() - 19.0, r.center().y), vec2(38.0, 22.0));
    let t = ui.ctx().animate_bool(resp.id, *on);
    let p = ui.painter();
    p.rect_filled(k, CornerRadius::same(11), if *on { ACCENT } else { Color32::from_white_alpha(36) });
    p.circle_filled(Pos2::new(k.left() + 11.0 + 16.0 * t, k.center().y), 8.0, Color32::WHITE);
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, label));
    if resp.clicked() {
        *on = !*on;
        return true;
    }
    false
}

// ───────────────────────────── icons ─────────────────────────────

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Icon {
    Play,
    Pause,
    Prev,
    Next,
    Back,
    Forward,
    Volume,
    Muted,
    Close,
    List,
    Gear,
    Info,
    Tracks,
    Tune,
    Audio,
    Reset,
    Cast,
    Fullscreen,
    Windowed,
    File,
    Folder,
    Tv,
    Check,
}

pub fn paint_icon(p: &egui::Painter, ic: Icon, c: Pos2, r: f32, col: Color32) {
    let st = Stroke::new((r * 0.16).max(1.5), col);
    let pt = |x: f32, y: f32| Pos2::new(c.x + x * r, c.y + y * r);
    match ic {
        Icon::Play => tri(p, [pt(-0.6, -0.9), pt(-0.6, 0.9), pt(0.95, 0.0)], col),
        Icon::Pause => {
            for x in [-0.55, 0.2] {
                p.rect_filled(
                    Rect::from_min_max(pt(x, -0.85), pt(x + 0.4, 0.85)),
                    CornerRadius::same(2),
                    col,
                );
            }
        }
        Icon::Next => {
            tri(p, [pt(-0.9, -0.8), pt(-0.9, 0.8), pt(0.5, 0.0)], col);
            p.rect_filled(Rect::from_min_max(pt(0.6, -0.8), pt(0.95, 0.8)), 1.0, col);
        }
        Icon::Prev => {
            tri(p, [pt(0.9, -0.8), pt(0.9, 0.8), pt(-0.5, 0.0)], col);
            p.rect_filled(Rect::from_min_max(pt(-0.95, -0.8), pt(-0.6, 0.8)), 1.0, col);
        }
        Icon::Volume | Icon::Muted => {
            p.add(Shape::convex_polygon(
                vec![
                    pt(-1.0, -0.35),
                    pt(-0.5, -0.35),
                    pt(0.05, -0.85),
                    pt(0.05, 0.85),
                    pt(-0.5, 0.35),
                    pt(-1.0, 0.35),
                ],
                col,
                Stroke::NONE,
            ));
            if ic == Icon::Volume {
                for rad in [0.55f32, 0.95] {
                    let pts: Vec<Pos2> = (-4..=4)
                        .map(|k| {
                            let a = k as f32 * 0.1 * std::f32::consts::PI;
                            pt(0.1 + rad * a.cos() * 0.8, rad * a.sin())
                        })
                        .collect();
                    p.add(Shape::line(pts, st));
                }
            } else {
                p.line_segment([pt(0.35, -0.45), pt(1.0, 0.45)], st);
                p.line_segment([pt(0.35, 0.45), pt(1.0, -0.45)], st);
            }
        }
        Icon::List => {
            for k in [-0.7f32, 0.0, 0.7] {
                p.circle_filled(pt(-0.85, k), r * 0.15, col);
                p.line_segment([pt(-0.3, k), pt(0.95, k)], st);
            }
        }
        Icon::Gear => {
            p.circle_stroke(c, r * 0.5, st);
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::TAU / 8.0;
                let d = vec2(a.cos(), a.sin());
                p.line_segment([c + d * r * 0.72, c + d * r * 1.0], Stroke::new(st.width * 1.7, col));
            }
        }
        Icon::Close => {
            p.line_segment([pt(-0.6, -0.6), pt(0.6, 0.6)], st);
            p.line_segment([pt(-0.6, 0.6), pt(0.6, -0.6)], st);
        }
        Icon::Back | Icon::Forward => {
            let dir = if ic == Icon::Forward { 1.0 } else { -1.0 };
            let pts: Vec<Pos2> = (0..=20)
                .map(|k| {
                    let a = (-60.0 + k as f32 * 15.0f32).to_radians();
                    pt(dir * a.sin(), -a.cos())
                })
                .map(|q| Pos2::new(2.0 * c.x - q.x, q.y))
                .collect();
            let end = if dir > 0.0 { pt(0.5, -0.86) } else { pt(-0.5, -0.86) };
            p.add(Shape::line(pts, st));
            tri(p, [end + vec2(-dir * r * 0.05, -r * 0.5), end + vec2(-dir * r * 0.05, r * 0.5), end + vec2(dir * r * 0.55, r * 0.05)], col);
            p.text(c + vec2(0.0, r * 0.1), Align2::CENTER_CENTER, "10", FontId::proportional(r * 0.95), col);
        }
        Icon::Info => {
            p.circle_stroke(c, r * 0.95, st);
            p.circle_filled(pt(0.0, -0.42), r * 0.14, col);
            p.line_segment([pt(0.0, -0.05), pt(0.0, 0.5)], st);
        }
        Icon::Tracks => {
            p.rect_stroke(Rect::from_min_max(pt(-1.0, -0.8), pt(1.0, 0.8)), CornerRadius::same((r * 0.3) as u8), st, StrokeKind::Middle);
            p.line_segment([pt(-0.6, 0.05), pt(0.1, 0.05)], st);
            p.line_segment([pt(0.35, 0.05), pt(0.6, 0.05)], st);
            p.line_segment([pt(-0.6, 0.42), pt(-0.35, 0.42)], st);
            p.line_segment([pt(-0.1, 0.42), pt(0.6, 0.42)], st);
        }
        Icon::Tune => {
            for (y, k) in [(-0.65f32, 0.35f32), (0.0, -0.4), (0.65, 0.15)] {
                p.line_segment([pt(-1.0, y), pt(1.0, y)], st);
                p.circle_filled(pt(k, y), r * 0.27, col);
            }
        }
        Icon::Audio => {
            for (x, h) in [(-0.9f32, 0.3f32), (-0.45, 0.75), (0.0, 0.45), (0.45, 0.95), (0.9, 0.35)] {
                p.line_segment([pt(x, -h), pt(x, h)], st);
            }
        }
        Icon::Reset => {
            let pts: Vec<Pos2> = (0..=20).map(|k| (-50.0 + k as f32 * 14.5f32).to_radians()).map(|a| pt(0.8 * a.cos(), 0.8 * a.sin())).collect();
            let end = pts[0];
            p.add(Shape::line(pts, st));
            tri(p, [end + vec2(-0.55 * r, 0.05 * r), end + vec2(0.3 * r, 0.3 * r), end + vec2(0.25 * r, -0.6 * r)], col);
        }
        Icon::Cast => {
            p.add(Shape::line(
                vec![pt(-1.0, -0.3), pt(-1.0, -0.8), pt(1.0, -0.8), pt(1.0, 0.8), pt(0.35, 0.8)],
                st,
            ));
            for rad in [0.45f32, 0.9] {
                let pts: Vec<Pos2> = (0..=8)
                    .map(|k| {
                        let a = (k as f32 * 11.25).to_radians();
                        pt(-1.0 + rad * a.sin(), 0.85 - rad * a.cos())
                    })
                    .collect();
                p.add(Shape::line(pts, st));
            }
            p.circle_filled(pt(-0.95, 0.8), r * 0.13, col);
        }
        Icon::Tv => {
            p.rect_stroke(Rect::from_min_max(pt(-1.0, -0.75), pt(1.0, 0.5)), CornerRadius::same((r * 0.2) as u8), st, StrokeKind::Middle);
            p.line_segment([pt(-0.45, 0.85), pt(0.45, 0.85)], st);
        }
        Icon::Fullscreen | Icon::Windowed => {
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let (o, i) = if ic == Icon::Fullscreen { (0.85, 0.3) } else { (0.3, 0.9) };
                p.add(Shape::line(vec![pt(sx * i, sy * o), pt(sx * o, sy * o), pt(sx * o, sy * i)], st));
            }
        }
        Icon::File => {
            p.add(Shape::closed_line(vec![pt(-0.7, -1.0), pt(0.25, -1.0), pt(0.7, -0.5), pt(0.7, 1.0), pt(-0.7, 1.0)], st));
            tri(p, [pt(-0.25, -0.2), pt(-0.25, 0.55), pt(0.4, 0.18)], col);
        }
        Icon::Folder => {
            p.add(Shape::closed_line(
                vec![pt(-1.0, -0.75), pt(-0.3, -0.75), pt(-0.05, -0.45), pt(1.0, -0.45), pt(1.0, 0.8), pt(-1.0, 0.8)],
                st,
            ));
        }
        Icon::Check => {
            p.add(Shape::line(vec![pt(-0.8, 0.05), pt(-0.25, 0.6), pt(0.8, -0.55)], st));
        }
    }
}

/// Round icon button; highlighted while `active`.
pub fn icon_button(ui: &mut Ui, id: &str, center: Pos2, size: f32, ic: Icon, active: bool, tip: &str) -> egui::Response {
    let rect = Rect::from_center_size(center, vec2(size, size));
    let resp = ui.interact(rect, ui.scope_id().with(id), Sense::click());
    let p = ui.painter();
    if active {
        p.circle_filled(center, size * 0.5, ACCENT.gamma_multiply(0.24));
    } else if resp.hovered() {
        p.circle_filled(center, size * 0.5, Color32::from_white_alpha(18));
    }
    let col = if active { ACCENT } else if resp.hovered() { Color32::WHITE } else { Color32::from_rgb(208, 213, 224) };
    paint_icon(p, ic, center, size * 0.27, col);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if tip.is_empty() { resp } else { resp.on_hover_text(tip) }
}

pub fn tri(p: &egui::Painter, pts: [Pos2; 3], c: Color32) {
    p.add(Shape::convex_polygon(pts.to_vec(), c, Stroke::NONE));
}

pub fn lighten(c: Color32) -> Color32 {
    let f = |v: u8| v.saturating_add(((255 - v as u16) * 35 / 100) as u8);
    Color32::from_rgb(f(c.r()), f(c.g()), f(c.b()))
}

pub fn luminance(c: Color32) -> f32 {
    (0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32) / 255.0
}

/// Horizontal slider drawn by hand. Returns the response and, while the user is
/// interacting, the value under the pointer (0..=1).
pub fn h_slider(ui: &mut Ui, id: &str, rect: Rect, value: f32, accent: Color32) -> (egui::Response, Option<f32>) {
    let resp = ui.interact(rect, ui.scope_id().with(id), Sense::click_and_drag());
    let active = resp.hovered() || resp.dragged();
    let cy = rect.center().y;
    let th = if active { 6.0 } else { 4.0 };
    let track = Rect::from_min_max(
        Pos2::new(rect.left(), cy - th / 2.0),
        Pos2::new(rect.right(), cy + th / 2.0),
    );
    let p = ui.painter();
    p.rect_filled(track, CornerRadius::same(3), Color32::from_white_alpha(22));
    let x = rect.left() + rect.width() * value.clamp(0.0, 1.0);
    p.rect_filled(
        Rect::from_min_max(track.min, Pos2::new(x, track.max.y)),
        CornerRadius::same(3),
        accent,
    );
    if active {
        p.circle_filled(Pos2::new(x, cy), 7.0, Color32::WHITE);
    }
    let new = if resp.dragged() || resp.clicked() || resp.drag_started() {
        resp.interact_pointer_pos()
            .map(|pos| ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0))
    } else {
        None
    };
    (resp.on_hover_cursor(egui::CursorIcon::PointingHand), new)
}

/// Slider with a mark at its neutral value; double click returns to it.
pub fn centre_slider(ui: &mut Ui, id: &str, rect: Rect, value: f32, neutral: f32) -> Option<f32> {
    let resp = ui.interact(rect, ui.scope_id().with(id), Sense::click_and_drag());
    let active = resp.hovered() || resp.dragged();
    let cy = rect.center().y;
    let at = |v: f32| rect.left() + rect.width() * v.clamp(0.0, 1.0);
    let p = ui.painter();
    p.rect_filled(Rect::from_min_max(Pos2::new(rect.left(), cy - 2.0), Pos2::new(rect.right(), cy + 2.0)), 2.0, Color32::from_white_alpha(30));
    let (a, b) = (at(neutral).min(at(value)), at(neutral).max(at(value)));
    p.rect_filled(Rect::from_min_max(Pos2::new(a, cy - 2.0), Pos2::new(b, cy + 2.0)), 2.0, ACCENT);
    p.rect_filled(Rect::from_center_size(Pos2::new(at(neutral), cy), vec2(2.0, 10.0)), 1.0, Color32::from_white_alpha(70));
    p.circle_filled(Pos2::new(at(value), cy), if active { 8.0 } else { 6.5 }, Color32::from_rgb(222, 225, 234));
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.double_clicked() {
        return Some(neutral);
    }
    let pos = resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.clicked())?;
    let v = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
    Some(if (v - neutral).abs() < 0.012 { neutral } else { v })
}

/// Vertical equaliser slider for `-max..=max`; returns the response and the new value.
pub fn eq_slider(ui: &mut Ui, id: &str, rect: Rect, value: f32, max: f32) -> (egui::Response, Option<f32>) {
    let resp = ui.interact(rect, ui.scope_id().with(id), Sense::click_and_drag());
    let track = rect.shrink2(vec2(0.0, 8.0));
    let y = |v: f32| track.center().y - v / max * track.height() / 2.0;
    let cx = rect.center().x;
    let p = ui.painter();
    p.rect_filled(Rect::from_min_max(Pos2::new(cx - 2.0, track.top()), Pos2::new(cx + 2.0, track.bottom())), 2.0, Color32::from_white_alpha(30));
    let (a, b) = (y(value).min(y(0.0)), y(value).max(y(0.0)));
    p.rect_filled(Rect::from_min_max(Pos2::new(cx - 2.0, a), Pos2::new(cx + 2.0, b)), 2.0, ACCENT);
    let big = resp.hovered() || resp.dragged();
    p.circle_filled(Pos2::new(cx, y(value)), if big { 8.0 } else { 6.5 }, Color32::from_rgb(222, 225, 234));
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let new = if resp.double_clicked() {
        Some(0.0)
    } else {
        resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.clicked()).map(|q| {
            let v = ((track.center().y - q.y) / (track.height() / 2.0) * max).clamp(-max, max);
            if v.abs() < 0.4 { 0.0 } else { (v * 2.0).round() / 2.0 }
        })
    };
    (resp, new)
}

/// Connected choices in one row; returns the clicked index. `None` as selection = another value.
pub fn segments(ui: &mut Ui, id: &str, labels: &[&str], selected: Option<usize>) -> Option<usize> {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    ui.painter().rect_filled(rect, 10.0, Color32::from_white_alpha(12));
    let widths: Vec<f32> = labels.iter().map(|l| text_width(ui, l, 12.5)).collect();
    let pad = ((rect.width() - 4.0 - widths.iter().sum::<f32>()) / labels.len() as f32).max(4.0);
    let mut x = rect.left() + 2.0;
    let mut out = None;
    for (i, l) in labels.iter().enumerate() {
        let r = Rect::from_min_size(Pos2::new(x, rect.top() + 2.0), vec2(widths[i] + pad, rect.height() - 4.0));
        x += widths[i] + pad;
        let resp = ui.interact(r, ui.scope_id().with((id, i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let on = selected == Some(i);
        if on {
            ui.painter().rect_filled(r, 8.0, ACCENT.gamma_multiply(0.55));
        } else if resp.hovered() {
            ui.painter().rect_filled(r, 8.0, Color32::from_white_alpha(16));
        }
        ui.painter().text(r.center(), Align2::CENTER_CENTER, *l, FontId::proportional(12.5), if on { TEXT } else { DIM });
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, *l));
        if resp.clicked() {
            out = Some(i);
        }
    }
    out
}

pub fn pill_button(ui: &mut Ui, id: &str, rect: Rect, label: &str, selected: bool, accent: Color32) -> egui::Response {
    let resp = ui.interact(rect, ui.scope_id().with(id), Sense::click());
    let fill = if selected {
        accent.gamma_multiply(0.28)
    } else if resp.hovered() {
        SURFACE_HI
    } else {
        SURFACE
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same((rect.height() / 2.0) as u8), fill);
    if selected {
        p.rect_stroke(
            rect,
            CornerRadius::same((rect.height() / 2.0) as u8),
            Stroke::new(1.0, accent.gamma_multiply(0.7)),
            StrokeKind::Inside,
        );
    }
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(13.5),
        if selected { TEXT } else { DIM },
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn gradient_rect(painter: &egui::Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut m = Mesh::default();
    m.colored_vertex(rect.left_top(), top);
    m.colored_vertex(rect.right_top(), top);
    m.colored_vertex(rect.right_bottom(), bottom);
    m.colored_vertex(rect.left_bottom(), bottom);
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(m));
}

/// Draws `text` inside `area`. If it fits it is static; if it is too long it gets an
/// ellipsis, or – when `active` – scrolls back and forth so the whole title can be read.
pub fn scroll_text(ui: &Ui, area: Rect, text: &str, font: FontId, color: Color32, center: bool, active: bool) {
    let ctx = ui.ctx();
    let p = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font.clone(), color);
    let tw = galley.size().x;
    let y = area.center().y - galley.size().y / 2.0;
    if tw <= area.width() {
        let x = if center { area.center().x - tw / 2.0 } else { area.left() };
        p.galley(Pos2::new(x, y), galley, color);
        return;
    }
    if !active {
        let mut job = egui::text::LayoutJob::single_section(
            text.to_owned(),
            egui::TextFormat::simple(font, color),
        );
        job.wrap.max_width = area.width();
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        job.wrap.overflow_character = Some('…');
        let g = ui.painter().layout_job(job);
        p.galley(Pos2::new(area.left(), y), g, color);
        return;
    }

    const SPEED: f32 = 45.0; // px / s
    const PAUSE: f32 = 1.3; // s
    let overflow = tw - area.width();
    let travel = overflow / SPEED;
    let cycle = 2.0 * (PAUSE + travel);
    let id = egui::Id::NULL.with(("marquee", text));
    let now = ctx.input(|i| i.time);
    // (start, last seen): restart the animation if it was not drawn for a while.
    let start = ctx.data_mut(|d| {
        let e = d.get_temp_mut_or_insert_with(id, || (now, now));
        if now - e.1 > 0.4 {
            e.0 = now;
        }
        e.1 = now;
        e.0
    });
    let t = ((now - start) as f32) % cycle;
    let offset = if t < PAUSE {
        0.0
    } else if t < PAUSE + travel {
        (t - PAUSE) * SPEED
    } else if t < 2.0 * PAUSE + travel {
        overflow
    } else {
        overflow - (t - 2.0 * PAUSE - travel) * SPEED
    };
    p.galley(Pos2::new(area.left() - offset, y), galley, color);
    ctx.request_repaint_after(Duration::from_millis(16));
}

pub fn primary_button(ui: &mut Ui, id: &str, rect: Rect, label: &str, accent: Color32) -> egui::Response {
    let resp = ui.interact(rect, ui.scope_id().with(id), Sense::click());
    let fill = if resp.hovered() { lighten(accent) } else { accent };
    ui.painter().rect_filled(rect, CornerRadius::same(12), fill);
    let fg = if luminance(accent) > 0.6 { Color32::from_rgb(18, 18, 24) } else { Color32::WHITE };
    scroll_text(ui, rect.shrink2(vec2(8.0, 0.0)), label, FontId::proportional(13.5), fg, true, false);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn ghost_button(ui: &mut Ui, id: &str, rect: Rect, label: &str) -> egui::Response {
    let resp = ui.interact(rect, ui.scope_id().with(id), Sense::click());
    let fill = if resp.hovered() { Color32::from_white_alpha(20) } else { Color32::from_white_alpha(10) };
    ui.painter().rect_filled(rect, CornerRadius::same(12), fill);
    scroll_text(ui, rect.shrink2(vec2(8.0, 0.0)), label, FontId::proportional(13.5), TEXT, true, false);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn load_fallback_fonts(ctx: &egui::Context) {
    let candidates = [
        "/System/Library/Fonts/PingFang.ttc",
        "C:\\Windows\\Fonts\\msyh.ttc",
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
        "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
        "/Library/Fonts/Arial Unicode.ttf",
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\YuGothR.ttc",
        "C:\\Windows\\Fonts\\malgun.ttf",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            let mut fonts = FontDefinitions::default();
            fonts
                .font_data
                .insert("fallback".into(), Arc::new(FontData::from_owned(bytes)));
            for fam in [FontFamily::Proportional, FontFamily::Monospace] {
                fonts.families.entry(fam).or_default().push("fallback".into());
            }
            ctx.set_fonts(fonts);
            return;
        }
    }
}
