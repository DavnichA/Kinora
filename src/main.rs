#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

mod cast;
mod i18n;
#[cfg(target_os = "macos")]
mod macos_open;
#[cfg(target_os = "macos")]
mod macos_video;
mod media;
mod mpv;
mod settings;
mod ui;
mod video;
#[cfg(target_os = "linux")]
mod wayland_video;
mod widgets;
#[cfg(windows)]
mod win_video;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use i18n::{Lang, K};
use media::{Info, Track, TrackKind};
use mpv::{Event, Mpv};
use settings::Settings;

/// Panel on the right side of the window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Panel {
    Playlist,
    Video,
    Audio,
    Subs,
    Info,
    Cast,
    Settings,
}

/// Picture adjustments of the video tab. They apply until the player is closed.
#[derive(Clone, Default)]
pub struct Picture {
    /// Brightness, contrast, saturation, gamma, hue: -100..=100, see `PICTURE`.
    pub eq: [f32; 5],
    /// Proportions, empty = as in the file.
    pub aspect: String,
    pub crop: String,
    pub rotate: i64,
    pub deinterlace: bool,
}

pub const PICTURE: [&str; 5] = ["brightness", "contrast", "saturation", "gamma", "hue"];

pub struct Player {
    pub mpv: Arc<Mpv>,
    pub out: video::Output,
    inline: Option<video::Inline>,
    /// Last look at the display's HDR state; asking takes a moment on Windows.
    headroom: std::cell::Cell<Option<(Instant, f32)>>,
}

impl Player {
    fn headroom(&self) -> f32 {
        if let Some((at, h)) = self.headroom.get().filter(|h| h.0.elapsed() < Duration::from_millis(500)) {
            let _ = at;
            return h;
        }
        let h = self.out.headroom();
        self.headroom.set(Some((Instant::now(), h)));
        h
    }
}

pub struct App {
    pub player: Option<Player>,
    /// Why there is no player.
    pub fatal: Option<String>,
    pub error: Option<(String, Instant)>,
    pub settings: Settings,
    saved: Settings,
    pub lang: Lang,

    /// Paths or URLs.
    pub items: Vec<String>,
    pub current: Option<usize>,
    /// A file is open and has reported its tracks.
    pub loaded: bool,
    pub tracks: Vec<Track>,
    pub info: Info,
    pub paused: bool,
    pub ended: bool,
    pub duration: f64,
    pub pos: f64,
    pub muted: bool,
    pub speed: f64,
    pub picture: Picture,
    /// Contents of the "other proportions" fields.
    pub aspect_input: String,
    pub crop_input: String,
    pub fonts: Fonts,
    pub sub_delay: f64,
    pub audio_delay: f64,
    /// HDR reaches the display as HDR (not converted to SDR).
    pub hdr_active: bool,

    pub panel: Option<Panel>,
    pub panel_shown: Panel,
    pub seeking: Option<f32>,
    pub fullscreen: bool,
    pub last_activity: Instant,
    /// When the format badge was last announced over the picture.
    pub announced: Option<Instant>,
    pub finder: cast::Finder,
    pub session: Option<cast::Session>,
    /// TV to continue on as soon as the next video is loaded.
    next_cast: Option<cast::Device>,
    pub wake: cast::Wake,
    awake: Option<keepawake::KeepAwake>,
    log: Vec<String>,
    /// Subtitles are moved up while the control bar would cover them.
    subs_raised: i32,
    /// The current file could not be opened.
    pub failed: bool,
    #[cfg(debug_assertions)]
    fake_input: Vec<egui::Event>,
}

/// Names of the installed fonts, collected in the background when first needed.
#[derive(Clone, Default)]
pub struct Fonts(Arc<std::sync::OnceLock<Vec<String>>>, Arc<std::sync::atomic::AtomicBool>);

impl Fonts {
    pub fn names(&self) -> &[String] {
        if !self.1.swap(true, std::sync::atomic::Ordering::Relaxed) {
            let list = self.0.clone();
            std::thread::spawn(move || {
                let mut db = fontdb::Database::new();
                db.load_system_fonts();
                let mut v: Vec<String> = db.faces().filter_map(|f| f.families.first().map(|n| n.0.clone())).filter(|n| !n.starts_with('.')).collect();
                v.sort_by_key(|n| n.to_lowercase());
                v.dedup();
                let _ = list.set(v);
            });
        }
        self.0.get().map_or(&[], |v| v)
    }
}

fn write_shader() -> Option<PathBuf> {
    let d = settings::dir()?;
    std::fs::create_dir_all(&d).ok()?;
    let p = d.join("dolby-vision-p5.glsl");
    std::fs::write(&p, include_str!("dolby5.glsl")).ok()?;
    Some(p)
}

