//! On-the-fly conversion with ffmpeg for TVs that cannot play a file as it is.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Container {
    /// Fragmented MP4 (Chromecast).
    Mp4,
    /// MPEG transport stream (DLNA).
    Ts,
}

impl Container {
    pub fn mime(self) -> &'static str {
        match self {
            Container::Mp4 => "video/mp4",
            Container::Ts => "video/mpeg",
        }
    }
}

/// How the file is delivered, from cheapest to most compatible.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// The original file.
    Direct,
    /// Original picture in another container, sound converted to AAC.
    Remux,
    /// Picture converted to H.264 (HDR → SDR).
    Transcode,
}

#[derive(Clone, Debug)]
pub struct Job {
    pub input: PathBuf,
    pub start: f64,
    /// Stream index inside the file; `None` = first audio track.
    pub audio: Option<i64>,
    pub mode: Mode,
    pub container: Container,
    pub vcodec: String,
    pub hdr: bool,
    pub w: i64,
    pub h: i64,
    pub fps: f64,
    /// Longest side of a converted picture, pixels.
    pub limit: i64,
}

#[derive(Clone, Debug)]
pub struct SubJob {
    pub input: PathBuf,
    pub stream: Option<i64>,
    pub start: f64,
    /// WebVTT for Chromecast, SRT for DLNA.
    pub vtt: bool,
}

struct Tool {
    path: PathBuf,
    encoder: &'static str,
    zscale: bool,
    /// Decoding, scaling and HDR → SDR on the GPU (macOS).
    gpu: bool,
}

fn find() -> Option<PathBuf> {
    let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        dirs.push(d);
    }
    if let Some(p) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&p).filter(|p| p.is_absolute()));
    }
    // Apps started from Finder do not inherit the shell's PATH.
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"].map(PathBuf::from));
    dirs.into_iter().map(|d| d.join(name)).find(|p| p.is_file())
}

fn command(path: &Path) -> Command {
    let mut c = Command::new(path);
    c.args(["-hide_banner", "-nostdin", "-loglevel", "error"]).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

fn tool() -> Option<&'static Tool> {
    static T: OnceLock<Option<Tool>> = OnceLock::new();
    T.get_or_init(|| {
        let path = find()?;
        let ask = |what: &str| {
            command(&path).arg(what).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
        };
        let enc = ask("-encoders");
        let encoder = ["h264_videotoolbox", "libx264", "h264_mf", "libopenh264"].into_iter().find(|e| enc.contains(e))?;
        let filters = ask("-filters");
        let gpu = encoder == "h264_videotoolbox" && filters.contains(" scale_vt ");
        Some(Tool { path, encoder, zscale: filters.contains(" zscale "), gpu })
    })
    .as_ref()
}

pub fn available() -> bool {
    tool().is_some()
}

/// Frame rate of a converted video. TVs stutter on the variable rate of phone and old camera clips.
fn steady_fps(fps: f64) -> &'static str {
    let known = [(23.976, "24000/1001"), (24.0, "24"), (25.0, "25"), (29.97, "30000/1001"), (30.0, "30"), (50.0, "50"), (59.94, "60000/1001"), (60.0, "60")];
    match known.iter().find(|(f, _)| (f - fps).abs() < 0.012) {
        Some((_, s)) => s,
        None if fps > 31.0 => "60",
        None => "30",
    }
}

impl Job {
    /// Short enough to be converted completely before it is sent: then it plays and seeks like an
    /// ordinary file.
    pub fn is_quick(&self, duration: f64) -> bool {
        if duration <= 0.0 {
            return false;
        }
        match self.mode {
            Mode::Direct => false,
            Mode::Remux => duration < 1200.0 && std::fs::metadata(&self.input).is_ok_and(|m| m.len() < 1_500_000_000),
            Mode::Transcode => duration < 900.0 && (self.w * self.h) as f64 * self.fps.clamp(24.0, 60.0) * duration < 4e9,
        }
    }

    fn can_use_gpu(&self, t: &Tool) -> bool {
        t.gpu && self.mode == Mode::Transcode && matches!(self.vcodec.as_str(), "h264" | "hevc")
    }

