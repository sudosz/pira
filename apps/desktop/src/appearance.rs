use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Appearance {
    pub dark: bool,
    pub motion: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            dark: true,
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
            dark: false,
            motion: false,
        };
        save_to(&path, value).unwrap();
        assert_eq!(load_from(&path), value);
        save_to(&path, Appearance::default()).unwrap();
        assert_eq!(load_from(&path), Appearance::default());
        fs::write(&path, "{broken").unwrap();
        assert_eq!(load_from(&path), Appearance::default());
    }
}
