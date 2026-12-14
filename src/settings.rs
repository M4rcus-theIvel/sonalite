use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use crate::player::{json_bool_field, json_f64_field, json_str_field};

static LANG_EN: AtomicBool = AtomicBool::new(false);
static COOKIE_BROWSER: AtomicU8 = AtomicU8::new(0);

pub fn is_en() -> bool {
    LANG_EN.load(Ordering::Relaxed)
}

pub fn set_lang(en: bool) {
    LANG_EN.store(en, Ordering::Relaxed);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CookieBrowser {
    #[default]
    None = 0,
    Firefox = 1,
    Edge = 2,
    Chrome = 3,
    Brave = 4,
}

impl CookieBrowser {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Firefox => "firefox",
            Self::Edge => "edge",
            Self::Chrome => "chrome",
            Self::Brave => "brave",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "firefox" => Self::Firefox,
            "edge" => Self::Edge,
            "chrome" => Self::Chrome,
            "brave" => Self::Brave,
            _ => Self::None,
        }
    }

    pub fn as_i32(self) -> i32 {
        self as i32
    }

    pub fn from_i32(v: i32) -> Self {
        match v {
            1 => Self::Firefox,
            2 => Self::Edge,
            3 => Self::Chrome,
            4 => Self::Brave,
            _ => Self::None,
        }
    }

    pub fn ytdlp_arg(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Firefox => Some("firefox"),
            Self::Edge => Some("edge"),
            Self::Chrome => Some("chrome"),
            Self::Brave => Some("brave"),
        }
    }
}

pub fn cookie_browser() -> CookieBrowser {
    CookieBrowser::from_i32(COOKIE_BROWSER.load(Ordering::Relaxed) as i32)
}

pub fn set_cookie_browser(browser: CookieBrowser) {
    COOKIE_BROWSER.store(browser as u8, Ordering::Relaxed);
}

pub fn tr<'a>(vi: &'a str, en: &'a str) -> &'a str {
    if is_en() {
        en
    } else {
        vi
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeId {
    #[default]
    Dark = 0,
    Light = 1,
    Oled = 2,
    Midnight = 3,
    Nord = 4,
    RosePine = 5,
}

impl ThemeId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::Oled => "oled",
            Self::Midnight => "midnight",
            Self::Nord => "nord",
            Self::RosePine => "rose-pine",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "light" => Self::Light,
            "oled" => Self::Oled,
            "midnight" => Self::Midnight,
            "nord" => Self::Nord,
            "rose-pine" | "rosepine" => Self::RosePine,
            _ => Self::Dark,
        }
    }

    pub fn as_i32(self) -> i32 {
        self as i32
    }

    pub fn from_i32(v: i32) -> Self {
        match v {
            1 => Self::Light,
            2 => Self::Oled,
            3 => Self::Midnight,
            4 => Self::Nord,
            5 => Self::RosePine,
            _ => Self::Dark,
        }
    }
}

pub const EQ_PRESETS: &[(&str, [i8; 10])] = &[
    ("Flat", [0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
    ("Bass Boost", [6, 5, 4, 2, 0, 0, 0, 0, 0, 0]),
    ("Vocal", [-2, -2, -1, 1, 3, 4, 4, 3, 1, 0]),
    ("Rock", [4, 3, 1, -1, -2, 0, 2, 3, 4, 4]),
    ("Pop", [-1, 1, 3, 4, 3, 1, -1, -1, 1, 2]),
    ("Classical", [3, 2, 1, 0, 0, 0, -1, 1, 2, 3]),
    ("Electronic", [5, 4, 1, 0, -2, 1, 2, 3, 4, 5]),
];

pub fn matching_eq_preset(eq: &[i8; 10]) -> i32 {
    EQ_PRESETS
        .iter()
        .position(|(_, bands)| bands == eq)
        .map(|i| i as i32)
        .unwrap_or(-1)
}

fn parse_eq_bands(raw: &str) -> [i8; 10] {
    let mut bands = [0i8; 10];
    for (slot, tok) in bands.iter_mut().zip(raw.split(',')) {
        if let Ok(v) = tok.trim().parse::<i32>() {
            *slot = v.clamp(-12, 12) as i8;
        }
    }
    bands
}

pub fn sanitize_discord_client_id(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_digit())
        .take(32)
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub theme: ThemeId,
    pub lang_en: bool,
    pub resume_on_startup: bool,
    pub loudnorm: bool,
    pub discord_rpc: bool,
    pub discord_client_id: String,
    pub cookies_browser: CookieBrowser,
    pub eq_bands: [i8; 10],
    pub pitch_semitones: i8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeId::Dark,
            lang_en: false,
            resume_on_startup: true,
            loudnorm: false,
            discord_rpc: false,
            discord_client_id: String::new(),
            cookies_browser: CookieBrowser::None,
            eq_bands: [0; 10],
            pitch_semitones: 0,
        }
    }
}

