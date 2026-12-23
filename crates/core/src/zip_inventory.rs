//! Strict ZIP32 central-directory inventory, never an extraction authorization.
//! Original metadata-only reader based on PKWARE APPNOTE sections 4.3 and 4.4.
use serde::Serialize;
use std::{io, path::Path};

#[cfg(any(target_os = "linux", test))]
use {
    caseless::Caseless,
    std::{
        collections::BTreeMap,
        io::{Read, Seek, SeekFrom},
    },
    unicode_normalization::UnicodeNormalization,
};

#[cfg(any(target_os = "linux", test))]
const MAX_DIRECTORY: usize = 4 * 1024 * 1024;
#[cfg(any(target_os = "linux", test))]
const MAX_MEMBERS: usize = 4096;
#[cfg(any(target_os = "linux", test))]
const MAX_NAME: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Regular,
    Directory,
    SymbolicLink,
    Special,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Concern {
    AbsolutePath,
    Traversal,
    UnsafePath,
    UnknownEncoding,
    UnsafeDisplay,
    UnknownType,
    SymbolicLink,
    SpecialFile,
    TypeConflict,
    Encrypted,
    UnknownExtraMetadata,
    UnknownFlags,
    DuplicateName,
    PortableNameCollision,
    PossiblePrefixConflict,
    ImpossibleDeclaredRange,
    OverlappingDeclaredRange,
}

#[derive(Debug, Serialize)]
pub struct Member {
    pub index: usize,
    pub name: Option<String>,
    pub raw_name_hex: Option<String>,
    pub kind_hint: Kind,
    pub declared_compressed_bytes: u64,
    pub declared_uncompressed_bytes: u64,
    pub declared_ratio: Option<f64>,
    pub compression_method: u16,
    pub encrypted_flag: bool,
    pub local_header_offset: u64,
    pub concerns: Vec<Concern>,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub mode: &'static str,
    pub archive_bytes: u64,
    pub directory_bytes: u64,
    pub declared_compressed_bytes: u64,
    pub declared_uncompressed_bytes: u64,
    pub members_with_concerns: usize,
    pub local_headers_checked: bool,
    pub payload_read: bool,
    pub integrity_verified: bool,
    pub extraction_authorized: bool,
    pub members: Vec<Member>,
}

#[cfg(any(target_os = "linux", test))]
fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(any(target_os = "linux", test))]
fn unsupported(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}

#[cfg(any(target_os = "linux", test))]
fn le16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}
#[cfg(any(target_os = "linux", test))]
fn le32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

#[cfg(any(target_os = "linux", test))]
fn flag(concerns: &mut Vec<Concern>, value: Concern) {
    if !concerns.contains(&value) {
        concerns.push(value);
    }
}

#[cfg(any(target_os = "linux", test))]
fn hex(name: &[u8]) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(name.len() * 2);
    for byte in name {
        let _ = write!(result, "{byte:02x}");
    }
    result
}

#[cfg(any(target_os = "linux", test))]
fn displayable(name: &str) -> bool {
    !name.chars().any(|ch| ch.is_control() ||
        matches!(ch,'\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{2028}' | '\u{2029}'))
}

#[cfg(any(target_os = "linux", test))]
fn reserved(component: &str) -> bool {
    let base = component.split('.').next().unwrap_or("");
    matches!(base, "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        || ((base.starts_with("com") || base.starts_with("lpt"))
            && base.len() == 4
            && matches!(base.as_bytes()[3], b'1'..=b'9'))
}

