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
    // Append new hints so the previous ordering and serialized IDs remain stable.
    AiModel,
    Compiled,
    Font,
    Data,
    DiskImage,
}

impl Category {
    pub const ALL: [Self; 14] = [
        Self::Image,
        Self::Video,
        Self::Audio,
        Self::Document,
        Self::Archive,
        Self::Source,
        Self::Executable,
        Self::Temporary,
        Self::Other,
        Self::AiModel,
        Self::Compiled,
        Self::Font,
        Self::Data,
        Self::DiskImage,
    ];

    /// Stable serialized ID, also used as the catalog's stored text value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Document => "document",
            Self::Archive => "archive",
            Self::Source => "source",
            Self::Executable => "executable",
            Self::Temporary => "temporary",
            Self::Other => "other",
            Self::AiModel => "ai_model",
            Self::Compiled => "compiled",
            Self::Font => "font",
            Self::Data => "data",
            Self::DiskImage => "disk_image",
        }
    }
}

/// Extension-based hints only. Never evidence of safe deletion.
pub fn classify(path: &Path) -> Category {
    classify_extension(
        path.extension().and_then(|ext| ext.to_str()).unwrap_or(""),
        || path.file_name().and_then(|name| name.to_str()),
    )
}

/// A provider's POSIX leaf name must not be interpreted using Windows path
/// syntax (literal backslashes or colons can occur in remote names).
pub(crate) fn classify_posix_leaf(name: &str) -> Category {
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return Category::Other;
    };
    if stem.is_empty() || !extension.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Category::Other;
    }
    classify_extension(extension, || Some(name))
}

fn classify_extension<'a>(extension: &str, leaf: impl FnOnce() -> Option<&'a str>) -> Category {
    use Category::*;
    match extension.to_ascii_lowercase().as_str() {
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
        // These are explicit format names, not evidence that the file actually
        // contains a model, executable code, database, font or usable image.
        "gguf" | "safetensors" | "onnx" => AiModel,
        "so" | "dll" | "dylib" | "rlib" | "rmeta" | "wasm" | "class" | "dex" | "pyc" | "pyo"
        | "o" | "ko" | "a" | "lib" => Compiled,
        "ttf" | "ttc" | "otf" | "otc" | "woff" | "woff2" => Font,
        "sqlite" | "sqlite3" | "db" | "db3" | "duckdb" | "jsonl" | "ndjson" | "parquet"
        | "arrow" | "feather" | "hdf5" | "h5" => Data,
        "iso" | "vhd" | "vhdx" | "vmdk" | "qcow" | "qcow2" | "vdi" => DiskImage,
        // Only the uncommon all-numeric suffix needs the whole leaf spelling.
        // Do not guess a versioned library from a generic numeric extension.
        _ if numeric_version_part(extension) && leaf().is_some_and(versioned_shared_library) => {
            Compiled
        }
        _ => Other,
    }
}

fn numeric_version_part(part: &str) -> bool {
    (1..=10).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit())
}

