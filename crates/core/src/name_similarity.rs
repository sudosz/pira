//! Metadata-only hints for a small, deliberately conservative filename pattern.
//! These pairs compare names, not contents or provenance. Even equal sizes do
//! not establish equality, and the plain name is not necessarily the original.
use std::{
    collections::BTreeMap,
    io,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

pub const MAX_FILES: usize = 50_000;
pub const MAX_PAIRS: usize = 1_000;

#[derive(Debug, PartialEq, Eq)]
pub struct Pair {
    pub plain_name: PathBuf,
    pub copy_name: PathBuf,
    pub plain_name_bytes: u64,
    pub copy_name_bytes: u64,
    pub pattern: &'static str,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Review {
    pub pairs: Vec<Pair>,
    pub matched_pairs: usize,
    pub skipped_non_utf8_paths: usize,
    /// Dot-prefixed file names are deliberately outside this heuristic.
    pub skipped_dotfiles: usize,
}

impl Review {
    pub fn omitted_pairs(&self) -> usize {
        self.matched_pairs - self.pairs.len()
    }
}

/// Compare metadata records from one already-bounded scan. No filesystem I/O.
///
/// Only an existing plain-name sibling with the exact extension and stem
/// qualifies. The suffix recognition is ASCII-only; names themselves are
/// compared exactly, including case and Unicode. Output is deterministic even
/// when the scan was sorted by size rather than path.
pub fn review<'a>(
    entries: impl IntoIterator<Item = (&'a Path, u64)>,
    cancel: &AtomicBool,
) -> io::Result<Review> {
    let mut files = BTreeMap::new();
    let mut result = Review::default();
    for (index, (path, bytes)) in entries.into_iter().enumerate() {
        check_cancelled(cancel)?;
        if index >= MAX_FILES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "filename review accepts at most 50,000 scanned files",
            ));
        }
        if path.as_os_str().is_empty()
            || !path
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "filename review requires exact relative file paths",
            ));
        }
        if path.to_str().is_none() {
            result.skipped_non_utf8_paths += 1;
            continue;
        }
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with('.'))
        {
            result.skipped_dotfiles += 1;
            continue;
        }
        files.insert(path, bytes);
    }
    for (path, bytes) in &files {
        check_cancelled(cancel)?;
        let Some((sibling, pattern)) = plain_sibling(path) else {
            continue;
        };
        let Some(sibling_bytes) = files.get(sibling.as_path()) else {
            continue;
        };
        result.matched_pairs += 1;
        if result.pairs.len() < MAX_PAIRS {
            result.pairs.push(Pair {
                plain_name: sibling,
                copy_name: path.to_path_buf(),
                plain_name_bytes: *sibling_bytes,
                copy_name_bytes: *bytes,
                pattern,
            });
        }
    }
    check_cancelled(cancel)?;
    Ok(result)
}

fn check_cancelled(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
    }
    Ok(())
}

fn plain_sibling(path: &Path) -> Option<(PathBuf, &'static str)> {
    let stem = path.file_stem()?.to_str()?;
    let (base, pattern) = plain_stem(stem)?;
    // Reject compound suffixes left after one recognized rewrite rather than
    // pretending that a copy of a copy establishes the underlying plain name.
    if base.is_empty() || base.trim() != base || base.starts_with('.') || plain_stem(base).is_some()
    {
        return None;
    }
    let mut file_name = base.to_owned();
    if let Some(ext) = path.extension() {
        file_name.push('.');
        file_name.push_str(ext.to_str()?);
    }
    Some((path.with_file_name(file_name), pattern))
}

fn plain_stem(stem: &str) -> Option<(&str, &'static str)> {
    // Windows/browser naming: "report (1)" or "report - Copy (2)".
    if let Some((before, digits)) = stem.strip_suffix(')').and_then(|s| s.rsplit_once(" ("))
        && positive_small_number(digits)
    {
        return Some(match without_copy_suffix(before) {
            Some(base) => (base, "copy_suffix_with_number"),
            None => (before, "parenthesized_copy_number"),
        });
    }
    // macOS-style English naming: "report copy" or "report copy 2".
    if let Some((before, digits)) = stem.rsplit_once(' ')
        && positive_small_number(digits)
        && let Some(base) = without_copy_suffix(before)
    {
        return Some((base, "copy_suffix_with_number"));
    }
    without_copy_suffix(stem).map(|base| (base, "copy_suffix"))
}