    fn args(&self, encoder: &str, zscale: bool, gpu: bool) -> Vec<String> {
        let mut a: Vec<String> = Vec::new();
        let mut add = |s: &[&str]| a.extend(s.iter().map(|s| s.to_string()));
        if self.mode == Mode::Transcode {
            match gpu {
                true => add(&["-hwaccel", "videotoolbox", "-hwaccel_output_format", "videotoolbox_vld"]),
                // old formats have no hardware decoder: asking for one only makes ffmpeg complain
                false if matches!(self.vcodec.as_str(), "h264" | "hevc" | "vp9" | "av1") => add(&["-hwaccel", "auto"]),
                false => {}
            }
        }
        if self.start > 0.0 {
            add(&["-ss", &format!("{:.3}", self.start)]);
        }
        add(&["-i", &self.input.to_string_lossy(), "-map", "0:v:0", "-map"]);
        match self.audio {
            Some(i) => add(&[&format!("0:{i}")]),
            None => add(&["0:a:0?"]),
        }
        add(&["-sn", "-dn"]);
        if self.mode == Mode::Transcode {
            let n = self.limit;
            let size = format!("w='if(gt(iw,ih),min({n},iw),-2)':h='if(gt(iw,ih),-2,min({n},ih))'");
            // Without a GPU 4K at 60 frames per second is too much for most processors.
            let mut fps = steady_fps(self.fps);
            let huge = self.w * self.h > 2560 * 1440;
            if !gpu && huge && self.fps > 31.0 {
                fps = "30";
            }
            let mut vf = format!("fps={fps},");
            if gpu {
                vf.push_str(&format!("scale_vt={size}"));
                if self.hdr {
                    vf.push_str(":color_matrix=bt709:color_primaries=bt709:color_transfer=bt709");
                }
            } else {
                vf.push_str(&format!("scale={size}:flags={}", if huge { "bilinear" } else { "bicubic" }));
                if self.hdr && zscale {
                    vf.push_str(
                        ",zscale=t=linear:npl=203,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=hable:desat=0,\
                         zscale=t=bt709:m=bt709:r=tv",
                    );
                } else if self.hdr {
                    // swscale of FFmpeg 7.1+ maps gamut and brightness by itself
                    vf.push_str(",scale=out_primaries=bt709:out_transfer=bt709:out_color_matrix=bt709:out_range=tv:intent=perceptual");
                }
                vf.push_str(",format=yuv420p");
            }
            let shrink = (n as f64 / self.w.max(self.h).max(1) as f64).min(1.0);
            let rate = if self.fps > 31.0 && fps != "30" { 60.0 } else { 30.0 };
            let kbit = ((self.w * self.h) as f64 * shrink * shrink * rate * 0.12 / 1000.0).clamp(3000.0, 12000.0) as i64;
            let k = |x: i64| format!("{x}k");
            add(&["-vf", &vf, "-c:v", encoder, "-b:v", &k(kbit), "-maxrate", &k(kbit * 3 / 2), "-bufsize", &k(kbit * 2)]);
            add(&["-g", if rate > 31.0 { "120" } else { "60" }]);
            match encoder {
                "libx264" => add(&["-preset", "veryfast", "-profile:v", "high", "-level", "4.2"]),
                "h264_videotoolbox" => add(&["-allow_sw", "1", "-profile:v", "high"]),
                _ => {}
            }
        } else {
            add(&["-c:v", "copy"]);
            if self.vcodec == "hevc" && self.container == Container::Mp4 {
                add(&["-tag:v", "hvc1", "-strict", "unofficial"]);
            }
        }
        add(&["-c:a", "aac", "-ac", "2", "-b:a", "192k"]);
        a
    }

    fn spawn(&self, gpu: bool) -> std::io::Result<Child> {
        let t = tool().ok_or(std::io::ErrorKind::NotFound)?;
        let mut c = command(&t.path);
        c.args(self.args(t.encoder, t.zscale, gpu));
        match self.container {
            Container::Mp4 => c.args(["-movflags", "+frag_keyframe+empty_moov+default_base_moof", "-f", "mp4", "pipe:1"]),
            Container::Ts => c.args(["-f", "mpegts", "pipe:1"]),
        };
        c.stdout(Stdio::piped()).spawn()
    }

