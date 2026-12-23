//! The interface: picture edge to edge, controls floating above it and hiding by themselves.

use std::path::Path;
use std::time::{Duration, Instant};

use eframe::egui::{self, vec2, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Ui};

use crate::cast::{self, Mode, Phase};
use crate::i18n::{self, K};
use crate::media::{self, Range, TrackKind};
use crate::widgets::*;
use crate::{App, Panel};

const HIDE_AFTER: Duration = Duration::from_millis(2600);
const TOAST: Duration = Duration::from_millis(4500);
const PANEL_W: f32 = 372.0;
const RATIOS: [&str; 5] = ["4:3", "16:9", "16:10", "21:9", "5:4"];
const SPEEDS: [f64; 8] = [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 3.0];

pub fn handle_keys(app: &mut App, ctx: &egui::Context) {
    use egui::Key;
    if ctx.egui_wants_keyboard_input() {
        return;
    }
    let pressed: Vec<Key> = ctx.input(|i| {
        i.events
            .iter()
            .filter_map(|e| match e {
                egui::Event::Key { key, pressed: true, modifiers, .. } if !modifiers.command && !modifiers.alt => Some(*key),
                _ => None,
            })
            .collect()
    });
    let open = ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::O));
    if open {
        pick_file(app);
    }
    for k in pressed {
        app.last_activity = Instant::now();
        match k {
            Key::Space | Key::K => app.toggle_play(),
            Key::ArrowLeft => app.seek_by(-5.0),
            Key::ArrowRight => app.seek_by(5.0),
            Key::ArrowUp => app.set_volume(app.volume() + 0.05),
            Key::ArrowDown => app.set_volume(app.volume() - 0.05),
            Key::M => app.toggle_mute(),
            Key::F | Key::F11 => app.toggle_fullscreen(ctx),
            Key::N => app.step(1),
            Key::P => app.step(-1),
            Key::I => toggle_panel(app, Panel::Info),
            Key::V if app.current.is_some() => toggle_panel(app, Panel::Video),
            Key::A if app.current.is_some() => toggle_panel(app, Panel::Audio),
            Key::S if app.current.is_some() => toggle_panel(app, Panel::Subs),
            Key::OpenBracket | Key::CloseBracket => {
                let cur = SPEEDS.iter().position(|s| (s - app.speed).abs() < 0.001).unwrap_or(2);
                let i = if k == Key::CloseBracket { (cur + 1).min(SPEEDS.len() - 1) } else { cur.saturating_sub(1) };
                app.set_speed(SPEEDS[i]);
            }
            Key::Comma | Key::Period if app.session.is_none() && app.loaded => {
                if let Some(p) = &app.player {
                    p.mpv.command_async(&[if k == Key::Period { "frame-step" } else { "frame-back-step" }]);
                }
            }
            Key::Escape => {
                if app.panel.is_some() {
                    app.panel = None;
                } else if app.fullscreen {
                    app.toggle_fullscreen(ctx);
                }
            }
            _ => {}
        }
    }
}

fn toggle_panel(app: &mut App, p: Panel) {
    app.panel = if app.panel == Some(p) { None } else { Some(p) };
}

fn pick_file(app: &mut App) {
    let dlg = rfd::FileDialog::new()
        .add_filter("Video", media::VIDEO_EXT)
        .add_filter(app.tr(K::Subtitles), media::SUB_EXT)
        .add_filter("*", &["*"]);
    if let Some(f) = dlg.pick_files() {
        app.open(f.iter().map(|p| p.to_string_lossy().into_owned()).collect());
    }
}

fn pick_folder(app: &mut App) {
    if let Some(d) = rfd::FileDialog::new().pick_folder() {
        app.open(vec![d.to_string_lossy().into_owned()]);
    }
}

// ───────────────────────────── layout ─────────────────────────────

pub fn draw(app: &mut App, root: &mut Ui) {
    let ctx = root.ctx().clone();
    let full = root.max_rect();
    let watching = app.current.is_some();

    if let Some(p) = app.player.as_ref().filter(|_| !watching || app.session.is_some() || app.failed) {
        p.out.hide();
    }
    if !watching {
        draw_home(app, root, full);
    } else if app.session.is_some() {
        draw_cast_stage(app, root, full);
    } else if app.failed {
        root.painter().rect_filled(full, 0.0, Color32::BLACK);
    } else if let Some(p) = &app.player {
        p.out.paint(root, full);
    }

    // Controls are visible while the user is active, and always when nothing moves.
    let moved = ctx.input(|i| i.pointer.velocity() != egui::Vec2::ZERO || i.pointer.any_down() || i.smooth_scroll_delta() != egui::Vec2::ZERO);
    if moved {
        app.last_activity = Instant::now();
    }
    let idle = app.last_activity.elapsed();
    let inside = ctx.input(|i| i.pointer.has_pointer());
    let keep = !app.is_playing() || app.panel.is_some() || app.seeking.is_some() || !app.loaded;
    let show = keep || idle < if inside { HIDE_AFTER } else { Duration::from_millis(900) };
    let alpha = ctx.animate_bool_with_time(egui::Id::unique("controls"), show, 0.22);
    if watching && app.is_playing() {
        if show {
            // clock and progress bar
            ctx.request_repaint_after(Duration::from_millis(200));
        } else if inside {
            ctx.set_cursor_icon(egui::CursorIcon::None);
        }
    }
    #[cfg(target_os = "macos")]
    if let Some(p) = &app.player {
        if let crate::video::Output::Layer(l) = &p.out {
            l.set_title_buttons_alpha(alpha);
        }
    }

    app.raise_subtitles(if show && watching { (108.0 / full.height()).min(0.3) } else { 0.0 });
    if watching {
        draw_background_input(app, root, full, &ctx);
    }
    let panel_t = ctx.animate_bool_with_time(egui::Id::unique("panel"), app.panel.is_some(), 0.18);
    if let Some(p) = app.panel {
        app.panel_shown = p;
    }

    if watching && alpha > 0.01 {
        root.scope(|ui| {
            ui.set_opacity(alpha);
            if !show {
                ui.disable();
            }
            draw_top(app, ui, full, alpha);
            draw_controls(app, ui, full);
        });
    }
    if watching {
        draw_toast(app, root, full, alpha);
    }
    if panel_t > 0.01 {
        draw_panel(app, root, full, panel_t);
    }
    draw_error(app, root, full);

    if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
        let r = full.shrink(14.0);
        root.painter().rect_filled(r, CornerRadius::same(20), ACCENT.gamma_multiply(0.18));
        root.painter().rect_stroke(r, CornerRadius::same(20), Stroke::new(2.0, ACCENT), StrokeKind::Inside);
    }
}

