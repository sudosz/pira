//! Narrow native argv contract for the opt-in, single-file Explorer verb.

use std::{
    ffi::OsString,
    fs,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, PathBuf, Prefix},
};

const REPARSE_POINT: u32 = 0x400;

pub(crate) fn one_explorer_file(mut args: impl Iterator<Item = OsString>) -> Option<PathBuf> {
    let selected = PathBuf::from(args.next()?);
    if args.next().is_some() || selected.file_name().is_none() || !selected.is_absolute() {
        return None;
    }
    let mut components = selected.components();
    if !matches!(components.next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_)))
        || components.next() != Some(Component::RootDir)
        || !components.all(|part| {
            let Component::Normal(name) = part else {
                return false;
            };
            let mut last = 0;
            for unit in name.encode_wide() {
                if matches!(unit, 0..=31 | 34 | 42 | 58 | 60 | 62 | 63 | 124) {
                    return false;
                }
                last = unit;
            }
            !matches!(last, 0 | 32 | 46)
        })
    {
        return None;
    }

    // Inspect ancestors before the leaf. Do not deliberately traverse a
    // junction, symlink, or cloud placeholder supplied by the file manager.
    let mut ancestors: Vec<_> = selected.ancestors().skip(1).collect();
    ancestors.reverse();
    for directory in ancestors {
        // Path::ancestors also returns the drive prefix without its root.
        if !directory.is_absolute() {
            continue;
        }
        let metadata = fs::symlink_metadata(directory).ok()?;
        if !metadata.is_dir() || metadata.file_attributes() & REPARSE_POINT != 0 {
            return None;
        }
    }
    let metadata = fs::symlink_metadata(&selected).ok()?;
    (metadata.is_file() && metadata.file_attributes() & REPARSE_POINT == 0).then_some(selected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_one_existing_unicode_file_and_its_literal_punctuation() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("گزارش & %1 (تست).txt");
        fs::write(&file, b"unchanged").unwrap();
        assert_eq!(
            one_explorer_file([file.clone().into_os_string()].into_iter()),
            Some(file.clone())
        );
        assert!(
            one_explorer_file([file.clone().into_os_string(), "--help".into()].into_iter())
                .is_none()
        );
        assert_eq!(fs::read(file).unwrap(), b"unchanged");
    }

    #[test]
    fn refuses_missing_relative_unc_and_non_file_sources() {
        let dir = tempfile::tempdir().unwrap();
        for input in [
            OsString::from("relative.txt"),
            OsString::from(r"\\hostname\remote\a.txt"),
            OsString::from(r"\\?\C:\a.txt"),
            dir.path().join("missing.txt").into_os_string(),
            dir.path().as_os_str().to_os_string(),
        ] {
            assert!(one_explorer_file([input].into_iter()).is_none());
        }
        assert!(one_explorer_file(std::iter::empty()).is_none());
    }
}