    /// Converts everything into an ordinary MP4 file. `tick` gets the converted seconds several
    /// times a second and returns false to cancel.
    pub fn to_file(&self, out: &Path, tick: &mut dyn FnMut(f64) -> bool) -> Result<(), String> {
        let t = tool().ok_or("ffmpeg not found")?;
        let mut tries = vec![false];
        if self.can_use_gpu(t) {
            tries.insert(0, true);
        }
        for gpu in tries {
            let mut c = command(&t.path);
            c.args(self.args(t.encoder, t.zscale, gpu));
            c.args(["-movflags", "+faststart", "-progress", "pipe:1", "-stats_period", "0.2", "-f", "mp4", "-y"]).arg(out);
            let mut child = c.stdout(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
            for line in child.stdout.take().into_iter().flat_map(|o| BufReader::new(o).lines()).map_while(Result::ok) {
                let us = line.strip_prefix("out_time_us=").map(|v| v.trim().parse::<f64>().unwrap_or(0.0));
                if us.is_some_and(|us| !tick(us.max(0.0) / 1e6)) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("cancelled".into());
                }
            }
            if child.wait().is_ok_and(|s| s.success()) {
                return Ok(());
            }
        }
        Err("ffmpeg could not convert this video".into())
    }
}

// ───────────────────────────── conversion while playing ─────────────────────────────

/// Converted ahead of the TV, so that a slow moment does not interrupt the picture.
const AHEAD: u64 = 96 << 20;
/// Kept for TVs that reconnect and ask for a part again.
const BEHIND: u64 = 24 << 20;

#[derive(Default)]
struct Window {
    chunks: VecDeque<Arc<Vec<u8>>>,
    /// Stream offsets of the first byte kept and the end.
    base: u64,
    end: u64,
    /// Furthest position a TV has read.
    front: u64,
    running: bool,
    done: bool,
    closed: bool,
    child: Option<Child>,
}

/// One conversion shared by all connections of the TV (many open several of them).
pub struct Live {
    pub job: Job,
    w: Mutex<Window>,
    changed: Condvar,
}

