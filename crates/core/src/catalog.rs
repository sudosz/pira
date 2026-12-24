//! An explicit, private local index of relative paths, not file contents.
use crate::{
    classify::{Category, ExtensionRules},
    scan::{self, ScanOptions},
};
use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use serde::Serialize;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

// The filename stays at its original version so legacy catalogs reopen.
const LEGACY_VERSION: i64 = 1;
const RULES_VERSION: i64 = 2;
const MAX_RULE_DOCUMENT_BYTES: i64 = 16 * 1024;
const APPLICATION_ID: i64 = 0x5049_5241;

#[derive(Debug, Serialize)]
pub struct Summary {
    pub entries: i64,
    pub error_count: i64,
    pub truncated: bool,
    pub indexed_unix_secs: i64,
    /// Exact rules used by this snapshot, never current global preferences.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category_rules: Option<RuleProvenance>,
}

#[derive(Debug, Serialize)]
pub struct RuleProvenance {
    pub fingerprint: String,
    pub rules: Vec<AppliedRule>,
}

#[derive(Debug, Serialize)]
pub struct AppliedRule {
    pub suffix: String,
    pub category: Category,
}

fn provenance(rules: &ExtensionRules, document: &[u8]) -> RuleProvenance {
    RuleProvenance {
        fingerprint: blake3::hash(document).to_hex().to_string(),
        rules: rules
            .rules()
            .iter()
            .map(|rule| AppliedRule {
                suffix: rule.suffix().to_owned(),
                category: rule.category(),
            })
            .collect(),
    }
}

#[derive(Debug, Serialize)]
pub struct Hit {
    pub relative_path: String,
    pub category: Category,
    pub logical_bytes: u64,
}

#[derive(Debug, Serialize)]
pub struct Results {
    pub summary: Summary,
    pub matches: Vec<Hit>,
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn database_error(error: rusqlite::Error) -> io::Error {
    io::Error::other(error)
}

fn database_path(store: &Path, root: &Path) -> io::Result<(PathBuf, PathBuf, PathBuf)> {
    let metadata = fs::symlink_metadata(store)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(invalid(
            "catalog store must be an existing private directory, not a symlink",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(invalid(
                "catalog directory must not grant group or other access",
            ));
        }
    }
    if !fs::symlink_metadata(root)?.is_dir() {
        return Err(invalid("catalog root must be a real directory"));
    }
    let store = fs::canonicalize(store)?;
    let root = fs::canonicalize(root)?;
    if root == store {
        return Err(invalid("catalog directory cannot be the scan root"));
    }
    let digest = blake3::hash(root.as_os_str().as_encoded_bytes());
    let file = format!("files-v{LEGACY_VERSION}-{digest}.sqlite3");
    let path = store.join(&file);
    for suffix in ["", "-journal", "-wal", "-shm"] {
        match fs::symlink_metadata(store.join(format!("{file}{suffix}"))) {
            Ok(m) if !m.is_file() || m.file_type().is_symlink() => {
                return Err(invalid(
                    "catalog database and its sidecars must be regular files",
                ));
            }
            #[cfg(unix)]
            Ok(m) => {
                use std::os::unix::fs::MetadataExt;
                if m.nlink() != 1 || m.mode() & 0o077 != 0 {
                    return Err(invalid(
                        "catalog database and its sidecars must be private and unlinked elsewhere",
                    ));
                }
            }
            #[cfg(not(unix))]
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok((root, store, path))
}

fn open(path: &Path, write: bool) -> io::Result<Connection> {
    if write && !path.exists() {
        let mut create = fs::OpenOptions::new();
        create.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            create.mode(0o600);
        }
        match create.open(path) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    let mode = if write {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let db = Connection::open_with_flags(path, mode | OpenFlags::SQLITE_OPEN_NOFOLLOW)
        .map_err(database_error)?;
    db.busy_timeout(Duration::from_secs(2))
        .map_err(database_error)?;
    db.pragma_update(None, "trusted_schema", false)
        .map_err(database_error)?;
    Ok(db)
}

fn has_schema(db: &Connection, initialize: bool) -> io::Result<i64> {
    let id: i64 = db
        .pragma_query_value(None, "application_id", |row| row.get(0))
        .map_err(database_error)?;
    let version: i64 = db
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(database_error)?;
    if id == APPLICATION_ID && [LEGACY_VERSION, RULES_VERSION].contains(&version) {
        return Ok(version);
    }
    if initialize && id == 0 && version == 0 {
        let objects: i64 = db
            .query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get(0))
            .map_err(database_error)?;
        if objects == 0 {
            return db.execute_batch(
                "PRAGMA application_id=1346982465;
                 PRAGMA user_version=1;
                 CREATE TABLE state (slot INTEGER PRIMARY KEY CHECK(slot=1), entries INTEGER NOT NULL, errors INTEGER NOT NULL, truncated INTEGER NOT NULL, updated INTEGER NOT NULL);
                 CREATE TABLE files (path TEXT PRIMARY KEY, folded TEXT NOT NULL, category TEXT NOT NULL, bytes BLOB NOT NULL) WITHOUT ROWID;
                 CREATE INDEX sizes ON files(bytes DESC, path);
                 CREATE INDEX category_sizes ON files(category, bytes DESC, path);"
            ).map_err(database_error).map(|_| LEGACY_VERSION);
        }
    }
    Err(invalid(
        "catalog format is unknown, incomplete, or unsupported",
    ))
}

fn not_cancelled(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "catalog refresh cancelled; previous index retained",
        ));
    }
    Ok(())
}

