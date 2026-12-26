//! Read-only numbered rename preview for selected regular files in one folder.
use caseless::Caseless;
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Component, Path, PathBuf},
};
use unicode_normalization::UnicodeNormalization;

pub(crate) const RECOVERY_DIR: &str = ".pira-organizer";
const MAX_FILES: usize = 256;
const MAX_FOLDER_ENTRIES: usize = 100_000;
const MAX_NAME_BYTES: usize = 255;
const MAX_NUMBER: u32 = 999_999_999;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Selection,
    Name,
}

#[derive(Clone, Debug)]
pub struct Options<'a> {
    pub prefix: &'a str,
    pub start: u32,
    pub digits: u8,
    pub order: Order,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Status {
    Proposed,
    Unchanged,
    Collision { occupied_by: Vec<String> },
}

#[derive(Debug, Serialize)]
pub struct Row {
    pub source: String,
    pub proposed_name: String,
    #[serde(flatten)]
    pub status: Status,
}

#[derive(Debug, Serialize)]
pub struct Preview {
    pub mode: &'static str,
    pub folder: PathBuf,
    pub proposed_count: usize,
    pub collision_count: usize,
    pub unchanged_count: usize,
    pub rows: Vec<Row>,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

// Full default case fold and compatibility normalization. Intentionally more
// conservative than many volumes; this is not a filesystem identity predicate.
fn fold(name: &str) -> String {
    name.nfkc().default_case_fold().nfkc().collect()
}

fn key(name: &str) -> String {
    let folded = fold(name);
    folded.trim_end_matches(['.', ' ']).to_owned()
}

fn invalid_name_chars(name: &str) -> bool {
    name.chars().any(|c| {
        c.is_control()
            || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
            || matches!(
                c,
                '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' |
                '\u{2066}'..='\u{2069}' | '\u{2028}' | '\u{2029}'
            )
    })
}

fn reserved(name: &str) -> bool {
    let folded = fold(name);
    let stem = folded
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ');
    matches!(
        stem,
        "con" | "prn" | "aux" | "nul" | "conin$" | "conout$" | "clock$"
    ) || ["com", "lpt"].into_iter().any(|device| {
        stem.strip_prefix(device)
            .is_some_and(|number| number.len() == 1 && number.as_bytes()[0].is_ascii_digit())
    })
}

fn portable(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && name.encode_utf16().count() <= MAX_NAME_BYTES
        && !name.starts_with(['.', ' '])
        && !name.ends_with(['.', ' '])
        && !invalid_name_chars(name)
        && !invalid_name_chars(&fold(name))
        && !reserved(name)
}

fn no_links(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x0400;
        !metadata.file_type().is_symlink() && metadata.file_attributes() & REPARSE_POINT == 0
    }
    #[cfg(not(windows))]
    {
        !metadata.file_type().is_symlink()
    }
}

fn regular_source(metadata: &fs::Metadata) -> bool {
    if !metadata.is_file() || !no_links(metadata) {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        metadata.nlink() == 1
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const HIDDEN_OR_SYSTEM: u32 = 0x0002 | 0x0004;
        metadata.file_attributes() & HIDDEN_OR_SYSTEM == 0
    }
    #[cfg(not(any(unix, windows)))]
    true
}

fn chosen_folder(folder: &Path) -> io::Result<PathBuf> {
    let folder = std::path::absolute(folder)?;
    if folder.parent().is_none() || folder.components().any(|c| c == Component::ParentDir) {
        return Err(invalid(
            "choose a folder, not a volume root or parent traversal",
        ));
    }
    for folder in folder.ancestors() {
        let metadata = fs::symlink_metadata(folder)?;
        if !metadata.is_dir() || !no_links(&metadata) {
            return Err(invalid(
                "the selected folder and its parents must be real directories, not links",
            ));
        }
        if let Some(name) = folder.file_name().and_then(|name| name.to_str())
            && (key(name).starts_with('.') || key(name) == "__pycache__")
        {
            return Err(invalid(
                "hidden folders, app recovery stores and Python cache folders are excluded",
            ));
        }
    }
    Ok(folder)
}

