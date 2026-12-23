//! Persistent user settings (`<config dir>/kinora/settings.conf`, plain `key=value` lines).

use std::path::PathBuf;

use crate::i18n::Lang;

pub const RECENT_MAX: usize = 12;

/// Centre frequencies of the sound equaliser, Hz.
pub const EQ_BANDS: [f32; 10] = [31.25, 62.5, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
pub const EQ_MAX: f32 = 12.0;

/// Look of text subtitles. Colours are RGBA.
#[derive(Clone, Debug, PartialEq)]
pub struct SubStyle {
    /// Empty = the default font.
    pub font: String,
    pub size: f32,
    pub color: [u8; 4],
    pub outline_color: [u8; 4],
    pub outline: f32,
    pub back_color: [u8; 4],
}

impl Default for SubStyle {
    fn default() -> Self {
        Self { font: String::new(), size: 55.0, color: [255; 4], outline_color: [0, 0, 0, 255], outline: 3.0, back_color: [0; 4] }
    }
}

fn hex(c: [u8; 4]) -> String {
    c.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<[u8; 4]> {
    (s.len() == 8 && s.is_ascii()).then(|| u32::from_str_radix(s, 16).ok().map(u32::to_be_bytes)).flatten()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// `None` = follow the system language.
    pub language: Option<Lang>,
    /// 0.0..=1.0
    pub volume: f32,
    /// Send HDR to an HDR display; otherwise convert to SDR.
    pub hdr_output: bool,
    pub hwdec: bool,
    /// Continue files where they were left.
    pub resume: bool,
    /// Subtitle size, 1.0 = normal.
    pub sub_scale: f32,
    /// 0 (top) ..= 100 (bottom)
    pub sub_pos: f32,
    pub sub_style: SubStyle,
    /// Gains of the sound equaliser bands, dB.
    pub eq: [f32; EQ_BANDS.len()],
    /// 0 = automatic, otherwise the number of lines videos are converted to for the TV.
    pub cast_quality: i64,
    /// Most recent first.
    pub recent: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: None,
            volume: 1.0,
            hdr_output: true,
            hwdec: true,
            resume: true,
            sub_scale: 1.0,
            sub_pos: 100.0,
            sub_style: SubStyle::default(),
            eq: [0.0; EQ_BANDS.len()],
            cast_quality: 0,
            recent: Vec::new(),
        }
    }
}

/// `KINORA_CONFIG_DIR` overrides the folder (portable mode, tests).
pub fn dir() -> Option<PathBuf> {
    match std::env::var_os("KINORA_CONFIG_DIR") {
        Some(d) => Some(PathBuf::from(d)),
        None => dirs::config_dir().map(|d| d.join("kinora")),
    }
}

/// Takes over the settings and positions saved under the app's first name.
fn adopt_old_dir(old: &std::path::Path, new: &std::path::Path) {
    if old.is_dir() && !new.exists() {
        let _ = std::fs::rename(old, new);
    }
}

impl Settings {
    pub fn load() -> Settings {
        if let (None, Some(c)) = (std::env::var_os("KINORA_CONFIG_DIR"), dirs::config_dir()) {
            adopt_old_dir(&c.join("framelet"), &c.join("kinora"));
        }
        dir()
            .and_then(|d| std::fs::read_to_string(d.join("settings.conf")).ok())
            .map(|t| Self::parse(&t))
            .unwrap_or_default()
    }

    /// Writes the file; returns false if it could not be written.
    pub fn save(&self) -> bool {
        let Some(d) = dir() else { return false };
        std::fs::create_dir_all(&d).is_ok() && std::fs::write(d.join("settings.conf"), self.serialize()).is_ok()
    }

    pub fn add_recent(&mut self, item: &str) {
        if item.contains('\n') {
            return;
        }
        self.recent.retain(|r| r != item);
        self.recent.insert(0, item.to_string());
        self.recent.truncate(RECENT_MAX);
    }