/// Click: pause, double click: fullscreen, drag: move the window, wheel: volume.
fn draw_background_input(app: &mut App, ui: &mut Ui, full: Rect, ctx: &egui::Context) {
    let resp = ui.interact(full, egui::Id::unique("stage"), Sense::click_and_drag());
    if resp.double_clicked() {
        // the first click of the pair has already toggled playback: undo it
        app.toggle_play();
        app.toggle_fullscreen(ctx);
    } else if resp.clicked() {
        if app.panel.is_some() {
            app.panel = None;
        } else {
            app.toggle_play();
        }
    }
    if resp.drag_started() && !app.fullscreen {
        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    if resp.hovered() {
        let dy = ctx.input(|i| i.smooth_scroll_delta().y);
        if dy != 0.0 {
            app.set_volume(app.volume() + dy / 600.0);
        }
    }
}

/// Space for the window buttons macOS draws over the content.
fn left_inset(app: &App) -> f32 {
    if cfg!(target_os = "macos") && !app.fullscreen { 100.0 } else { 22.0 }
}

fn draw_top(app: &mut App, ui: &mut Ui, full: Rect, _alpha: f32) {
    let bar = Rect::from_min_size(full.min, vec2(full.width(), 96.0));
    gradient_rect(ui.painter(), bar, Color32::from_black_alpha(190), Color32::TRANSPARENT);
    let cy = full.top() + 30.0;

    let mut x = full.right() - 34.0;
    let items = [
        (Icon::Close, None, String::new()),
        (Icon::Gear, Some(Panel::Settings), app.tr(K::Settings).to_string()),
        (Icon::Info, Some(Panel::Info), app.tr(K::Info).to_string()),
    ];
    for (i, (ic, panel, tip)) in items.iter().enumerate() {
        let active = panel.is_some() && app.panel == *panel;
        if icon_button(ui, &format!("top{i}"), Pos2::new(x, cy), 36.0, *ic, active, tip).clicked() {
            match panel {
                Some(p) => toggle_panel(app, *p),
                None => app.close_video(),
            }
        }
        x -= 40.0;
    }
    x -= -8.0;
    x = draw_badges(app, ui, x, cy);

    let title = app.current.and_then(|i| app.items.get(i)).map(|i| media::display_name(i)).unwrap_or_default();
    let area = Rect::from_min_max(Pos2::new(full.left() + left_inset(app), cy - 14.0), Pos2::new(x - 14.0, cy + 14.0));
    if area.width() > 40.0 {
        scroll_text(ui, area, &title, FontId::proportional(16.0), TEXT, false, false);
    }
}

/// Colours of the dynamic range badge.
fn range_colors(r: Range) -> (Color32, Color32, Color32) {
    let dark = Color32::from_rgb(20, 16, 10);
    match r {
        Range::DolbyVision(_) => (Color32::from_rgb(124, 92, 255), Color32::from_rgb(226, 84, 190), Color32::WHITE),
        Range::Hdr10Plus => (Color32::from_rgb(255, 214, 92), Color32::from_rgb(255, 122, 72), dark),
        Range::Hdr10 => (Color32::from_rgb(255, 206, 84), Color32::from_rgb(255, 160, 64), dark),
        Range::Hlg => (Color32::from_rgb(110, 226, 190), Color32::from_rgb(64, 176, 240), dark),
        Range::Sdr => (Color32::from_white_alpha(30), Color32::from_white_alpha(30), TEXT),
    }
}

/// Paints the format badges right-aligned at `right`; returns the left edge.
fn draw_badges(app: &mut App, ui: &mut Ui, right: f32, cy: f32) -> f32 {
    if !app.info.has_video {
        return right;
    }
    let i = &app.info;
    let mut list: Vec<(String, bool)> = Vec::new();
    if ui.available_width() > 900.0 && !i.audio.is_empty() {
        list.push((i.audio.clone(), false));
    }
    if ui.available_width() > 760.0 {
        list.push((i.codec.clone(), false));
    }
    list.push((media::resolution_label(i.w, i.h), false));
    list.push((i.range.label().to_string(), true));
    let range = i.range;
    let mut x = right;
    for (text, is_range) in list {
        if text.is_empty() {
            continue;
        }
        let size = if is_range { 12.0 } else { 11.5 };
        let w = text_width(ui, &text, size) + 18.0;
        let r = Rect::from_min_size(Pos2::new(x - w, cy - 11.5), vec2(w, 23.0));
        let (a, b, fg) = range_colors(range);
        if is_range && range.is_hdr() {
            gradient_pill(ui.painter(), r, a, b);
            ui.painter().text(r.center(), Align2::CENTER_CENTER, &text, FontId::proportional(size), fg);
        } else {
            ui.painter().rect_filled(r, CornerRadius::same(7), Color32::from_white_alpha(26));
            ui.painter().text(r.center(), Align2::CENTER_CENTER, &text, FontId::proportional(size), TEXT);
        }
        if is_range {
            let resp = ui.interact(r, ui.scope_id().with("range"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let resp = resp.on_hover_text(output_text(app));
            if resp.clicked() {
                toggle_panel(app, Panel::Info);
            }
        }
        x -= w + 7.0;
    }
    x
}

fn output_text(app: &App) -> String {
    let out = match (app.info.range.is_hdr(), app.hdr_active) {
        (false, _) => "SDR",
        (true, true) => app.tr(K::OutputHdr),
        (true, false) => app.tr(K::OutputTone),
    };
    format!("{}: {out}", app.tr(K::Output))
}

/// Announces HDR formats when a video starts, like TVs do.
fn draw_toast(app: &App, ui: &mut Ui, full: Rect, controls: f32) {
    let Some(at) = app.announced else { return };
    let t = at.elapsed();
    if t > TOAST || !app.info.range.is_hdr() || app.session.is_some() {
        return;
    }
    let (s, total) = (t.as_secs_f32(), TOAST.as_secs_f32());
    let a = (s / 0.35).min((total - s) / 0.5).clamp(0.0, 1.0);
    let (c1, c2, fg) = range_colors(app.info.range);
    let title = app.info.range.label();
    let mut sub = vec![media::resolution_label(app.info.w, app.info.h)];
    if let Range::DolbyVision(p) = app.info.range {
        if p > 0 {
            sub.push(format!("{} {p}", app.tr(K::Profile)));
        }
    }
    sub.push(output_text(app));
    let sub = sub.join(" · ");
    let tw = text_width(ui, title, 17.0) + 26.0;
    let w = tw.max(text_width(ui, &sub, 12.5)) + 32.0;
    let y = full.top() + 22.0 + 44.0 * controls;
    let r = Rect::from_min_size(Pos2::new(full.left() + 22.0 - 24.0 * (1.0 - a), y), vec2(w, 78.0));
    ui.scope(|ui| {
        ui.set_opacity(a);
        glass(ui.painter(), r, 18, 1.0);
        let b = Rect::from_min_size(r.min + vec2(16.0, 13.0), vec2(tw, 28.0));
        gradient_pill(ui.painter(), b, c1, c2);
        ui.painter().text(b.center(), Align2::CENTER_CENTER, title, FontId::proportional(17.0), fg);
        ui.painter().text(Pos2::new(r.left() + 16.0, b.bottom() + 16.0), Align2::LEFT_CENTER, sub, FontId::proportional(12.5), DIM);
    });
    ui.ctx().request_repaint_after(Duration::from_millis(if (0.4..total - 0.6).contains(&s) { 200 } else { 16 }));
}

fn draw_error(app: &mut App, ui: &mut Ui, full: Rect) {
    let Some((text, at)) = app.error.clone() else { return };
    if at.elapsed() > Duration::from_secs(8) {
        app.error = None;
        return;
    }
    let w = (text_width(ui, &text, 13.5) + 44.0).min(full.width() - 40.0);
    let r = Rect::from_center_size(Pos2::new(full.center().x, full.top() + 84.0), vec2(w, 42.0));
    glass(ui.painter(), r, 14, 1.0);
    scroll_text(ui, r.shrink2(vec2(20.0, 4.0)), &text, FontId::proportional(13.5), Color32::from_rgb(255, 138, 138), true, true);
    ui.ctx().request_repaint_after(Duration::from_millis(500));
}

// ───────────────────────────── controls ─────────────────────────────

fn draw_controls(app: &mut App, ui: &mut Ui, full: Rect) {
    let ctx = ui.ctx().clone();
    let shade = Rect::from_min_max(Pos2::new(full.left(), full.bottom() - 170.0), full.max);
    gradient_rect(ui.painter(), shade, Color32::TRANSPARENT, Color32::from_black_alpha(150));
    let w = (full.width() - 36.0).min(960.0);
    let r = Rect::from_min_size(Pos2::new(full.center().x - w / 2.0, full.bottom() - 110.0), vec2(w, 92.0));
    // swallow clicks between the buttons
    ui.interact(r, ui.scope_id().with("bar"), Sense::click_and_drag());
    glass(ui.painter(), r, 22, 1.0);

    // progress
    let y = r.top() + 23.0;
    let shown = app.seeking.map_or(app.pos, |f| f as f64 * app.duration);
    let font = FontId::monospace(12.0);
    ui.painter().text(Pos2::new(r.left() + 20.0, y), Align2::LEFT_CENTER, fmt_time(shown), font.clone(), TEXT);
    let left = format!("-{}", fmt_time(app.duration - shown));
    ui.painter().text(Pos2::new(r.right() - 20.0, y), Align2::RIGHT_CENTER, left, font, DIM);
    let bar = Rect::from_min_max(Pos2::new(r.left() + 82.0, y - 9.0), Pos2::new(r.right() - 88.0, y + 9.0));
    let frac = if app.duration > 0.0 { (shown / app.duration) as f32 } else { 0.0 };
    let (resp, new) = h_slider(ui, "seek", bar, frac, ACCENT);
    if app.duration > 0.0 {
        if let Some(p) = resp.hover_pos().filter(|_| app.seeking.is_none()) {
            let f = ((p.x - bar.left()) / bar.width()).clamp(0.0, 1.0);
            time_bubble(ui, Pos2::new(p.x, r.top() - 16.0), f as f64 * app.duration);
        }
        if let Some(v) = new {
            // follow the pointer in the picture, precise seek on release
            if app.seeking != Some(v) && app.session.is_none() && resp.dragged() {
                if let Some(p) = &app.player {
                    p.mpv.command_async(&["seek", &format!("{:.2}", v as f64 * app.duration), "absolute+keyframes"]);
                }
            }
            app.seeking = Some(v);
            time_bubble(ui, Pos2::new(bar.left() + bar.width() * v, r.top() - 16.0), v as f64 * app.duration);
        }
        if resp.drag_stopped() || resp.clicked() {
            if let Some(v) = app.seeking.take() {
                app.seek_to(v as f64 * app.duration);
            }
        }
    }

    // buttons
    let y = r.top() + 60.0;
    let cx = r.center().x;
    let has = (app.has(-1), app.has(1));
    if has.0 && icon_button(ui, "prev", Pos2::new(cx - 104.0, y), 38.0, Icon::Prev, false, app.tr(K::Previous)).clicked() {
        app.step(-1);
    }
    if icon_button(ui, "back", Pos2::new(cx - 56.0, y), 42.0, Icon::Back, false, "").clicked() {
        app.seek_by(-10.0);
    }
    let pc = Pos2::new(cx, y);
    let resp = ui.interact(Rect::from_center_size(pc, vec2(50.0, 50.0)), ui.scope_id().with("play"), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Play"));
    ui.painter().circle_filled(pc, if resp.hovered() { 24.5 } else { 23.0 }, ACCENT);
    let ic = if app.is_paused() { Icon::Play } else { Icon::Pause };
    paint_icon(ui.painter(), ic, if ic == Icon::Play { pc + vec2(1.0, 0.0) } else { pc }, 9.0, Color32::WHITE);
    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        app.toggle_play();
    }
    if icon_button(ui, "fwd", Pos2::new(cx + 56.0, y), 42.0, Icon::Forward, false, "").clicked() {
        app.seek_by(10.0);
    }
    if has.1 && icon_button(ui, "next", Pos2::new(cx + 104.0, y), 38.0, Icon::Next, false, app.tr(K::NextItem)).clicked() {
        app.step(1);
    }

    // volume
    let v = app.volume();
    let muted = app.muted || v == 0.0;
    if icon_button(ui, "mute", Pos2::new(r.left() + 34.0, y), 36.0, if muted { Icon::Muted } else { Icon::Volume }, false, app.tr(K::Mute)).clicked() {
        app.toggle_mute();
    }
    let vw = (r.width() * 0.5 - 104.0 - 24.0 - 64.0 - 20.0).clamp(40.0, 110.0);
    let vr = Rect::from_min_size(Pos2::new(r.left() + 58.0, y - 9.0), vec2(vw, 18.0));
    if let (_, Some(n)) = h_slider(ui, "vol", vr, if app.muted { 0.0 } else { v }, Color32::from_rgb(208, 213, 224)) {
        app.set_volume(n);
    }

    // right side
    let mut x = r.right() - 32.0;
    let fs = if app.fullscreen { Icon::Windowed } else { Icon::Fullscreen };
    if icon_button(ui, "fs", Pos2::new(x, y), 36.0, fs, false, app.tr(K::Fullscreen)).clicked() {
        app.toggle_fullscreen(&ctx);
    }
    // in a small window one button opens the panel, its tabs lead to the rest
    let roomy = w > 720.0;
    for (id, ic, p, k) in [
        ("b-list", Icon::List, Panel::Playlist, K::Playlist),
        ("b-cast", Icon::Cast, Panel::Cast, K::Cast),
        ("b-video", Icon::Tune, Panel::Video, K::Picture),
        ("b-subs", Icon::Tracks, Panel::Subs, K::Subtitles),
        ("b-audio", Icon::Audio, Panel::Audio, K::AudioTrack),
    ] {
        if !roomy && matches!(p, Panel::Subs | Panel::Audio) {
            continue;
        }
        x -= 40.0;
        let active = app.panel == Some(p) || (p == Panel::Cast && app.session.is_some());
        if icon_button(ui, id, Pos2::new(x, y), 36.0, ic, active, app.tr(k)).clicked() {
            toggle_panel(app, p);
        }
    }
    if app.speed != 1.0 && w > 720.0 {
        ui.painter().text(Pos2::new(x - 26.0, y), Align2::RIGHT_CENTER, format!("{}×", app.speed), FontId::proportional(12.5), ACCENT);
    }
}

fn time_bubble(ui: &Ui, at: Pos2, t: f64) {
    let s = fmt_time(t);
    let r = Rect::from_center_size(at, vec2(text_width(ui, &s, 12.5) + 20.0, 25.0));
    glass(ui.painter(), r, 9, 1.0);
    ui.painter().text(r.center(), Align2::CENTER_CENTER, s, FontId::proportional(12.5), TEXT);
}

// ───────────────────────────── start screen ─────────────────────────────

fn draw_home(app: &mut App, ui: &mut Ui, full: Rect) {
    ui.painter().rect_filled(full, 0.0, BG);
    gradient_rect(
        ui.painter(),
        Rect::from_min_size(full.min, vec2(full.width(), full.height() * 0.65)),
        ACCENT.gamma_multiply(0.20),
        Color32::TRANSPARENT,
    );
    let resp = ui.interact(Rect::from_min_size(full.min, vec2(full.width(), 60.0)), egui::Id::unique("drag"), Sense::drag());
    if resp.drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    let top = full.top() + 30.0;
    ui.painter().text(Pos2::new(full.left() + left_inset(app), top), Align2::LEFT_CENTER, "K I N O R A", FontId::proportional(12.0), ACCENT);
    let gear = icon_button(ui, "gear", Pos2::new(full.right() - 34.0, top), 36.0, Icon::Gear, app.panel == Some(Panel::Settings), app.tr(K::Settings));
    if gear.clicked() {
        toggle_panel(app, Panel::Settings);
    }

    let recent = app.settings.recent.clone();
    let rows = recent.len().min(((full.height() - 400.0) / 44.0).max(0.0) as usize).min(6);
    let block = 230.0 + if rows > 0 { 44.0 + rows as f32 * 44.0 } else { 0.0 };
    let mut y = full.center().y - block / 2.0 + 10.0;
    let cx = full.center().x;

    // logo
    let logo = Rect::from_center_size(Pos2::new(cx, y + 46.0), vec2(92.0, 92.0));
    let sh = egui::Shadow { offset: [0, 12], blur: 44, spread: 0, color: ACCENT.gamma_multiply(0.45) };
    ui.painter().add(sh.as_shape(logo, CornerRadius::same(24)));
    ui.painter().rect_filled(logo, CornerRadius::same(24), Color32::from_rgb(34, 29, 76));
    ui.painter().rect_stroke(logo, CornerRadius::same(24), Stroke::new(1.0, Color32::from_white_alpha(28)), StrokeKind::Inside);
    paint_icon(ui.painter(), Icon::Play, logo.center() + vec2(3.0, 0.0), 24.0, Color32::from_rgb(214, 206, 255));
    y += 122.0;

    if let Some(e) = app.fatal.clone() {
        let r = Rect::from_center_size(Pos2::new(cx, y + 6.0), vec2(full.width() - 60.0, 22.0));
        scroll_text(ui, r, app.tr(K::ErrEngine), FontId::proportional(17.0), Color32::from_rgb(255, 138, 138), true, true);
        scroll_text(ui, r.translate(vec2(0.0, 28.0)), &e, FontId::proportional(13.0), DIM, true, true);
        let how = if cfg!(target_os = "macos") {
            "brew install mpv"
        } else if cfg!(windows) {
            "libmpv-2.dll → kinora.exe"
        } else {
            "sudo apt install libmpv2"
        };
        scroll_text(ui, r.translate(vec2(0.0, 58.0)), how, FontId::monospace(13.5), TEXT, true, true);
        return;
    }

    let line = Rect::from_center_size(Pos2::new(cx, y + 6.0), vec2(full.width() - 60.0, 24.0));
    scroll_text(ui, line, app.tr(K::DropHint), FontId::proportional(17.0), TEXT, true, false);
    y += 36.0;
    let b = vec2(186.0, 42.0);
    if primary_button(ui, "open", Rect::from_min_size(Pos2::new(cx - b.x - 6.0, y), b), app.tr(K::OpenFile), ACCENT).clicked() {
        pick_file(app);
    }
    if ghost_button(ui, "folder", Rect::from_min_size(Pos2::new(cx + 6.0, y), b), app.tr(K::OpenFolder)).clicked() {
        pick_folder(app);
    }
    y += 76.0;

    if rows > 0 {
        let w = (full.width() - 60.0).min(560.0);
        let x0 = cx - w / 2.0;
        ui.painter().text(Pos2::new(x0 + 4.0, y), Align2::LEFT_CENTER, app.tr(K::Recent).to_uppercase(), FontId::proportional(11.5), ACCENT);
        let clear = app.tr(K::Clear);
        let cw = text_width(ui, clear, 12.0);
        let cr = Rect::from_min_size(Pos2::new(x0 + w - cw - 4.0, y - 10.0), vec2(cw, 20.0));
        let resp = ui.interact(cr, ui.scope_id().with("clear"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        ui.painter().text(cr.center(), Align2::CENTER_CENTER, clear, FontId::proportional(12.0), if resp.hovered() { TEXT } else { DIM });
        if resp.clicked() {
            app.settings.recent.clear();
        }
        y += 18.0;
        for (i, item) in recent.iter().take(rows).enumerate() {
            let r = Rect::from_min_size(Pos2::new(x0, y), vec2(w, 40.0));
            let folder = Path::new(item).parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
            if list_row(ui, ("recent", i), r, if Path::new(item).is_dir() { Icon::Folder } else { Icon::File }, &media::display_name(item), folder.as_deref().unwrap_or(""), false).clicked() {
                app.open(vec![item.clone()]);
            }
            y += 44.0;
        }
    }
}

fn list_row(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, r: Rect, ic: Icon, title: &str, note: &str, active: bool) -> egui::Response {
    let resp = ui.interact(r, ui.scope_id().with(id), Sense::click());
    let fill = match (active, resp.hovered()) {
        (true, _) => ACCENT.gamma_multiply(0.22),
        (_, true) => Color32::from_white_alpha(20),
        _ => Color32::from_white_alpha(8),
    };
    ui.painter().rect_filled(r, CornerRadius::same(11), fill);
    paint_icon(ui.painter(), ic, Pos2::new(r.left() + 22.0, r.center().y), 7.5, if active { ACCENT } else { DIM });
    let nw = if note.is_empty() { 0.0 } else { text_width(ui, note, 12.0).min(r.width() * 0.32) + 12.0 };
    let t = Rect::from_min_max(Pos2::new(r.left() + 42.0, r.top()), Pos2::new(r.right() - 12.0 - nw, r.bottom()));
    scroll_text(ui, t, title, FontId::proportional(13.5), TEXT, false, resp.hovered());
    if nw > 0.0 {
        let n = Rect::from_min_max(Pos2::new(t.right() + 12.0, r.top()), Pos2::new(r.right() - 12.0, r.bottom()));
        scroll_text(ui, n, note, FontId::proportional(12.0), DIM, false, false);
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

// ───────────────────────────── casting ─────────────────────────────

fn draw_cast_stage(app: &mut App, ui: &mut Ui, full: Rect) {
    ui.painter().rect_filled(full, 0.0, BG);
    gradient_rect(ui.painter(), full, ACCENT.gamma_multiply(0.24), Color32::TRANSPARENT);
    let Some(s) = &app.session else { return };
    let p = s.progress();
    let c = full.center() - vec2(0.0, 60.0);
    if p.phase == Phase::Connecting {
        let t = ui.input(|i| i.time) as f32;
        for k in 0..3 {
            let f = (t * 0.5 + k as f32 / 3.0).fract();
            ui.painter().circle_stroke(c, 56.0 + 60.0 * f, Stroke::new(1.5, ACCENT.gamma_multiply(0.5 * (1.0 - f))));
        }
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }
    ui.painter().circle_filled(c, 54.0, ACCENT.gamma_multiply(0.22));
    paint_icon(ui.painter(), Icon::Tv, c, 24.0, TEXT);
    let line = |dy: f32, h: f32| Rect::from_center_size(Pos2::new(full.center().x, c.y + dy), vec2(full.width() - 60.0, h));
    scroll_text(ui, line(82.0, 18.0), app.tr(K::CastingTo), FontId::proportional(13.0), DIM, true, false);
    scroll_text(ui, line(108.0, 28.0), &s.device.name, FontId::proportional(22.0), TEXT, true, false);
    let how = match p.prepared {
        Some(f) => format!("{}… {:.0}%", app.tr(K::CastPreparing), f * 100.0),
        None if p.phase == Phase::Connecting => app.tr(K::CastConnecting).to_string(),
        None => mode_text(app, p.mode).to_string(),
    };
    if let Some(f) = p.prepared {
        let r = Rect::from_center_size(Pos2::new(full.center().x, c.y + 158.0), vec2(220.0, 4.0));
        ui.painter().rect_filled(r, 2.0, Color32::from_white_alpha(30));
        ui.painter().rect_filled(r.with_max_x(r.left() + r.width() * f), 2.0, ACCENT);
    }
    scroll_text(ui, line(136.0, 18.0), &how, FontId::proportional(12.5), DIM, true, false);
}

fn mode_text(app: &App, m: Mode) -> &'static str {
    app.tr(match m {
        Mode::Direct => K::CastDirect,
        Mode::Remux => K::CastRemux,
        Mode::Transcode => K::CastTranscode,
    })
}

// ───────────────────────────── side panel ─────────────────────────────

fn draw_panel(app: &mut App, root: &mut Ui, full: Rect, t: f32) {
    let bottom = if app.current.is_some() { 124.0 } else { 18.0 };
    let r = Rect::from_min_max(
        Pos2::new(full.right() - PANEL_W - 18.0, full.top() + 58.0),
        Pos2::new(full.right() - 18.0, full.bottom() - bottom),
    )
    .translate(vec2((1.0 - t) * 40.0, 0.0));
    root.scope(|ui| {
        ui.set_opacity(t);
        ui.interact(r, egui::Id::unique("panel-bg"), Sense::click_and_drag());
        glass(ui.painter(), r, 20, 1.0);
        let panel = app.panel_shown;
        let title = app.tr(match panel {
            Panel::Playlist => K::Playlist,
            Panel::Video | Panel::Audio | Panel::Subs => K::Picture,
            Panel::Info => K::Info,
            Panel::Cast => K::Cast,
            Panel::Settings => K::Settings,
        });
        let head = Rect::from_min_size(r.min, vec2(r.width(), 50.0));
        let ta = Rect::from_min_max(head.min + vec2(20.0, 4.0), head.max - vec2(56.0, 0.0));
        if matches!(panel, Panel::Video | Panel::Audio | Panel::Subs) {
            draw_tabs(app, ui, ta.expand2(vec2(6.0, 0.0)), panel);
        } else {
            scroll_text(ui, ta, title, FontId::proportional(16.0), TEXT, false, false);
        }
        if icon_button(ui, "close-panel", Pos2::new(r.right() - 28.0, head.center().y + 1.0), 32.0, Icon::Close, false, "").clicked() {
            app.panel = None;
        }
        let body = Rect::from_min_max(Pos2::new(r.left() + 16.0, head.bottom()), r.max - vec2(8.0, 14.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            ui.set_clip_rect(body);
            egui::ScrollArea::vertical().id_salt(panel as u8).auto_shrink([false, false]).show(ui, |ui| {
                ui.set_width(body.width() - 10.0);
                ui.spacing_mut().item_spacing.y = 5.0;
                match panel {
                    Panel::Playlist => panel_playlist(app, ui),
                    Panel::Video => panel_video(app, ui),
                    Panel::Audio => panel_audio(app, ui),
                    Panel::Subs => panel_subs(app, ui),
                    Panel::Info => panel_info(app, ui),
                    Panel::Cast => panel_cast(app, ui),
                    Panel::Settings => panel_settings(app, ui),
                }
            });
        });
    });
}

fn row(ui: &mut Ui, h: f32) -> Rect {
    ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover()).0
}

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    let r = row(ui, 20.0);
    ui.painter().text(r.left_center(), Align2::LEFT_CENTER, text.to_uppercase(), FontId::proportional(11.5), ACCENT);
}

fn note(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).size(12.5).color(DIM)).wrap());
}

fn panel_playlist(app: &mut App, ui: &mut Ui) {
    let r = row(ui, 36.0);
    let (a, b) = r.split_left_right_at_fraction(0.5);
    if ghost_button(ui, "pl-file", a.with_max_x(a.right() - 4.0), app.tr(K::OpenFile)).clicked() {
        pick_file(app);
    }
    if ghost_button(ui, "pl-dir", b.with_min_x(b.left() + 4.0), app.tr(K::OpenFolder)).clicked() {
        pick_folder(app);
    }
    ui.add_space(4.0);
    let mut play = None;
    for (i, item) in app.items.iter().enumerate() {
        let r = row(ui, 38.0);
        if !ui.is_rect_visible(r) {
            continue;
        }
        let cur = app.current == Some(i);
        if list_row(ui, ("item", i), r, if cur { Icon::Play } else { Icon::File }, &media::display_name(item), "", cur).clicked() {
            play = Some(i);
        }
    }
    if let Some(i) = play {
        app.play_index(i);
    }
}

fn draw_tabs(app: &mut App, ui: &mut Ui, area: Rect, panel: Panel) {
    let tabs = [(Panel::Video, Icon::Tune, K::VideoTab), (Panel::Audio, Icon::Audio, K::Audio), (Panel::Subs, Icon::Tracks, K::Subtitles)];
    let widths = tabs.map(|t| text_width(ui, app.tr(t.2), 13.5) + 24.0);
    let gap = ((area.width() - widths.iter().sum::<f32>()) / 3.0).max(2.0);
    let mut x = area.left();
    for ((p, ic, k), w) in tabs.into_iter().zip(widths) {
        let r = Rect::from_min_size(Pos2::new(x, area.top() + 6.0), vec2(w + gap, area.height() - 6.0));
        x += w + gap;
        let resp = ui.interact(r, ui.scope_id().with(("tab", p as u8)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let on = p == panel;
        let col = if on || resp.hovered() { TEXT } else { DIM };
        let x0 = r.center().x - w / 2.0;
        paint_icon(ui.painter(), ic, Pos2::new(x0 + 8.0, r.center().y), 7.0, if on { ACCENT } else { col });
        ui.painter().text(Pos2::new(x0 + 22.0, r.center().y), Align2::LEFT_CENTER, app.tr(k), FontId::proportional(13.5), col);
        if on {
            ui.painter().rect_filled(Rect::from_min_max(Pos2::new(x0, r.bottom() - 2.0), Pos2::new(x0 + w, r.bottom())), 1.0, ACCENT);
        }
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, app.tr(k)));
        if resp.clicked() {
            app.panel = Some(p);
        }
    }
}

/// The tracks of one kind with an "off" row on top. Returns the clicked choice.
fn track_list(app: &App, ui: &mut Ui, kind: TrackKind, second: bool) -> Option<Option<i64>> {
    let list: Vec<_> = app.tracks.iter().filter(|t| t.kind == kind).collect();
    let on = |t: &media::Track| if second { t.second } else { t.selected };
    let none = !list.iter().any(|t| on(t));
    let mut out = None;
    let r = row(ui, 32.0);
    if list_row(ui, (kind as u8, second, -1i64), r, if none { Icon::Check } else { Icon::Close }, app.tr(K::Off), "", none).clicked() {
        out = Some(None);
    }
    let ic = match kind {
        TrackKind::Video => Icon::File,
        TrackKind::Audio => Icon::Audio,
        TrackKind::Sub => Icon::Tracks,
    };
    for t in list {
        let r = row(ui, 32.0);
        let text = format!("#{}  {}", t.id, t.describe());
        let note = if t.default { app.tr(K::ByDefault) } else { "" };
        if list_row(ui, (kind as u8, second, t.id), r, if on(t) { Icon::Check } else { ic }, &text, note, on(t)).clicked() {
            out = Some(Some(t.id));
        }
    }
    out
}

/// Heading with a button that returns the group to its defaults. True when clicked.
fn heading_reset(ui: &mut Ui, text: &str, tip: &str, changed: bool) -> bool {
    heading(ui, text);
    if !changed {
        return false;
    }
    let r = ui.min_rect();
    icon_button(ui, &format!("reset-{text}"), Pos2::new(r.right() - 12.0, r.bottom() - 10.0), 24.0, Icon::Reset, false, tip).clicked()
}

fn number(ui: &mut Ui, r: Rect, v: &mut f64, range: std::ops::RangeInclusive<f64>, suffix: &str) -> bool {
    ui.put(r, egui::DragValue::new(v).range(range).speed(0.02).max_decimals(2).suffix(suffix)).changed()
}

/// Slider with marks at both ends and the middle, and a field for the exact value.
fn delay_row(ui: &mut Ui, id: &str, value: f64) -> Option<f64> {
    let r = row(ui, 26.0);
    let s = Rect::from_min_max(r.min + vec2(8.0, 0.0), Pos2::new(r.right() - 88.0, r.bottom()));
    let mut out = centre_slider(ui, id, s, (value / 10.0 + 0.5) as f32, 0.5).map(|v| ((v as f64 - 0.5) * 200.0).round() / 20.0);
    let mut v = value;
    if number(ui, Rect::from_min_max(Pos2::new(r.right() - 72.0, r.top()), r.max), &mut v, -600.0..=600.0, " s") {
        out = Some(v);
    }
    let l = row(ui, 12.0);
    for (x, a, t) in [(s.left(), Align2::LEFT_CENTER, "−5 s"), (s.center().x, Align2::CENTER_CENTER, "0"), (s.right(), Align2::RIGHT_CENTER, "+5 s")] {
        ui.painter().text(Pos2::new(x, l.center().y), a, t, FontId::proportional(10.5), DIM);
    }
    out
}

/// Preset proportions and a field for any other. Returns the new choice, empty = original.
fn ratio_row(ui: &mut Ui, id: &str, first: &str, current: &str, input: &mut String) -> Option<String> {
    let mut labels = vec![first];
    labels.extend(RATIOS);
    let sel = if current.is_empty() { Some(0) } else { RATIOS.iter().position(|r| *r == current).map(|i| i + 1) };
    let mut out = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let w = ui.available_width() - 62.0;
        ui.allocate_ui(vec2(w, 30.0), |ui| {
            if let Some(i) = segments(ui, id, &labels, sel) {
                input.clear();
                out = Some(if i == 0 { String::new() } else { RATIOS[i - 1].to_string() });
            }
        });
        let e = ui.add_sized(vec2(56.0, 28.0), egui::TextEdit::singleline(input).hint_text("2.35:1").align(egui::Align2::LEFT_CENTER).font(FontId::proportional(12.5)));
        if e.lost_focus() && media::parse_ratio(input).is_some() {
            out = Some(input.trim().to_string());
        }
    });
    out
}

