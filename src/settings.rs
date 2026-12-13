use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::player::json_str_field;

static LANG_EN: AtomicBool = AtomicBool::new(false);

pub fn is_en() -> bool {
    LANG_EN.load(Ordering::Relaxed)
}

pub fn set_lang(en: bool) {
    LANG_EN.store(en, Ordering::Relaxed);
}

pub fn tr<'a>(vi: &'a str, en: &'a str) -> &'a str {
    if is_en() {
        en
    } else {
        vi
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Settings {
    pub light_theme: bool,
    pub lang_en: bool,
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
    let light_theme = json_str_field(&raw, "theme").as_deref() == Some("light");
    let lang_en = json_str_field(&raw, "lang").as_deref() == Some("en");
    Settings {
        light_theme,
        lang_en,
    }
}

pub fn save_settings_to(path: &Path, s: Settings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("{}: {e}", tr("Không tạo được thư mục cài đặt", "Failed to create settings directory")))?;
        }
    }
    let theme = if s.light_theme { "light" } else { "dark" };
    let lang = if s.lang_en { "en" } else { "vi" };
    let json = format!("{{\n  \"theme\": \"{theme}\",\n  \"lang\": \"{lang}\"\n}}\n");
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

        let light_en = Settings {
            light_theme: true,
            lang_en: true,
        };
        save_settings_to(&path, light_en).unwrap();
        assert_eq!(load_settings_from(&path), light_en);

        let dark_vi = Settings {
            light_theme: false,
            lang_en: false,
        };
        save_settings_to(&path, dark_vi).unwrap();
        assert_eq!(load_settings_from(&path), dark_vi);

        fs::write(&path, b"{not valid json!!!").unwrap();
        assert_eq!(load_settings_from(&path), Settings::default());

        let _ = fs::remove_dir_all(&dir);
    }
}
