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

/// One lexical final-extension override. This never authorizes a file action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionRule {
    suffix: String,
    category: Category,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CategoryHint {
    pub default: Category,
    pub proposed: Category,
    pub matched: bool,
}

impl ExtensionRule {
    /// Accept one ASCII alphanumeric suffix, optionally preceded by one dot.
    pub fn new(raw: &str, category: Category) -> Result<Self, &'static str> {
        let suffix = raw.strip_prefix('.').unwrap_or(raw);
        if !(1..=32).contains(&suffix.len()) || !suffix.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err("Enter one extension, such as csv or .csv (letters and numbers only).");
        }
        Ok(Self {
            suffix: suffix.to_ascii_lowercase(),
            category,
        })
    }

    /// A filename-only hint; does not inspect metadata, content or link identity.
    pub fn hint(&self, path: &Path) -> CategoryHint {
        let default = classify(path);
        let matched = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case(&self.suffix));
        CategoryHint {
            default,
            proposed: if matched { self.category } else { default },
            matched,
        }
    }
}

#[cfg(test)]
mod rule_tests {
    use super::*;

    #[test]
    fn rule_matches_only_the_final_extension_and_preserves_default_hints() {
        let rule = ExtensionRule::new(".CSV", Category::Source).unwrap();
        for (name, matched, default) in [
            ("گزارش.CSV", true, Category::Document),
            ("report.csv", true, Category::Document),
            ("report.csv.tmp", false, Category::Temporary),
            (".csv", false, Category::Other),
            ("README", false, Category::Other),
            ("image.jpg", false, Category::Image),
        ] {
            let hint = rule.hint(Path::new(name));
            assert_eq!(hint.matched, matched);
            assert_eq!(hint.default, default);
            assert_eq!(
                hint.proposed,
                if matched { Category::Source } else { default }
            );
        }
        let unchanged = ExtensionRule::new("csv", Category::Document)
            .unwrap()
            .hint(Path::new("a.csv"));
        assert!(unchanged.matched);
        assert_eq!(unchanged.proposed, unchanged.default);
    }

    #[test]
    fn rule_rejects_ambiguous_suffixes() {
        for raw in [
            "",
            ".",
            "*.csv",
            "tar.gz",
            ".csv.tmp",
            "..csv",
            "a/b",
            "a\\b",
            " c",
            "csv ",
            "گزارش",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ] {
            assert!(
                ExtensionRule::new(raw, Category::Source).is_err(),
                "{raw:?}"
            );
        }
        assert!(ExtensionRule::new("7z", Category::Archive).is_ok());
    }
}