fn saved_provenance(db: &Connection, version: i64) -> io::Result<Option<RuleProvenance>> {
    if version == LEGACY_VERSION {
        return Ok(None);
    }
    let (kind, length): (String, Option<i64>) = db
        .query_row(
            "SELECT typeof(category_rules), length(category_rules) FROM state WHERE slot=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(database_error)?;
    if kind == "null" && length.is_none() {
        return Ok(None);
    }
    if kind != "blob" || !length.is_some_and(|n| (1..=MAX_RULE_DOCUMENT_BYTES).contains(&n)) {
        return Err(invalid("catalog rule provenance is malformed"));
    }
    // Check type and length before allocating the persisted blob.
    let document: Vec<u8> = db.query_row(
        "SELECT category_rules FROM state WHERE slot=1 AND typeof(category_rules)='blob' AND length(category_rules)<=16384",
        [], |row| row.get(0),
    ).map_err(database_error)?;
    let rules = ExtensionRules::from_json(&document).map_err(invalid)?;
    if rules.rules().is_empty() || rules.to_json().map_err(io::Error::other)? != document {
        return Err(invalid("catalog rule provenance is not canonical"));
    }
    Ok(Some(provenance(&rules, &document)))
}

/// Measured rows staged during this refresh. They are not yet committed, and
/// neither the file count nor logical bytes is a completion estimate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RefreshProgress {
    pub files_staged: usize,
    pub logical_bytes: u64,
    pub building_index: bool,
    pub committing: bool,
}

pub fn refresh(
    store: &Path,
    root: &Path,
    options: &ScanOptions,
    accept_partial: bool,
    cancel: &AtomicBool,
) -> io::Result<Summary> {
    refresh_with_progress(store, root, options, accept_partial, cancel, |_| {})
}

pub fn refresh_with_progress(
    store: &Path,
    root: &Path,
    options: &ScanOptions,
    accept_partial: bool,
    cancel: &AtomicBool,
    observe: impl FnMut(RefreshProgress),
) -> io::Result<Summary> {
    refresh_inner(store, root, options, accept_partial, cancel, None, observe)
}

/// Explicitly create a new catalog using an immutable reviewed lexical rule
/// snapshot. This does not change the built-in scan or Cleanup classifier.
pub fn refresh_with_rules(
    store: &Path,
    root: &Path,
    options: &ScanOptions,
    accept_partial: bool,
    cancel: &AtomicBool,
    rules: &ExtensionRules,
    observe: impl FnMut(RefreshProgress),
) -> io::Result<Summary> {
    if rules.rules().is_empty() {
        return Err(invalid(
            "select at least one saved category rule or use the default refresh",
        ));
    }
    refresh_inner(
        store,
        root,
        options,
        accept_partial,
        cancel,
        Some(rules),
        observe,
    )
}

/// Bulk SQL steps run on the refresh worker. An interrupt handle can stop
/// SQLite's sorter/index builder on cancellation; all persistent changes are
/// still owned by the caller's transaction. A commit itself is never interrupted.
fn build_index(tx: &Connection, cancel: &AtomicBool) -> io::Result<()> {
    struct Finish<'a>(&'a AtomicBool);
    impl Drop for Finish<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }
    let finished = AtomicBool::new(false);
    std::thread::scope(|scope| {
        // Stop the monitor even if a library unexpectedly unwinds.
        let _finish = Finish(&finished);
        let interrupt = tx.get_interrupt_handle();
        let finished = &finished;
        scope.spawn(move || {
            while !finished.load(Ordering::Relaxed) {
                if cancel.load(Ordering::Relaxed) {
                    interrupt.interrupt();
                    break;
                }
                std::thread::sleep(Duration::from_millis(8));
            }
        });
        (|| {
            // Insert ordered primary keys, then build the secondary B-trees
            // in bulk instead of splitting pages as random walk rows arrive.
            for statement in [
                "DROP INDEX sizes",
                "DROP INDEX category_sizes",
                "DELETE FROM files",
                "INSERT INTO files SELECT path, folded, category, bytes FROM temp.catalog_staging ORDER BY path",
                "CREATE INDEX sizes ON files(bytes DESC, path)",
                "CREATE INDEX category_sizes ON files(category, bytes DESC, path)",
            ] {
                not_cancelled(cancel)?;
                let result = tx.execute(statement, []);
                not_cancelled(cancel)?;
                result.map_err(database_error)?;
            }
            Ok(())
        })()
    })
}

