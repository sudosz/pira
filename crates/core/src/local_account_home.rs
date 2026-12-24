//! Local Linux account metadata for an explicitly requested isolated preview.
//! Not used for routine native-profile location hints or inside classification.
use rustix::{
    fs::{Mode, OFlags, open},
    process::{geteuid, getuid},
};
use std::{
    ffi::OsString,
    fs::File,
    io::Read,
    os::unix::{ffi::OsStringExt, fs::MetadataExt},
    path::PathBuf,
};

const MAX_ACCOUNT_BYTES: usize = 1024 * 1024;
const MAX_RECORD_BYTES: usize = 16 * 1024;

/// Resolve the non-privileged real account's local, root-owned passwd record.
/// No NSS subprocess/network access, fallback guessing, or home directory I/O.
pub fn current_home() -> Option<PathBuf> {
    let uid = nonprivileged_uid(getuid().as_raw(), geteuid().as_raw())?;
    let fd = open(
        "/etc/passwd",
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let file = File::from(fd);
    let metadata = file.metadata().ok()?;
    if !metadata.is_file()
        || metadata.uid() != 0
        || metadata.mode() & 0o022 != 0
        || metadata.len() > MAX_ACCOUNT_BYTES as u64
    {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_ACCOUNT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    parse_home(&bytes, uid)
}

fn nonprivileged_uid(real: u32, effective: u32) -> Option<u32> {
    // Elevated launches cannot identify the original desktop session
    // reliably. Do not use root or infer an account from SUDO_USER.
    (real != 0 && real == effective).then_some(real)
}

fn parse_home(bytes: &[u8], uid: u32) -> Option<PathBuf> {
    if bytes.len() > MAX_ACCOUNT_BYTES {
        return None;
    }
    let mut found = None;
    for line in bytes.split(|&byte| byte == b'\n') {
        if line.len() > MAX_RECORD_BYTES {
            return None;
        }
        let fields: Vec<_> = line.splitn(8, |&byte| byte == b':').collect();
        let Some(record_uid) = fields
            .get(2)
            .and_then(|field| std::str::from_utf8(field).ok())
            .and_then(|field| field.parse::<u32>().ok())
        else {
            continue;
        };
        if record_uid != uid {
            continue;
        }
        if fields.len() != 7 || found.is_some() || fields[0].is_empty() {
            return None;
        }
        let home = fields[5];
        if !home.starts_with(b"/")
            || home.len() > 4096
            || home.iter().any(|byte| byte.is_ascii_control())
            || home[1..]
                .split(|&byte| byte == b'/')
                .any(|part| part.is_empty() || part == b"." || part == b"..")
        {
            return None;
        }
        found = Some(PathBuf::from(OsString::from_vec(home.to_vec())));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_root_and_elevated_accounts() {
        assert_eq!(nonprivileged_uid(1000, 1000), Some(1000));
        assert_eq!(nonprivileged_uid(1000, 0), None);
        assert_eq!(nonprivileged_uid(0, 0), None);
        assert_eq!(nonprivileged_uid(0, 1000), None);
    }

    #[test]
    fn selects_only_matching_uid_and_never_reads_home() {
        let data = b"root:x:0:0:root:/root:/bin/sh\nother:x:1001:1001::/home/other:/bin/sh\nfixture:x:1000:1000::/home/account-not-present:/bin/sh\n";
        assert_eq!(
            parse_home(data, 1000),
            Some("/home/account-not-present".into())
        );
        assert_eq!(parse_home(data, 1002), None);
    }

    #[test]
    fn ambiguous_malformed_and_unbounded_inputs_fail_closed() {
        for data in [
            &b"u:x:1000:1000::/home/a:/bin/sh\nv:x:1000:1000::/home/b:/bin/sh"[..],
            b"u:x:1000:1000::../home:/bin/sh",
            b"u:x:1000:1000::/home/../other:/bin/sh",
            b"u:x:1000:1000::/:/bin/sh",
            b"u:x:1000:1000::/home/invalid\0:/bin/sh",
            b"u:x:1000:1000::/home/a:/bin/sh:extra",
        ] {
            assert_eq!(parse_home(data, 1000), None);
        }
        assert_eq!(parse_home(&vec![b'a'; MAX_ACCOUNT_BYTES + 1], 1000), None);
        assert_eq!(parse_home(&vec![b'a'; MAX_RECORD_BYTES + 1], 1000), None);
    }
}
