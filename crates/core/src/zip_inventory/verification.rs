//! Explicit single-member verification. No extraction or file writes.
//! PKWARE APPNOTE 4.3/4.4: local and central records, method 0/8, CRC32.
use super::{Kind, Report, inspect_directory_raw, invalid, le16, le32, unsupported};
use serde::Serialize;
use std::{
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

pub const MAX_COMPRESSED: u64 = 64 * 1024 * 1024;
pub const MAX_UNCOMPRESSED: u64 = 128 * 1024 * 1024;
const CHUNK: usize = 64 * 1024;

#[derive(Debug, Serialize)]
pub struct Verification {
    pub mode: &'static str,
    pub member_index: usize,
    pub name: String,
    pub compression_method: u16,
    pub declared_compressed_bytes: u64,
    pub declared_uncompressed_bytes: u64,
    pub declared_crc32: String,
    pub approval: String,
    pub local_headers_checked: bool,
    pub payload_read: bool,
    pub actual_uncompressed_bytes: Option<u64>,
    pub actual_crc32: Option<String>,
    pub member_verified: Option<bool>,
    pub archive_integrity_verified: bool,
    pub extraction_authorized: bool,
}

struct Local<'a> {
    central: &'a [u8],
    name: &'a [u8],
}

struct Reviewed {
    report: Verification,
    data_offset: u64,
    crc: u32,
}

fn review(
    reader: &mut (impl Read + Seek),
    length: u64,
    identity: &str,
    member_index: usize,
) -> io::Result<Reviewed> {
    let (report, directory) = inspect_directory_raw(reader, length)?;
    let selected = report
        .members
        .get(member_index)
        .ok_or_else(|| invalid("Choose a valid zero-based member index from archive-inspect"))?;
    if selected.kind_hint != Kind::Regular
        || selected.declared_compressed_bytes > MAX_COMPRESSED
        || selected.declared_uncompressed_bytes > MAX_UNCOMPRESSED
    {
        return Err(unsupported(
            "Choose a regular member within 64 MiB compressed and 128 MiB uncompressed",
        ));
    }
    if report.members_with_concerns != 0 {
        return Err(unsupported(
            "Verification requires unambiguous central metadata for every archive member",
        ));
    }
    // Central data has already been strictly checked; independently collect
    // exact local counterparts, then require a contiguous sequence from byte 0.
    // This proves local ranges cannot overlap or lead into the central directory.
    let mut records = Vec::with_capacity(report.members.len());
    let mut position = 0;
    for member in &report.members {
        let fields = directory
            .get(position..position + 46)
            .ok_or_else(|| invalid("Truncated central record"))?;
        let flags = le16(fields, 8);
        let method = member.compression_method;
        let name_length = usize::from(le16(fields, 28));
        let allowed_flags = (1 << 11) | if method == 8 { (1 << 1) | (1 << 2) } else { 0 };
        // Reject descriptors, encryption, ZIP64, comments and unknown versions,
        // including on non-selected entries; otherwise their exact local range
        // cannot be proven by this deliberately narrow verifier.
        if !matches!(method, 0 | 8)
            || flags & !allowed_flags != 0
            || !matches!(le16(fields, 6), 10..=20)
            || le16(fields, 30) != 0
            || le16(fields, 32) != 0
            || !matches!(member.kind_hint, Kind::Regular | Kind::Directory)
            || (method == 0
                && member.declared_compressed_bytes != member.declared_uncompressed_bytes)
            || (member.kind_hint == Kind::Directory
                && (method != 0 || member.declared_compressed_bytes != 0 || le32(fields, 16) != 0))
        {
            return Err(unsupported(
                "Only plain stored/deflate ZIP32 records without extras, descriptors or comments can be verified",
            ));
        }
        position += 46;
        let name = directory
            .get(position..position + name_length)
            .ok_or_else(|| invalid("Truncated central member name"))?;
        position += name_length;
        records.push(Local {
            central: fields,
            name,
        });
    }
    if position != directory.len() {
        return Err(invalid("Unexpected central record tail"));
    }
    let (data_offset, crc) = local_ranges(reader, &report, &records, member_index)?;
    let mut approval = blake3::Hasher::new();
    approval.update(b"pira-zip-member-review-v1");
    approval.update(identity.as_bytes());
    approval.update(&(member_index as u64).to_le_bytes());
    approval.update(blake3::hash(&directory).as_bytes());
    let approval = approval.finalize().to_hex().to_string();
    Ok(Reviewed {
        report: Verification {
            mode: "zip32_single_member_review",
            member_index,
            name: selected
                .name
                .clone()
                .ok_or_else(|| invalid("Member name is unavailable"))?,
            compression_method: selected.compression_method,
            declared_compressed_bytes: selected.declared_compressed_bytes,
            declared_uncompressed_bytes: selected.declared_uncompressed_bytes,
            declared_crc32: format!("{crc:08x}"),
            approval,
            local_headers_checked: true,
            payload_read: false,
            actual_uncompressed_bytes: None,
            actual_crc32: None,
            member_verified: None,
            archive_integrity_verified: false,
            extraction_authorized: false,
        },
        data_offset,
        crc,
    })
}