pub fn settings_path() -> PathBuf {
    let base = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .or_else(|| env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("settings.json")
}

pub fn load_settings_from(path: &Path) -> Settings {
    let Ok(raw) = fs::read_to_string(path) else {
        return Settings::default();
    };
    let theme = json_str_field(&raw, "theme")
        .map(|s| ThemeId::from_str(&s))
        .unwrap_or_default();
    let lang_en = json_str_field(&raw, "lang").as_deref() == Some("en");
    Settings {
        theme,
        lang_en,
        resume_on_startup: json_bool_field(&raw, "resume_on_startup").unwrap_or(true),
        loudnorm: json_bool_field(&raw, "loudnorm").unwrap_or(false),
        discord_rpc: json_bool_field(&raw, "discord_rpc").unwrap_or(false),
        discord_client_id: json_str_field(&raw, "discord_client_id")
            .map(|s| sanitize_discord_client_id(&s))
            .unwrap_or_default(),
        cookies_browser: json_str_field(&raw, "cookies_browser")
            .map(|s| CookieBrowser::from_str(&s))
            .unwrap_or_default(),
        eq_bands: json_str_field(&raw, "eq_bands")
            .map(|s| parse_eq_bands(&s))
            .unwrap_or([0; 10]),
        pitch_semitones: json_f64_field(&raw, "pitch_semitones")
            .filter(|v| v.is_finite())
            .map(|v| v.round().clamp(-12.0, 12.0) as i8)
            .unwrap_or(0),
    }
}

pub fn save_settings_to(path: &Path, s: &Settings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("{}: {e}", tr("Không tạo được thư mục cài đặt", "Failed to create settings directory")))?;
        }
    }
    let theme = s.theme.as_str();
    let lang = if s.lang_en { "en" } else { "vi" };
    let resume = s.resume_on_startup;
    let loudnorm = s.loudnorm;
    let discord = s.discord_rpc;
    let discord_id = sanitize_discord_client_id(&s.discord_client_id);
    let cookies_browser = s.cookies_browser.as_str();
    let eq_str: String = s
        .eq_bands
        .iter()
        .map(|&g| g.clamp(-12, 12).to_string())
        .collect::<Vec<_>>()
        .join(",");
    let pitch = s.pitch_semitones.clamp(-12, 12);
    let json = format!(
        "{{\n  \"theme\": \"{theme}\",\n  \"lang\": \"{lang}\",\n  \"resume_on_startup\": {resume},\n  \"loudnorm\": {loudnorm},\n  \"discord_rpc\": {discord},\n  \"discord_client_id\": \"{discord_id}\",\n  \"cookies_browser\": \"{cookies_browser}\",\n  \"eq_bands\": \"{eq_str}\",\n  \"pitch_semitones\": {pitch}\n}}\n"
    );
    fs::write(path, json.as_bytes())
        .map_err(|e| format!("{}: {e}", tr("Không lưu được cài đặt", "Failed to save settings")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_settings_load_missing_and_roundtrip() {
        let dir = env::temp_dir().join(format!("sonalite_test_settings_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("settings.json");

        assert_eq!(load_settings_from(&path), Settings::default());
        assert!(load_settings_from(&path).resume_on_startup);

        for (idx, theme) in [
            ThemeId::Dark,
            ThemeId::Light,
            ThemeId::Oled,
            ThemeId::Midnight,
            ThemeId::Nord,
            ThemeId::RosePine,
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(ThemeId::from_i32(idx as i32), theme);
            let s = Settings {
                theme,
                lang_en: idx % 2 == 1,
                resume_on_startup: idx % 2 == 0,
                loudnorm: idx >= 3,
                discord_rpc: idx == 5,
                discord_client_id: if idx == 5 { "123456789012345678".to_string() } else { String::new() },
                cookies_browser: CookieBrowser::from_i32((idx % 5) as i32),
                eq_bands: EQ_PRESETS[idx % EQ_PRESETS.len()].1,
                pitch_semitones: (idx as i8) - 2,
            };
            save_settings_to(&path, &s).unwrap();
            assert_eq!(load_settings_from(&path), s);
        }

        assert_eq!(
            sanitize_discord_client_id("  1234-abcd-5678! "),
            "12345678"
        );
        assert_eq!(sanitize_discord_client_id(&"9".repeat(40)).len(), 32);

        fs::write(&path, b"{\n  \"theme\": \"light\",\n  \"lang\": \"en\"\n}\n").unwrap();
        assert_eq!(
            load_settings_from(&path),
            Settings {
                theme: ThemeId::Light,
                lang_en: true,
                resume_on_startup: true,
                loudnorm: false,
                discord_rpc: false,
                discord_client_id: String::new(),
                cookies_browser: CookieBrowser::None,
                eq_bands: [0; 10],
                pitch_semitones: 0,
            }
        );

        fs::write(
            &path,
            b"{\"eq_bands\":\"99,-99,2,0,0,0,0,0,0,0\",\"pitch_semitones\":50}",
        )
        .unwrap();
        let clamped = load_settings_from(&path);
        assert_eq!(clamped.eq_bands, [12, -12, 2, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(clamped.pitch_semitones, 12);
        assert_eq!(matching_eq_preset(&EQ_PRESETS[1].1), 1);
        assert_eq!(matching_eq_preset(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0]), -1);

        fs::write(&path, b"{\n  \"theme\": \"unknown-future-theme\"\n}\n").unwrap();
        assert_eq!(load_settings_from(&path).theme, ThemeId::Dark);

        fs::write(&path, b"{not valid json!!!").unwrap();
        assert_eq!(load_settings_from(&path), Settings::default());

        let _ = fs::remove_dir_all(&dir);
    }
}