fn panel_video(app: &mut App, ui: &mut Ui) {
    heading(ui, app.tr(K::VideoTrack));
    if let Some(id) = track_list(app, ui, TrackKind::Video, false) {
        app.select_track(TrackKind::Video, id);
    }

    heading(ui, app.tr(K::Aspect));
    let mut input = std::mem::take(&mut app.aspect_input);
    if let Some(v) = ratio_row(ui, "aspect", app.tr(K::AsIs), &app.picture.aspect, &mut input) {
        app.set_aspect(&v);
    }
    app.aspect_input = input;
    heading(ui, app.tr(K::Crop));
    let mut input = std::mem::take(&mut app.crop_input);
    if let Some(v) = ratio_row(ui, "crop", app.tr(K::Off), &app.picture.crop, &mut input) {
        app.set_crop(&v);
    }
    app.crop_input = input;
    heading(ui, app.tr(K::Rotation));
    if let Some(i) = segments(ui, "rotation", &["0°", "90°", "180°", "270°"], Some((app.picture.rotate / 90) as usize)) {
        app.set_rotation(i as i64 * 90);
    }

    // 0.25× … 16×, evenly spaced by factors of two
    if heading_reset(ui, app.tr(K::Speed), app.tr(K::Reset), app.speed != 1.0) {
        app.set_speed(1.0);
    }
    let r = row(ui, 26.0);
    let s = Rect::from_min_max(r.min + vec2(8.0, 0.0), Pos2::new(r.right() - 88.0, r.bottom()));
    if let Some(v) = centre_slider(ui, "speed", s, ((app.speed.log2() + 2.0) / 6.0) as f32, 1.0 / 3.0) {
        let v = 2f64.powf(v as f64 * 6.0 - 2.0);
        let step = if v < 2.0 { 20.0 } else { 4.0 };
        app.set_speed(((v * step).round() / step).clamp(0.25, 16.0));
    }
    let mut v = app.speed;
    if number(ui, Rect::from_min_max(Pos2::new(r.right() - 72.0, r.top()), r.max), &mut v, 0.25..=16.0, "×") {
        app.set_speed(v);
    }
    let l = row(ui, 12.0);
    for (t, x) in [("0.25×", 0.0), ("1×", 2.0), ("4×", 4.0), ("16×", 6.0)] {
        let a = if x == 0.0 { Align2::LEFT_CENTER } else if x == 6.0 { Align2::RIGHT_CENTER } else { Align2::CENTER_CENTER };
        ui.painter().text(Pos2::new(s.left() + s.width() * x / 6.0, l.center().y), a, t, FontId::proportional(10.5), DIM);
    }

    ui.add_space(6.0);
    let labels = [K::HwDecoding, K::Deinterlace, K::HdrOutput].map(|k| app.tr(k));
    let mut changed = switch_row(ui, "hw", labels[0], &mut app.settings.hwdec);
    let mut di = app.picture.deinterlace;
    if switch_row(ui, "deint", labels[1], &mut di) {
        app.set_deinterlace(di);
    }
    changed |= switch_row(ui, "hdr", labels[2], &mut app.settings.hdr_output);
    if changed {
        app.apply_settings();
    }

    let touched = app.picture.eq.iter().any(|v| *v != 0.0);
    if heading_reset(ui, app.tr(K::Picture), app.tr(K::Reset), touched) {
        (0..5).for_each(|i| app.set_picture(i, 0.0));
    }
    for (i, k) in [K::Brightness, K::Contrast, K::Saturation, K::Gamma, K::Hue].into_iter().enumerate() {
        let r = row(ui, 26.0);
        scroll_text(ui, r.with_max_x(r.left() + 104.0), app.tr(k), FontId::proportional(13.0), TEXT, false, false);
        let v = app.picture.eq[i];
        let s = Rect::from_min_max(Pos2::new(r.left() + 116.0, r.top()), Pos2::new(r.right() - 46.0, r.bottom()));
        if let Some(n) = centre_slider(ui, crate::PICTURE[i], s, v / 200.0 + 0.5, 0.5) {
            app.set_picture(i, (n - 0.5) * 200.0);
        }
        ui.painter().text(r.right_center(), Align2::RIGHT_CENTER, format!("{v:+.0}"), FontId::proportional(12.0), DIM);
    }
}