fn local_ranges(
    reader: &mut (impl Read + Seek),
    report: &Report,
    records: &[Local<'_>],
    member_index: usize,
) -> io::Result<(u64, u32)> {
    let central_start = report.archive_bytes - 22 - report.directory_bytes;
    let mut order: Vec<usize> = (0..report.members.len()).collect();
    order.sort_unstable_by_key(|&index| report.members[index].local_header_offset);
    let mut cursor = 0u64;
    let mut selected = None;
    for index in order {
        let member = &report.members[index];
        let metadata = &records[index];
        if member.local_header_offset != cursor {
            return Err(invalid(
                "ZIP local records are overlapping, out of range or contain gaps",
            ));
        }
        let data_offset = cursor
            .checked_add(30 + metadata.name.len() as u64)
            .ok_or_else(|| invalid("ZIP local offset overflow"))?;
        let end = data_offset
            .checked_add(member.declared_compressed_bytes)
            .ok_or_else(|| invalid("ZIP payload offset overflow"))?;
        if end > central_start {
            return Err(invalid("ZIP payload crosses central-directory boundary"));
        }
        reader.seek(SeekFrom::Start(cursor))?;
        let mut local = [0u8; 30];
        reader.read_exact(&mut local)?;
        // Exact version, flags, method, time/date, CRC and both lengths.
        if local[..4] != *b"PK\x03\x04"
            || local[4..26] != metadata.central[6..28]
            || usize::from(le16(&local, 26)) != metadata.name.len()
            || le16(&local, 28) != 0
        {
            return Err(invalid("ZIP local header differs from its central record"));
        }
        let mut name = vec![0u8; metadata.name.len()];
        reader.read_exact(&mut name)?;
        if name != metadata.name {
            return Err(invalid("ZIP local name differs from its central record"));
        }
        if index == member_index {
            selected = Some((data_offset, le32(metadata.central, 16)));
        }
        // Seek over every non-selected payload; review never reads any of them.
        cursor = end;
    }
    if cursor != central_start {
        return Err(invalid(
            "ZIP local extents do not exactly cover the declared data area",
        ));
    }
    selected.ok_or_else(|| invalid("Selected member local range missing"))
}

fn check_cancel(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "ZIP member verification stopped",
        ));
    }
    Ok(())
}

// read_exact deliberately retries Interrupted; do not return Interrupted
// here or a cancelled read could spin. The outer request normalizes this
// to Interrupted after the operation returns.
struct CancelReader<'a, R> {
    inner: &'a mut R,
    cancel: &'a AtomicBool,
}
impl<R: Read> Read for CancelReader<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::other("ZIP member verification stopped"));
        }
        self.inner.read(buffer)
    }
}
impl<R: Seek> Seek for CancelReader<'_, R> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::other("ZIP member verification stopped"));
        }
        self.inner.seek(position)
    }
}

#[cfg(test)]
fn payload(reader: &mut (impl Read + Seek), reviewed: &mut Reviewed) -> io::Result<()> {
    payload_cancellable(reader, reviewed, &AtomicBool::new(false))
}