/// Generate names but never open a file for writing or schedule a rename.
pub fn preview(folder: &Path, selected: &[String], options: &Options<'_>) -> io::Result<Preview> {
    let folder = chosen_folder(folder)?;
    preview_at(&folder, &folder, selected, options)
}

fn preview_at(
    folder: &Path,
    display_folder: &Path,
    selected: &[String],
    options: &Options<'_>,
) -> io::Result<Preview> {
    if selected.is_empty() || selected.len() > MAX_FILES {
        return Err(invalid("select between 1 and 256 explicit filenames"));
    }
    if !portable(options.prefix) || options.prefix.contains('.') || options.prefix.contains('~') {
        return Err(invalid(
            "use a safe non-empty prefix without dots, tildes, or reserved names",
        ));
    }
    if !(1..=9).contains(&options.digits)
        || options
            .start
            .checked_add(selected.len() as u32 - 1)
            .is_none_or(|last| last > MAX_NUMBER)
    {
        return Err(invalid(
            "use 1–9 padding digits and numbers from 0 through 999999999",
        ));
    }
    let mut chosen = BTreeSet::new();
    let mut sources = Vec::with_capacity(selected.len());
    for source in selected {
        if !portable(source) {
            return Err(invalid(format!(
                "not a portable non-hidden filename: {source:?}"
            )));
        }
        let key = key(source);
        if !chosen.insert(key.clone()) {
            return Err(invalid(
                "selection contains duplicate or equivalent filenames",
            ));
        }
        sources.push((source.as_str(), key));
    }
    if options.order == Order::Name {
        sources.sort_unstable_by(|a, b| (&a.1, a.0).cmp(&(&b.1, b.0)));
    }

    // Compare against every immediate entry, including directories and links.
    // Fail closed if an entry cannot be represented or the bounded list fails.
    let mut occupants: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (index, entry) in fs::read_dir(folder)?.enumerate() {
        if index >= MAX_FOLDER_ENTRIES {
            return Err(invalid(
                "folder contains more than 100000 entries; choose a smaller folder",
            ));
        }
        let name = entry?.file_name().into_string().map_err(|_| {
            invalid("folder has a non-UTF-8 entry; it cannot be screened conservatively")
        })?;
        occupants.entry(key(&name)).or_default().push(name);
    }
    for names in occupants.values_mut() {
        names.sort_unstable();
    }

    let mut rows = Vec::with_capacity(sources.len());
    let mut seen_targets = BTreeSet::new();
    for (offset, (source, source_key)) in sources.into_iter().enumerate() {
        let exact = occupants
            .get(&source_key)
            .filter(|names| names.len() == 1 && names[0] == source);
        if exact.is_none() {
            return Err(invalid(format!(
                "selected name is missing or ambiguous: {source:?}"
            )));
        }
        if !regular_source(&fs::symlink_metadata(folder.join(source))?) {
            return Err(invalid(format!(
                "selected entry is not a supported regular file: {source:?}"
            )));
        }

        let number = options.start + offset as u32;
        let digits = usize::from(options.digits);
        let mut proposed_name = format!("{}-{number:0digits$}", options.prefix);
        if let Some(extension) = Path::new(source).extension().and_then(|ext| ext.to_str()) {
            proposed_name.push('.');
            proposed_name.push_str(extension);
        }
        if !portable(&proposed_name) || proposed_name.contains('~') {
            return Err(invalid(
                "generated name is unsafe or too long; use a shorter portable prefix",
            ));
        }
        let target_key = key(&proposed_name);
        if !seen_targets.insert(target_key.clone()) {
            return Err(invalid("generated names collide after normalization"));
        }
        let status = if source == proposed_name {
            Status::Unchanged
        } else if let Some(names) = occupants.get(&target_key) {
            Status::Collision {
                occupied_by: names.clone(),
            }
        } else {
            // Also ask the actual filesystem. For example a Windows 8.3 alias
            // might not appear as its own name in directory enumeration.
            match fs::symlink_metadata(folder.join(&proposed_name)) {
                Ok(_) => Status::Collision {
                    occupied_by: vec![proposed_name.clone()],
                },
                Err(e) if e.kind() == io::ErrorKind::NotFound => Status::Proposed,
                Err(e) => return Err(e),
            }
        };
        rows.push(Row {
            source: source.into(),
            proposed_name,
            status,
        });
    }
    Ok(Preview {
        mode: "review_only",
        folder: display_folder.to_owned(),
        proposed_count: rows
            .iter()
            .filter(|row| row.status == Status::Proposed)
            .count(),
        collision_count: rows
            .iter()
            .filter(|row| matches!(row.status, Status::Collision { .. }))
            .count(),
        unchanged_count: rows
            .iter()
            .filter(|row| row.status == Status::Unchanged)
            .count(),
        rows,
    })
}