fn without_copy_suffix(stem: &str) -> Option<&str> {
    // Longest match first so "report - Copy" becomes "report", not "report -".
    [" - copy", " copy"].into_iter().find_map(|suffix| {
        let split = stem.len().checked_sub(suffix.len())?;
        let (base, tail) = (stem.get(..split)?, stem.get(split..)?);
        tail.eq_ignore_ascii_case(suffix).then_some(base)
    })
}

fn positive_small_number(text: &str) -> bool {
    // Deliberately exclude four-digit years, zero and leading-zero variants.
    (1..=3).contains(&text.len())
        && !text.starts_with('0')
        && text.bytes().all(|byte| byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect(records: &[(&str, u64)]) -> Review {
        review(
            records
                .iter()
                .map(|(path, bytes)| (Path::new(path), *bytes)),
            &AtomicBool::new(false),
        )
        .unwrap()
    }

    #[test]
    fn recognized_sibling_names_are_hints_even_with_different_sizes() {
        let result = collect(&[
            ("reports/report (1).pdf", 17),
            ("reports/report copy.pdf", 18),
            ("reports/report - COPY (2).pdf", 19),
            ("reports/report copy 3.pdf", 20),
            ("reports/report.pdf", 7),
            ("گزارش (1).pdf", 12),
            ("گزارش.pdf", 12),
        ]);
        assert_eq!(result.matched_pairs, 5);
        assert_eq!(result.omitted_pairs(), 0);
        let picked = result
            .pairs
            .iter()
            .find(|pair| pair.copy_name == Path::new("reports/report (1).pdf"))
            .unwrap();
        assert_eq!(picked.plain_name, Path::new("reports/report.pdf"));
        assert_eq!(picked.plain_name_bytes, 7);
        assert_eq!(picked.copy_name_bytes, 17);
        assert_eq!(picked.pattern, "parenthesized_copy_number");
    }

    #[test]
    fn no_cross_folder_case_extension_or_ambiguous_suffix_matches() {
        let result = collect(&[
            ("a/report.pdf", 8),
            ("b/report (1).pdf", 8),
            ("a/Report (1).pdf", 8),
            ("a/report (2).PDF", 8),
            ("a/report (2024).pdf", 8),
            ("a/report (01).pdf", 8),
            ("a/report (0).pdf", 8),
            ("a/report 2.pdf", 8),
            ("a/report (1) (2).pdf", 8),
            ("a/report copy (1) copy.pdf", 8),
            ("a/report copy (1).pdf", 8),
            ("a/.report.pdf", 8),
            ("a/.report (1).pdf", 8),
            ("a/photo(1).jpg", 9),
            ("a/photo.jpg", 9),
        ]);
        assert_eq!(result.matched_pairs, 1);
        assert_eq!(
            result.pairs[0].copy_name,
            Path::new("a/report copy (1).pdf")
        );
        assert_eq!(result.skipped_dotfiles, 2);
    }

    #[test]
    fn deterministic_output_limit_does_not_hide_match_count() {
        let mut files = Vec::new();
        for index in 0..MAX_PAIRS + 4 {
            files.push((format!("document-{index:04}.pdf"), 1));
            files.push((format!("document-{index:04} copy.pdf"), 2));
        }
        let first = review(
            files.iter().map(|(p, b)| (Path::new(p), *b)),
            &AtomicBool::new(false),
        )
        .unwrap();
        files.reverse();
        let second = review(
            files.iter().map(|(p, b)| (Path::new(p), *b)),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(first, second);
        assert_eq!(first.pairs.len(), MAX_PAIRS);
        assert_eq!(first.matched_pairs, MAX_PAIRS + 4);
        assert_eq!(first.omitted_pairs(), 4);
    }

    #[test]
    fn bounds_and_cancellation_stop_analysis() {
        assert_eq!(
            review(
                std::iter::repeat_n((Path::new("file.pdf"), 1), MAX_FILES + 1),
                &AtomicBool::new(false)
            )
            .unwrap_err()
            .kind(),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(
            review([(Path::new("file.pdf"), 1)], &AtomicBool::new(true))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        assert_eq!(
            review([(Path::new("../file"), 1)], &AtomicBool::new(false))
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[cfg(unix)]
    #[test]
    fn lossless_paths_only() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        let bad = Path::new(OsStr::from_bytes(b"bad\xff.pdf"));
        let result = review(
            [
                (bad, 7),
                (Path::new("valid.pdf"), 8),
                (Path::new("valid copy.pdf"), 9),
            ],
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(result.skipped_non_utf8_paths, 1);
        assert_eq!(result.matched_pairs, 1);
    }
}