fn payload_cancellable(
    reader: &mut (impl Read + Seek),
    reviewed: &mut Reviewed,
    cancel: &AtomicBool,
) -> io::Result<()> {
    check_cancel(cancel)?;
    let report = &mut reviewed.report;
    reader.seek(SeekFrom::Start(reviewed.data_offset))?;
    let (actual_bytes, crc) = match report.compression_method {
        0 => stored(reader, report.declared_compressed_bytes, cancel)?,
        8 => deflate(
            reader,
            report.declared_compressed_bytes,
            report.declared_uncompressed_bytes,
            cancel,
        )?,
        _ => return Err(unsupported("Unsupported compression method")),
    };
    check_cancel(cancel)?;
    report.mode = "zip32_single_member_crc32";
    report.payload_read = report.declared_compressed_bytes != 0;
    report.actual_uncompressed_bytes = Some(actual_bytes);
    report.actual_crc32 = Some(format!("{crc:08x}"));
    report.member_verified =
        Some(actual_bytes == report.declared_uncompressed_bytes && crc == reviewed.crc);
    Ok(())
}

fn stored(reader: &mut impl Read, bytes: u64, cancel: &AtomicBool) -> io::Result<(u64, u32)> {
    let mut buffer = [0u8; CHUNK];
    let mut crc = crc32fast::Hasher::new();
    let mut remaining = bytes;
    while remaining > 0 {
        check_cancel(cancel)?;
        let count = remaining.min(CHUNK as u64) as usize;
        reader.read_exact(&mut buffer[..count])?;
        crc.update(&buffer[..count]);
        remaining -= count as u64;
    }
    Ok((bytes, crc.finalize()))
}

fn deflate(
    reader: &mut impl Read,
    compressed: u64,
    declared: u64,
    cancel: &AtomicBool,
) -> io::Result<(u64, u32)> {
    use flate2::{Decompress, FlushDecompress, Status};
    let mut decoder = Decompress::new(false); // raw deflate; ZIP supplies CRC
    let mut crc = crc32fast::Hasher::new();
    let mut input = [0u8; CHUNK];
    let mut output = [0u8; CHUNK];
    let mut remaining = compressed;
    let (mut at, mut available) = (0, 0);
    loop {
        check_cancel(cancel)?;
        if at == available && remaining > 0 {
            available = remaining.min(CHUNK as u64) as usize;
            reader.read_exact(&mut input[..available])?;
            remaining -= available as u64;
            at = 0;
        }
        let (before_in, before_out) = (decoder.total_in(), decoder.total_out());
        let status = decoder
            .decompress(&input[at..available], &mut output, FlushDecompress::None)
            .map_err(|_| invalid("Invalid raw deflate stream"))?;
        let used = usize::try_from(decoder.total_in() - before_in)
            .map_err(|_| invalid("Invalid deflate input count"))?;
        let produced = usize::try_from(decoder.total_out() - before_out)
            .map_err(|_| invalid("Invalid deflate output count"))?;
        if used > available - at
            || produced > output.len()
            || decoder.total_out() > declared
            || decoder.total_out() > MAX_UNCOMPRESSED
        {
            return Err(invalid("Deflate output exceeds its reviewed size or bound"));
        }
        at += used;
        crc.update(&output[..produced]);
        if status == Status::StreamEnd {
            if remaining != 0 || at != available || decoder.total_in() != compressed {
                return Err(invalid("Trailing data after reviewed deflate stream"));
            }
            return Ok((decoder.total_out(), crc.finalize()));
        }
        if used == 0 && produced == 0 {
            return Err(invalid("Truncated or non-progressing deflate stream"));
        }
    }
}

pub fn verify(
    path: &Path,
    member_index: usize,
    approval: Option<&str>,
) -> io::Result<Verification> {
    verify_bound(path, None, member_index, approval, &AtomicBool::new(false))
}

/// Desktop-only scan guard applies before reading any archive bytes, for
/// BOTH metadata review and approved payload verification.
pub fn verify_indexed(
    entry: &crate::scan::Entry,
    member_index: usize,
    approval: Option<&str>,
    cancel: &AtomicBool,
) -> io::Result<Verification> {
    if !super::indexed_preview_available(entry) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "A fresh eligible ZIP scan is required",
        ));
    }
    verify_bound(&entry.path, Some(entry), member_index, approval, cancel)
}