#[cfg(any(target_os = "linux", test))]
fn portable_name(name: &str, concerns: &mut Vec<Concern>) -> Option<String> {
    let replaced = name.replace('\\', "/");
    if replaced.starts_with('/')
        || (replaced.as_bytes().get(1) == Some(&b':')
            && replaced.as_bytes()[0].is_ascii_alphabetic())
    {
        flag(concerns, Concern::AbsolutePath);
    }
    if replaced.split('/').any(|part| part == "..") {
        flag(concerns, Concern::Traversal);
    }
    if name.contains('\\') {
        flag(concerns, Concern::UnsafePath);
    }
    let trimmed = replaced.strip_suffix('/').unwrap_or(&replaced);
    let mut normalized = String::new();
    for part in trimmed.split('/') {
        if part.is_empty()
            || matches!(part, "." | "..")
            || part.ends_with(['.', ' '])
            || part
                .chars()
                .any(|ch| matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        {
            flag(concerns, Concern::UnsafePath);
        }
        let folded: String = part.nfkc().default_case_fold().nfkc().collect();
        let folded = folded.trim_end_matches(['.', ' ']);
        if reserved(folded)
            || folded.is_empty()
            || matches!(folded, "." | "..")
            || folded
                .chars()
                .any(|ch| matches!(ch, '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        {
            flag(concerns, Concern::UnsafePath);
        }
        if !normalized.is_empty() {
            normalized.push('/');
        }
        normalized.push_str(folded);
        if normalized.len() > MAX_NAME * 4 {
            flag(concerns, Concern::UnsafePath);
            return None;
        }
    }
    (!normalized.is_empty()).then_some(normalized)
}

#[cfg(any(target_os = "linux", test))]
fn kind(host: u8, attrs: u32, name: &[u8], concerns: &mut Vec<Concern>) -> Kind {
    let slash = name.ends_with(b"/");
    let dos_directory = attrs & 0x10 != 0;
    let result = match host {
        3 | 19 => match (attrs >> 16) & 0o170000 {
            0o100000 => Kind::Regular,
            0o040000 => Kind::Directory,
            0o120000 => Kind::SymbolicLink,
            0 => Kind::Unknown,
            _ => Kind::Special,
        },
        0 if dos_directory => Kind::Directory,
        // Other host attributes may encode special/reparse data. Never infer
        // regular-file identity solely from a filename or absence of DOS bits.
        _ => Kind::Unknown,
    };
    if (matches!(result, Kind::Regular | Kind::SymbolicLink | Kind::Special)
        && (slash || dos_directory))
        || (result == Kind::Directory && !slash)
    {
        flag(concerns, Concern::TypeConflict);
    }
    match result {
        Kind::Unknown => flag(concerns, Concern::UnknownType),
        Kind::SymbolicLink => flag(concerns, Concern::SymbolicLink),
        Kind::Special => flag(concerns, Concern::SpecialFile),
        _ => {}
    }
    result
}

#[cfg(any(target_os = "linux", test))]
fn check_extra(mut bytes: &[u8], concerns: &mut Vec<Concern>) -> io::Result<()> {
    while !bytes.is_empty() {
        if bytes.len() < 4 {
            return Err(invalid("Malformed ZIP central extra field"));
        }
        let id = le16(bytes, 0);
        let size = usize::from(le16(bytes, 2));
        if id == 1 {
            return Err(unsupported("ZIP64 extra fields are not supported"));
        }
        bytes = bytes
            .get(4 + size..)
            .ok_or_else(|| invalid("Truncated ZIP central extra field"))?;
        // Extra fields may introduce alternative names, Unix links or other
        // data we are intentionally not interpreting. No extraction allowed.
        flag(concerns, Concern::UnknownExtraMetadata);
    }
    Ok(())
}

#[cfg(any(target_os = "linux", test))]
fn inspect_directory(reader: &mut (impl Read + Seek), length: u64) -> io::Result<Report> {
    inspect_directory_raw(reader, length).map(|(report, _)| report)
}

#[cfg(any(target_os = "linux", test))]
fn inspect_directory_raw(
    reader: &mut (impl Read + Seek),
    length: u64,
) -> io::Result<(Report, Vec<u8>)> {
    if length < 22 {
        return Err(invalid("ZIP end record is absent"));
    }
    let end = length - 22;
    reader.seek(SeekFrom::Start(end))?;
    let mut eocd = [0u8; 22];
    reader.read_exact(&mut eocd)?;
    if eocd[..4] != [0x50, 0x4b, 0x05, 0x06] || le16(&eocd, 20) != 0 {
        return Err(unsupported(
            "Only ZIP32 archives with no archive comment or trailing data are supported",
        ));
    }
    if le16(&eocd, 4) != 0 || le16(&eocd, 6) != 0 || le16(&eocd, 8) != le16(&eocd, 10) {
        return Err(unsupported(
            "Split or multi-disk ZIP archives are not supported",
        ));
    }
    let count = usize::from(le16(&eocd, 10));
    let size = le32(&eocd, 12);
    let start = le32(&eocd, 16);
    if count == usize::from(u16::MAX) || size == u32::MAX || start == u32::MAX {
        return Err(unsupported("ZIP64 archives are not supported"));
    }
    if count > MAX_MEMBERS || size as usize > MAX_DIRECTORY {
        return Err(unsupported(
            "ZIP inventory exceeds 4096 members or 4 MiB central metadata",
        ));
    }
    let size =
        usize::try_from(size).map_err(|_| invalid("ZIP directory length cannot be represented"))?;
    let start = u64::from(start);
    if start.checked_add(size as u64) != Some(end)
        || count.checked_mul(46).is_none_or(|minimum| minimum > size)
        || (count == 0 && (size != 0 || start != 0))
    {
        return Err(invalid(
            "ZIP central-directory length, offset or member count is inconsistent",
        ));
    }
    // A fixed, independently capped read. No local headers, entry data,
    // archive comment, password, or decompressor are used.
    reader.seek(SeekFrom::Start(start))?;
    let mut directory = vec![0u8; size];
    reader.read_exact(&mut directory)?;
    let mut report = Report {
        mode: "zip32_central_directory_only",
        archive_bytes: length,
        directory_bytes: size as u64,
        declared_compressed_bytes: 0,
        declared_uncompressed_bytes: 0,
        members_with_concerns: 0,
        local_headers_checked: false,
        payload_read: false,
        integrity_verified: false,
        extraction_authorized: false,
        members: Vec::with_capacity(count),
    };
    let mut raw_names: BTreeMap<Vec<u8>, Vec<usize>> = BTreeMap::new();
    let mut portable_names: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut ranges = Vec::with_capacity(count);
    let mut position = 0usize;
    for index in 0..count {
        let header = directory
            .get(position..position + 46)
            .ok_or_else(|| invalid("Truncated ZIP central header"))?;
        if header[..4] != [0x50, 0x4b, 0x01, 0x02] {
            return Err(invalid("Invalid ZIP central header signature"));
        }
        let flags = le16(header, 8);
        let method = le16(header, 10);
        let compressed = le32(header, 20);
        let uncompressed = le32(header, 24);
        let name_len = usize::from(le16(header, 28));
        let extra_len = usize::from(le16(header, 30));
        let comment_len = usize::from(le16(header, 32));
        let disk = le16(header, 34);
        let attrs = le32(header, 38);
        let offset = le32(header, 42);
        if disk != 0
            || [compressed, uncompressed, offset].contains(&u32::MAX)
            || flags & (1 << 13) != 0
        {
            return Err(unsupported(
                "ZIP64, multi-disk or masked central-directory metadata is not supported",
            ));
        }
        if name_len == 0 || name_len > MAX_NAME {
            return Err(unsupported(
                "ZIP member name is empty or exceeds 1024 bytes",
            ));
        }
        let record = directory
            .get(position + 46..position + 46 + name_len + extra_len + comment_len)
            .ok_or_else(|| invalid("ZIP central entry lengths exceed directory"))?;
        position += 46 + record.len();
        let raw = &record[..name_len];
        let mut concerns = Vec::new();
        check_extra(&record[name_len..name_len + extra_len], &mut concerns)?;
        raw_names.entry(raw.to_vec()).or_default().push(index);
        let decoded = if flags & (1 << 11) != 0 || raw.is_ascii() {
            std::str::from_utf8(raw).ok()
        } else {
            None
        };
        let (name, raw_name_hex) = match decoded {
            Some(name) if displayable(name) => {
                if let Some(key) = portable_name(name, &mut concerns) {
                    portable_names.entry(key).or_default().push(index);
                }
                (Some(name.to_owned()), None)
            }
            Some(_) => {
                flag(&mut concerns, Concern::UnsafeDisplay);
                (None, Some(hex(raw)))
            }
            None => {
                flag(&mut concerns, Concern::UnknownEncoding);
                (None, Some(hex(raw)))
            }
        };
        // Byte-level escape detection still works when text decoding refused.
        if raw.starts_with(b"/")
            || raw.starts_with(b"\\")
            || (raw.get(1) == Some(&b':') && raw[0].is_ascii_alphabetic())
        {
            flag(&mut concerns, Concern::AbsolutePath);
        }
        if raw
            .split(|b| *b == b'/' || *b == b'\\')
            .any(|part| part == b"..")
        {
            flag(&mut concerns, Concern::Traversal);
        }
        if raw.contains(&b'\\') {
            flag(&mut concerns, Concern::UnsafePath);
        }
        let encrypted = flags & ((1 << 0) | (1 << 6)) != 0;
        if encrypted {
            flag(&mut concerns, Concern::Encrypted);
        }
        if flags & !((1 << 0) | (1 << 1) | (1 << 2) | (1 << 3) | (1 << 6) | (1 << 11)) != 0 {
            flag(&mut concerns, Concern::UnknownFlags);
        }
        let kind_hint = kind(header[5], attrs, raw, &mut concerns);
        let (compressed, uncompressed, offset) = (
            u64::from(compressed),
            u64::from(uncompressed),
            u64::from(offset),
        );
        let minimum_end = offset + 30 + compressed;
        if minimum_end > start {
            flag(&mut concerns, Concern::ImpossibleDeclaredRange);
        } else {
            ranges.push((offset, minimum_end, index));
        }
        report.declared_compressed_bytes += compressed;
        report.declared_uncompressed_bytes += uncompressed;
        report.members.push(Member {
            index,
            name,
            raw_name_hex,
            kind_hint,
            declared_compressed_bytes: compressed,
            declared_uncompressed_bytes: uncompressed,
            declared_ratio: (compressed != 0).then(|| uncompressed as f64 / compressed as f64),
            compression_method: method,
            encrypted_flag: encrypted,
            local_header_offset: offset,
            concerns,
        });
    }
    if position != directory.len() {
        return Err(unsupported(
            "Extra central-directory records or inconsistent entry count",
        ));
    }
    if count > 0
        && !report
            .members
            .iter()
            .any(|row| row.local_header_offset == 0)
    {
        return Err(unsupported(
            "Prepended data or nonstandard archive offsets are not supported",
        ));
    }
    for indexes in raw_names.values().filter(|rows| rows.len() > 1) {
        for &index in indexes {
            flag(&mut report.members[index].concerns, Concern::DuplicateName);
        }
    }
    for (key, indexes) in &portable_names {
        if indexes.len() > 1 {
            for &index in indexes {
                flag(
                    &mut report.members[index].concerns,
                    Concern::PortableNameCollision,
                );
            }
        }
        for (pos, _) in key.match_indices('/') {
            if let Some(prefix) = portable_names.get(&key[..pos]) {
                let conflicts = prefix
                    .iter()
                    .filter(|&&i| report.members[i].kind_hint != Kind::Directory)
                    .copied()
                    .collect::<Vec<_>>();
                if !conflicts.is_empty() {
                    for &i in indexes.iter().chain(conflicts.iter()) {
                        flag(
                            &mut report.members[i].concerns,
                            Concern::PossiblePrefixConflict,
                        );
                    }
                }
            }
        }
    }
    ranges.sort_unstable();
    // Mark intersecting minimum declared ranges (local-header length itself
    // remains unknown, so non-overlap is not a validation).
    let mut largest_end: Option<(u64, usize)> = None;
    for (begin, end, index) in ranges {
        if let Some((previous_end, previous_index)) = largest_end
            && begin < previous_end
        {
            flag(
                &mut report.members[index].concerns,
                Concern::OverlappingDeclaredRange,
            );
            flag(
                &mut report.members[previous_index].concerns,
                Concern::OverlappingDeclaredRange,
            );
        }
        if largest_end.is_none_or(|(previous_end, _)| end > previous_end) {
            largest_end = Some((end, index));
        }
    }
    report.members_with_concerns = report
        .members
        .iter()
        .filter(|row| !row.concerns.is_empty())
        .count();
    Ok((report, directory))
}

/// Desktop preview is deliberately limited to explicit indexed .zip files.
pub fn zip_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("zip"))
}