    /// Unknown keys and invalid values are ignored.
    pub fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        let num = |v: &str, lo: f32, hi: f32| v.parse::<f32>().ok().filter(|v| (lo..=hi).contains(v));
        for line in text.lines() {
            let Some((k, v)) = line.trim().split_once('=') else { continue };
            let v = v.trim();
            match k.trim() {
                "language" => s.language = Lang::from_code(v),
                "volume" => s.volume = num(v, 0.0, 1.0).unwrap_or(s.volume),
                "sub_scale" => s.sub_scale = num(v, 0.5, 2.5).unwrap_or(s.sub_scale),
                "sub_pos" => s.sub_pos = num(v, 0.0, 100.0).unwrap_or(s.sub_pos),
                "sub_font" => s.sub_style.font = v.to_string(),
                "sub_size" => s.sub_style.size = num(v, 10.0, 200.0).unwrap_or(s.sub_style.size),
                "sub_color" => s.sub_style.color = unhex(v).unwrap_or(s.sub_style.color),
                "sub_outline_color" => s.sub_style.outline_color = unhex(v).unwrap_or(s.sub_style.outline_color),
                "sub_outline" => s.sub_style.outline = num(v, 0.0, 20.0).unwrap_or(s.sub_style.outline),
                "sub_back_color" => s.sub_style.back_color = unhex(v).unwrap_or(s.sub_style.back_color),
                "eq" => {
                    for (g, v) in s.eq.iter_mut().zip(v.split(',')) {
                        *g = num(v, -EQ_MAX, EQ_MAX).unwrap_or(0.0);
                    }
                }
                "cast_quality" => s.cast_quality = v.parse().ok().filter(|q| [0, 1080, 720].contains(q)).unwrap_or(0),
                "hdr_output" => s.hdr_output = v != "0",
                "hwdec" => s.hwdec = v != "0",
                "resume" => s.resume = v != "0",
                "recent" if !v.is_empty() && s.recent.len() < RECENT_MAX => s.recent.push(v.to_string()),
                _ => {}
            }
        }
        s
    }

    pub fn serialize(&self) -> String {
        let mut t = format!(
            "language={}\nvolume={}\nsub_scale={}\nhdr_output={}\nhwdec={}\nresume={}\ncast_quality={}\n",
            self.language.map_or("auto", |l| l.code()),
            self.volume,
            self.sub_scale,
            self.hdr_output as u8,
            self.hwdec as u8,
            self.resume as u8,
            self.cast_quality,
        );
        let st = &self.sub_style;
        t.push_str(&format!(
            "sub_pos={}\nsub_font={}\nsub_size={}\nsub_color={}\nsub_outline_color={}\nsub_outline={}\nsub_back_color={}\neq={}\n",
            self.sub_pos,
            st.font.replace('\n', " "),
            st.size,
            hex(st.color),
            hex(st.outline_color),
            st.outline,
            hex(st.back_color),
            self.eq.map(|g| g.to_string()).join(","),
        ));
        for r in &self.recent {
            t.push_str(&format!("recent={r}\n"));
        }
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let mut s = Settings { language: Some(Lang::Uk), volume: 0.35, hdr_output: false, sub_scale: 1.25, ..Default::default() };
        s.eq[3] = -4.5;
        s.sub_style = SubStyle { font: "Helvetica Neue".into(), color: [255, 200, 0, 255], outline: 1.5, ..Default::default() };
        s.add_recent("/a/x=1.mkv");
        s.add_recent("/b.mp4");
        s.add_recent("/a/x=1.mkv");
        assert_eq!(s.recent, ["/a/x=1.mkv", "/b.mp4"]);
        assert_eq!(Settings::parse(&s.serialize()), s);
    }

    #[test]
    fn old_settings_are_kept() {
        let d = std::env::temp_dir().join(format!("kinora-settings-{}", std::process::id()));
        let (old, new) = (d.join("old"), d.join("new"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("settings.conf"), "volume=0.5").unwrap();
        adopt_old_dir(&old, &new);
        assert_eq!(std::fs::read_to_string(new.join("settings.conf")).unwrap(), "volume=0.5");
        // never overwrites newer settings
        std::fs::create_dir_all(&old).unwrap();
        adopt_old_dir(&old, &new);
        assert!(new.join("settings.conf").exists() && old.exists());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn tolerant_parsing() {
        assert_eq!(Settings::parse("garbage\nlanguage=xx\nvolume=7\n"), Settings::default());
    }
}