fn refresh_inner(
    store: &Path,
    root: &Path,
    options: &ScanOptions,
    accept_partial: bool,
    cancel: &AtomicBool,
    rules: Option<&ExtensionRules>,
    mut observe: impl FnMut(RefreshProgress),
) -> io::Result<Summary> {
    not_cancelled(cancel)?;
    let document = rules
        .map(ExtensionRules::to_json)
        .transpose()
        .map_err(io::Error::other)?;
    let mut progress = RefreshProgress::default();
    observe(progress);
    let (root, store, path) = database_path(store, root)?;
    let mut exclusions = options.exclude_directories.clone();
    if let Ok(nested) = store.strip_prefix(&root) {
        exclusions.push(nested.to_owned());
    }
    not_cancelled(cancel)?;
    // Stage only metadata rows inside SQLite while walking. Use its
    // disk-backed temporary store, not a retained/sorted Rust file list.
    // A failure rolls back persistent rows and any schema migration.
    let mut db = open(&path, true)?;
    db.pragma_update(None, "temp_store", "FILE")
        .map_err(database_error)?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(database_error)?;
    let mut version = has_schema(&tx, true)?;
    if rules.is_some() && version == LEGACY_VERSION {
        // Upgrade only on explicit use. Earlier app versions refuse this
        // version rather than overwrite rows while mislabeling provenance.
        tx.execute_batch(
            "ALTER TABLE state ADD COLUMN category_rules BLOB
             CHECK(category_rules IS NULL OR (typeof(category_rules)='blob' AND length(category_rules)<=16384));
             PRAGMA user_version=2;"
        ).map_err(database_error)?;
        version = RULES_VERSION;
    }
    // Preserve the existing rows until the whole walk and provenance validate.
    // Staging is connection-local and automatically discarded on close.
    tx.execute(
        "CREATE TEMP TABLE catalog_staging (path TEXT NOT NULL, folded TEXT NOT NULL, category TEXT NOT NULL, bytes BLOB NOT NULL)",
        [],
    ).map_err(database_error)?;
    let walk = {
        let mut insert = tx
            .prepare("INSERT INTO temp.catalog_staging VALUES (?1, ?2, ?3, ?4)")
            .map_err(database_error)?;
        scan::stream_catalog(
            &root,
            &ScanOptions {
                exclude_directories: exclusions,
                ..*options
            },
            cancel,
            |relative, bytes, category| {
                not_cancelled(cancel)?;
                let path = relative.to_str().ok_or_else(|| {
                    invalid(
                        "a file path is outside the root or is not UTF-8; previous index retained",
                    )
                })?;
                let category = rules
                    .and_then(|rules| rules.category_override(relative))
                    .unwrap_or(category);
                insert
                    .execute(params![
                        path,
                        path.to_lowercase(),
                        category_text(category),
                        bytes.to_be_bytes().as_slice()
                    ])
                    .map_err(database_error)?;
                progress.files_staged += 1;
                progress.logical_bytes = progress.logical_bytes.saturating_add(bytes);
                if progress.files_staged == 1 || progress.files_staged.is_multiple_of(64) {
                    observe(progress);
                }
                Ok(())
            },
        )?
    };
    not_cancelled(cancel)?;
    if walk.cancelled {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "catalog refresh cancelled; previous index retained",
        ));
    }
    if !accept_partial && (walk.truncated || walk.error_count != 0) {
        return Err(invalid(
            "scan was incomplete; previous index retained (use --allow-partial to opt in)",
        ));
    }
    progress.building_index = true;
    observe(progress);
    build_index(&tx, cancel)?;
    let summary = Summary {
        entries: i64::try_from(walk.files).map_err(io::Error::other)?,
        error_count: i64::try_from(walk.error_count).map_err(io::Error::other)?,
        truncated: walk.truncated,
        category_rules: rules
            .zip(document.as_ref())
            .map(|(rules, doc)| provenance(rules, doc)),
        indexed_unix_secs: i64::try_from(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(io::Error::other)?
                .as_secs(),
        )
        .map_err(io::Error::other)?,
    };
    tx.execute(
        "INSERT OR REPLACE INTO state (slot, entries, errors, truncated, updated) VALUES (1, ?1, ?2, ?3, ?4)",
        params![
            summary.entries,
            summary.error_count,
            summary.truncated,
            summary.indexed_unix_secs
        ],
    )
    .map_err(database_error)?;
    if version == RULES_VERSION {
        tx.execute(
            "UPDATE state SET category_rules=?1 WHERE slot=1",
            params![document],
        )
        .map_err(database_error)?;
    }
    not_cancelled(cancel)?;
    progress.building_index = false;
    progress.committing = true;
    observe(progress);
    not_cancelled(cancel)?;
    tx.commit().map_err(database_error)?;
    Ok(summary)
}