pub fn indexed_preview_available(entry: &crate::scan::Entry) -> bool {
    #[cfg(target_os = "linux")]
    {
        zip_extension(&entry.path) && entry.path.is_absolute() && entry.preview_stamp.is_some()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = entry;
        false
    }
}

/// An ephemeral scan metadata guard, not a content identity or digest.
pub fn inspect_indexed(entry: &crate::scan::Entry) -> io::Result<Report> {
    if !indexed_preview_available(entry) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "A fresh eligible ZIP scan is required",
        ));
    }
    #[cfg(target_os = "linux")]
    {
        inspect_linux(&entry.path, Some(entry))
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Indexed ZIP inspection is Linux only",
        ))
    }
}

#[cfg(target_os = "linux")]
pub fn inspect(path: &Path) -> io::Result<Report> {
    inspect_linux(path, None)
}

#[cfg(target_os = "linux")]
fn inspect_linux(path: &Path, indexed: Option<&crate::scan::Entry>) -> io::Result<Report> {
    with_pinned_linux(path, indexed, |file, length, _, _| {
        inspect_directory(file, length)
    })
}

#[cfg(target_os = "linux")]
fn with_pinned_linux<T>(
    path: &Path,
    indexed: Option<&crate::scan::Entry>,
    operation: impl FnOnce(
        &mut std::fs::File,
        u64,
        &str,
        &dyn Fn(&std::fs::File) -> io::Result<()>,
    ) -> io::Result<T>,
) -> io::Result<T> {
    use rustix::fs::{self, CWD, Mode, OFlags, ResolveFlags};
    use std::{
        fs::File,
        os::{
            fd::AsRawFd,
            unix::{ffi::OsStrExt, fs::MetadataExt},
        },
        path::{Component, PathBuf},
    };
    let absolute: PathBuf = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir()?.join(path)
    };
    if absolute
        .components()
        .any(|part| matches!(part, Component::ParentDir))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Choose an exact archive path without parent traversal",
        ));
    }
    let anchor = || -> io::Result<File> {
        Ok(File::from(fs::openat2(
            CWD,
            &absolute,
            OFlags::PATH | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
        )?))
    };
    let pin = anchor()?;
    let stamp = |file: &File| -> io::Result<_> {
        let info = file.metadata()?;
        let kind = fs::fstatfs(file)?.f_type as u32;
        if !info.is_file()
            || !matches!(
                kind,
                0xef53 | 0x9123_683e | 0x5846_5342 | 0xf2f5_2010 | 0x0102_1994 | 0x794c_7630
            )
        {
            return Err(unsupported(
                "Choose a regular archive on a supported local filesystem",
            ));
        }
        Ok((
            info.dev(),
            info.ino(),
            info.len(),
            info.mode(),
            info.nlink(),
            info.mtime(),
            info.mtime_nsec(),
            info.ctime(),
            info.ctime_nsec(),
        ))
    };
    let before = stamp(&pin)?;
    if let Some(entry) = indexed
        && !crate::file_preview::matches_scan_stamp(entry, &pin.metadata()?)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Current archive metadata differs from the live scan",
        ));
    }
    let fds = fs::open(
        "/proc/self/fd",
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    if fs::fstatfs(&fds)?.f_type != fs::PROC_SUPER_MAGIC {
        return Err(unsupported("Cannot open a pinned archive descriptor"));
    }
    let mut file = File::from(fs::openat(
        &fds,
        pin.as_raw_fd().to_string(),
        OFlags::RDONLY | OFlags::NOATIME | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    if stamp(&file)? != before {
        return Err(invalid("Archive changed before inspection"));
    }
    if let Some(entry) = indexed
        && !crate::file_preview::matches_scan_stamp(entry, &file.metadata()?)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Current archive metadata differs from the live scan",
        ));
    }
    let validate = |file: &File| {
        if stamp(file)? != before || stamp(&anchor()?)? != before {
            return Err(invalid("Archive changed during inspection"));
        }
        Ok(())
    };
    let mut identity = blake3::Hasher::new();
    identity.update(b"pira-archive-descriptor-v1");
    identity.update(&(absolute.as_os_str().as_bytes().len() as u64).to_le_bytes());
    identity.update(absolute.as_os_str().as_bytes());
    identity.update(&serde_json::to_vec(&before).map_err(io::Error::other)?);
    let identity = identity.finalize().to_hex();
    let result = operation(&mut file, before.2, &identity, &validate)?;
    validate(&file)?;
    Ok(result)
}