fn panel_audio(app: &mut App, ui: &mut Ui) {
    heading(ui, app.tr(K::AudioTrack));
    if let Some(id) = track_list(app, ui, TrackKind::Audio, false) {
        app.select_track(TrackKind::Audio, id);
    }
    let r = row(ui, 34.0);
    if ghost_button(ui, "load-audio", r, app.tr(K::LoadAudio)).clicked() {
        if let Some(f) = rfd::FileDialog::new().add_filter(app.tr(K::Audio), media::AUDIO_EXT).add_filter("*", &["*"]).pick_file() {
            app.add_audio(&f.to_string_lossy());
        }
    }
    if heading_reset(ui, app.tr(K::AudioDelay), app.tr(K::Reset), app.audio_delay != 0.0) {
        app.set_audio_delay(0.0);
    }
    if let Some(v) = delay_row(ui, "audio-delay", app.audio_delay) {
        app.set_audio_delay(v);
    }

    let touched = app.settings.eq.iter().any(|g| *g != 0.0);
    if heading_reset(ui, app.tr(K::Equalizer), app.tr(K::Reset), touched) {
        app.settings.eq = Default::default();
        app.apply_equalizer();
    }
    let r = row(ui, 176.0);
    let w = (r.width() - 40.0) / 10.0;
    let max = crate::settings::EQ_MAX;
    let bars = Rect::from_min_size(r.min, vec2(r.width() - 40.0, 150.0));
    for (v, y) in [(max, bars.top() + 8.0), (0.0, bars.center().y), (-max, bars.bottom() - 8.0)] {
        ui.painter().hline(bars.x_range(), y, Stroke::new(1.0, Color32::from_white_alpha(12)));
        ui.painter().text(Pos2::new(r.right(), y), Align2::RIGHT_CENTER, if v == 0.0 { "0 dB".into() } else { format!("{v:+.0} dB") }, FontId::proportional(10.0), DIM);
    }
    for (i, f) in crate::settings::EQ_BANDS.iter().enumerate() {
        let b = Rect::from_min_size(Pos2::new(bars.left() + i as f32 * w, bars.top()), vec2(w, bars.height()));
        let g = app.settings.eq[i];
        let (resp, new) = eq_slider(ui, &format!("eq{i}"), b, g, max);
        if let Some(n) = new.filter(|n| *n != g) {
            app.settings.eq[i] = n;
            app.apply_equalizer();
        }
        if resp.hovered() || resp.dragged() {
            resp.on_hover_text(format!("{f} Hz  {g:+.1} dB"));
        }
        let label = if *f >= 1000.0 { format!("{}k", f / 1000.0) } else { format!("{f:.0}") };
        ui.painter().text(Pos2::new(b.center().x, b.bottom() + 12.0), Align2::CENTER_CENTER, label, FontId::proportional(10.5), DIM);
    }
}

