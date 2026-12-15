use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    Light,
    #[default]
    Dark,
    System,
}

impl ThemeMode {
    pub fn is_dark(self, system: gpui::WindowAppearance) -> bool {
        use gpui::WindowAppearance::{Dark, VibrantDark};

        match self {
            Self::Light => false,
            Self::Dark => true,
            Self::System => matches!(system, Dark | VibrantDark),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(from = "SavedAppearance")]
pub struct Appearance {
    pub theme_mode: ThemeMode,
    pub motion: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SavedAppearance {
    theme_mode: Option<ThemeMode>,
    dark: Option<bool>,
    motion: Option<bool>,
}

impl From<SavedAppearance> for Appearance {
    fn from(saved: SavedAppearance) -> Self {
        let legacy = saved.dark.map(|dark| {
            if dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            }
        });
        Self {
            theme_mode: saved.theme_mode.or(legacy).unwrap_or_default(),
            motion: saved.motion.unwrap_or(true),
        }
    }
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::default(),
            motion: true,
        }
    }
}

fn location() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("pira").join("appearance.json"))
}

pub fn load() -> Appearance {
    location().map_or_else(Appearance::default, |path| load_from(&path))
}

pub fn save(value: Appearance) -> io::Result<()> {
    let Some(path) = location() else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "No user config folder",
        ));
    };
    save_to(&path, value)
}

fn load_from(path: &Path) -> Appearance {
    let mut data = Vec::new();
    File::open(path)
        .and_then(|file| file.take(4097).read_to_end(&mut data))
        .ok()
        .filter(|&len| len <= 4096)
        .and_then(|_| serde_json::from_slice(&data).ok())
        .unwrap_or_default()
}

fn save_to(path: &Path, value: Appearance) -> io::Result<()> {
    let folder = path
        .parent()
        .ok_or_else(|| io::Error::other("missing config parent"))?;
    fs::create_dir_all(folder)?;
    let mut file = tempfile::NamedTempFile::new_in(folder)?;
    serde_json::to_writer(&mut file, &value).map_err(io::Error::other)?;
    file.flush()?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_only_appearance_and_handles_missing_or_corrupt_data() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("pira").join("appearance.json");
        assert_eq!(load_from(&path), Appearance::default());
        let value = Appearance {
            theme_mode: ThemeMode::System,
            motion: false,
        };
        save_to(&path, value).unwrap();
        assert_eq!(load_from(&path), value);
        save_to(&path, Appearance::default()).unwrap();
        assert_eq!(load_from(&path), Appearance::default());
        fs::write(&path, "{broken").unwrap();
        assert_eq!(load_from(&path), Appearance::default());
    }
    #[test]
    fn migrates_legacy_preferences_and_writes_only_the_explicit_policy() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("appearance.json");
        for (legacy, mode) in [(false, ThemeMode::Light), (true, ThemeMode::Dark)] {
            let original = format!(r#"{{"dark":{legacy},"motion":false}}"#);
            fs::write(&path, &original).unwrap();
            let state = load_from(&path);
            assert_eq!(
                state,
                Appearance {
                    theme_mode: mode,
                    motion: false
                }
            );
            assert_eq!(fs::read_to_string(&path).unwrap(), original);
        }
        fs::write(&path, r#"{"dark":false,"theme_mode":"system"}"#).unwrap();
        assert_eq!(
            load_from(&path),
            Appearance {
                theme_mode: ThemeMode::System,
                motion: true
            }
        );
        let selected = Appearance {
            theme_mode: ThemeMode::System,
            motion: false,
        };
        save_to(&path, selected).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&fs::read(&path).unwrap()).unwrap(),
            serde_json::json!({"theme_mode":"system", "motion":false})
        );
        assert_eq!(load_from(&path), selected);
    }

    #[test]
    fn manual_modes_do_not_follow_platform_changes_but_system_does() {
        use gpui::WindowAppearance::{Dark, Light, VibrantDark, VibrantLight};

        for (platform, dark) in [
            (Light, false),
            (VibrantLight, false),
            (Dark, true),
            (VibrantDark, true),
        ] {
            assert!(!ThemeMode::Light.is_dark(platform));
            assert!(ThemeMode::Dark.is_dark(platform));
            assert_eq!(ThemeMode::System.is_dark(platform), dark);
        }
    }
}