#[cfg(not(target_os = "linux"))]
pub fn inspect(_: &Path) -> io::Result<Report> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Pinned ZIP metadata inspection is currently available on Linux only",
    ))
}

#[cfg(target_os = "linux")]
mod verification;
#[cfg(target_os = "linux")]
pub use verification::{MAX_COMPRESSED, MAX_UNCOMPRESSED, Verification, verify, verify_indexed};

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    struct Fixture<'a> {
        name: &'a [u8],
        flags: u16,
        mode: u32,
        extra: &'a [u8],
    }
    fn item(name: &[u8]) -> Fixture<'_> {
        Fixture {
            name,
            flags: 1 << 11,
            mode: 0o100644,
            extra: &[],
        }
    }
    fn put16(bytes: &mut Vec<u8>, value: u16) {
        bytes.extend(value.to_le_bytes())
    }
    fn put32(bytes: &mut Vec<u8>, value: u32) {
        bytes.extend(value.to_le_bytes())
    }
    fn zip(members: &[Fixture<'_>]) -> (Vec<u8>, usize) {
        let mut bytes = vec![];
        let mut cd = vec![];
        for member in members {
            let offset = bytes.len() as u32;
            // Valid stored abc entry, CRC32 abc = 0x352441c2.
            bytes.extend(b"PK\x03\x04");
            for value in [20, member.flags, 0, 0, 0] {
                put16(&mut bytes, value);
            }
            for value in [0x352441c2, 3, 3] {
                put32(&mut bytes, value);
            }
            put16(&mut bytes, member.name.len() as u16);
            put16(&mut bytes, 0);
            bytes.extend(member.name);
            bytes.extend(b"abc");
            cd.extend(b"PK\x01\x02");
            for value in [0x0314, 20, member.flags, 0, 0, 0] {
                put16(&mut cd, value);
            }
            for value in [0x352441c2, 3, 3] {
                put32(&mut cd, value);
            }
            for value in [member.name.len() as u16, member.extra.len() as u16, 0, 0, 0] {
                put16(&mut cd, value);
            }
            put32(&mut cd, member.mode << 16);
            put32(&mut cd, offset);
            cd.extend(member.name);
            cd.extend(member.extra);
        }
        let start = bytes.len();
        let size = cd.len();
        bytes.extend(cd);
        bytes.extend(b"PK\x05\x06");
        for value in [0, 0, members.len() as u16, members.len() as u16] {
            put16(&mut bytes, value);
        }
        put32(&mut bytes, size as u32);
        put32(&mut bytes, start as u32);
        put16(&mut bytes, 0);
        (bytes, start)
    }

    struct Guarded {
        cursor: Cursor<Vec<u8>>,
        start: u64,
        read: usize,
    }
    impl Read for Guarded {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            assert!(
                self.cursor.position() >= self.start,
                "attempted payload or local header read"
            );
            let count = self.cursor.read(buffer)?;
            self.read += count;
            Ok(count)
        }
    }
    impl Seek for Guarded {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            let offset = self.cursor.seek(position)?;
            assert!(
                offset >= self.start,
                "attempted payload or local header seek"
            );
            Ok(offset)
        }
    }

    #[test]
    fn reads_only_exact_declared_metadata_and_not_member_content() {
        let (bytes, start) = zip(&[item("گزارش.txt".as_bytes()), item(b"folder/file.txt")]);
        let len = bytes.len();
        let mut reader = Guarded {
            cursor: Cursor::new(bytes),
            start: start as u64,
            read: 0,
        };
        let result = inspect_directory(&mut reader, len as u64).unwrap();
        assert_eq!(reader.read, len - start);
        assert_eq!(result.members.len(), 2);
        assert_eq!(result.members[0].name.as_deref(), Some("گزارش.txt"));
        assert_eq!(result.declared_compressed_bytes, 6);
        assert_eq!(result.declared_uncompressed_bytes, 6);
        assert_eq!(result.members[0].declared_ratio, Some(1.0));
        assert!(
            !result.integrity_verified
                && !result.extraction_authorized
                && !result.local_headers_checked
                && !result.payload_read
        );
        assert_eq!(result.members_with_concerns, 0);
        let (empty, _) = zip(&[]);
        assert!(
            inspect_directory(&mut Cursor::new(&empty), empty.len() as u64)
                .unwrap()
                .members
                .is_empty()
        );
    }

    #[test]
    fn flags_traversal_absolute_links_special_collisions_and_unknowns_without_content_reads() {
        let fixtures = [
            item(b"../escape"),
            item(b"C:drive"),
            item(b"\\\\host\\path"),
            item(b"CON.txt"),
            Fixture {
                mode: 0o120777,
                ..item(b"symlink")
            },
            Fixture {
                mode: 0o010600,
                ..item(b"pipe")
            },
            item(b"same"),
            item(b"same"),
            item(b"SAME"),
            item(b"same/child"),
            Fixture {
                flags: 0,
                ..item(b"legacy-\xff")
            },
            item("x\u{202e}txt".as_bytes()),
            Fixture {
                flags: 1 | (1 << 11),
                ..item(b"encrypted")
            },
            Fixture {
                extra: &[0x75, 0x70, 1, 0, 0],
                ..item(b"extra")
            },
            Fixture {
                mode: 0,
                ..item(b"unknown")
            },
        ];
        let (bytes, start) = zip(&fixtures);
        let len = bytes.len();
        let mut reader = Guarded {
            cursor: Cursor::new(bytes),
            start: start as u64,
            read: 0,
        };
        let report = inspect_directory(&mut reader, len as u64).unwrap();
        let flagged = |i: usize, c| report.members[i].concerns.contains(&c);
        assert!(flagged(0, Concern::Traversal));
        assert!(flagged(1, Concern::AbsolutePath));
        assert!(flagged(2, Concern::AbsolutePath));
        assert!(flagged(3, Concern::UnsafePath));
        assert!(flagged(4, Concern::SymbolicLink));
        assert!(flagged(5, Concern::SpecialFile));
        assert!(
            flagged(6, Concern::DuplicateName)
                && flagged(7, Concern::DuplicateName)
                && flagged(8, Concern::PortableNameCollision)
        );
        assert!(
            flagged(6, Concern::PossiblePrefixConflict)
                && flagged(9, Concern::PossiblePrefixConflict)
        );
        assert!(flagged(10, Concern::UnknownEncoding) && report.members[10].name.is_none());
        assert!(flagged(11, Concern::UnsafeDisplay) && report.members[11].raw_name_hex.is_some());
        assert!(flagged(12, Concern::Encrypted));
        assert!(flagged(13, Concern::UnknownExtraMetadata));
        assert!(flagged(14, Concern::UnknownType));
        assert_eq!(reader.read, len - start);
    }

    #[test]
    fn refuses_malformed_bounded_and_unsupported_formats() {
        let (valid, start) = zip(&[item(b"ok")]);
        let len = valid.len();
        let inspect = |bytes: Vec<u8>| {
            let length = bytes.len() as u64;
            inspect_directory(&mut Cursor::new(bytes), length)
        };
        let mut invalid = valid.clone();
        invalid[len - 2] = 1;
        assert!(inspect(invalid).is_err());
        let mut split = valid.clone();
        split[len - 18] = 1;
        assert!(inspect(split).is_err());
        let mut zip64 = valid.clone();
        zip64[len - 10..len - 6].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(inspect(zip64).is_err());
        let mut too_many = valid.clone();
        too_many[len - 14..len - 12].copy_from_slice(&(MAX_MEMBERS as u16 + 1).to_le_bytes());
        too_many[len - 12..len - 10].copy_from_slice(&(MAX_MEMBERS as u16 + 1).to_le_bytes());
        assert_eq!(
            inspect(too_many).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
        let mut too_large = valid.clone();
        too_large[len - 10..len - 6].copy_from_slice(&(MAX_DIRECTORY as u32 + 1).to_le_bytes());
        assert_eq!(
            inspect(too_large).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
        let mut malformed = valid.clone();
        malformed[start + 28..start + 30].copy_from_slice(&500u16.to_le_bytes());
        assert!(inspect(malformed).is_err());
        let mut broken = valid.clone();
        broken[start] = 0;
        assert!(inspect(broken).is_err());
        let (zip64_extra, _) = zip(&[Fixture {
            extra: &[1, 0, 0, 0],
            ..item(b"zip64")
        }]);
        assert_eq!(
            inspect(zip64_extra).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
        let (bad_extra, _) = zip(&[Fixture {
            extra: &[0x75, 0x70, 2, 0, 1],
            ..item(b"malformed")
        }]);
        assert!(inspect(bad_extra).is_err());
        let (long, _) = zip(&[item(&vec![b'a'; MAX_NAME + 1])]);
        assert_eq!(
            inspect(long).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
        let mut impossible = valid.clone();
        impossible[start + 20..start + 24].copy_from_slice(&u32::MAX.wrapping_sub(1).to_le_bytes());
        assert!(
            inspect(impossible).unwrap().members[0]
                .concerns
                .contains(&Concern::ImpossibleDeclaredRange)
        );
        let (mut overlap, offset) = zip(&[item(b"a"), item(b"b")]);
        overlap[offset + 47 + 42..offset + 47 + 46].copy_from_slice(&0u32.to_le_bytes());
        let report = inspect(overlap).unwrap();
        assert!(
            report
                .members
                .iter()
                .all(|entry| entry.concerns.contains(&Concern::OverlappingDeclaredRange))
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn indexed_zip_metadata_requires_current_scan_stamp_before_any_parser_read() {
        use std::{fs, sync::atomic::AtomicBool, time::UNIX_EPOCH};
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("ARCHIVE.ZIP");
        let (bytes, _) = zip(&[item(b"original.txt")]);
        fs::write(&archive, &bytes).unwrap();
        let scan = crate::scan::scan(
            dir.path(),
            &crate::scan::ScanOptions::default(),
            &AtomicBool::new(false),
        )
        .unwrap();
        let entry = scan
            .files
            .iter()
            .find(|entry| entry.path == archive)
            .unwrap();
        assert!(indexed_preview_available(entry));
        assert_eq!(
            inspect_indexed(entry).unwrap().members[0].name.as_deref(),
            Some("original.txt")
        );
        let cancel = AtomicBool::new(false);
        let review = verify_indexed(entry, 0, None, &cancel).unwrap();
        assert!(!review.payload_read && review.member_verified.is_none());
        assert_eq!(review.name, "original.txt");
        let verified = verify_indexed(entry, 0, Some(&review.approval), &cancel).unwrap();
        assert_eq!(verified.member_verified, Some(true));
        assert_eq!(
            verify_indexed(entry, 0, Some(&review.approval), &AtomicBool::new(true))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        // The guard is intentionally transient, not a catalog identity.
        let stored: crate::scan::Entry =
            serde_json::from_value(serde_json::to_value(entry).unwrap()).unwrap();
        assert!(!indexed_preview_available(&stored));
        assert_eq!(
            inspect_indexed(&stored).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(
            verify_indexed(&stored, 0, None, &cancel)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
        // A replacement of the same byte length with a restored modification
        // timestamp still differs in inode and ctime. Its malformed bytes
        // must not reach the archive parser (which would return a different error).
        let modified = fs::metadata(&archive).unwrap().modified().unwrap();
        let replacement = dir.path().join("replacement");
        fs::write(&replacement, vec![0u8; bytes.len()]).unwrap();
        fs::File::open(&replacement)
            .unwrap()
            .set_times(
                fs::FileTimes::new()
                    .set_modified(modified)
                    .set_accessed(UNIX_EPOCH),
            )
            .unwrap();
        fs::rename(&replacement, &archive).unwrap();
        assert_eq!(
            inspect_indexed(entry).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        for approval in [None, Some(review.approval.as_str())] {
            assert_eq!(
                verify_indexed(entry, 0, approval, &cancel)
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::InvalidInput
            );
        }
        assert_eq!(
            fs::metadata(&archive).unwrap().accessed().unwrap(),
            UNIX_EPOCH
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn native_pinned_inspection_keeps_fixture_bytes_and_metadata_and_refuses_links() {
        use std::{
            fs,
            os::unix::fs::{MetadataExt, symlink},
        };
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("plain.zip");
        let (bytes, _) = zip(&[item(b"abc.txt")]);
        fs::write(&archive, &bytes).unwrap();
        let file = fs::File::open(&archive).unwrap();
        file.set_times(fs::FileTimes::new().set_accessed(std::time::UNIX_EPOCH))
            .unwrap();
        let stamp = |m: fs::Metadata| {
            (
                m.dev(),
                m.ino(),
                m.mode(),
                m.nlink(),
                m.len(),
                m.atime(),
                m.atime_nsec(),
                m.mtime(),
                m.mtime_nsec(),
                m.ctime(),
                m.ctime_nsec(),
            )
        };
        let before = stamp(file.metadata().unwrap());
        assert_eq!(inspect(&archive).unwrap().members.len(), 1);
        assert_eq!(stamp(file.metadata().unwrap()), before);
        let link = dir.path().join("link.zip");
        symlink(&archive, &link).unwrap();
        assert!(inspect(&link).is_err());
        let linked_parent = dir.path().join("linked-parent");
        symlink(dir.path(), &linked_parent).unwrap();
        assert!(inspect(&linked_parent.join("plain.zip")).is_err());
        let fifo = dir.path().join("fifo.zip");
        rustix::fs::mkfifoat(
            rustix::fs::CWD,
            &fifo,
            rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        )
        .unwrap();
        assert!(inspect(&fifo).is_err());
        assert_eq!(stamp(file.metadata().unwrap()), before);
        assert_eq!(fs::read(&archive).unwrap(), bytes);
    }
}