fn color_button(ui: &mut Ui, center: Pos2, c: &mut [u8; 4]) -> bool {
    let mut col = Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]);
    let r = Rect::from_center_size(center, vec2(36.0, 22.0));
    let resp = ui
        .scope_builder(egui::UiBuilder::new().max_rect(r), |ui| {
            ui.spacing_mut().interact_size = r.size();
            egui::color_picker::color_edit_button_srgba(ui, &mut col, egui::color_picker::Alpha::OnlyBlend)
        })
        .inner;
    if resp.changed() {
        *c = col.to_srgba_unmultiplied();
    }
    resp.changed()
}

fn panel_subs(app: &mut App, ui: &mut Ui) {
    heading(ui, app.tr(K::Subtitles));
    if let Some(id) = track_list(app, ui, TrackKind::Sub, false) {
        app.select_track(TrackKind::Sub, id);
    }
    if app.tracks.iter().filter(|t| t.kind == TrackKind::Sub).count() > 1 {
        heading(ui, app.tr(K::SecondSubs));
        if let Some(id) = track_list(app, ui, TrackKind::Sub, true) {
            app.select_second_subs(id);
        }
    }
    let (a, b) = row(ui, 34.0).split_left_right_at_fraction(0.54);
    if ghost_button(ui, "load-subs", a.with_max_x(a.right() - 4.0), app.tr(K::LoadSubs)).clicked() {
        if let Some(f) = rfd::FileDialog::new().add_filter(app.tr(K::Subtitles), media::SUB_EXT).pick_file() {
            app.open(vec![f.to_string_lossy().into_owned()]);
        }
    }
    if ghost_button(ui, "find-subs", b.with_min_x(b.left() + 4.0), app.tr(K::FindOnline)).clicked() {
        if let Some(i) = app.current.and_then(|c| app.items.get(c)) {
            ui.ctx().open_url(egui::OpenUrl::new_tab(subtitle_search(&media::display_name(i))));
        }
    }
    if heading_reset(ui, app.tr(K::SubDelay), app.tr(K::Reset), app.sub_delay != 0.0) {
        app.set_sub_delay(0.0);
    }
    if let Some(v) = delay_row(ui, "sub-delay", app.sub_delay) {
        app.set_sub_delay(v);
    }

    let d = crate::settings::Settings::default();
    let s = &app.settings;
    let touched = s.sub_scale != d.sub_scale || s.sub_pos != d.sub_pos || s.sub_style != d.sub_style;
    if heading_reset(ui, app.tr(K::TextStyle), app.tr(K::Reset), touched) {
        (app.settings.sub_scale, app.settings.sub_pos, app.settings.sub_style) = (d.sub_scale, d.sub_pos, d.sub_style);
        app.apply_settings();
        app.apply_sub_style();
    }
    let label = |ui: &mut Ui, k: K, app: &App| {
        let r = row(ui, 28.0);
        scroll_text(ui, r.with_max_x(r.left() + 112.0), app.tr(k), FontId::proportional(13.0), TEXT, false, false);
        r
    };
    let slider = |r: Rect| Rect::from_min_max(Pos2::new(r.left() + 122.0, r.top()), Pos2::new(r.right() - 50.0, r.bottom()));
    let value = |ui: &Ui, r: Rect, t: String| {
        ui.painter().text(r.right_center(), Align2::RIGHT_CENTER, t, FontId::proportional(12.0), DIM);
    };
    let r = label(ui, K::Size, app);
    let v = app.settings.sub_scale;
    if let Some(n) = centre_slider(ui, "sub-scale", slider(r), (v.log2() + 1.0) / 2.32, 1.0 / 2.32) {
        app.settings.sub_scale = ((2f32.powf(n * 2.32 - 1.0) * 20.0).round() / 20.0).clamp(0.5, 2.5);
        app.apply_settings();
    }
    value(ui, r, format!("{:.0}%", v * 100.0));
    let r = label(ui, K::Position, app);
    if let Some(n) = centre_slider(ui, "sub-pos", slider(r), app.settings.sub_pos / 100.0, 1.0) {
        app.settings.sub_pos = (n * 100.0).round();
    }
    value(ui, r, format!("{:.0}%", app.settings.sub_pos));

    let mut st = app.settings.sub_style.clone();
    let r = label(ui, K::Font, app);
    let fonts = app.fonts.clone();
    let system = app.tr(K::LangAuto);
    ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_max(Pos2::new(r.left() + 122.0, r.top() + 1.0), r.max)), |ui| {
        let shown = if st.font.is_empty() { system.to_string() } else { st.font.clone() };
        egui::ComboBox::from_id_salt("sub-font").width(ui.available_width() - 4.0).selected_text(shown).truncate().show_ui(ui, |ui| {
            ui.selectable_value(&mut st.font, String::new(), system);
            for f in fonts.names() {
                ui.selectable_value(&mut st.font, f.clone(), f);
            }
        });
    });
    for (k, color, size) in [
        (K::Color, &mut st.color, Some((&mut st.size, 10.0..=200.0))),
        (K::Outline, &mut st.outline_color, Some((&mut st.outline, 0.0..=20.0))),
        (K::Background, &mut st.back_color, None),
    ] {
        let r = label(ui, k, app);
        color_button(ui, Pos2::new(r.left() + 142.0, r.center().y), color);
        if let Some((v, range)) = size {
            ui.put(Rect::from_min_max(Pos2::new(r.right() - 72.0, r.top() + 2.0), r.max - vec2(0.0, 2.0)), egui::DragValue::new(v).range(range).speed(0.2).max_decimals(1));
        }
    }
    if st != app.settings.sub_style {
        app.settings.sub_style = st;
        app.apply_sub_style();
    }
    note(ui, app.tr(K::StyleNote));
}