fn start_player(cc: &eframe::CreationContext<'_>, s: &Settings) -> Result<Player, String> {
    let resume_dir = settings::dir().map(|d| d.join("resume").to_string_lossy().into_owned()).unwrap_or_default();
    let volume = format!("{:.0}", s.volume * 100.0);
    let sub_scale = s.sub_scale.to_string();
    let yes_no = |b: bool| if b { "yes" } else { "no" };
    let mpv = Mpv::new(&[
        ("vo", "libmpv"),
        ("config", "no"),
        ("terminal", "no"),
        ("load-scripts", "no"),
        ("ytdl", "no"),
        ("osc", "no"),
        ("osd-level", "0"),
        ("input-default-bindings", "no"),
        ("input-media-keys", "no"),
        ("idle", "yes"),
        ("keep-open", "yes"),
        ("sub-auto", "fuzzy"),
        ("hwdec", if s.hwdec { "auto-safe" } else { "no" }),
        ("volume", &volume),
        ("sub-scale", &sub_scale),
        ("audio-client-name", "Kinora"),
        ("watch-later-dir", &resume_dir),
        ("watch-later-options", "start,aid,sid"),
        ("resume-playback", yes_no(s.resume)),
        ("hdr-compute-peak", "auto"),
    ])?;
    let out = video::Output::new(cc, &mpv)?;
    let ctx = cc.egui_ctx.clone();
    mpv.on_wakeup(move || ctx.request_repaint());
    for p in ["pause", "eof-reached", "track-list", "duration", "mute", "hwdec-current", "video-params/gamma", "video-params/w"] {
        mpv.observe(p);
    }
    Ok(Player { mpv, out, inline: video::Inline::new(cc).ok(), headroom: Default::default() })
}