fn category_text(category: Category) -> &'static str {
    category.as_str()
}

/// Literal by default; the optional Persian mode equates only yeh and kaf variants.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SearchMode {
    #[default]
    Literal,
    Persian,
}

/// Ordering applies before the bounded result limit; ties use the exact path.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SearchOrder {
    #[default]
    Largest,
    Smallest,
    Path,
}

#[derive(Clone, Copy, Debug)]
pub struct SearchOptions {
    pub category: Option<Category>,
    pub limit: u16,
    pub mode: SearchMode,
    pub min_bytes: Option<u64>,
    pub max_bytes: Option<u64>,
    pub order: SearchOrder,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            category: None,
            limit: 50,
            mode: SearchMode::Literal,
            min_bytes: None,
            max_bytes: None,
            order: SearchOrder::Largest,
        }
    }
}

pub fn search(
    store: &Path,
    root: &Path,
    query: &str,
    category: Option<Category>,
    limit: u16,
) -> io::Result<Results> {
    search_with_mode(store, root, query, category, limit, SearchMode::Literal)
}

pub fn search_with_mode(
    store: &Path,
    root: &Path,
    query: &str,
    category: Option<Category>,
    limit: u16,
    mode: SearchMode,
) -> io::Result<Results> {
    search_with_options(
        store,
        root,
        query,
        SearchOptions {
            category,
            limit,
            mode,
            ..Default::default()
        },
    )
}

