use super::{LISTING_TIMEOUT, Listing, OUTPUT_LIMIT, PreparedSftp, browse_prepared, invalid};
use crate::classify::{Category, classify_posix_leaf};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
};

const MAX_ROWS: usize = 4096;

/// An in-memory review; it never persists credentials, keys or the approval.
pub struct ReviewedFolder {
    remote: PreparedSftp,
    folder: String,
    max_entries: usize,
}

impl ReviewedFolder {
    pub fn prepare(
        config: &Path,
        name: &str,
        folder: &str,
        known_hosts: &Path,
        max_entries: usize,
    ) -> io::Result<Self> {
        let folder = directory_path(folder)?;
        if !(1..=MAX_ROWS).contains(&max_entries) {
            return Err(invalid("max entries must be between 1 and 4096"));
        }
        Ok(Self {
            remote: super::prepare_reviewed_sftp(config, name, known_hosts)?,
            folder,
            max_entries,
        })
    }

    fn approval(&self) -> String {
        let mut hash = blake3::Hasher::new_derive_key("pira one-folder remote summary review v1");
        for part in [
            self.remote.name.as_bytes(),
            self.remote.review_fingerprint().as_bytes(),
            self.folder.as_bytes(),
            &(self.max_entries as u64).to_be_bytes(),
        ] {
            hash.update(&(part.len() as u64).to_be_bytes());
            hash.update(part);
        }
        hash.finalize().to_hex().to_string()
    }

    pub fn review(&self) -> Value {
        json!({
            "status": "review",
            "profile": self.remote.name,
            "account": self.remote.profile["user"],
            "host": self.remote.host(),
            "port": self.remote.port(),
            "folder": self.folder,
            "max_report_entries": self.max_entries,
            "max_listing_bytes": OUTPUT_LIMIT,
            "listing_timeout_seconds": LISTING_TIMEOUT.as_secs(),
            "recursive": false,
            "approval": self.approval(),
        })
    }

    pub fn summarize(self, approval: &str) -> io::Result<FolderSummary> {
        if self.approval() != approval {
            return Err(invalid(
                "SFTP review does not match; run summarize without --approve",
            ));
        }
        let listing = browse_prepared(
            &self.remote.name,
            &self.folder,
            &self.remote.profile,
            Some(&self.remote.pins),
            Listing::Summary,
        )?;
        FolderSummary::from_listing(self.folder, self.max_entries, listing)
    }
}