/// mpv audio filter for the equaliser; empty when nothing is changed.
fn equalizer_filter(gains: &[f32]) -> String {
    if gains.iter().all(|g| g.abs() < 0.05) {
        return String::new();
    }
    let bands: Vec<String> = settings::EQ_BANDS.iter().zip(gains).map(|(f, g)| format!("equalizer=f={f}:t=o:w=1:g={g:.1}")).collect();
    // the limiter keeps raised bands from clipping
    format!("lavfi=[{},alimiter=level=disabled]", bands.join(","))
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, initial: Vec<String>) -> Self {
        #[cfg(target_os = "macos")]
        {
            macos_open::set_repaint(&cc.egui_ctx);
            macos_open::install();
        }
        widgets::setup_style(&cc.egui_ctx);
        let settings = Settings::load();
        let (player, fatal) = match start_player(cc, &settings) {
            Ok(p) => (Some(p), None),
            Err(e) => (None, Some(e)),
        };
        let ctx = cc.egui_ctx.clone();
        let mut app = App {
            player,
            fatal,
            error: None,
            lang: settings.language.unwrap_or_else(i18n::system_lang),
            saved: settings.clone(),
            settings,
            items: Vec::new(),
            current: None,
            loaded: false,
            tracks: Vec::new(),
            info: Info::default(),
            paused: false,
            ended: false,
            duration: 0.0,
            pos: 0.0,
            muted: false,
            speed: 1.0,
            picture: Picture::default(),
            aspect_input: String::new(),
            crop_input: String::new(),
            fonts: Fonts::default(),
            sub_delay: 0.0,
            audio_delay: 0.0,
            hdr_active: false,
            panel: None,
            panel_shown: Panel::Playlist,
            seeking: None,
            fullscreen: false,
            last_activity: Instant::now(),
            announced: None,
            finder: cast::Finder::default(),
            session: None,
            next_cast: None,
            wake: Arc::new(move || ctx.request_repaint()),
            awake: None,
            log: Vec::new(),
            subs_raised: -1,
            failed: false,
            #[cfg(debug_assertions)]
            fake_input: Vec::new(),
        };
        std::thread::spawn(cast::remove_stale_copies);
        app.apply_sub_style();
        app.apply_equalizer();
        if !initial.is_empty() {
            app.open(initial);
        }
        app
    }

    pub fn tr(&self, k: K) -> &'static str {
        i18n::tr(self.lang, k)
    }

    fn mpv(&self) -> Option<&Mpv> {
        self.player.as_ref().map(|p| &*p.mpv)
    }

    pub fn set(&self, name: &str, value: &str) {
        if let Some(m) = self.mpv() {
            m.try_set(name, value);
        }
    }

    // ───────────── opening ─────────────

    /// Opens files, folders, URLs or subtitles handed over by the user or the system.
    pub fn open(&mut self, inputs: Vec<String>) {
        let (mut items, mut subs) = (Vec::new(), Vec::new());
        for i in &inputs {
            let p = Path::new(i);
            if i.contains("://") {
                items.push(i.clone());
            } else if p.is_dir() {
                items.extend(media::collect(p, 3).iter().map(|p| p.to_string_lossy().into_owned()));
            } else if media::has_ext(p, media::SUB_EXT) {
                subs.push(i.clone());
            } else {
                items.push(std::path::absolute(p).unwrap_or(p.into()).to_string_lossy().into_owned());
            }
        }
        if items.is_empty() {
            for s in subs {
                self.add_subtitles(&s);
            }
            return;
        }
        let mut start = 0;
        if items.len() == 1 && !items[0].contains("://") {
            // One file: queue the rest of its folder, so that the next episode follows.
            let file = PathBuf::from(&items[0]);
            if media::has_ext(&file, media::VIDEO_EXT) {
                let all = file.parent().map(|d| media::collect(d, 0)).unwrap_or_default();
                if let Some(i) = all.iter().position(|p| *p == file) {
                    items = all.iter().map(|p| p.to_string_lossy().into_owned()).collect();
                    start = i;
                }
            }
        }
        self.items = items;
        self.current = None;
        self.play_index(start);
        for s in subs {
            self.add_subtitles(&s);
        }
    }

    fn add_subtitles(&mut self, path: &str) {
        if let Some(m) = self.mpv() {
            if self.current.is_some() {
                m.command_async(&["sub-add", path, "select"]);
            }
        }
    }

    pub fn add_audio(&mut self, path: &str) {
        if let Some(m) = self.mpv() {
            m.command_async(&["audio-add", path, "select"]);
        }
    }

    pub fn play_index(&mut self, i: usize) {
        let Some(item) = self.items.get(i).cloned() else { return };
        self.stop_cast(false);
        self.remember_position();
        self.current = Some(i);
        self.loaded = false;
        self.tracks.clear();
        self.info = Info::default();
        self.duration = 0.0;
        self.pos = 0.0;
        self.ended = false;
        self.failed = false;
        self.seeking = None;
        self.error = None;
        self.sub_delay = 0.0;
        self.audio_delay = 0.0;
        self.picture.aspect.clear();
        self.picture.crop.clear();
        self.picture.rotate = 0;
        self.log.clear();
        let Some(m) = self.mpv() else { return };
        for (k, v) in [("vf", ""), ("glsl-shaders", ""), ("sub-delay", "0"), ("audio-delay", "0"), ("vid", "auto"), ("aid", "auto"), ("sid", "auto"), ("secondary-sid", "no"), ("video-aspect-override", "no"), ("video-crop", ""), ("video-rotate", "0"), ("pause", "no")] {
            m.try_set(k, v);
        }
        let r = m.command(&["loadfile", &item, "replace"]);
        self.paused = false;
        match r {
            Ok(()) => self.settings.add_recent(&item),
            Err(e) => self.fail(&item, &e),
        }
    }

    fn fail(&mut self, item: &str, why: &str) {
        self.failed = true;
        let detail = self.log.last().map(|l| format!(" ({l})")).unwrap_or_default();
        eprintln!("kinora: {item}: {why}{detail}");
        self.error = Some((format!("{} «{}»: {why}", self.tr(K::ErrPlay), media::display_name(item)), Instant::now()));
    }

    pub fn step(&mut self, delta: isize) {
        if let Some(i) = self.current.and_then(|c| c.checked_add_signed(delta)).filter(|i| *i < self.items.len()) {
            self.play_index(i);
        }
    }

    pub fn has(&self, delta: isize) -> bool {
        self.current.and_then(|c| c.checked_add_signed(delta)).is_some_and(|i| i < self.items.len())
    }

    /// Back to the start screen.
    pub fn close_video(&mut self) {
        self.stop_cast(false);
        self.remember_position();
        if let Some(m) = self.mpv() {
            m.command_async(&["stop"]);
        }
        self.current = None;
        self.loaded = false;
        self.tracks.clear();
        self.info = Info::default();
        self.panel = None;
        self.update_output();
    }

    /// Lets the next opening of this file continue from here.
    fn remember_position(&self) {
        let Some(m) = self.mpv() else { return };
        if self.loaded && self.settings.resume && !self.ended && self.pos > 20.0 && self.pos < self.duration * 0.95 {
            let _ = m.command(&["write-watch-later-config"]);
        }
    }

    // ───────────── transport (local or on the TV) ─────────────

    pub fn is_paused(&self) -> bool {
        match &self.session {
            Some(s) => s.progress().phase == cast::Phase::Paused,
            None => self.paused || self.ended || self.failed,
        }
    }

    pub fn toggle_play(&mut self) {
        if let Some(s) = &self.session {
            s.send(if self.is_paused() { cast::Cmd::Play } else { cast::Cmd::Pause });
            return;
        }
        if self.current.is_none() {
            return;
        }
        if self.ended {
            self.seek_to(0.0);
            self.paused = true;
        }
        self.paused = !self.paused;
        self.set("pause", if self.paused { "yes" } else { "no" });
    }

    pub fn seek_to(&mut self, t: f64) {
        let t = t.clamp(0.0, self.duration.max(0.0));
        self.pos = t;
        self.ended = false;
        if let Some(s) = &self.session {
            s.send(cast::Cmd::Seek(t));
        } else if let Some(m) = self.mpv() {
            m.command_async(&["seek", &format!("{t:.3}"), "absolute+exact"]);
        }
    }

    pub fn seek_by(&mut self, d: f64) {
        self.seek_to(self.pos + d);
    }

    pub fn volume(&self) -> f32 {
        self.session.as_ref().and_then(|s| s.progress().volume).unwrap_or(self.settings.volume)
    }

    pub fn set_volume(&mut self, v: f32) {
        let v = v.clamp(0.0, 1.0);
        if let Some(s) = &self.session {
            s.send(cast::Cmd::Volume(v));
            return;
        }
        self.settings.volume = v;
        self.set("volume", &format!("{:.1}", v * 100.0));
        if self.muted && v > 0.0 {
            self.toggle_mute();
        }
    }

    pub fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        self.set("mute", if self.muted { "yes" } else { "no" });
    }

    pub fn set_speed(&mut self, v: f64) {
        self.speed = v;
        self.set("speed", &v.to_string());
    }

    pub fn select_track(&mut self, kind: TrackKind, id: Option<i64>) {
        let prop = match kind {
            TrackKind::Video => "vid",
            TrackKind::Audio => "aid",
            TrackKind::Sub => "sid",
        };
        self.set(prop, &id.map_or("no".into(), |i| i.to_string()));
        if kind != TrackKind::Video {
            self.restart_cast();
        }
    }

    /// A running cast has to be restarted to use other tracks or another quality.
    pub fn restart_cast(&mut self) {
        if let (Some(s), Some(p)) = (&self.session, &self.player) {
            let device = s.device.clone();
            self.pos = s.progress().now();
            self.tracks = media::read_tracks(&p.mpv);
            self.start_cast(device);
        }
    }

    /// `covered`: height of the controls over the picture, as a fraction of the window.
    pub fn raise_subtitles(&mut self, covered: f32) {
        let pos = (100.0 - covered * 100.0).min(self.settings.sub_pos).round() as i32;
        if pos != self.subs_raised {
            self.subs_raised = pos;
            self.set("sub-pos", &pos.to_string());
        }
    }

    pub fn select_second_subs(&self, id: Option<i64>) {
        self.set("secondary-sid", &id.map_or("no".into(), |i| i.to_string()));
    }

    pub fn set_sub_delay(&mut self, v: f64) {
        self.sub_delay = (v * 100.0).round() / 100.0;
        self.set("sub-delay", &self.sub_delay.to_string());
        self.set("secondary-sub-delay", &self.sub_delay.to_string());
    }

    pub fn set_audio_delay(&mut self, v: f64) {
        self.audio_delay = (v * 100.0).round() / 100.0;
        self.set("audio-delay", &self.audio_delay.to_string());
    }

    /// `ratio`: "16:9" or empty for the original.
    pub fn set_aspect(&mut self, ratio: &str) {
        let Some(m) = self.mpv() else { return };
        let v = media::parse_ratio(ratio).map_or("no".into(), |r| format!("{r:.5}"));
        m.try_set("video-aspect-override", &v);
        self.picture.aspect = if v == "no" { String::new() } else { ratio.to_string() };
    }

    pub fn set_crop(&mut self, ratio: &str) {
        let turned = self.picture.rotate % 180 != 0;
        let crop = media::parse_ratio(ratio).and_then(|r| media::crop_to(self.info.w, self.info.h, if turned { 1.0 / r } else { r }));
        self.set("video-crop", crop.as_deref().unwrap_or(""));
        self.picture.crop = if crop.is_some() { ratio.to_string() } else { String::new() };
    }

    pub fn set_rotation(&mut self, degrees: i64) {
        self.picture.rotate = degrees;
        self.set("video-rotate", &degrees.to_string());
        let crop = self.picture.crop.clone();
        self.set_crop(&crop);
    }

    pub fn set_picture(&mut self, i: usize, v: f32) {
        self.picture.eq[i] = v.round().clamp(-100.0, 100.0);
        self.apply_picture();
    }

    fn apply_picture(&self) {
        // Brightness is added to the signal, and a step of the PQ signal is far brighter than one of SDR.
        let k = if matches!(self.info.gamma.as_str(), "pq" | "hlg") { 0.35 } else { 1.0 };
        for (i, name) in PICTURE.iter().enumerate() {
            let v = self.picture.eq[i] * if i < 2 { k } else { 1.0 };
            self.set(name, &format!("{v:.0}"));
        }
    }

    pub fn set_deinterlace(&mut self, on: bool) {
        self.picture.deinterlace = on;
        self.set("deinterlace", if on { "yes" } else { "no" });
    }

    pub fn apply_equalizer(&self) {
        self.set("af", &equalizer_filter(&self.settings.eq));
    }

    pub fn apply_sub_style(&self) {
        let Some(m) = self.mpv() else { return };
        let s = &self.settings.sub_style;
        let argb = |[r, g, b, a]: [u8; 4]| format!("#{a:02X}{r:02X}{g:02X}{b:02X}");
        // older versions of mpv say "border" instead of "outline"
        let either = |new: &str, old: &str, v: &str| m.set(new, v).or_else(|_| m.set(old, v)).ok();
        m.try_set("sub-font", if s.font.is_empty() { "sans-serif" } else { &s.font });
        m.try_set("sub-font-size", &s.size.to_string());
        m.try_set("sub-color", &argb(s.color));
        either("sub-outline-color", "sub-border-color", &argb(s.outline_color));
        either("sub-outline-size", "sub-border-size", &s.outline.to_string());
        m.try_set("sub-back-color", &argb(s.back_color));
        m.try_set("sub-border-style", if s.back_color[3] > 0 { "background-box" } else { "outline-and-shadow" });
    }

    pub fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        self.fullscreen = !self.fullscreen;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
    }

    // ───────────── casting ─────────────

    /// The current file, if it can be sent to a TV.
    fn cast_media(&self) -> Option<cast::Media> {
        let item = self.items.get(self.current?)?;
        if !self.loaded || item.contains("://") {
            return None;
        }
        let sel = |k: TrackKind| self.tracks.iter().find(|t| t.kind == k && t.selected);
        let audio = sel(TrackKind::Audio).filter(|t| t.external.is_none());
        let first = self.tracks.iter().find(|t| t.kind == TrackKind::Audio);
        Some(cast::Media {
            path: item.into(),
            title: media::display_name(item),
            duration: self.duration,
            start: if self.ended { 0.0 } else { self.pos },
            vcodec: sel(TrackKind::Video).map(|t| t.codec.clone()).unwrap_or_default(),
            hdr: self.info.range.is_hdr(),
            w: self.info.w,
            h: self.info.h,
            fps: self.info.fps,
            quality: self.settings.cast_quality,
            audio: audio.and_then(|t| t.ff_index),
            acodec: audio.map(|t| t.codec.clone()).unwrap_or_default(),
            audio_is_first: audio.is_none() || audio.map(|t| t.id) == first.map(|t| t.id),
            subs: sel(TrackKind::Sub).filter(|t| t.is_text_sub()).map(|t| match &t.external {
                Some(p) => (p.clone(), None),
                None => (PathBuf::from(item), t.ff_index),
            }),
        })
    }

    pub fn can_cast(&self) -> bool {
        self.cast_media().is_some()
    }

    pub fn start_cast(&mut self, device: cast::Device) {
        let Some(media) = self.cast_media() else { return };
        self.session = None; // stops a previous cast
        self.paused = true;
        self.set("pause", "yes");
        self.error = None;
        self.session = Some(cast::Session::start(device, media, self.wake.clone()));
    }

    /// Ends the cast; local playback takes over at the same position.
    pub fn stop_cast(&mut self, resume: bool) {
        let Some(s) = self.session.take() else { return };
        let pos = s.progress().now();
        drop(s);
        self.seek_to(pos);
        if resume {
            self.paused = false;
            self.set("pause", "no");
        }
    }

    fn poll_cast(&mut self) {
        let Some(s) = &self.session else { return };
        let p = s.progress();
        self.pos = p.now();
        match p.phase {
            cast::Phase::Ended => {
                let device = s.device.clone();
                if self.has(1) {
                    // continue with the next video on the same TV, once it is loaded here
                    self.session = None;
                    self.step(1);
                    self.next_cast = Some(device);
                } else {
                    self.stop_cast(false);
                }
            }
            cast::Phase::Failed(e) => {
                self.stop_cast(false);
                let sep = if e.is_empty() { "" } else { ": " };
                self.error = Some((format!("{}{sep}{e}", self.tr(K::CastFailed)), Instant::now()));
            }
            _ => {}
        }
    }

    // ───────────── player events ─────────────

    fn refresh(&mut self) {
        let Some(p) = &self.player else { return };
        let m = &p.mpv;
        self.tracks = media::read_tracks(m);
        self.info = media::read_info(m, &self.tracks);
        self.duration = m.get_f64("duration").unwrap_or(0.0);
        self.paused = m.get_flag("pause");
        self.muted = m.get_flag("mute");
        self.update_output();
    }

    /// Chooses between HDR and SDR output for the current video and display.
    fn update_output(&mut self) {
        let Some(p) = &self.player else { return };
        let headroom = p.headroom();
        let hdr = self.current.is_some()
            && self.settings.hdr_output
            && headroom > 1.05
            && matches!(self.info.gamma.as_str(), "pq" | "hlg");
        if hdr != self.hdr_active {
            self.hdr_active = hdr;
            if p.out.is_mpv_window() {
                // mpv follows the display by itself; it only has to know when HDR is not wanted
                let sdr = !self.settings.hdr_output;
                p.mpv.try_set("target-trc", if sdr { "srgb" } else { "auto" });
                p.mpv.try_set("target-prim", if sdr { "bt.709" } else { "auto" });
                return;
            }
            let peak = format!("{:.0}", (headroom * 100.0).clamp(400.0, 1600.0));
            let (trc, prim, peak) = if hdr { ("pq", "bt.2020", peak.as_str()) } else { ("auto", "auto", "auto") };
            p.mpv.try_set("target-trc", trc);
            p.mpv.try_set("target-prim", prim);
            p.mpv.try_set("target-peak", peak);
            p.out.set_hdr(hdr);
        }
    }

    /// Dolby Vision profile 5 needs its own colour conversion, see `dolby5.glsl`.
    fn setup_dolby5(&self) {
        let is5 = self.tracks.iter().any(|t| t.kind == TrackKind::Video && t.selected && t.dv_profile == Some(5));
        if self.player.as_ref().is_some_and(|p| p.out.is_mpv_window()) {
            return; // that renderer understands Dolby Vision
        }
        if let (true, Some(shader)) = (is5, write_shader()) {
            let vf = "format:colormatrix=bt.2020-ncl:colorlevels=full:primaries=bt.2020:gamma=pq";
            if let Some(m) = self.mpv() {
                // `max-luma` is unknown to older versions of mpv
                m.set("vf", &format!("{vf}:max-luma=1000")).or_else(|_| m.set("vf", vf)).ok();
            }
            self.set("glsl-shaders", &shader.to_string_lossy());
        }
    }

    fn poll_player(&mut self) {
        let Some(mpv) = self.player.as_ref().map(|p| p.mpv.clone()) else { return };
        for e in mpv.poll() {
            match e {
                Event::FileLoaded => {
                    self.loaded = true;
                    self.announced = None;
                    self.refresh();
                    self.setup_dolby5();
                    self.apply_picture();
                    self.last_activity = Instant::now();
                }
                Event::EndFile(None) => self.finished(),
                Event::EndFile(Some(why)) => {
                    let item = self.current.and_then(|i| self.items.get(i)).cloned().unwrap_or_default();
                    self.loaded = false;
                    self.fail(&item, &why);
                }
                Event::Changed => {
                    self.refresh();
                    if mpv.get_flag("eof-reached") && !self.ended && self.session.is_none() {
                        self.finished();
                    }
                }
                Event::Restarted => {
                    self.ended = mpv.get_flag("eof-reached");
                    if self.announced.is_none() && self.info.has_video {
                        self.announced = Some(Instant::now());
                    }
                }
                Event::Log(l) => {
                    if l.contains("selected video_out") || l.contains("opening/initializing the VO") {
                        self.leave_mpv_window();
                    }
                    if self.log.len() < 50 {
                        self.log.push(l);
                    }
                }
            }
        }
        if let (Some(d), true) = (&self.next_cast, self.loaded && self.duration > 0.0) {
            let d = d.clone();
            self.next_cast = None;
            self.start_cast(d);
        }
        if self.session.is_none() && self.loaded && self.seeking.is_none() {
            if let Some(t) = mpv.get_f64("time-pos") {
                self.pos = t;
            }
        }
    }

    /// The HDR renderer does not work on this computer: continue with the ordinary one.
    fn leave_mpv_window(&mut self) {
        let Some(p) = &mut self.player else { return };
        let Some(i) = p.inline.clone() else { return };
        if p.out.fall_back(i, &p.mpv) {
            eprintln!("kinora: the HDR renderer failed, using the built-in one");
            for (k, v) in [("target-trc", "auto"), ("target-prim", "auto"), ("vid", "no"), ("vid", "auto")] {
                p.mpv.try_set(k, v);
            }
            self.hdr_active = false;
            self.setup_dolby5();
        }
    }

    fn finished(&mut self) {
        self.ended = true;
        if self.has(1) {
            self.step(1);
        }
    }

    pub fn is_playing(&self) -> bool {
        self.session.is_none() && self.loaded && !self.paused && !self.ended
    }

    /// The screen must not go to sleep during a film.
    fn update_awake(&mut self) {
        let want = self.is_playing() && self.info.has_video || self.session.is_some();
        if want && self.awake.is_none() {
            self.awake = keepawake::Builder::default()
                .display(self.session.is_none())
                .idle(true)
                .reason("Video playback")
                .app_name("Kinora")
                .app_reverse_domain("com.davnicha.kinora")
                .create()
                .ok();
        } else if !want {
            self.awake = None;
        }
    }

    /// Debug builds only: `KINORA_SCRIPT="2 pause;3 panel info;5 seek 20;6 cast My TV"` performs
    /// actions at the given seconds, for automated checks of the interface.
    #[cfg(debug_assertions)]
    fn run_script(&mut self, ctx: &egui::Context) {
        use std::sync::{Mutex, OnceLock};
        type Steps = Mutex<Vec<(f64, String)>>;
        static STEPS: OnceLock<Steps> = OnceLock::new();
        let steps = STEPS.get_or_init(|| {
            let s = std::env::var("KINORA_SCRIPT").unwrap_or_default();
            Mutex::new(s.split(';').filter_map(|p| p.trim().split_once(' ')).filter_map(|(t, c)| Some((t.parse().ok()?, c.to_string()))).collect())
        });
        let Ok(mut steps) = steps.lock() else { return };
        let Some((t, cmd)) = steps.first().cloned() else { return };
        ctx.request_repaint_after(Duration::from_millis(50));
        if ctx.input(|i| i.time) < t {
            return;
        }
        steps.remove(0);
        let (cmd, arg) = cmd.split_once(' ').unwrap_or((&cmd, ""));
        eprintln!("script: {cmd} {arg}");
        match cmd {
            "pause" => self.toggle_play(),
            "seek" => self.seek_to(arg.parse().unwrap_or(0.0)),
            "fullscreen" => self.toggle_fullscreen(ctx),
            "next" => self.step(1),
            "hdr" => {
                self.settings.hdr_output = arg == "1";
                self.apply_settings();
            }
            "sub" => self.select_track(TrackKind::Sub, arg.parse().ok()),
            "aspect" => self.set_aspect(arg),
            "crop" => self.set_crop(arg),
            "rotate" => self.set_rotation(arg.parse().unwrap_or(0)),
            "picture" => {
                let (i, v) = arg.split_once(' ').unwrap_or(("0", "0"));
                self.set_picture(i.parse().unwrap_or(0), v.parse().unwrap_or(0.0));
            }
            "get" => {
                if let Some(m) = self.mpv() {
                    arg.split(' ').for_each(|p| eprintln!("state: {p}={:?}", m.get(p)));
                }
            }
            "size" => {
                let (w, h) = arg.split_once('x').unwrap_or(("1120", "680"));
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w.parse().unwrap_or(1120.0), h.parse().unwrap_or(680.0))));
            }
            "panel" => {
                self.panel = match arg {
                    "playlist" => Some(Panel::Playlist),
                    "video" => Some(Panel::Video),
                    "audio" => Some(Panel::Audio),
                    "subs" => Some(Panel::Subs),
                    "info" => Some(Panel::Info),
                    "cast" => Some(Panel::Cast),
                    "settings" => Some(Panel::Settings),
                    _ => None,
                }
            }
            "cast" => {
                if let Some(d) = self.finder.devices().into_iter().find(|d| d.name == arg) {
                    self.start_cast(d);
                }
            }
            // "drag x1 y1 x2 y2" or "click x y", in points
            "click" | "drag" => {
                let n: Vec<f32> = arg.split(' ').filter_map(|v| v.parse().ok()).collect();
                let button = |x, y, pressed| egui::Event::PointerButton {
                    pos: egui::pos2(x, y),
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                if let [x, y, rest @ ..] = &n[..] {
                    let (x, y) = (*x, *y);
                    let (x2, y2) = if let [a, b] = rest { (*a, *b) } else { (x, y) };
                    let at = |t: f32| egui::Event::PointerMoved(egui::pos2(x + (x2 - x) * t, y + (y2 - y) * t));
                    self.fake_input.extend([at(0.0), button(x, y, true), at(0.3), at(0.7), at(1.0), button(x2, y2, false)]);
                }
            }
            "stopcast" => self.stop_cast(true),
            "state" => eprintln!(
                "state: pos={:.1}/{:.1} paused={} ended={} hdr={} info={:?} cast={:?}",
                self.pos, self.duration, self.paused, self.ended, self.hdr_active, self.info,
                self.session.as_ref().map(|s| s.progress())
            ),
            "quit" => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            _ => {}
        }
    }

    pub fn set_language(&mut self, l: Option<Lang>) {
        self.settings.language = l;
        self.lang = l.unwrap_or_else(i18n::system_lang);
    }

    pub fn apply_settings(&mut self) {
        self.set("hwdec", if self.settings.hwdec { "auto-safe" } else { "no" });
        self.set("sub-scale", &self.settings.sub_scale.to_string());
        self.set("resume-playback", if self.settings.resume { "yes" } else { "no" });
        self.update_output();
    }
}

