//! Playing the current video on a TV over the local network.
//!
//! The TV fetches the video from a small HTTP server inside the app. If it refuses the original
//! file, the session falls back to repackaging and then to converting it with ffmpeg.

mod chromecast;
pub mod convert;
mod dlna;
mod http;

use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub use convert::Mode;
use convert::{Container, Job, Live, SubJob};
use http::{Resource, Server};

/// TVs speak classic TLS only, so the provider without post-quantum key exchange is fine here.
#[allow(deprecated)]
fn crypto() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Chromecast { port: u16 },
    Dlna { avt: String, rc: Option<String> },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub model: String,
    pub ip: IpAddr,
    pub target: Target,
}

impl Device {
    pub fn protocol(&self) -> &'static str {
        match self.target {
            Target::Chromecast { .. } => "Google Cast",
            Target::Dlna { .. } => "DLNA",
        }
    }
}

/// What a TV is asked to open.
pub struct Load {
    pub url: String,
    pub mime: String,
    pub title: String,
    pub duration: f64,
    pub start: f64,
    pub seekable: bool,
    pub subs: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Buffering,
    Playing,
    Paused,
    Idle { error: bool },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Status {
    pub state: State,
    pub pos: Option<f64>,
    pub volume: Option<f32>,
}

trait Remote {
    fn load(&mut self, l: &Load) -> Result<(), String>;
    fn play(&mut self) -> Result<(), String>;
    fn pause(&mut self) -> Result<(), String>;
    fn seek(&mut self, pos: f64) -> Result<(), String>;
    fn stop(&mut self);
    fn volume(&mut self, v: f32) -> Result<(), String>;
    fn status(&mut self) -> Result<Status, String>;
    fn poll_every(&self) -> Duration;
}

/// The video to cast.
#[derive(Clone, Debug)]
pub struct Media {
    pub path: PathBuf,
    pub title: String,
    pub duration: f64,
    pub start: f64,
    /// Codec name as reported by FFmpeg.
    pub vcodec: String,
    pub hdr: bool,
    pub w: i64,
    pub h: i64,
    pub fps: f64,
    /// Always convert, to at most this many lines (1080, 720); 0 = only when the TV needs it.
    pub quality: i64,
    /// Selected audio track (stream index in the file) and its codec.
    pub audio: Option<i64>,
    pub acodec: String,
    /// The first audio track is selected (TVs always play the first one of an original file).
    pub audio_is_first: bool,
    /// Selected text subtitles: file and stream index in it.
    pub subs: Option<(PathBuf, Option<i64>)>,
}

/// Ways to deliver `m`, in the order they should be tried.
fn plan(m: &Media, t: &Target, ffmpeg: bool) -> Vec<Mode> {
    if !ffmpeg {
        return vec![Mode::Direct];
    }
    if m.quality > 0 {
        return vec![Mode::Transcode];
    }
    let ext = m.path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let direct = m.audio_is_first
        && match t {
            Target::Chromecast { .. } => {
                matches!(ext.as_str(), "mp4" | "m4v" | "webm")
                    && matches!(m.vcodec.as_str(), "h264" | "hevc" | "vp8" | "vp9" | "av1")
                    && matches!(m.acodec.as_str(), "" | "aac" | "mp3" | "opus" | "vorbis" | "flac")
            }
            // TVs differ a lot: let them try the original first
            Target::Dlna { .. } => true,
        };
    // MPEG-TS cannot carry VP9 / AV1 in a way TVs understand
    let remux = match t {
        Target::Chromecast { .. } => matches!(m.vcodec.as_str(), "h264" | "hevc" | "vp9" | "av1"),
        Target::Dlna { .. } => matches!(m.vcodec.as_str(), "h264" | "hevc" | "mpeg2video"),
    };
    if let (Target::Dlna { .. }, true) = (t, old_codec(&m.vcodec)) {
        // TVs open such files but often play them badly, so the original is the last resort
        return if direct { vec![Mode::Transcode, Mode::Direct] } else { vec![Mode::Transcode] };
    }
    let mut v = Vec::new();
    if direct {
        v.push(Mode::Direct);
    }
    if remux {
        v.push(Mode::Remux);
    }
    v.push(Mode::Transcode);
    v
}

/// Formats of old cameras and downloads (MPEG-4 ASP / DivX, H.263, MJPEG …).
fn old_codec(c: &str) -> bool {
    !matches!(c, "h264" | "hevc" | "av1" | "vp9" | "mpeg1video" | "mpeg2video" | "vc1" | "wmv3" | "vvc")
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Connecting,
    Playing,
    Paused,
    /// Reached the end of the video.
    Ended,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Progress {
    pub phase: Phase,
    pub mode: Mode,
    pub pos: f64,
    pub volume: Option<f32>,
    /// Share of a short video already converted, before it is sent.
    pub prepared: Option<f32>,
    at: Instant,
}

impl Progress {
    /// Position extrapolated between status updates.
    pub fn now(&self) -> f64 {
        if self.phase == Phase::Playing { self.pos + self.at.elapsed().as_secs_f64().min(3.0) } else { self.pos }
    }
}

#[derive(Debug)]
pub enum Cmd {
    Play,
    Pause,
    Seek(f64),
    Volume(f32),
}

pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// A running cast. Dropping it stops playback on the TV.
pub struct Session {
    pub device: Device,
    pub duration: f64,
    tx: Sender<Cmd>,
    progress: Arc<Mutex<Progress>>,
}

impl Session {
    pub fn start(device: Device, media: Media, wake: Wake) -> Session {
        let (tx, rx) = channel();
        let progress = Arc::new(Mutex::new(Progress {
            phase: Phase::Connecting,
            mode: Mode::Direct,
            pos: media.start,
            volume: None,
            prepared: None,
            at: Instant::now(),
        }));
        let (p, d, duration) = (progress.clone(), device.clone(), media.duration);
        let spawned = std::thread::Builder::new().name("cast".into()).spawn(move || {
            if let Err(e) = run(&d, &media, &rx, &p, &wake) {
                if let Ok(mut p) = p.lock() {
                    p.phase = Phase::Failed(e);
                }
            }
            wake();
        });
        if let (Err(e), Ok(mut p)) = (spawned, progress.lock()) {
            p.phase = Phase::Failed(e.to_string());
        }
        Session { device, duration, tx, progress }
    }

    pub fn send(&self, c: Cmd) {
        // Reflect the change at once, the TV confirms it a moment later.
        if let Ok(mut p) = self.progress.lock() {
            match c {
                Cmd::Play if p.phase == Phase::Paused => (p.phase, p.at) = (Phase::Playing, Instant::now()),
                Cmd::Pause if p.phase == Phase::Playing => (p.pos, p.phase) = (p.now(), Phase::Paused),
                Cmd::Seek(s) => (p.pos, p.at) = (s, Instant::now()),
                Cmd::Volume(v) => p.volume = Some(v),
                _ => {}
            }
        }
        let _ = self.tx.send(c);
    }

    pub fn progress(&self) -> Progress {
        match self.progress.lock() {
            Ok(p) => p.clone(),
            Err(e) => e.into_inner().clone(),
        }
    }
}

fn connect(d: &Device) -> Result<Box<dyn Remote>, String> {
    Ok(match &d.target {
        Target::Chromecast { port } => Box::new(chromecast::Chromecast::connect(d.ip, *port)?),
        Target::Dlna { avt, rc } => Box::new(dlna::Renderer::new(avt.clone(), rc.clone())),
    })
}

fn job(m: &Media, mode: Mode, start: f64, container: Container) -> Job {
    Job {
        input: m.path.clone(),
        start,
        audio: m.audio,
        mode,
        container,
        vcodec: m.vcodec.clone(),
        hdr: m.hdr,
        w: m.w,
        h: m.h,
        fps: m.fps,
        limit: if m.quality == 720 { 1280 } else { 1920 },
    }
}

/// A converted copy of a short video; deleted when the cast ends.
struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Copies left behind if the app was killed while casting.
pub fn remove_stale_copies() {
    let day = Duration::from_secs(24 * 3600);
    for e in std::fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let id = name.strip_prefix("kinora-").and_then(|n| n.strip_suffix(".mp4"));
        let ours = id.is_some_and(|i| i.len() == 32 && i.bytes().all(|b| b.is_ascii_hexdigit()));
        if ours && e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|a| a > day)) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Publishes the media in the given mode and returns what the TV should open.
fn prepare(server: &Server, d: &Device, m: &Media, mode: Mode, start: f64, ready: Option<&TempFile>) -> Load {
    let cast = matches!(d.target, Target::Chromecast { .. });
    let container = if cast { Container::Mp4 } else { Container::Ts };
    let whole = mode == Mode::Direct || ready.is_some();
    // A converted stream begins at `start`, so its subtitles have to be shifted too.
    let offset = if whole { 0.0 } else { start };
    let mime = match (mode, ready) {
        (_, Some(_)) => "video/mp4",
        (Mode::Direct, _) => convert::mime_for(&m.path),
        _ => container.mime(),
    };
    let (name, video) = match (mode, ready) {
        (_, Some(f)) => ("video.mp4".into(), Resource::File { path: f.0.clone(), mime: mime.into() }),
        (Mode::Direct, _) => {
            // some TVs decide by the extension
            let ext = m.path.extension().map(|e| e.to_string_lossy().to_lowercase()).filter(|e| e.chars().all(|c| c.is_ascii_alphanumeric()));
            (format!("video.{}", ext.as_deref().unwrap_or("mp4")), Resource::File { path: m.path.clone(), mime: mime.into() })
        }
        _ => (if cast { "video.mp4".into() } else { "video.ts".to_string() }, Resource::Live(Live::new(job(m, mode, start, container)))),
    };
    let mut list = vec![(name.as_str(), video)];
    if let (Some((input, stream)), true) = (m.subs.clone(), convert::available()) {
        let job = SubJob { input, stream, start: offset, vtt: cast };
        list.push((if cast { "subs.vtt" } else { "subs.srt" }, Resource::Subs { job, cache: Default::default() }));
    }
    let urls: Vec<String> = server.publish(list).iter().map(|p| server.url_for(d.ip, p)).collect();
    Load {
        url: urls[0].clone(),
        mime: mime.into(),
        title: m.title.clone(),
        duration: (m.duration - offset).max(0.0),
        start: start - offset,
        seekable: whole,
        subs: urls.get(1).cloned(),
    }
}

fn run(d: &Device, m: &Media, rx: &Receiver<Cmd>, progress: &Mutex<Progress>, wake: &Wake) -> Result<(), String> {
    let server = Server::start().map_err(|e| e.to_string())?;
    let mut remote = connect(d)?;
    let r = drive(d, m, rx, progress, wake, &server, remote.as_mut());
    remote.stop();
    server.clear();
    r
}

fn drive(
    d: &Device,
    m: &Media,
    rx: &Receiver<Cmd>,
    progress: &Mutex<Progress>,
    wake: &Wake,
    server: &Server,
    remote: &mut dyn Remote,
) -> Result<(), String> {
    let modes = plan(m, &d.target, convert::available());
    let set = |f: &mut dyn FnMut(&mut Progress)| {
        if let Ok(mut p) = progress.lock() {
            f(&mut p);
        }
        wake();
    };
    let mut stage = 0;
    let mut start = m.start;
    let mut last_error = String::from("the TV cannot play this video");
    let mut ready: Option<(Mode, TempFile)> = None;

    'load: loop {
        let Some(&mode) = modes.get(stage) else { return Err(last_error) };
        set(&mut |p| {
            p.phase = Phase::Connecting;
            p.mode = mode;
            p.pos = start;
        });
        let whole = job(m, mode, 0.0, Container::Mp4);
        if whole.is_quick(m.duration) && ready.as_ref().is_none_or(|r| r.0 != mode) {
            let file = TempFile(std::env::temp_dir().join(format!("kinora-{}.mp4", http::token())));
            let mut gone = false;
            let r = whole.to_file(&file.0, &mut |t| {
                loop {
                    match rx.try_recv() {
                        Ok(Cmd::Seek(s)) => start = s,
                        Ok(_) => {}
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => {
                            gone = true;
                            return false;
                        }
                    }
                }
                set(&mut |p| {
                    p.prepared = Some((t / m.duration).clamp(0.0, 1.0) as f32);
                    p.pos = start;
                });
                true
            });
            set(&mut |p| p.prepared = None);
            if gone {
                return Ok(());
            }
            // if it failed, try the same mode on the fly
            ready = r.is_ok().then_some((mode, file));
        }
        let copy = ready.as_ref().filter(|r| r.0 == mode).map(|r| &r.1);
        let seekable = mode == Mode::Direct || copy.is_some();
        let offset = if seekable { 0.0 } else { start };
        let item = prepare(server, d, m, mode, start, copy);
        if let Err(e) = remote.load(&item) {
            last_error = e;
            stage += 1;
            continue 'load;
        }
        // DLNA has no "start at": seek as soon as it plays.
        let mut pending_seek = (seekable && start > 1.0 && matches!(d.target, Target::Dlna { .. })).then_some(start);
        let loaded = Instant::now();
        let mut played = false;
        let mut errors = 0;
        let mut pos = start;
        let mut hold = Instant::now(); // ignore stale status right after a command

        loop {
            match rx.recv_timeout(remote.poll_every()) {
                Ok(mut cmd) => {
                    // Only the last of several queued seeks / volume steps matters.
                    while let Ok(next) = rx.try_recv() {
                        if std::mem::discriminant(&next) != std::mem::discriminant(&cmd) {
                            apply_simple(remote, &cmd);
                        }
                        cmd = next;
                    }
                    hold = Instant::now() + Duration::from_millis(1200);
                    match cmd {
                        Cmd::Seek(s) if !seekable => {
                            start = s.clamp(0.0, (m.duration - 1.0).max(0.0));
                            continue 'load;
                        }
                        Cmd::Seek(s) => {
                            pos = s;
                            pending_seek = None;
                            let _ = remote.seek(s);
                        }
                        c => apply_simple(remote, &c),
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Ok(()), // the user stopped casting
            }

            let s = match remote.status() {
                Ok(s) => {
                    errors = 0;
                    s
                }
                Err(e) => {
                    errors += 1;
                    if errors > 4 || matches!(d.target, Target::Chromecast { .. }) {
                        return Err(e);
                    }
                    continue;
                }
            };
            if Instant::now() < hold {
                continue;
            }
            if let Some(p) = s.pos {
                // Many TVs report whole seconds: do not let the clock jump back and forth.
                let shown = progress.lock().map(|p| if p.phase == Phase::Playing { p.now() } else { -10.0 }).unwrap_or(-10.0);
                pos = if s.state == State::Playing && (offset + p - shown).abs() < 1.5 { shown } else { offset + p };
            }
            let phase = match s.state {
                State::Playing => {
                    played = true;
                    if let Some(t) = pending_seek.take() {
                        let _ = remote.seek(t);
                        pos = t;
                        hold = Instant::now() + Duration::from_millis(1200);
                    }
                    Phase::Playing
                }
                State::Paused if played => Phase::Paused,
                State::Buffering | State::Paused => {
                    if !played && loaded.elapsed() > Duration::from_secs(if mode == Mode::Direct { 15 } else { 40 }) {
                        stage += 1;
                        continue 'load;
                    }
                    Phase::Connecting
                }
                State::Idle { error } => {
                    let near_end = m.duration > 0.0 && pos > m.duration - 15.0;
                    if played && (near_end || !error) {
                        // finished, or stopped with the TV's remote
                        set(&mut |p| p.phase = if near_end { Phase::Ended } else { Phase::Failed(String::new()) });
                        return Ok(());
                    }
                    if error || loaded.elapsed() > Duration::from_secs(12) {
                        start = pos;
                        stage += 1;
                        continue 'load;
                    }
                    Phase::Connecting
                }
            };
            set(&mut |p| {
                p.phase = phase.clone();
                p.pos = pos;
                p.at = Instant::now();
                p.volume = s.volume.or(p.volume);
            });
        }
    }
}

fn apply_simple(remote: &mut dyn Remote, c: &Cmd) {
    let _ = match c {
        Cmd::Play => remote.play(),
        Cmd::Pause => remote.pause(),
        Cmd::Volume(v) => remote.volume(*v),
        Cmd::Seek(s) => remote.seek(*s),
    };
}

/// Keeps the list of TVs up to date while the cast panel is open.
#[derive(Default)]
pub struct Finder {
    devices: Arc<Mutex<Vec<Device>>>,
    busy: Arc<AtomicBool>,
    last: Option<Instant>,
}

impl Finder {
    pub fn devices(&self) -> Vec<Device> {
        self.devices.lock().map(|d| d.clone()).unwrap_or_default()
    }

    pub fn searching(&self) -> bool {
        self.busy.load(Ordering::Relaxed)
    }

    /// Call regularly; starts a new search when the previous one is old enough.
    pub fn tick(&mut self, wake: &Wake) {
        if self.searching() || self.last.is_some_and(|l| l.elapsed() < Duration::from_secs(10)) {
            return;
        }
        self.last = Some(Instant::now());
        self.busy.store(true, Ordering::Relaxed);
        let (devices, busy, wake) = (self.devices.clone(), self.busy.clone(), wake.clone());
        std::thread::spawn(move || {
            let add = |d: Device| {
                if let Ok(mut v) = devices.lock() {
                    match v.iter_mut().find(|x| x.id == d.id) {
                        Some(x) => *x = d,
                        None => v.push(d),
                    }
                    v.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
                }
                wake();
            };
            std::thread::scope(|s| {
                s.spawn(|| dlna::discover(&add));
                s.spawn(|| chromecast::discover(&add));
            });
            busy.store(false, Ordering::Relaxed);
            wake();
        });
    }
}


#[cfg(test)]
mod tests;