/// Web page with subtitles for a film; opened in the browser when the user asks for it.
fn subtitle_search(name: &str) -> String {
    let words: Vec<String> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect())
        .collect();
    format!("https://www.opensubtitles.org/search2/sublanguageid-all/moviename-{}", words.join("+"))
}

fn panel_info(app: &mut App, ui: &mut Ui) {
    let i = app.info.clone();
    if !i.has_video && i.audio.is_empty() {
        return;
    }
    if i.has_video {
        let r = row(ui, 44.0);
        let (a, b, fg) = range_colors(i.range);
        let label = i.range.label();
        let b_ = Rect::from_min_size(r.min + vec2(0.0, 4.0), vec2(text_width(ui, label, 17.0) + 28.0, 32.0));
        if i.range.is_hdr() {
            gradient_pill(ui.painter(), b_, a, b);
        } else {
            ui.painter().rect_filled(b_, CornerRadius::same(9), Color32::from_white_alpha(26));
        }
        ui.painter().text(b_.center(), Align2::CENTER_CENTER, label, FontId::proportional(17.0), fg);
    }
    let mut lines: Vec<(K, String)> = Vec::new();
    if i.has_video {
        let base = match i.gamma.as_str() {
            "pq" => "PQ (HDR10)",
            "hlg" => "HLG",
            _ => "SDR",
        };
        let range = match i.range {
            Range::DolbyVision(0) => format!("Dolby Vision · {base}"),
            Range::DolbyVision(5) => format!("Dolby Vision, {} 5", app.tr(K::Profile)),
            Range::DolbyVision(p) => format!("Dolby Vision, {} {p} · {base}", app.tr(K::Profile)),
            r => r.label().to_string(),
        };
        lines.push((K::DynamicRange, range));
        if i.range.is_hdr() {
            lines.push((K::Output, app.tr(if app.hdr_active { K::OutputHdr } else { K::OutputTone }).into()));
        }
        lines.push((K::Resolution, format!("{} × {} · {}", i.w, i.h, media::resolution_label(i.w, i.h))));
        if i.fps > 0.0 {
            lines.push((K::FrameRate, format!("{} fps", (i.fps * 1000.0).round() / 1000.0)));
        }
        lines.push((K::VideoCodec, format!("{} · {} {}", i.codec, i.bits, app.tr(K::Bit))));
        if !i.primaries.is_empty() {
            lines.push((K::Color, i.primaries.to_uppercase()));
        }
        let peak = if i.max_cll > 0.0 { i.max_cll } else { i.peak };
        if i.range.is_hdr() && peak > 0.0 {
            lines.push((K::Peak, format!("{peak:.0} {}", app.tr(K::Nits))));
        }
        let hw = if i.hwdec.is_empty() { app.tr(K::Software).to_string() } else { format!("{} ({})", app.tr(K::Hardware), i.hwdec) };
        lines.push((K::Decoder, hw));
    }
    if !i.audio.is_empty() {
        lines.push((K::Audio, i.audio.clone()));
    }
    lines.push((K::Container, i.container.split(',').next().unwrap_or("").to_uppercase()));
    if let Some(item) = app.current.and_then(|c| app.items.get(c)) {
        if let Ok(m) = std::fs::metadata(item) {
            lines.push((K::FileSize, fmt_size(m.len())));
        }
        lines.push((K::Location, item.clone()));
    }
    for (k, v) in lines {
        ui.add_space(3.0);
        let r = row(ui, 15.0);
        ui.painter().text(r.left_center(), Align2::LEFT_CENTER, app.tr(k), FontId::proportional(11.5), DIM);
        ui.add(egui::Label::new(egui::RichText::new(v).size(13.5).color(TEXT)).wrap().selectable(true));
    }
}