fn verify_bound(
    path: &Path,
    indexed: Option<&crate::scan::Entry>,
    member_index: usize,
    approval: Option<&str>,
    cancel: &AtomicBool,
) -> io::Result<Verification> {
    check_cancel(cancel)?;
    super::with_pinned_linux(path, indexed, |file, length, identity, validate| {
        let result = review(
            &mut CancelReader {
                inner: file,
                cancel,
            },
            length,
            identity,
            member_index,
        );
        check_cancel(cancel)?;
        let mut reviewed = result?;
        if let Some(approval) = approval {
            if approval != reviewed.report.approval {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Archive or selected member changed; review again",
                ));
            }
            validate(file)?;
            check_cancel(cancel)?;
            let result = payload_cancellable(
                &mut CancelReader {
                    inner: file,
                    cancel,
                },
                &mut reviewed,
                cancel,
            );
            check_cancel(cancel)?;
            result?;
        }
        check_cancel(cancel)?;
        Ok(reviewed.report)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::DeflateEncoder};
    use std::io::{Cursor, Write};

    struct Record<'a> {
        name: &'a [u8],
        method: u16,
        flags: u16,
        mode: u32,
        payload: Vec<u8>,
        size: u32,
        crc: u32,
    }
    fn record<'a>(name: &'a [u8], bytes: &[u8], method: u16) -> Record<'a> {
        let payload = if method == 8 {
            let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(bytes).unwrap();
            encoder.finish().unwrap()
        } else {
            bytes.to_vec()
        };
        Record {
            name,
            method,
            flags: 1 << 11,
            mode: 0o100644,
            payload,
            size: bytes.len() as u32,
            crc: crc32fast::hash(bytes),
        }
    }

    fn zip(records: &[Record<'_>]) -> (Vec<u8>, usize, Vec<std::ops::Range<u64>>) {
        fn put16(data: &mut Vec<u8>, n: u16) {
            data.extend(n.to_le_bytes());
        }
        fn put32(data: &mut Vec<u8>, n: u32) {
            data.extend(n.to_le_bytes());
        }
        let mut data = Vec::new();
        let mut directory = Vec::new();
        let mut ranges = Vec::new();
        for row in records {
            let local_offset = data.len() as u32;
            data.extend(b"PK\x03\x04");
            for n in [20, row.flags, row.method, 0, 0] {
                put16(&mut data, n);
            }
            for n in [row.crc, row.payload.len() as u32, row.size] {
                put32(&mut data, n);
            }
            put16(&mut data, row.name.len() as u16);
            put16(&mut data, 0);
            data.extend(row.name);
            let start = data.len() as u64;
            data.extend(&row.payload);
            ranges.push(start..data.len() as u64);
            directory.extend(b"PK\x01\x02");
            for n in [0x0314, 20, row.flags, row.method, 0, 0] {
                put16(&mut directory, n);
            }
            for n in [row.crc, row.payload.len() as u32, row.size] {
                put32(&mut directory, n);
            }
            for n in [row.name.len() as u16, 0, 0, 0, 0] {
                put16(&mut directory, n);
            }
            put32(&mut directory, row.mode << 16);
            put32(&mut directory, local_offset);
            directory.extend(row.name);
        }
        let start = data.len();
        data.extend(&directory);
        data.extend(b"PK\x05\x06");
        for n in [0, 0, records.len() as u16, records.len() as u16] {
            put16(&mut data, n);
        }
        put32(&mut data, directory.len() as u32);
        put32(&mut data, start as u32);
        put16(&mut data, 0);
        (data, start, ranges)
    }

    struct Guarded {
        cursor: Cursor<Vec<u8>>,
        forbidden: Vec<std::ops::Range<u64>>,
    }
    impl Read for Guarded {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            let start = self.cursor.position();
            let end = start + bytes.len() as u64;
            assert!(
                self.forbidden.iter().all(|range| range.start == range.end
                    || start >= range.end
                    || end <= range.start),
                "read outside approved metadata/payload range: {start}..{end}"
            );
            self.cursor.read(bytes)
        }
    }
    impl Seek for Guarded {
        fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
            self.cursor.seek(pos)
        }
    }
    fn guarded(bytes: Vec<u8>, forbidden: Vec<std::ops::Range<u64>>) -> Guarded {
        Guarded {
            cursor: Cursor::new(bytes),
            forbidden,
        }
    }

    #[test]
    fn review_metadata_only_and_verify_only_exact_selected_member() {
        let content: Vec<u8> = (0..150_000u32)
            .map(|n| ((n.wrapping_mul(13) ^ n.rotate_left(9)) % 251) as u8)
            .collect();
        let records = [
            record(b"stored.txt", b"abc", 0),
            record("گزارش.txt".as_bytes(), &content, 8),
        ];
        let (bytes, _, ranges) = zip(&records);
        let length = bytes.len() as u64;
        let mut reader = guarded(bytes, ranges.clone());
        let mut first = review(&mut reader, length, "identity", 0).unwrap();
        assert!(!first.report.payload_read && first.report.member_verified.is_none());
        let mut second = review(&mut reader, length, "identity", 1).unwrap();
        assert_eq!(second.report.name, "گزارش.txt");
        assert_ne!(first.report.approval, second.report.approval);
        reader.forbidden = vec![ranges[1].clone()];
        payload(&mut reader, &mut first).unwrap();
        assert_eq!(first.report.member_verified, Some(true));
        assert_eq!(first.report.actual_crc32.as_deref(), Some("352441c2"));
        reader.forbidden = vec![ranges[0].clone()];
        payload(&mut reader, &mut second).unwrap();
        assert_eq!(second.report.member_verified, Some(true));
        assert_eq!(
            second.report.actual_uncompressed_bytes,
            Some(content.len() as u64)
        );
        assert!(!second.report.archive_integrity_verified && !second.report.extraction_authorized);
    }

    #[test]
    fn deflate_bounds_stream_end_and_crc_mismatch() {
        let data = vec![b'x'; 150_000];
        let mut row = record(b"x", &data, 8);
        row.crc ^= 1;
        let (bytes, _, _) = zip(&[row]);
        let length = bytes.len() as u64;
        let mut reader = Cursor::new(bytes);
        let mut result = review(&mut reader, length, "identity", 0).unwrap();
        payload(&mut reader, &mut result).unwrap();
        assert_eq!(result.report.member_verified, Some(false));
        let mut row = record(b"x", &data, 8);
        row.size += 1; // shorter than declared: completed negative, not success
        let (bytes, _, _) = zip(&[row]);
        let length = bytes.len() as u64;
        let mut reader = Cursor::new(bytes);
        let mut result = review(&mut reader, length, "identity", 0).unwrap();
        payload(&mut reader, &mut result).unwrap();
        assert_eq!(result.report.member_verified, Some(false));
        let mut row = record(b"x", &data, 8);
        row.payload.push(0); // valid stream plus trailing input
        let (bytes, _, _) = zip(&[row]);
        let mut reader = Cursor::new(bytes);
        let length = reader.get_ref().len() as u64;
        let mut result = review(&mut reader, length, "identity", 0).unwrap();
        assert!(payload(&mut reader, &mut result).is_err());
        let mut row = record(b"x", &data, 8);
        row.payload.pop(); // truncated end of stream
        let (bytes, _, _) = zip(&[row]);
        let mut reader = Cursor::new(bytes);
        let length = reader.get_ref().len() as u64;
        let mut result = review(&mut reader, length, "identity", 0).unwrap();
        assert!(payload(&mut reader, &mut result).is_err());
        let mut row = record(b"x", &data, 8);
        row.size = 1; // tiny declared output, large expansion
        let (bytes, _, _) = zip(&[row]);
        let mut reader = Cursor::new(bytes);
        let length = reader.get_ref().len() as u64;
        let mut result = review(&mut reader, length, "identity", 0).unwrap();
        assert!(payload(&mut reader, &mut result).is_err());
        let mut row = record(b"x", &data, 8);
        row.size = MAX_UNCOMPRESSED as u32 + 1;
        let (bytes, _, ranges) = zip(&[row]);
        let length = bytes.len() as u64;
        assert!(review(&mut guarded(bytes, ranges), length, "identity", 0).is_err());
    }

    #[test]
    fn ambiguous_or_mismatching_metadata_refused_without_reading_payload() {
        let (mut bytes, _, ranges) = zip(&[record(b"x", b"abc", 0)]);
        bytes[30] = b'y'; // exact local name mismatch
        let length = bytes.len() as u64;
        assert!(review(&mut guarded(bytes, ranges), length, "identity", 0).is_err());
        let (mut bytes, _, ranges) = zip(&[record(b"x", b"abc", 0)]);
        bytes[14] ^= 1; // local CRC mismatch
        let length = bytes.len() as u64;
        assert!(review(&mut guarded(bytes, ranges), length, "identity", 0).is_err());
        for name in [b"../x".as_slice(), b"dup"] {
            let (bytes, _, ranges) = zip(&[record(name, b"abc", 0), record(b"dup", b"xyz", 0)]);
            let length = bytes.len() as u64;
            assert!(review(&mut guarded(bytes, ranges), length, "identity", 1).is_err());
        }
        for flag in [1, 1 << 3, 1 << 5] {
            let mut row = record(b"x", b"abc", 0);
            row.flags |= flag;
            let (bytes, _, ranges) = zip(&[row]);
            let length = bytes.len() as u64;
            assert!(review(&mut guarded(bytes, ranges), length, "identity", 0).is_err());
        }
        let mut link = record(b"x", b"abc", 0);
        link.mode = 0o120777;
        let (bytes, _, ranges) = zip(&[link]);
        let length = bytes.len() as u64;
        assert!(review(&mut guarded(bytes, ranges), length, "identity", 0).is_err());
        let (mut bytes, directory, ranges) =
            zip(&[record(b"x", b"abc", 0), record(b"y", b"xyz", 0)]);
        // Central second local offset into first name (declared extents would overlap).
        bytes[directory + 47 + 42..directory + 47 + 46].copy_from_slice(&30u32.to_le_bytes());
        let length = bytes.len() as u64;
        assert!(review(&mut guarded(bytes, ranges), length, "identity", 1).is_err());
    }

    #[test]
    fn empty_and_large_incompressible_streams_use_bounded_input_chunks() {
        let empty = record(b"empty", b"", 8);
        let mut random = Vec::with_capacity(200_000);
        let mut x = 0x12345678u32;
        for _ in 0..200_000 {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            random.push(x as u8);
        }
        let large = record(b"large", &random, 8);
        assert!(large.payload.len() > CHUNK);
        let (bytes, _, _) = zip(&[empty, large]);
        let length = bytes.len() as u64;
        let mut reader = Cursor::new(bytes);
        for i in 0..2 {
            let mut result = review(&mut reader, length, "id", i).unwrap();
            payload(&mut reader, &mut result).unwrap();
            assert_eq!(result.report.member_verified, Some(true));
        }
    }

    #[test]
    fn pinned_review_approval_stale_and_atime_unchanged() {
        use std::{
            fs::{self, FileTimes},
            os::unix::fs::MetadataExt,
            time::{Duration, UNIX_EPOCH},
        };
        let temporary = tempfile::tempdir().unwrap();
        let path = temporary.path().join("synthetic.zip");
        let (bytes, _, _) = zip(&[record(b"sample", b"abc", 0)]);
        fs::write(&path, &bytes).unwrap();
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_times(FileTimes::new().set_accessed(UNIX_EPOCH + Duration::from_secs(1_000_000)))
            .unwrap();
        let stamp = |path: &Path| {
            let m = fs::metadata(path).unwrap();
            (
                m.dev(),
                m.ino(),
                m.mode(),
                m.len(),
                m.atime(),
                m.atime_nsec(),
                m.mtime(),
                m.mtime_nsec(),
                m.ctime(),
                m.ctime_nsec(),
            )
        };
        let before = stamp(&path);
        let reviewed = verify(&path, 0, None).unwrap();
        assert!(!reviewed.payload_read);
        assert_eq!(stamp(&path), before);
        let verified = verify(&path, 0, Some(&reviewed.approval)).unwrap();
        assert_eq!(verified.member_verified, Some(true));
        assert_eq!(stamp(&path), before);
        assert!(verify(&path, 0, Some("wrong")).is_err());
        assert_eq!(stamp(&path), before);
        // Replace same bytes and preserve mtime; inode identity must invalidate approval.
        let old_modified = file.metadata().unwrap().modified().unwrap();
        let replacement = temporary.path().join("replacement");
        fs::write(&replacement, &bytes).unwrap();
        let replacement_file = fs::File::options().write(true).open(&replacement).unwrap();
        replacement_file
            .set_times(
                FileTimes::new()
                    .set_modified(old_modified)
                    .set_accessed(UNIX_EPOCH + Duration::from_secs(1_000_000)),
            )
            .unwrap();
        fs::rename(&replacement, &path).unwrap();
        let replacement_stamp = stamp(&path);
        assert_ne!(replacement_stamp.1, before.1);
        assert_eq!(replacement_stamp.3, before.3);
        assert_eq!(
            (replacement_stamp.6, replacement_stamp.7),
            (before.6, before.7)
        );
        assert!(verify(&path, 0, Some(&reviewed.approval)).is_err());
        assert_eq!(stamp(&path), replacement_stamp);
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}