#[cfg(target_os = "linux")]
mod rename_linux;
#[cfg(target_os = "linux")]
pub(crate) use rename_linux::move_receipt;

/// Stable reasons for refusing a local rename review. The CLI keeps the
/// detailed error text; desktop callers can offer recovery without parsing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameReviewBlock {
    PrivateFolder,
    UnsupportedFilesystem,
    BusyFolder,
    IneligibleFile,
    FileChanged,
    TargetsUnavailable,
}

impl std::fmt::Display for RenameReviewBlock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::PrivateFolder => "choose an owner-only private directory (for example mode 0700)",
            Self::UnsupportedFilesystem => "filesystem is not in the supported local rename set",
            Self::BusyFolder => "another Pira file operation may be using this folder",
            Self::IneligibleFile => {
                "expected an owned supported regular file without extra links or shared writers"
            }
            Self::FileChanged => "file changed while reading",
            Self::TargetsUnavailable => {
                "every batch target must be unused; overlaps and no-op rows are not supported"
            }
        })
    }
}

impl std::error::Error for RenameReviewBlock {}

#[cfg(target_os = "linux")]
impl RenameReviewBlock {
    fn io(self) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidInput, self)
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn rename_review_blocks_nonprivate_folder_with_stable_reason() {
    use std::os::unix::fs::PermissionsExt;
    let folder = tempfile::Builder::new()
        .prefix("pira-review-restriction-")
        .tempdir_in(std::env::current_dir().unwrap())
        .unwrap();
    let files = ["گزارش.csv".to_owned(), "photo.png".to_owned()];
    for file in &files {
        fs::write(folder.path().join(file), file.as_bytes()).unwrap();
    }
    fs::set_permissions(folder.path(), fs::Permissions::from_mode(0o755)).unwrap();
    let options = Options {
        prefix: "review",
        start: 1,
        digits: 3,
        order: Order::Selection,
    };
    let error = rename_batch(folder.path(), &files, &options, None).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(
        error
            .get_ref()
            .and_then(|source| source.downcast_ref::<RenameReviewBlock>()),
        Some(&RenameReviewBlock::PrivateFolder)
    );
    assert!(error.to_string().contains("owner-only"));
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 2);
    for file in &files {
        assert_eq!(fs::read(folder.path().join(file)).unwrap(), file.as_bytes());
    }
}

/// Review or explicitly apply a bounded, non-atomic no-clobber batch on Linux.
pub fn rename_batch(
    folder: &Path,
    selected: &[String],
    options: &Options<'_>,
    approval: Option<&str>,
) -> io::Result<(serde_json::Value, bool)> {
    #[cfg(target_os = "linux")]
    {
        rename_linux::rename_batch(folder, selected, options, approval)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (folder, selected, options, approval);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Organizer batch execution currently requires Linux",
        ))
    }
}

/// Read observed per-file batch states; no writes or automatic recovery.
pub fn batch_receipt(folder: &Path, id: &str) -> io::Result<serde_json::Value> {
    #[cfg(target_os = "linux")]
    {
        rename_linux::batch_receipt(folder, id)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (folder, id);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Organizer batch receipts currently require Linux",
        ))
    }
}