impl eframe::App for App {
    /// Debug builds only: feeds the pointer events queued by `run_script`.
    #[cfg(debug_assertions)]
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if !self.fake_input.is_empty() {
            raw.events.push(self.fake_input.remove(0));
            self.wake.clone()();
        }
    }

    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4] // on macOS the video layer is behind the window's own surface
    }

    fn ui(&mut self, root: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = root.ctx().clone();
        if !self.fullscreen {
            // line the window buttons up with our own title row
            frame.set_traffic_lights_position(&ctx, egui::Rangef::new(0.0, 60.0), 22.0);
        }
        #[cfg(target_os = "macos")]
        {
            let opened = macos_open::take();
            if !opened.is_empty() {
                self.open(opened.iter().map(|p| p.to_string_lossy().into_owned()).collect());
            }
        }
        let dropped: Vec<String> = ctx.input(|i| {
            i.raw.dropped_files.iter().map(|f| f.path().to_string_lossy().into_owned()).filter(|p| !p.is_empty()).collect()
        });
        if !dropped.is_empty() {
            self.open(dropped);
        }
        self.fullscreen = ctx.input(|i| i.viewport().fullscreen).unwrap_or(self.fullscreen);

        self.poll_player();
        self.poll_cast();
        self.update_awake();
        if self.settings.hdr_output && self.current.is_some() {
            self.update_output(); // the window may have moved to another display
        }

        ui::handle_keys(self, &ctx);
        ui::draw(self, root);

        // While a slider is being dragged wait for the release.
        if self.settings != self.saved && !ctx.input(|i| i.pointer.any_down()) {
            if !self.settings.save() {
                eprintln!("kinora: could not write settings file");
            }
            self.saved = self.settings.clone();
        }
        if self.session.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        #[cfg(debug_assertions)]
        self.run_script(&ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.remember_position();
        self.settings.save();
        if self.session.take().is_some() {
            // let the cast thread tell the TV to stop
            std::thread::sleep(Duration::from_millis(600));
        }
        // the renderer has to go before the player core
        #[cfg(target_os = "macos")]
        macos_video::shutdown();
        self.player = None;
    }
}

