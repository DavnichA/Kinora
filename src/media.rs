//! What is being played: dynamic range (HDR10 / HDR10+ / HLG / Dolby Vision), resolution,
//! codecs and tracks, read from libmpv.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::mpv::Mpv;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Range {
    #[default]
    Sdr,
    Hdr10,
    Hdr10Plus,
    Hlg,
    /// Dolby Vision with its profile (5, 7, 8 …), 0 = unknown.
    DolbyVision(u8),
}

impl Range {
    pub fn is_hdr(self) -> bool {
        self != Range::Sdr
    }

    pub fn label(self) -> &'static str {
        match self {
            Range::Sdr => "SDR",
            Range::Hdr10 => "HDR10",
            Range::Hdr10Plus => "HDR10+",
            Range::Hlg => "HLG",
            Range::DolbyVision(_) => "DOLBY VISION",
        }
    }

    /// `gamma` is mpv's transfer name, `dv` the profile from the container or bitstream.
    pub fn detect(gamma: &str, dv: Option<u8>, dynamic_metadata: bool) -> Range {
        match (dv, gamma) {
            (Some(p), _) => Range::DolbyVision(p),
            (None, "pq") if dynamic_metadata => Range::Hdr10Plus,
            (None, "pq") => Range::Hdr10,
            (None, "hlg") => Range::Hlg,
            _ => Range::Sdr,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrackKind {
    Video,
    Audio,
    Sub,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub id: i64,
    pub kind: TrackKind,
    pub title: String,
    pub lang: String,
    pub codec: String,
    pub profile: String,
    pub channels: i64,
    pub rate: i64,
    pub w: i64,
    pub h: i64,
    pub fps: f64,
    pub default: bool,
    pub selected: bool,
    /// Selected as the second subtitles.
    pub second: bool,
    pub image: bool,
    pub external: Option<PathBuf>,
    pub ff_index: Option<i64>,
    pub dv_profile: Option<u8>,
}

impl Track {
    fn from_json(v: &Value) -> Option<Track> {
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let flag = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
        let n = |k: &str| v.get(k).and_then(Value::as_i64).unwrap_or(0);
        let second = flag("selected") && n("main-selection") == 1;
        Some(Track {
            id: v.get("id")?.as_i64()?,
            kind: match v.get("type")?.as_str()? {
                "video" => TrackKind::Video,
                "audio" => TrackKind::Audio,
                "sub" => TrackKind::Sub,
                _ => return None,
            },
            title: s("title"),
            lang: s("lang"),
            codec: s("codec"),
            profile: s("codec-profile"),
            channels: n("demux-channel-count"),
            rate: n("demux-samplerate"),
            w: n("demux-w"),
            h: n("demux-h"),
            fps: v.get("demux-fps").and_then(Value::as_f64).unwrap_or(0.0),
            default: flag("default"),
            selected: flag("selected") && !second,
            second,
            image: flag("image") || flag("albumart"),
            external: v.get("external-filename").and_then(Value::as_str).map(PathBuf::from),
            ff_index: v.get("ff-index").and_then(Value::as_i64),
            dv_profile: v.get("dolby-vision-profile").and_then(Value::as_i64).map(|p| p as u8),
        })
    }

    /// Text subtitles can be converted for a TV; picture subtitles (Blu-ray, DVD) cannot.
    pub fn is_text_sub(&self) -> bool {
        self.kind == TrackKind::Sub
            && !matches!(self.codec.as_str(), "hdmv_pgs_subtitle" | "dvd_subtitle" | "dvb_subtitle" | "xsub")
    }

    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if !self.lang.is_empty() {
            parts.push(self.lang.to_uppercase());
        }
        if !self.title.is_empty() {
            parts.push(self.title.clone());
        }
        match self.kind {
            TrackKind::Audio => {
                parts.push(audio_label(&self.codec, &self.profile));
                if self.channels > 0 {
                    parts.push(channels_label(self.channels));
                }
                if self.rate > 0 {
                    parts.push(format!("{} kHz", self.rate as f64 / 1000.0));
                }
            }
            TrackKind::Video => {
                parts.push(codec_label(&self.codec));
                if self.w > 0 {
                    parts.push(format!("{}×{}", self.w, self.h));
                }
                if self.fps > 0.0 && !self.image {
                    parts.push(format!("{} fps", (self.fps * 1000.0).round() / 1000.0));
                }
            }
            _ => parts.push(codec_label(&self.codec)),
        }
        parts.join(" · ")
    }
}

pub fn codec_label(c: &str) -> String {
    match c {
        "h264" => "H.264".into(),
        "hevc" => "HEVC".into(),
        "av1" => "AV1".into(),
        "vp9" => "VP9".into(),
        "vp8" => "VP8".into(),
        "vvc" => "VVC".into(),
        "mpeg2video" => "MPEG-2".into(),
        "mpeg4" => "MPEG-4".into(),
        "prores" => "ProRes".into(),
        "subrip" => "SRT".into(),
        "ass" => "ASS".into(),
        "webvtt" => "WebVTT".into(),
        "mov_text" => "TX3G".into(),
        "hdmv_pgs_subtitle" => "PGS".into(),
        "dvd_subtitle" => "VobSub".into(),
        c => c.to_uppercase(),
    }
}

pub fn audio_label(codec: &str, profile: &str) -> String {
    let base = match codec {
        "ac3" => "Dolby Digital",
        "eac3" => "Dolby Digital+",
        "truehd" => "Dolby TrueHD",
        "ac4" => "Dolby AC-4",
        "dts" if profile.contains("MA") => "DTS-HD MA",
        "dts" if profile.contains("HRA") => "DTS-HD HRA",
        "dts" => "DTS",
        "aac" => "AAC",
        "flac" => "FLAC",
        "opus" => "Opus",
        "mp3" => "MP3",
        "vorbis" => "Vorbis",
        c if c.starts_with("pcm") => "PCM",
        c => return c.to_uppercase(),
    };
    if profile.contains("Atmos") {
        format!("{base} Atmos")
    } else if profile.contains("DTS:X") {
        "DTS:X".into()
    } else {
        base.into()
    }
}

pub fn channels_label(n: i64) -> String {
    match n {
        1 => "1.0".into(),
        2 => "2.0".into(),
        6 => "5.1".into(),
        7 => "6.1".into(),
        8 => "7.1".into(),
        n => format!("{n}ch"),
    }
}

/// "4K", "1080p" … judged by both dimensions so that cinema crops keep their usual name.
pub fn resolution_label(w: i64, h: i64) -> String {
    let (w, h) = (w.max(h), w.min(h));
    match () {
        _ if w <= 0 || h <= 0 => String::new(),
        _ if w >= 7000 || h >= 4000 => "8K".into(),
        _ if w >= 3400 || h >= 2000 => "4K".into(),
        _ if w >= 2500 || h >= 1400 => "1440p".into(),
        _ if w >= 1800 || h >= 1000 => "1080p".into(),
        _ if w >= 1200 || h >= 700 => "720p".into(),
        _ => format!("{h}p"),
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub range: Range,
    pub w: i64,
    pub h: i64,
    pub fps: f64,
    pub bits: i64,
    pub codec: String,
    pub primaries: String,
    pub gamma: String,
    /// Mastering display / content peak brightness, nits.
    pub peak: f64,
    pub max_cll: f64,
    pub hwdec: String,
    pub container: String,
    pub audio: String,
    pub has_video: bool,
}

pub fn read_tracks(mpv: &Mpv) -> Vec<Track> {
    match mpv.get_json("track-list") {
        Some(Value::Array(a)) => a.iter().filter_map(Track::from_json).collect(),
        _ => Vec::new(),
    }
}

/// Bits per component from a pixel format name such as `yuv420p10` or `p010`.
fn bits_from_format(fmt: &str) -> i64 {
    match fmt {
        f if f.contains("p010") || f.contains("p210") || f.contains("p410") => 10,
        f if f.contains("p012") => 12,
        f if f.contains("p016") => 16,
        f => {
            let f = f.trim_end_matches("le").trim_end_matches("be");
            [16, 14, 12, 10, 9].into_iter().find(|b| f.ends_with(&format!("p{b}"))).unwrap_or(8)
        }
    }
}

pub fn read_info(mpv: &Mpv, tracks: &[Track]) -> Info {
    let p = mpv.get_json("video-params").unwrap_or(Value::Null);
    let s = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let n = |k: &str| p.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let video = tracks.iter().find(|t| t.kind == TrackKind::Video && t.selected);
    // The container may not mention Dolby Vision although the bitstream carries it.
    let dv = video
        .and_then(|t| t.dv_profile)
        .or_else(|| (s("colormatrix") == "dolbyvision").then_some(0));
    let dynamic = n("scene-max-r") > 0.0 || n("scene-avg") > 0.0;
    // Profile 5 streams do not describe their colours: they are always BT.2020 PQ in IPT form.
    let p5 = dv == Some(5);
    let gamma = if p5 { "pq".to_string() } else { s("gamma") };
    let fmt = p
        .get("hw-pixelformat")
        .or_else(|| p.get("pixelformat"))
        .and_then(Value::as_str)
        .unwrap_or("");
    Info {
        range: if video.is_some_and(|t| t.image) { Range::Sdr } else { Range::detect(&gamma, dv, dynamic) },
        w: n("w") as i64,
        h: n("h") as i64,
        fps: mpv.get_f64("container-fps").unwrap_or(0.0),
        bits: bits_from_format(fmt),
        codec: video.map(|t| codec_label(&t.codec)).unwrap_or_default(),
        primaries: if p5 { "bt.2020".into() } else { s("primaries") },
        gamma,
        peak: n("max-luma"),
        max_cll: n("max-cll"),
        hwdec: mpv.get("hwdec-current").filter(|h| h != "no").unwrap_or_default(),
        container: mpv.get("file-format").unwrap_or_default(),
        audio: tracks
            .iter()
            .find(|t| t.kind == TrackKind::Audio && t.selected)
            .map(|t| {
                let a = audio_label(&t.codec, &t.profile);
                if t.channels > 0 { format!("{a} {}", channels_label(t.channels)) } else { a }
            })
            .unwrap_or_default(),
        has_video: video.is_some_and(|t| !t.image),
    }
}

// ───────────────────────────── files ─────────────────────────────

pub const VIDEO_EXT: &[&str] = &[
    "mkv", "mp4", "m4v", "mov", "webm", "avi", "ts", "m2ts", "mts", "mpg", "mpeg", "vob", "wmv", "asf", "flv", "f4v",
    "ogv", "3gp", "3g2", "mxf", "divx", "rm", "rmvb", "hevc", "h264", "h265", "264", "265", "av1", "ivf", "dv", "y4m",
];
pub const AUDIO_EXT: &[&str] = &["mka", "m4a", "mp3", "aac", "ac3", "eac3", "dts", "dtshd", "thd", "flac", "wav", "ogg", "opus", "wma"];
pub const SUB_EXT: &[&str] = &["srt", "ass", "ssa", "vtt", "sub", "sup"];

pub fn has_ext(p: &Path, list: &[&str]) -> bool {
    p.extension().is_some_and(|e| list.contains(&e.to_string_lossy().to_lowercase().as_str()))
}

/// Largest centred part of a `w`×`h` picture with the given proportions, as mpv's `video-crop`.
pub fn crop_to(w: i64, h: i64, ratio: f64) -> Option<String> {
    if w < 16 || h < 16 || !(0.1..=10.0).contains(&ratio) {
        return None;
    }
    let (fw, fh) = (w as f64, h as f64);
    let (cw, ch) = if fw / fh > ratio { ((fh * ratio) as i64, h) } else { (w, (fw / ratio) as i64) };
    let (cw, ch) = (cw & !1, ch & !1);
    Some(format!("{cw}x{ch}+{}+{}", (w - cw) / 2, (h - ch) / 2))
}

/// "16:9", "2.35" … → number.
pub fn parse_ratio(s: &str) -> Option<f64> {
    let num = |s: &str| s.trim().replace(',', ".").parse::<f64>().ok().filter(|v| *v > 0.0);
    match s.split_once([':', '/', 'x', '×']) {
        Some((a, b)) => Some(num(a)? / num(b)?),
        None => num(s),
    }
    .filter(|r| (0.1..=10.0).contains(r))
}

/// Compares names so that "Episode 2" comes before "Episode 10".
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    fn key(s: &str) -> Vec<(u8, u64, String)> {
        let mut out = Vec::new();
        let lower = s.to_lowercase();
        let mut it = lower.chars().peekable();
        while let Some(&c) = it.peek() {
            let digit = c.is_ascii_digit();
            let mut part = String::new();
            while let Some(&c) = it.peek() {
                if c.is_ascii_digit() != digit {
                    break;
                }
                part.push(c);
                it.next();
            }
            out.push(if digit { (0, part.parse().unwrap_or(u64::MAX), part) } else { (1, 0, part) });
        }
        out
    }
    key(a).cmp(&key(b))
}

fn sort(v: &mut [PathBuf]) {
    v.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
}

/// Videos in a folder (and its subfolders, a few levels deep).
pub fn collect(dir: &Path, depth: usize) -> Vec<PathBuf> {
    let (mut files, mut dirs) = (Vec::new(), Vec::new());
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if p.is_dir() {
            dirs.push(p);
        } else if has_ext(&p, VIDEO_EXT) {
            files.push(p);
        }
    }
    sort(&mut files);
    sort(&mut dirs);
    if depth > 0 {
        for d in dirs {
            files.extend(collect(&d, depth - 1));
        }
    }
    files
}