fn directory_path(folder: &str) -> io::Result<String> {
    if !folder.starts_with('/') || folder.contains("//") || !super::valid_path(folder) {
        return Err(invalid("enter one explicit absolute SFTP directory"));
    }
    // rclone otherwise accepts a lone file path and lists that file as a row.
    // A trailing slash requests a directory; this is not a confinement check.
    if folder.ends_with('/') {
        Ok(folder.to_owned())
    } else if folder.len() < 4096 {
        Ok(format!("{folder}/"))
    } else {
        Err(invalid("SFTP directory path is too long"))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Row {
    path: String,
    name: String,
    is_dir: bool,
    size: i64,
}

#[derive(Default, Serialize)]
struct Totals {
    files: usize,
    known_logical_bytes: u64,
    files_with_unknown_size: usize,
}

impl Totals {
    fn add(&mut self, size: i64) -> io::Result<()> {
        self.files += 1;
        if let Ok(bytes) = u64::try_from(size) {
            self.known_logical_bytes =
                self.known_logical_bytes.checked_add(bytes).ok_or_else(|| {
                    bad_listing("remote logical byte total exceeds the supported range")
                })?;
        } else {
            self.files_with_unknown_size += 1;
        }
        Ok(())
    }
}

const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;

#[derive(Serialize)]
struct SizeBand {
    minimum_bytes_inclusive: u64,
    maximum_bytes_exclusive: Option<u64>,
    files: usize,
    known_logical_bytes: u64,
}

impl SizeBand {
    fn new(min: u64, max: Option<u64>) -> Self {
        Self {
            minimum_bytes_inclusive: min,
            maximum_bytes_exclusive: max,
            files: 0,
            known_logical_bytes: 0,
        }
    }
}

#[derive(Serialize)]
pub struct FolderSummary {
    status: &'static str,
    folder: String,
    recursive: bool,
    rows_reported: usize,
    rows_counted: usize,
    rows_outside_report_limit: usize,
    child_directories_not_scanned: usize,
    invalid_rows_not_counted: usize,
    totals: Totals,
    categories: BTreeMap<Category, Totals>,
    file_size_bands: [SizeBand; 4],
}

fn bad_listing(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

impl FolderSummary {
    fn from_listing(folder: String, max_entries: usize, listing: Value) -> io::Result<Self> {
        let rows: Vec<Value> = serde_json::from_value(listing)
            .map_err(|_| bad_listing("unexpected remote directory listing"))?;
        let mut report = Self {
            status: "complete",
            folder,
            recursive: false,
            rows_reported: rows.len(),
            rows_counted: 0,
            rows_outside_report_limit: rows.len().saturating_sub(max_entries),
            child_directories_not_scanned: 0,
            invalid_rows_not_counted: 0,
            totals: Totals::default(),
            categories: BTreeMap::new(),
            file_size_bands: [
                SizeBand::new(0, Some(MIB)),
                SizeBand::new(MIB, Some(100 * MIB)),
                SizeBand::new(100 * MIB, Some(GIB)),
                SizeBand::new(GIB, None),
            ],
        };
        // Refuse ambiguous duplicate names rather than count the same row twice.
        let mut seen = BTreeSet::new();
        for entry in rows.into_iter().take(max_entries) {
            let Ok(row) = serde_json::from_value::<Row>(entry) else {
                report.invalid_rows_not_counted += 1;
                continue;
            };
            if row.path != row.name
                || row.name.is_empty()
                || row.name == "."
                || row.name == ".."
                || row.name.contains(['/', '\0'])
                || !seen.insert(row.name.clone())
            {
                report.invalid_rows_not_counted += 1;
                continue;
            }
            report.rows_counted += 1;
            if row.is_dir {
                report.child_directories_not_scanned += 1;
                continue;
            }
            report.totals.add(row.size)?;
            if let Ok(size) = u64::try_from(row.size) {
                let band = report
                    .file_size_bands
                    .iter_mut()
                    .find(|band| band.maximum_bytes_exclusive.is_none_or(|max| size < max))
                    .expect("the last size band is unbounded");
                band.files += 1;
                // Each band is a subset of the checked, nonnegative total.
                band.known_logical_bytes += size;
            }
            // A Windows CLI must categorize the provider's POSIX leaf names
            // the same way as a Unix CLI, including literal backslashes.
            let category = classify_posix_leaf(&row.name);
            report
                .categories
                .entry(category)
                .or_default()
                .add(row.size)?;
        }
        if report.rows_counted != report.rows_reported || report.totals.files_with_unknown_size > 0
        {
            report.status = "partial";
        }
        Ok(report)
    }

    /// Whether the returned one-level listing was fully counted with known sizes.
    pub fn is_complete(&self) -> bool {
        self.status == "complete"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, size: i64) -> Value {
        json!({"Path": name, "Name": name, "Size": size, "IsDir": false})
    }

    #[test]
    fn review_accepts_only_a_single_absolute_directory() {
        for path in [
            "",
            "folder",
            "/folder/./",
            "/folder/..",
            "//folder",
            "/folder\\x",
        ] {
            assert!(directory_path(path).is_err());
        }
        assert_eq!(directory_path("/").unwrap(), "/");
        assert_eq!(directory_path("/folder").unwrap(), "/folder/");
        assert_eq!(directory_path("/folder/").unwrap(), "/folder/");
    }

    #[test]
    fn provider_leaf_names_share_the_new_file_type_hints() {
        let report = FolderSummary::from_listing(
            "/".into(),
            10,
            json!([
                file("weights.GGUF", 1),
                file("libfoo.so.1.2", 2),
                file("font.otf", 3),
                file("records.jsonl", 4),
                file("disk.vmdk", 5),
                file("weights.pt", 6)
            ]),
        )
        .unwrap();
        for (category, bytes) in [
            (Category::AiModel, 1),
            (Category::Compiled, 2),
            (Category::Font, 3),
            (Category::Data, 4),
            (Category::DiskImage, 5),
            (Category::Other, 6),
        ] {
            assert_eq!(report.categories[&category].known_logical_bytes, bytes);
            assert_eq!(report.categories[&category].files, 1);
        }
        assert_eq!(report.totals.known_logical_bytes, 21);
    }

    #[test]
    fn report_does_not_invent_bytes_or_count_ambiguous_rows() {
        let report = FolderSummary::from_listing(
            "/".into(),
            5,
            json!([
                file("نمایش.PDF", 8),
                file("Unknown.tmp", -1),
                {"Name": "Child", "Path": "Child", "IsDir": true, "Size": -1},
                file("bad/nested.jpg", 15),
                file("نمایش.PDF", 8),
                file("outside_cap.jpg", 15)
            ]),
        )
        .unwrap();
        assert!(!report.is_complete());
        assert_eq!(report.rows_reported, 6);
        assert_eq!(report.rows_counted, 3);
        assert_eq!(report.rows_outside_report_limit, 1);
        assert_eq!(report.invalid_rows_not_counted, 2);
        assert_eq!(report.child_directories_not_scanned, 1);
        assert_eq!(report.totals.files, 2);
        assert_eq!(report.totals.known_logical_bytes, 8);
        assert_eq!(report.totals.files_with_unknown_size, 1);
        assert_eq!(
            report.categories[&Category::Document].known_logical_bytes,
            8
        );
        assert_eq!(
            report.categories[&Category::Temporary].files_with_unknown_size,
            1
        );
        let serialized = serde_json::to_string(&report).unwrap();
        assert!(!serialized.contains("نمایش"));
        assert!(!serialized.contains("Unknown.tmp"));
    }

    #[test]
    fn size_bands_have_exact_boundaries_and_exclude_unknown_or_uncounted_rows() {
        let mib = i64::try_from(MIB).unwrap();
        let gib = i64::try_from(GIB).unwrap();
        let report = FolderSummary::from_listing(
            "/".into(),
            10,
            json!([
                file("zero", 0),
                file("under-mib", mib - 1),
                file("at-mib", mib),
                file("under-100mib", 100 * mib - 1),
                file("at-100mib", 100 * mib),
                file("under-gib", gib - 1),
                file("at-gib", gib),
                file("unknown", -1),
                file("not/a/leaf", gib),
                {"Name":"subdir","Path":"subdir","IsDir":true,"Size":gib},
                file("over-report-limit", gib),
            ]),
        )
        .unwrap();
        assert!(!report.is_complete());
        assert_eq!(
            report.file_size_bands.each_ref().map(|band| band.files),
            [2, 2, 2, 1],
        );
        let bytes = report
            .file_size_bands
            .each_ref()
            .map(|band| band.known_logical_bytes);
        assert_eq!(bytes, [MIB - 1, 101 * MIB - 1, 100 * MIB + GIB - 1, GIB]);
        assert_eq!(
            bytes.into_iter().sum::<u64>(),
            report.totals.known_logical_bytes
        );
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["file_size_bands"][0]["maximum_bytes_exclusive"], MIB);
        assert_eq!(json["file_size_bands"][3]["minimum_bytes_inclusive"], GIB);
        assert!(json["file_size_bands"][3]["maximum_bytes_exclusive"].is_null());
        assert!(!json.to_string().contains("under-100mib"));
    }

    #[test]
    fn overflow_or_nonarray_is_not_reported_as_an_empty_success() {
        assert!(FolderSummary::from_listing("/".into(), 2, json!(null)).is_err());
        let rows = json!([file("A", i64::MAX), file("B", i64::MAX), file("C", 2)]);
        assert!(FolderSummary::from_listing("/".into(), 3, rows).is_err());
    }
}
