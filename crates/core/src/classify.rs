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