pub fn search_with_options(
    store: &Path,
    root: &Path,
    query: &str,
    options: SearchOptions,
) -> io::Result<Results> {
    let SearchOptions {
        category,
        limit,
        mode,
        min_bytes,
        max_bytes,
        order,
    } = options;
    if min_bytes.zip(max_bytes).is_some_and(|(min, max)| min > max) {
        return Err(invalid("catalog minimum size cannot exceed maximum size"));
    }
    if !(1..=1000).contains(&limit) || query.len() > 4096 {
        return Err(invalid(
            "catalog limit must be 1–1000 and query at most 4096 bytes",
        ));
    }
    let (_, _, path) = database_path(store, root)?;
    let mut db = open(&path, false)?;
    let tx = db.transaction().map_err(database_error)?;
    let version = has_schema(&tx, false)?;
    let mut summary = tx
        .query_row(
            "SELECT entries,errors,truncated,updated FROM state WHERE slot=1",
            [],
            |row| {
                Ok(Summary {
                    entries: row.get(0)?,
                    error_count: row.get(1)?,
                    truncated: row.get(2)?,
                    indexed_unix_secs: row.get(3)?,
                    category_rules: None,
                })
            },
        )
        .map_err(database_error)?;
    summary.category_rules = saved_provenance(&tx, version)?;
    let mut key = query.to_lowercase();
    let persian = mode == SearchMode::Persian && key.contains(['ي', 'ی', 'ك', 'ک']);
    if persian {
        key = key.replace('ي', "ی").replace('ك', "ک");
    }
    // Keep legacy index rows and returned paths untouched. Only the comparison
    // sees aliases; no database migration or recompilation of old snapshots.
    let folded = if persian {
        "replace(replace(folded,'ي','ی'),'ك','ک')"
    } else {
        "folded"
    };
    let category_sql = if category.is_some() {
        "category=?2"
    } else {
        "?2 IS NULL"
    };
    // Sizes are eight-byte, unsigned big-endian BLOBs in both existing schemas.
    // Compare like-typed values lexicographically; never cast into signed SQLite
    // INTEGERs (which cannot represent u64::MAX) or rewrite the stored index.
    let lower = if min_bytes.is_some() {
        "bytes >= ?4"
    } else {
        "?4 IS NULL"
    };
    let upper = if max_bytes.is_some() {
        "bytes <= ?5"
    } else {
        "?5 IS NULL"
    };
    let ordering = match order {
        SearchOrder::Largest => "bytes DESC,path ASC",
        SearchOrder::Smallest => "bytes ASC,path ASC",
        SearchOrder::Path => "path ASC",
    };
    let sql = format!(
        "SELECT path,category,bytes FROM files WHERE (?1='' OR instr({folded},?1)>0) AND {category_sql} AND {lower} AND {upper} ORDER BY {ordering} LIMIT ?3"
    );
    let mut stmt = tx.prepare(&sql).map_err(database_error)?;
    let mut rows = stmt
        .query(params![
            key,
            category.map(category_text),
            limit,
            min_bytes.map(|n| n.to_be_bytes().to_vec()),
            max_bytes.map(|n| n.to_be_bytes().to_vec())
        ])
        .map_err(database_error)?;
    let mut matches = Vec::new();
    while let Some(row) = rows.next().map_err(database_error)? {
        let category: String = row.get(1).map_err(database_error)?;
        let category = serde_json::from_value(serde_json::Value::String(category))
            .map_err(io::Error::other)?;
        let bytes: Vec<u8> = row.get(2).map_err(database_error)?;
        matches.push(Hit {
            relative_path: row.get(0).map_err(database_error)?,
            category,
            logical_bytes: u64::from_be_bytes(
                bytes
                    .try_into()
                    .map_err(|_| invalid("catalog file size is invalid"))?,
            ),
        });
    }
    Ok(Results { summary, matches })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let store = root.path().join("private");
        let builder = fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        builder.create(&store).unwrap();
        (root, store)
    }

    #[test]
    fn new_category_filters_and_old_saved_hints_roundtrip_without_implicit_refresh() {
        let (root, store) = fixture();
        let root = root.path();
        let cases = [
            ("model.gguf", Category::AiModel),
            ("lib.so.1", Category::Compiled),
            ("font.otf", Category::Font),
            ("records.jsonl", Category::Data),
            ("disk.vhdx", Category::DiskImage),
            ("ambiguous.bin", Category::Other),
            ("old.txt", Category::Document),
        ];
        for (name, _) in cases {
            fs::write(root.join(name), b"opaque bytes").unwrap();
        }
        let options = ScanOptions::default();
        let cancel = AtomicBool::new(false);
        refresh(&store, root, &options, false, &cancel).unwrap();
        for (name, category) in cases {
            let result = search(&store, root, "", Some(category), 50).unwrap();
            assert_eq!(result.matches.len(), 1);
            assert_eq!(result.matches[0].relative_path, name);
            assert_eq!(result.matches[0].category, category);
        }
        // Simulate a genuine older snapshot where the then-unknown suffix
        // was recorded as Other. Opening/searching never reinterprets rows.
        let (_, _, dbpath) = database_path(&store, root).unwrap();
        let db = open(&dbpath, true).unwrap();
        db.execute(
            "UPDATE files SET category='other' WHERE path='model.gguf'",
            [],
        )
        .unwrap();
        let version: i64 = db
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        drop(db);
        assert!(
            search(&store, root, "", Some(Category::AiModel), 50)
                .unwrap()
                .matches
                .is_empty()
        );
        let saved = search(&store, root, "model.gguf", None, 50).unwrap();
        assert_eq!(saved.matches[0].category, Category::Other);
        assert_eq!(
            search(&store, root, "", Some(Category::Other), 50)
                .unwrap()
                .matches
                .len(),
            2
        );
        refresh(&store, root, &options, false, &cancel).unwrap();
        assert_eq!(
            search(&store, root, "", Some(Category::AiModel), 50)
                .unwrap()
                .matches[0]
                .relative_path,
            "model.gguf"
        );
        let db = open(&dbpath, false).unwrap();
        assert_eq!(
            db.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            version
        );
        for (name, _) in cases {
            assert_eq!(fs::read(root.join(name)).unwrap(), b"opaque bytes");
        }
    }

    #[test]
    fn refresh_search_and_partial_guard() {
        let (root, store) = fixture();
        let root = root.path();
        fs::create_dir(root.join("مثال")).unwrap();
        fs::write(root.join("مثال/RÉPORT.txt"), b"123456789").unwrap();
        fs::write(root.join("report.PNG"), b"abc").unwrap();
        fs::write(root.join("100% literal.txt"), b"q").unwrap();
        fs::write(store.join("not-an-entry.txt"), b"private").unwrap();
        let normal = ScanOptions::default();
        let cancel = AtomicBool::new(false);
        assert_eq!(
            refresh(&store, root, &normal, false, &cancel)
                .unwrap()
                .entries,
            3
        );
        let hit = search(&store, root, "réport", Some(Category::Document), 1).unwrap();
        assert_eq!(hit.matches[0].logical_bytes, 9);
        assert!(hit.matches[0].relative_path.contains("RÉPORT.txt"));
        assert_eq!(
            search(&store, root, "%", None, 50).unwrap().matches.len(),
            1
        );
        assert!(
            search(&store, root, "not-an-entry", None, 50)
                .unwrap()
                .matches
                .is_empty()
        );
        fs::remove_file(root.join("report.PNG")).unwrap();
        assert_eq!(
            search(&store, root, "report.PNG", None, 50)
                .unwrap()
                .matches
                .len(),
            1
        );
        let small = ScanOptions {
            max_entries: 1,
            ..ScanOptions::default()
        };
        assert!(refresh(&store, root, &small, false, &cancel).is_err());
        assert_eq!(
            search(&store, root, "", None, 50).unwrap().summary.entries,
            3
        );
        assert!(
            refresh(&store, root, &small, true, &cancel)
                .unwrap()
                .truncated
        );
        assert!(
            search(&store, root, "", None, 50)
                .unwrap()
                .summary
                .truncated
        );
        assert!(search(&store, root, "", None, 0).is_err());
        cancel.store(true, Ordering::Relaxed);
        assert!(refresh(&store, root, &normal, false, &cancel).is_err());
    }

    #[test]
    fn bounded_size_ranges_and_order_are_exact_unsigned_metadata_only() {
        let (root, store) = fixture();
        let root = root.path();
        for (path, bytes) in [
            ("a.txt", vec![b'a'; 0]),
            ("b.txt", vec![b'b'; 9]),
            ("c.txt", vec![b'c'; 9]),
            ("d.png", vec![b'd'; 10]),
        ] {
            fs::write(root.join(path), bytes).unwrap();
        }
        refresh(
            &store,
            root,
            &ScanOptions::default(),
            false,
            &AtomicBool::new(false),
        )
        .unwrap();
        // Synthetic database record exercises the full unsigned representation
        // without allocating a giant file or opening any indexed content.
        let (_, _, dbpath) = database_path(&store, root).unwrap();
        let db = open(&dbpath, true).unwrap();
        db.execute(
            "INSERT INTO files(path,folded,category,bytes) VALUES(?1,?2,?3,?4)",
            params![
                "huge.txt",
                "huge.txt",
                "document",
                u64::MAX.to_be_bytes().to_vec()
            ],
        )
        .unwrap();
        drop(db);
        fs::remove_file(root.join("b.txt")).unwrap();
        let paths = |opts| {
            search_with_options(&store, root, "", opts)
                .unwrap()
                .matches
                .into_iter()
                .map(|hit| hit.relative_path)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            paths(SearchOptions {
                min_bytes: Some(9),
                max_bytes: Some(10),
                category: Some(Category::Document),
                ..Default::default()
            }),
            ["b.txt", "c.txt"]
        );
        assert_eq!(
            paths(SearchOptions {
                limit: 2,
                order: SearchOrder::Smallest,
                ..Default::default()
            }),
            ["a.txt", "b.txt"]
        );
        assert_eq!(
            paths(SearchOptions {
                min_bytes: Some(u64::MAX),
                ..Default::default()
            }),
            ["huge.txt"]
        );
        assert_eq!(
            paths(SearchOptions {
                max_bytes: Some(0),
                ..Default::default()
            }),
            ["a.txt"]
        );
        assert_eq!(
            paths(SearchOptions {
                limit: 2,
                order: SearchOrder::Path,
                ..Default::default()
            }),
            ["a.txt", "b.txt"]
        );
        assert_eq!(
            paths(SearchOptions {
                limit: 1,
                ..Default::default()
            }),
            ["huge.txt"]
        );
        assert!(
            search_with_options(
                &store,
                root,
                "",
                SearchOptions {
                    min_bytes: Some(10),
                    max_bytes: Some(9),
                    ..Default::default()
                }
            )
            .is_err()
        );
        assert!(!root.join("huge.txt").exists());
    }

    #[test]
    fn explicit_rule_index_persists_exact_provenance_and_never_changes_default_scan() {
        use crate::classify::ExtensionRule;
        let (root, store) = fixture();
        let root = root.path();
        fs::write(root.join("گزارش.CSV"), b"abc").unwrap();
        fs::write(root.join("photo.png"), b"picture").unwrap();
        let cancel = AtomicBool::new(false);
        let options = ScanOptions::default();
        let default = refresh(&store, root, &options, false, &cancel).unwrap();
        assert!(default.category_rules.is_none());
        let (_, _, dbpath) = database_path(&store, root).unwrap();
        let version = || {
            let db = open(&dbpath, false).unwrap();
            db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                .unwrap()
        };
        assert_eq!(version(), LEGACY_VERSION);

        let rules = ExtensionRules::default()
            .with_rule(ExtensionRule::new("csv", Category::Source).unwrap())
            .unwrap();
        let token = blake3::hash(&rules.to_json().unwrap()).to_hex().to_string();
        let limited = ScanOptions {
            max_entries: 1,
            ..ScanOptions::default()
        };
        // Migration and rows are transactional even if the scan refuses.
        assert!(
            refresh_with_rules(&store, root, &limited, false, &cancel, &rules, |_| {}).is_err()
        );
        assert_eq!(version(), LEGACY_VERSION);
        let baseline = search(&store, root, "", None, 50).unwrap();
        assert_eq!(baseline.summary.entries, 2);
        assert!(baseline.summary.category_rules.is_none());

        let refreshed =
            refresh_with_rules(&store, root, &options, false, &cancel, &rules, |_| {}).unwrap();
        assert_eq!(version(), RULES_VERSION);
        let proof = refreshed.category_rules.unwrap();
        assert_eq!(proof.fingerprint, token);
        assert_eq!(proof.rules[0].suffix, "csv");
        assert_eq!(proof.rules[0].category, Category::Source);
        let reopened = search(&store, root, "", Some(Category::Source), 50).unwrap();
        assert_eq!(reopened.matches[0].relative_path, "گزارش.CSV");
        assert_eq!(reopened.matches[0].logical_bytes, 3);
        assert_eq!(reopened.summary.category_rules.unwrap().fingerprint, token);
        assert!(
            search(&store, root, "", Some(Category::Document), 50)
                .unwrap()
                .matches
                .is_empty()
        );
        let base_scan = scan::scan(root, &options, &cancel).unwrap();
        assert_eq!(
            base_scan
                .files
                .iter()
                .find(|f| f.path.ends_with("گزارش.CSV"))
                .unwrap()
                .category,
            Category::Document
        );

        let changed = rules
            .with_rule(ExtensionRule::new("csv", Category::Archive).unwrap())
            .unwrap();
        assert!(
            refresh_with_rules(
                &store,
                root,
                &options,
                false,
                &cancel,
                &changed,
                |progress| {
                    if progress.files_staged == 1 {
                        cancel.store(true, Ordering::Relaxed);
                    }
                }
            )
            .is_err()
        );
        cancel.store(false, Ordering::Relaxed);
        assert_eq!(
            search(&store, root, "", None, 50)
                .unwrap()
                .summary
                .category_rules
                .unwrap()
                .fingerprint,
            token
        );
        assert_eq!(
            search(&store, root, "", Some(Category::Source), 50)
                .unwrap()
                .matches
                .len(),
            1
        );

        // Default refresh deliberately clears rule provenance and reverts categories.
        let reset = refresh(&store, root, &options, false, &cancel).unwrap();
        assert!(reset.category_rules.is_none());
        let documents = search(&store, root, "", Some(Category::Document), 50).unwrap();
        assert_eq!(documents.matches.len(), 1);
        assert!(documents.summary.category_rules.is_none());
        assert_eq!(version(), RULES_VERSION); // older builds must refuse rather than mislabel
        assert_eq!(fs::read(root.join("گزارش.CSV")).unwrap(), b"abc");
    }

    #[test]
    fn unreadable_or_noncanonical_rule_provenance_never_labels_rows_as_builtin() {
        use crate::classify::ExtensionRule;
        let (root, store) = fixture();
        let root = root.path();
        fs::write(root.join("one.csv"), b"one").unwrap();
        let cancel = AtomicBool::new(false);
        let rules = ExtensionRules::default()
            .with_rule(ExtensionRule::new("csv", Category::Source).unwrap())
            .unwrap();
        refresh_with_rules(
            &store,
            root,
            &ScanOptions::default(),
            false,
            &cancel,
            &rules,
            |_| {},
        )
        .unwrap();
        let (_, _, path) = database_path(&store, root).unwrap();
        let db = open(&path, true).unwrap();
        let malformed: &[u8] = br#"{"version":1,"rules":[]}"#;
        db.execute(
            "UPDATE state SET category_rules=?1 WHERE slot=1",
            params![malformed],
        )
        .unwrap();
        assert!(search(&store, root, "", None, 50).is_err());
        let noncanonical: &[u8] =
            br#"{ "version":1,"rules":[{"suffix":"csv","category":"source"}]}"#;
        db.execute(
            "UPDATE state SET category_rules=?1 WHERE slot=1",
            params![noncanonical],
        )
        .unwrap();
        assert!(search(&store, root, "", None, 50).is_err());
    }

    #[test]
    fn measured_progress_and_mid_refresh_cancellation_preserve_the_previous_index() {
        let (root, store) = fixture();
        let root = root.path();
        let cancel = AtomicBool::new(false);
        let options = ScanOptions::default();
        fs::write(root.join("original.txt"), b"old").unwrap();
        refresh(&store, root, &options, false, &cancel).unwrap();
        for n in 0..130 {
            fs::write(root.join(format!("new-{n}.txt")), b"new").unwrap();
        }
        let mut seen = Vec::new();
        assert_eq!(
            refresh_with_progress(&store, root, &options, false, &cancel, |progress| {
                seen.push(progress);
                if progress.files_staged == 64 && !progress.committing {
                    cancel.store(true, Ordering::Relaxed);
                }
            })
            .unwrap_err()
            .kind(),
            io::ErrorKind::Interrupted,
        );
        assert_eq!(seen[0], RefreshProgress::default());
        assert_eq!(seen.last().unwrap().files_staged, 64);
        assert_eq!(seen.last().unwrap().logical_bytes, 192);
        assert!(seen.iter().all(|p| !p.committing));
        let unchanged = search(&store, root, "", None, 50).unwrap();
        assert_eq!(unchanged.summary.entries, 1);
        assert_eq!(unchanged.matches[0].relative_path, "original.txt");

        cancel.store(false, Ordering::Relaxed);
        let mut seen = Vec::new();
        let summary = refresh_with_progress(&store, root, &options, false, &cancel, |p| {
            seen.push(p);
        })
        .unwrap();
        assert_eq!(summary.entries, 131);
        assert_eq!(seen.last().unwrap().files_staged, 131);
        assert_eq!(seen.last().unwrap().logical_bytes, 393);
        assert!(seen.last().unwrap().committing);
        assert!(
            seen.iter()
                .any(|p| p.building_index && p.files_staged == 131)
        );
        assert!(
            seen.windows(2)
                .all(|p| p[0].files_staged <= p[1].files_staged)
        );

        fs::write(root.join("late.txt"), b"late").unwrap();
        assert!(
            refresh_with_progress(&store, root, &options, false, &cancel, |p| {
                if p.building_index {
                    cancel.store(true, Ordering::Relaxed);
                }
            })
            .is_err()
        );
        assert_eq!(
            search(&store, root, "", None, 50).unwrap().summary.entries,
            131
        );
        cancel.store(false, Ordering::Relaxed);
        // A cancellation requested at the commit boundary still rolls back.
        assert!(
            refresh_with_progress(&store, root, &options, false, &cancel, |p| {
                if p.committing {
                    cancel.store(true, Ordering::Relaxed);
                }
            })
            .is_err()
        );
        assert_eq!(
            search(&store, root, "", None, 50).unwrap().summary.entries,
            131
        );
    }

    #[test]
    fn persian_alias_mode_retains_exact_distinct_paths_and_half_space() {
        let (root, store) = fixture();
        let root = root.path();
        let classic = "كوييز-۱.pdf";
        let persian = "کوییز-۱.pdf";
        fs::write(root.join(classic), b"arabic variants").unwrap();
        fs::write(root.join(persian), b"persian").unwrap();
        fs::write(root.join("حل‌تمرین.tex"), b"tex").unwrap();
        fs::write(root.join("کوییز-۱.png"), b"image").unwrap();
        fs::write(root.join("کوییز%۲.txt"), b"percent").unwrap();
        refresh(
            &store,
            root,
            &ScanOptions::default(),
            false,
            &AtomicBool::new(false),
        )
        .unwrap();

        let docs = |q, mode| {
            search_with_mode(&store, root, q, Some(Category::Document), 50, mode)
                .unwrap()
                .matches
        };
        assert_eq!(
            docs("کوییز-۱", SearchMode::Literal)[0].relative_path,
            persian
        );
        assert_eq!(docs("کوییز-۱", SearchMode::Literal).len(), 1);
        for q in ["کوییز-۱", "كوييز-۱"] {
            let found = docs(q, SearchMode::Persian);
            assert_eq!(found.len(), 2);
            assert_eq!(found[0].relative_path, classic);
            assert_eq!(found[1].relative_path, persian);
            for hit in found {
                let original = fs::read(root.join(hit.relative_path)).unwrap();
                assert_eq!(original.len() as u64, hit.logical_bytes);
            }
        }
        assert!(
            search_with_mode(&store, root, "حلتمرین", None, 50, SearchMode::Persian)
                .unwrap()
                .matches
                .is_empty()
        );
        assert_eq!(
            search_with_mode(&store, root, "حل‌تمرین", None, 50, SearchMode::Persian)
                .unwrap()
                .matches[0]
                .relative_path,
            "حل‌تمرین.tex"
        );
        assert_eq!(
            docs("كوييز%", SearchMode::Persian)[0].relative_path,
            "کوییز%۲.txt"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn malformed_paths_roll_back() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        let (root, store) = fixture();
        let root = root.path();
        fs::write(root.join("keep.txt"), b"before").unwrap();
        let cancel = AtomicBool::new(false);
        let options = ScanOptions::default();
        refresh(&store, root, &options, false, &cancel).unwrap();
        fs::write(root.join(OsStr::from_bytes(b"bad-\xff")), b"unknown").unwrap();
        assert!(refresh(&store, root, &options, false, &cancel).is_err());
        assert_eq!(
            search(&store, root, "keep", None, 50).unwrap().matches[0].logical_bytes,
            6
        );
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlink_sidecars() {
        use std::os::unix::fs::symlink;
        let (root, store) = fixture();
        let root = root.path();
        fs::write(root.join("keep.txt"), b"before").unwrap();
        refresh(
            &store,
            root,
            &ScanOptions::default(),
            false,
            &AtomicBool::new(false),
        )
        .unwrap();
        let (_, _, path) = database_path(&store, root).unwrap();
        let sidecar = path.with_file_name(format!(
            "{}-journal",
            path.file_name().unwrap().to_str().unwrap()
        ));
        symlink(root.join("keep.txt"), sidecar).unwrap();
        assert!(search(&store, root, "", None, 50).is_err());
        assert_eq!(fs::read(root.join("keep.txt")).unwrap(), b"before");
    }
}