fn fmt_size(b: u64) -> String {
    let b = b as f64;
    if b >= 1e9 { format!("{:.2} GB", b / 1e9) } else { format!("{:.1} MB", b / 1e6) }
}

fn panel_cast(app: &mut App, ui: &mut Ui) {
    app.finder.tick(&app.wake.clone());
    ui.ctx().request_repaint_after(Duration::from_secs(2));
    let casting = app.session.as_ref().map(|s| s.device.id.clone());
    if casting.is_some() {
        let r = row(ui, 40.0);
        if primary_button(ui, "stop-cast", r, app.tr(K::CastStop), ACCENT).clicked() {
            app.stop_cast(true);
        }
        ui.add_space(6.0);
    } else if !app.can_cast() {
        note(ui, app.tr(K::CastNeedVideo));
    }
    let devices = app.finder.devices();
    let mut start: Option<cast::Device> = None;
    for d in &devices {
        let r = row(ui, 54.0);
        let on = casting.as_ref() == Some(&d.id);
        let resp = list_row(ui, ("tv", &d.id), r, Icon::Tv, "", "", on);
        let t = Rect::from_min_max(Pos2::new(r.left() + 42.0, r.top() + 7.0), Pos2::new(r.right() - 10.0, r.top() + 29.0));
        scroll_text(ui, t, &d.name, FontId::proportional(14.0), TEXT, false, resp.hovered());
        let sub = if d.model.is_empty() { d.protocol().to_string() } else { format!("{} · {}", d.protocol(), d.model) };
        scroll_text(ui, t.translate(vec2(0.0, 19.0)), &sub, FontId::proportional(11.5), DIM, false, resp.hovered());
        if resp.clicked() && !on && app.can_cast() {
            start = Some(d.clone());
        }
    }
    if let Some(d) = start {
        app.start_cast(d);
        app.panel = None;
    }
    ui.add_space(4.0);
    if app.finder.searching() {
        let r = row(ui, 24.0);
        let t = ui.input(|i| i.time) as f32;
        for k in 0..3 {
            let a = 0.35 + 0.65 * ((t * 4.0 - k as f32 * 0.9).sin() * 0.5 + 0.5);
            ui.painter().circle_filled(Pos2::new(r.left() + 6.0 + k as f32 * 10.0, r.center().y), 3.0, ACCENT.gamma_multiply(a));
        }
        ui.painter().text(Pos2::new(r.left() + 42.0, r.center().y), Align2::LEFT_CENTER, app.tr(K::CastSearching), FontId::proportional(12.5), DIM);
        ui.ctx().request_repaint_after(Duration::from_millis(50));
    } else if devices.is_empty() {
        note(ui, app.tr(K::CastEmpty));
    }
    if cast::convert::available() {
        heading(ui, app.tr(K::CastQuality));
        let q = [0, 1080, 720];
        if let Some(i) = segments(ui, "quality", &[app.tr(K::Auto), "1080p", "720p"], q.iter().position(|v| *v == app.settings.cast_quality)) {
            if app.settings.cast_quality != q[i] {
                app.settings.cast_quality = q[i];
                app.restart_cast();
            }
        }
        note(ui, app.tr(K::CastQualityNote));
    } else {
        ui.add_space(6.0);
        note(ui, app.tr(K::CastNoFfmpeg));
    }
}