pub fn display_name(item: &str) -> String {
    if item.contains("://") {
        return item.to_string();
    }
    Path::new(item).file_stem().map_or_else(|| item.to_string(), |s| s.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(Range::detect("bt.1886", None, false), Range::Sdr);
        assert_eq!(Range::detect("pq", None, false), Range::Hdr10);
        assert_eq!(Range::detect("pq", None, true), Range::Hdr10Plus);
        assert_eq!(Range::detect("hlg", None, false), Range::Hlg);
        // Dolby Vision wins over its HDR10 / HLG / SDR base layer
        assert_eq!(Range::detect("pq", Some(8), true), Range::DolbyVision(8));
        assert_eq!(Range::detect("bt.1886", Some(5), false), Range::DolbyVision(5));
    }

    #[test]
    fn labels() {
        assert_eq!(resolution_label(3840, 1608), "4K");
        assert_eq!(resolution_label(1920, 800), "1080p");
        assert_eq!(resolution_label(1080, 1920), "1080p");
        assert_eq!(resolution_label(640, 480), "480p");
        assert_eq!(audio_label("eac3", "Dolby Digital Plus + Dolby Atmos"), "Dolby Digital+ Atmos");
        assert_eq!(audio_label("dts", "DTS-HD MA"), "DTS-HD MA");
        assert_eq!(bits_from_format("yuv420p10le"), 10);
        assert_eq!(bits_from_format("yuv420p10"), 10);
        assert_eq!(bits_from_format("p010"), 10);
        assert_eq!(bits_from_format("nv12"), 8);
        assert_eq!(bits_from_format("yuv420p"), 8);
    }

    #[test]
    fn crops() {
        assert_eq!(crop_to(1920, 1080, 4.0 / 3.0).unwrap(), "1440x1080+240+0");
        assert_eq!(crop_to(640, 480, 16.0 / 9.0).unwrap(), "640x360+0+60");
        assert_eq!(crop_to(0, 0, 1.0), None);
        assert_eq!(parse_ratio("16:9"), Some(16.0 / 9.0));
        assert_eq!(parse_ratio("2,35"), Some(2.35));
        assert_eq!(parse_ratio("4:0"), None);
        assert_eq!(parse_ratio("x"), None);
    }

    #[test]
    fn natural_order() {
        let mut v = vec!["Ep 10", "ep 2", "Ep 1"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, ["Ep 1", "ep 2", "Ep 10"]);
    }
}