/// Review one no-clobber rename or apply it using its exact review fingerprint.
pub fn rename_one(
    folder: &Path,
    source: &str,
    options: &Options<'_>,
    approval: Option<&str>,
) -> io::Result<serde_json::Value> {
    #[cfg(target_os = "linux")]
    {
        rename_linux::rename_one(folder, source, options, approval)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (folder, source, options, approval);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Organizer execution currently requires Linux",
        ))
    }
}

/// Inspect one saved receipt, or undo it with a fresh exact undo fingerprint.
pub fn rename_receipt(
    folder: &Path,
    receipt: &str,
    undo: Option<&str>,
) -> io::Result<serde_json::Value> {
    #[cfg(target_os = "linux")]
    {
        rename_linux::receipt(folder, receipt, undo)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (folder, receipt, undo);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Organizer undo currently requires Linux",
        ))
    }
}

/// Review or hold one file manually on the same volume. This does not certify
/// that the file is a cache, is inactive, or can be regenerated.
pub fn manual_quarantine(
    folder: &Path,
    source: &str,
    approval: Option<&str>,
) -> io::Result<serde_json::Value> {
    #[cfg(target_os = "linux")]
    {
        rename_linux::quarantine(folder, source, approval)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (folder, source, approval);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Manual quarantine currently requires Linux",
        ))
    }
}

/// Review an Explorer hold without allowing the selected scan identity to change.
#[cfg(target_os = "linux")]
pub fn manual_quarantine_indexed(entry: &crate::scan::Entry) -> io::Result<serde_json::Value> {
    rename_linux::quarantine_indexed(entry)
}

/// Review or explicitly apply an ordered, non-atomic batch of manual holds.
pub fn quarantine_batch(
    folder: &Path,
    selected: &[String],
    approval: Option<&str>,
) -> io::Result<(serde_json::Value, bool)> {
    #[cfg(target_os = "linux")]
    {
        rename_linux::quarantine_batch(folder, selected, approval)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (folder, selected, approval);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Manual hold batches require Linux",
        ))
    }
}

/// Inspect a batch's observed child states without resuming or restoring anything.
pub fn quarantine_batch_receipt(folder: &Path, receipt: &str) -> io::Result<serde_json::Value> {
    #[cfg(target_os = "linux")]
    {
        rename_linux::quarantine_batch_receipt(folder, receipt)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (folder, receipt);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Manual batch hold receipts require Linux",
        ))
    }
}