/// Window / taskbar icon (Windows and Linux; macOS uses the bundle icon).
fn app_icon() -> egui::IconData {
    match image::load_from_memory(include_bytes!("../assets/icon-256.png")) {
        Ok(img) => {
            let rgba = img.to_rgba8();
            egui::IconData { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw() }
        }
        Err(_) => egui::IconData::default(),
    }
}

fn main() -> eframe::Result<()> {
    #[cfg(target_os = "macos")]
    macos_open::install_at_launch();
    let initial: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Kinora")
        .with_app_id("kinora")
        .with_inner_size([1120.0, 680.0])
        .with_min_inner_size([640.0, 400.0])
        .with_icon(app_icon())
        .with_drag_and_drop(true);
    if video::picture_behind() {
        viewport = viewport.with_transparent(true);
    }
    if cfg!(target_os = "macos") {
        // Picture up to the top edge; the video layer lies behind a transparent interface.
        viewport = viewport.with_transparent(true).with_fullsize_content_view(true).with_titlebar_shown(false).with_title_shown(false);
    }
    let options = eframe::NativeOptions { viewport, renderer: eframe::Renderer::Glow, ..Default::default() };
    eframe::run_native("Kinora", options, Box::new(|cc| Ok(Box::new(App::new(cc, initial)))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equalizer() {
        assert_eq!(equalizer_filter(&[0.0; 10]), "");
        let mut g = [0.0; 10];
        g[1] = -6.0;
        assert!(equalizer_filter(&g).contains("equalizer=f=62.5:t=o:w=1:g=-6.0"));
    }
}