fn versioned_shared_library(name: &str) -> bool {
    // Conventional name.so.VERSION, where VERSION is one to four numeric
    // dot-separated components. No general suffix guessing or content I/O.
    if name.len() > 255 {
        return false;
    }
    let Some(index) = name
        .as_bytes()
        .windows(4)
        .rposition(|part| part.eq_ignore_ascii_case(b".so."))
    else {
        return false;
    };
    if index == 0 {
        return false;
    }
    // The ASCII delimiter ends at a UTF-8 boundary.
    let version = &name[index + 4..];
    let mut count = 0;
    (1..=32).contains(&version.len())
        && version.split('.').all(|part| {
            count += 1;
            count <= 4 && numeric_version_part(part)
        })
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

    pub fn suffix(&self) -> &str {
        &self.suffix
    }

    pub fn category(&self) -> Category {
        self.category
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

/// Bounded deterministic set of user-assigned, filename-only category hints.
/// The built-in classifier and scan/index/cleanup callers remain unchanged.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtensionRules(Vec<ExtensionRule>);

const MAX_RULES: usize = 32;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleDocument {
    version: u8,
    rules: Vec<RuleRecord>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleRecord {
    suffix: String,
    category: Category,
}

impl ExtensionRules {
    pub fn rules(&self) -> &[ExtensionRule] {
        &self.0
    }

    pub fn find(&self, suffix: &str) -> Option<&ExtensionRule> {
        self.0.iter().find(|rule| rule.suffix == suffix)
    }

    /// Return a reviewed replacement set; no filesystem changes.
    pub fn with_rule(&self, rule: ExtensionRule) -> Result<Self, &'static str> {
        let mut result = self.clone();
        match result
            .0
            .binary_search_by(|old| old.suffix.cmp(&rule.suffix))
        {
            Ok(index) => {
                if result.0[index] == rule {
                    return Err("That exact rule is already saved.");
                }
                result.0[index] = rule;
            }
            Err(index) if result.0.len() < MAX_RULES => result.0.insert(index, rule),
            Err(_) => return Err("At most 32 rules may be saved. Remove a rule first."),
        }
        Ok(result)
    }

    pub fn without(&self, suffix: &str) -> Option<Self> {
        let index = self
            .0
            .binary_search_by(|rule| rule.suffix.as_str().cmp(suffix))
            .ok()?;
        let mut result = self.clone();
        result.0.remove(index);
        Some(result)
    }

    pub fn hint(&self, path: &Path) -> CategoryHint {
        self.hint_with_index(path).0
    }

    /// A bounded, allocation-free lookup into the sorted canonical rules.
    /// The index refers to the matching rule in rules(), not to a file.
    fn matching_index(&self, path: &Path) -> Option<usize> {
        path.extension()
            .and_then(|ext| ext.to_str())
            .and_then(|ext| {
                let bytes = ext.as_bytes();
                if !(1..=32).contains(&bytes.len()) || !bytes.iter().all(u8::is_ascii_alphanumeric)
                {
                    return None;
                }
                let mut normalized = [0u8; 32];
                normalized[..bytes.len()].copy_from_slice(bytes);
                normalized[..bytes.len()].make_ascii_lowercase();
                let suffix = std::str::from_utf8(&normalized[..bytes.len()]).ok()?;
                self.0
                    .binary_search_by(|rule| rule.suffix.as_str().cmp(suffix))
                    .ok()
            })
    }

    pub(crate) fn category_override(&self, path: &Path) -> Option<Category> {
        self.matching_index(path)
            .map(|index| self.0[index].category)
    }

    pub(crate) fn hint_with_index(&self, path: &Path) -> (CategoryHint, Option<usize>) {
        let default = classify(path);
        let matched = self.matching_index(path);
        let proposed = matched.map_or(default, |index| self.0[index].category);
        (
            CategoryHint {
                default,
                proposed,
                matched: matched.is_some(),
            },
            matched,
        )
    }

    pub fn to_json(&self) -> Result<Vec<u8>, serde_json::Error> {
        serde_json::to_vec(&RuleDocument {
            version: 1,
            rules: self
                .0
                .iter()
                .map(|rule| RuleRecord {
                    suffix: rule.suffix.clone(),
                    category: rule.category,
                })
                .collect(),
        })
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self, &'static str> {
        if bytes.len() > 16 * 1024 {
            return Err("Saved rules document is too large.");
        }
        let doc: RuleDocument =
            serde_json::from_slice(bytes).map_err(|_| "Invalid saved rules document.")?;
        if doc.version != 1 || doc.rules.len() > MAX_RULES {
            return Err("Unsupported saved rule version or too many rules.");
        }
        let mut result = Self::default();
        for record in doc.rules {
            let rule = ExtensionRule::new(&record.suffix, record.category)?;
            if rule.suffix != record.suffix || result.find(&rule.suffix).is_some() {
                return Err("Saved rules contain duplicate or noncanonical extensions.");
            }
            result = result.with_rule(rule)?;
        }
        Ok(result)
    }
}

#[cfg(test)]
mod rule_tests {
    use super::*;

    #[test]
    fn filename_hints_cover_common_formats_without_guessing_ambiguous_extensions() {
        use Category::*;
        for (name, expected) in [
            ("weights.GGUF", AiModel),
            ("مدل.SafeTensors", AiModel),
            ("model.onnx", AiModel),
            ("module.SO", Compiled),
            ("libfoo.so.1.2.3", Compiled),
            ("libfoo.So.1", Compiled),
            ("app.DLL", Compiled),
            ("plugin.dylib", Compiled),
            ("lib.rlib", Compiled),
            ("cache.rmeta", Compiled),
            ("module.wasm", Compiled),
            ("font.TTC", Font),
            ("font.ttf", Font),
            ("font.OTF", Font),
            ("font.woff2", Font),
            ("history.sqlite3", Data),
            ("history.DB", Data),
            ("events.jsonl", Data),
            ("events.ndjson", Data),
            ("data.parquet", Data),
            ("disk.ISO", DiskImage),
            ("disk.vhdx", DiskImage),
            ("disk.qcow2", DiskImage),
            ("old.EXE", Executable),
            ("image.dmg", Executable),
            ("source.JSON", Source),
            ("record.csv", Document),
            ("archive.tar.gz", Archive),
            ("weights.pt", Other),
            ("weights.pth", Other),
            ("weights.ckpt", Other),
            ("mesh.obj", Other),
            ("payload.bin", Other),
            ("dump.img", Other),
            ("README", Other),
            (".gguf", Other),
            (".so.1", Other),
            ("lib.so.1.2.3.4.5", Other),
            ("lib.so..1", Other),
            ("lib.so.alpha.2", Other),
            ("book.2026", Other),
            ("lib.so.99999999999", Other),
            ("notso.1", Other),
            ("folder.gguf/file", Other),
            ("archive.gguf.zip", Archive),
        ] {
            assert_eq!(classify(Path::new(name)), expected, "{name}");
            if !name.contains('/') {
                assert_eq!(classify_posix_leaf(name), expected, "remote {name}");
            }
        }
        #[cfg(unix)]
        {
            use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
            assert_eq!(
                classify(Path::new(OsStr::from_bytes(b"bad-\xff.gguf"))),
                AiModel
            );
        }
        // A POSIX provider's literal backslash is part of its leaf name.
        assert_eq!(classify_posix_leaf(r"name\weights.gguf"), AiModel);
        assert_eq!(classify_posix_leaf(r"ignored.dll\file"), Other);
    }

    #[test]
    fn category_ids_order_and_rule_roundtrips_are_backward_compatible() {
        let ids = [
            "image",
            "video",
            "audio",
            "document",
            "archive",
            "source",
            "executable",
            "temporary",
            "other",
            "ai_model",
            "compiled",
            "font",
            "data",
            "disk_image",
        ];
        for (category, id) in Category::ALL.into_iter().zip(ids) {
            assert_eq!(category.as_str(), id);
            assert_eq!(serde_json::to_value(category).unwrap(), id);
            assert_eq!(
                serde_json::from_value::<Category>(serde_json::Value::String(id.into())).unwrap(),
                category
            );
        }
        assert!(Category::ALL.windows(2).all(|pair| pair[0] < pair[1]));
        let old = br#"{"version":1,"rules":[{"suffix":"abc","category":"other"},{"suffix":"csv","category":"document"}]}"#;
        assert_eq!(
            ExtensionRules::from_json(old).unwrap().to_json().unwrap(),
            old
        );
        let mut rules = ExtensionRules::default();
        for (index, category) in Category::ALL.into_iter().enumerate() {
            rules = rules
                .with_rule(ExtensionRule::new(&format!("x{index}"), category).unwrap())
                .unwrap();
        }
        assert_eq!(
            ExtensionRules::from_json(&rules.to_json().unwrap()).unwrap(),
            rules
        );
    }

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
    fn saved_set_is_bounded_and_does_not_relabel_existing_scan_results() {
        let mut rules = ExtensionRules::default();
        for index in 0..32 {
            rules = rules
                .with_rule(ExtensionRule::new(&format!("x{index}"), Category::Source).unwrap())
                .unwrap();
        }
        assert!(
            rules
                .with_rule(ExtensionRule::new("another", Category::Image).unwrap())
                .is_err()
        );
        let updated = rules
            .with_rule(ExtensionRule::new(".X1", Category::Temporary).unwrap())
            .unwrap();
        assert_eq!(updated.rules().len(), 32);
        assert_eq!(
            ExtensionRules::from_json(&updated.to_json().unwrap()).unwrap(),
            updated
        );
        assert!(ExtensionRules::from_json(&vec![b' '; 16 * 1024 + 1]).is_err());
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("example.x1");
        std::fs::write(&file, b"fixture").unwrap();
        let scan = crate::scan::scan(
            directory.path(),
            &crate::scan::ScanOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(scan.files.len(), 1);
        assert_eq!(scan.files[0].category, Category::Other);
        assert_eq!(
            updated.hint(&scan.files[0].path).proposed,
            Category::Temporary
        );
        assert_eq!(scan.files[0].category, Category::Other);
        assert_eq!(std::fs::read(file).unwrap(), b"fixture");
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