/// Inspect or restore a manual hold. Restore refuses a new original-name occupant.
pub fn quarantine_receipt(
    folder: &Path,
    receipt: &str,
    restore: Option<&str>,
) -> io::Result<serde_json::Value> {
    #[cfg(target_os = "linux")]
    {
        rename_linux::quarantine_receipt(folder, receipt, restore)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (folder, receipt, restore);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Manual quarantine restore currently requires Linux",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace() -> tempfile::TempDir {
        tempfile::Builder::new()
            .prefix("pira-organizer-")
            .tempdir()
            .unwrap()
    }

    fn names(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).into()).collect()
    }

    fn options(prefix: &str, order: Order) -> Options<'_> {
        Options {
            prefix,
            start: 9,
            digits: 3,
            order,
        }
    }

    #[test]
    fn explicit_order_name_order_and_mixed_script_preserve_extensions_without_writes() {
        let root = workspace();
        let folder = root.path().canonicalize().unwrap();
        for file in ["گزارش.JPG", "A.tar.gz", "README"] {
            fs::write(folder.join(file), file).unwrap();
        }
        let files = names(&["گزارش.JPG", "README", "A.tar.gz"]);
        let result = preview(&folder, &files, &options("مرتب", Order::Selection)).unwrap();
        assert_eq!(result.proposed_count, 3);
        assert_eq!(result.rows[0].source, "گزارش.JPG");
        assert_eq!(result.rows[0].proposed_name, "مرتب-009.JPG");
        assert_eq!(result.rows[1].proposed_name, "مرتب-010");
        assert_eq!(result.rows[2].proposed_name, "مرتب-011.gz");
        let sorted = preview(&folder, &files, &options("مرتب", Order::Name)).unwrap();
        assert_eq!(sorted.rows[0].source, "A.tar.gz");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 3);
        for file in files {
            assert_eq!(fs::read_to_string(folder.join(&file)).unwrap(), file);
        }
    }

    #[test]
    fn case_compatibility_and_normalized_occupants_block_without_assuming_selected_moves() {
        let root = workspace();
        let folder = root.path().canonicalize().unwrap();
        fs::write(folder.join("report.TXT"), "original").unwrap();
        fs::create_dir(folder.join("STRASSE-009.txt")).unwrap();
        let result = preview(
            &folder,
            &names(&["report.TXT"]),
            &options("Straße", Order::Name),
        )
        .unwrap();
        assert_eq!(
            result.rows[0].status,
            Status::Collision {
                occupied_by: names(&["STRASSE-009.txt"])
            }
        );
        fs::write(folder.join("Cafe\u{301}-009.txt"), "occupied").unwrap();
        let result = preview(
            &folder,
            &names(&["report.TXT"]),
            &options("Café", Order::Name),
        )
        .unwrap();
        assert_eq!(result.collision_count, 1);
        fs::write(folder.join("Topic-010.TXT"), "selected but still occupied").unwrap();
        let result = preview(
            &folder,
            &names(&["Topic-010.TXT", "report.TXT"]),
            &options("Topic", Order::Selection),
        )
        .unwrap();
        assert_eq!(result.rows[0].status, Status::Proposed);
        assert_eq!(
            result.rows[1].status,
            Status::Collision {
                occupied_by: names(&["Topic-010.TXT"])
            }
        );
        let result = preview(
            &folder,
            &names(&["Topic-010.TXT"]),
            &Options {
                start: 10,
                ..options("Topic", Order::Selection)
            },
        )
        .unwrap();
        assert_eq!(result.unchanged_count, 1);
        assert_eq!(
            fs::read_to_string(folder.join("report.TXT")).unwrap(),
            "original"
        );
    }

    #[test]
    fn refuses_unsafe_inputs_and_requires_explicit_selection() {
        let root = workspace();
        let folder = root.path().canonicalize().unwrap();
        for file in ["a.txt", ".private", "COM¹.txt"] {
            if cfg!(windows) && file == "COM¹.txt" {
                continue;
            }
            fs::write(folder.join(file), "unchanged").unwrap();
        }
        let opts = options("Batch", Order::Name);
        for selection in &[
            &[][..],
            &["a.txt", "A.TXT"],
            &["../a.txt"],
            &[".private"],
            &["COM¹.txt"],
            &["missing"],
        ] {
            assert!(preview(&folder, &names(selection), &opts).is_err());
        }
        for prefix in [
            "CON",
            "lpt²",
            "dir/name",
            "name~",
            "before\u{202e}after",
            "bad.",
        ] {
            assert!(
                preview(
                    &folder,
                    &names(&["a.txt"]),
                    &options(prefix, Order::Selection)
                )
                .is_err()
            );
        }
        assert!(
            preview(
                &folder,
                &names(&["a.txt"]),
                &Options {
                    start: u32::MAX,
                    ..opts
                }
            )
            .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn links_hard_links_and_hidden_folders_are_unsupported_sources() {
        let root = workspace();
        let folder = root.path().canonicalize().unwrap();
        fs::write(folder.join("real"), "synthetic").unwrap();
        std::os::unix::fs::symlink(folder.join("real"), folder.join("link")).unwrap();
        assert!(preview(&folder, &names(&["link"]), &options("Batch", Order::Name)).is_err());
        fs::hard_link(folder.join("real"), folder.join("hard")).unwrap();
        assert!(preview(&folder, &names(&["real"]), &options("Batch", Order::Name)).is_err());
        fs::create_dir(folder.join(".git")).unwrap();
        fs::write(folder.join(".git/real"), "synthetic").unwrap();
        assert!(
            preview(
                &folder.join(".git"),
                &names(&["real"]),
                &options("Batch", Order::Name)
            )
            .is_err()
        );
    }
}