impl Live {
    pub fn new(job: Job) -> Arc<Live> {
        Arc::new(Live { job, w: Default::default(), changed: Condvar::new() })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Window> {
        self.w.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn close(&self) {
        let mut w = self.lock();
        w.closed = true;
        w.chunks.clear();
        if let Some(c) = &mut w.child {
            let _ = c.kill();
        }
        self.changed.notify_all();
    }

    fn start(self: &Arc<Self>, w: &mut Window) {
        if w.running || w.done || w.closed {
            return;
        }
        w.running = true;
        let me = self.clone();
        let spawned = std::thread::Builder::new().name("cast-convert".into()).spawn(move || {
            let gpu = tool().is_some_and(|t| me.job.can_use_gpu(t));
            // if the GPU refuses this video, do it the ordinary way
            if me.produce(gpu) == 0 && gpu {
                me.produce(false);
            }
            let mut w = me.lock();
            w.done = true;
            w.running = false;
            me.changed.notify_all();
        });
        if spawned.is_err() {
            (w.running, w.done) = (false, true);
        }
    }

    /// Runs ffmpeg to the end; returns the number of bytes it produced.
    fn produce(&self, gpu: bool) -> u64 {
        let Ok(mut child) = self.job.spawn(gpu) else { return 0 };
        let Some(mut out) = child.stdout.take() else { return 0 };
        self.lock().child = Some(child);
        let mut total = 0;
        loop {
            let mut buf = vec![0u8; 128 * 1024];
            let n = out.read(&mut buf).unwrap_or(0);
            buf.truncate(n);
            let mut w = self.lock();
            if n == 0 || w.closed {
                break;
            }
            total += n as u64;
            w.end += n as u64;
            w.chunks.push_back(Arc::new(buf));
            self.changed.notify_all();
            while w.end > w.front + AHEAD && !w.closed {
                w = self.changed.wait(w).unwrap_or_else(|e| e.into_inner());
            }
        }
        if let Some(mut c) = self.lock().child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        total
    }

    /// Starts the conversion if needed and waits until something at `pos` exists. Returns the
    /// available end and whether that is the end of the video.
    pub fn wait_for(self: &Arc<Self>, pos: u64) -> Option<(u64, bool)> {
        let mut w = self.lock();
        if pos == 0 && w.base > 0 && w.done {
            // asked to play from the beginning again
            *w = Window { closed: w.closed, ..Default::default() };
        }
        self.start(&mut w);
        loop {
            if w.closed || pos < w.base || pos > w.end + AHEAD {
                return None;
            }
            if w.end > pos || w.done {
                return (w.end > pos).then_some((w.end, w.done));
            }
            w = self.changed.wait_timeout(w, Duration::from_secs(1)).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// The bytes at `pos`, `None` at the end.
    pub fn read(self: &Arc<Self>, pos: u64) -> Option<Vec<u8>> {
        self.wait_for(pos)?;
        let mut w = self.lock();
        let mut at = w.base;
        let chunk = w.chunks.iter().find_map(|c| {
            let start = at;
            at += c.len() as u64;
            (pos >= start && pos < at).then(|| (c.clone(), (pos - start) as usize))
        });
        let (chunk, skip) = chunk?;
        w.front = w.front.max(pos + (chunk.len() - skip) as u64);
        while w.chunks.front().is_some_and(|c| w.base + (c.len() as u64) + BEHIND < w.front) {
            w.base += w.chunks.pop_front().map_or(0, |c| c.len() as u64);
        }
        drop(w);
        self.changed.notify_all();
        Some(chunk[skip..].to_vec())
    }
}

impl SubJob {
    pub fn mime(&self) -> &'static str {
        if self.vtt { "text/vtt" } else { "text/srt" }
    }

    pub fn run(&self) -> Option<Vec<u8>> {
        let mut c = command(&tool()?.path);
        if self.start > 0.0 {
            c.args(["-ss", &format!("{:.3}", self.start)]);
        }
        c.arg("-i").arg(&self.input).arg("-map");
        c.arg(self.stream.map_or("0:s:0".to_string(), |i| format!("0:{i}")));
        c.args(["-f", if self.vtt { "webvtt" } else { "srt" }, "pipe:1"]);
        c.output().ok().filter(|o| o.status.success()).map(|o| o.stdout)
    }
}

pub fn mime_for(path: &Path) -> &'static str {
    match path.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref() {
        Some("mp4" | "m4v") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("mkv") => "video/x-matroska",
        Some("webm") => "video/webm",
        Some("avi") => "video/x-msvideo",
        Some("ts" | "m2ts" | "mts") => "video/vnd.dlna.mpeg-tts",
        Some("mpg" | "mpeg" | "vob") => "video/mpeg",
        Some("wmv" | "asf") => "video/x-ms-wmv",
        Some("ogv") => "video/ogg",
        Some("3gp") => "video/3gpp",
        Some("flv") => "video/x-flv",
        _ => "video/mp4",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments() {
        let mut j = Job {
            input: "/v.mkv".into(),
            start: 12.5,
            audio: Some(2),
            mode: Mode::Remux,
            container: Container::Mp4,
            vcodec: "hevc".into(),
            hdr: true,
            w: 3840,
            h: 2160,
            fps: 59.94,
            limit: 1920,
        };
        let a = j.args("libx264", true, false).join(" ");
        assert!(a.starts_with("-ss 12.500 -i /v.mkv -map 0:v:0 -map 0:2 "), "{a}");
        assert!(a.contains("-c:v copy -tag:v hvc1") && !a.contains("-vf"), "{a}");
        j.mode = Mode::Transcode;
        let a = j.args("libx264", true, false).join(" ");
        assert!(a.contains("fps=30,") && a.contains("tonemap") && a.contains("-c:v libx264"), "{a}");
        let a = j.args("h264_videotoolbox", true, true).join(" ");
        assert!(a.contains("fps=60000/1001,scale_vt=") && a.contains("-b:v 12000k"), "{a}");
        // an old camera clip: steady rate, sensible size, prepared in full
        (j.w, j.h, j.fps, j.hdr, j.vcodec) = (640, 480, 27.63, false, "mpeg4".into());
        let a = j.args("h264_videotoolbox", true, false).join(" ");
        assert!(a.contains("fps=30,") && a.contains("-b:v 3000k"), "{a}");
        assert!(!a.contains("-hwaccel"), "{a}");
        assert!(j.is_quick(60.0) && !j.is_quick(7200.0));
    }
}
