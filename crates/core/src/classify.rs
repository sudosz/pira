use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Image,
    Video,
    Audio,
    Document,
    Archive,
    Source,
    Executable,
    Temporary,
    Other,
}

/// Extension-based hints only. Never evidence of safe deletion.
pub fn classify(path: &Path) -> Category {
    use Category::*;
    match path
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "png" | "jpg" | "jpeg" | "webp" | "heic" | "gif" | "svg" | "tiff" | "avif" => Image,
        "mp4" | "mov" | "mkv" | "avi" | "webm" => Video,
        "mp3" | "wav" | "flac" | "m4a" | "ogg" | "opus" => Audio,
        "pdf" | "doc" | "docx" | "txt" | "md" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "csv" => {
            Document
        }
        "zip" | "tar" | "gz" | "xz" | "bz2" | "7z" | "rar" | "zst" => Archive,
        "rs" | "c" | "h" | "cpp" | "py" | "js" | "ts" | "go" | "java" | "toml" | "json"
        | "yaml" | "yml" | "sh" => Source,
        "exe" | "msi" | "appimage" | "deb" | "rpm" | "dmg" | "pkg" => Executable,
        "tmp" | "temp" | "part" | "crdownload" => Temporary,
        _ => Other,
    }
}