fn panel_settings(app: &mut App, ui: &mut Ui) {
    let labels = [K::HdrOutput, K::HwDecoding, K::Resume].map(|k| app.tr(k));
    let s = &mut app.settings;
    let mut changed = switch_row(ui, "hdr", labels[0], &mut s.hdr_output);
    changed |= switch_row(ui, "hw", labels[1], &mut s.hwdec);
    changed |= switch_row(ui, "resume", labels[2], &mut s.resume);
    if changed {
        app.apply_settings();
    }

    heading(ui, app.tr(K::Language));
    let mut names: Vec<(Option<i18n::Lang>, &str)> = vec![(None, app.tr(K::LangAuto))];
    names.extend(i18n::ALL.iter().map(|l| (Some(*l), l.native_name())));
    for pair in names.chunks(2) {
        let r = row(ui, 32.0);
        for (i, (l, name)) in pair.iter().enumerate() {
            let w = (r.width() - 6.0) / 2.0;
            let b = Rect::from_min_size(Pos2::new(r.left() + i as f32 * (w + 6.0), r.top()), vec2(w, 30.0));
            if pill_button(ui, &format!("lang{name}"), b, name, app.settings.language == *l, ACCENT).clicked() {
                app.set_language(*l);
            }
        }
    }

    heading(ui, app.tr(K::Shortcuts));
    for (keys, k) in [
        ("Space", K::KeyPlay),
        ("←  →", K::KeySeek),
        ("↑  ↓", K::KeyVolume),
        ("F", K::Fullscreen),
        ("M", K::Mute),
        ("P  N", K::NextItem),
        ("[  ]", K::Speed),
        (",  .", K::KeyFrame),
        ("I", K::Info),
        ("V", K::VideoTab),
        ("A", K::Audio),
        ("S", K::Subtitles),
    ] {
        let r = row(ui, 24.0);
        ui.painter().text(r.left_center(), Align2::LEFT_CENTER, keys, FontId::monospace(12.0), TEXT);
        let t = Rect::from_min_max(Pos2::new(r.left() + 74.0, r.top()), r.max);
        let text = if k == K::NextItem { format!("{} / {}", app.tr(K::Previous), app.tr(K::NextItem)) } else { app.tr(k).into() };
        scroll_text(ui, t, &text, FontId::proportional(12.5), DIM, false, false);
    }
}
