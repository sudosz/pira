//! Explicitly opt-in kernel data movement; verification and publication are
//! still enforced by the same transfer transaction as buffered copies.
use rustix::io::Errno;
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    sync::atomic::{AtomicBool, Ordering},
};

const CHUNK: u64 = 2 * 1024 * 1024;

fn check_cancel(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"))
    } else {
        Ok(())
    }
}

fn ranges(
    len: u64,
    cancel: &AtomicBool,
    mut copy: impl FnMut(u64, usize) -> Result<usize, Errno>,
    mut progress: impl FnMut(u64),
) -> io::Result<bool> {
    let mut copied = 0;
    while copied < len {
        check_cancel(cancel)?;
        let limit = (len - copied).min(CHUNK) as usize;
        match copy(copied, limit) {
            Ok(n) if n > 0 && n <= limit => {
                copied += n as u64;
                progress(copied);
            }
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "source shortened during kernel copy",
                ));
            }
            Ok(_) => {
                return Err(io::Error::other(
                    "kernel copy reported an invalid byte count",
                ));
            }
            Err(Errno::INTR) => continue,
            // Capability errors only. Real I/O, space and permission errors
            // are never retried using a different strategy.
            Err(Errno::NOSYS | Errno::OPNOTSUPP | Errno::XDEV) => return Ok(false),
            Err(error) => return Err(error.into()),
        }
    }
    check_cancel(cancel)?;
    Ok(true)
}

fn stage(
    output: &mut File,
    len: u64,
    cancel: &AtomicBool,
    mut copy: impl FnMut(&File, u64, usize) -> Result<usize, Errno>,
    progress: impl FnMut(u64),
) -> io::Result<bool> {
    // Some virtual files report size zero despite containing bytes. The
    // buffered path checks this without treating zero as an offload success.
    if len == 0 {
        return Ok(false);
    }
    let staged = ranges(len, cancel, |at, n| copy(output, at, n), progress)?;
    if !staged {
        // Restart at zero, without trusting or preserving any offloaded
        // prefix. This clears even a partly cloned range without publishing.
        check_cancel(cancel)?;
        output.set_len(0)?;
        output.seek(SeekFrom::Start(0))?;
    }
    Ok(staged)
}

pub(super) fn try_stage(
    input: &File,
    output: &mut File,
    len: u64,
    cancel: &AtomicBool,
    progress: impl FnMut(u64),
) -> io::Result<bool> {
    stage(
        output,
        len,
        cancel,
        |output, at, n| {
            let (mut from, mut to) = (at, at);
            rustix::fs::copy_file_range(input, Some(&mut from), output, Some(&mut to), n)
        },
        progress,
    )
}

pub(super) fn source_digest(
    input: &mut File,
    len: u64,
    cancel: &AtomicBool,
    buffer: &mut [u8],
) -> io::Result<blake3::Hash> {
    // Kernel copy did not touch the descriptor cursor. Hash the same open
    // source and let the outer transaction validate its identity afterward.
    let mut remaining = len;
    let mut hash = blake3::Hasher::new();
    while remaining > 0 {
        check_cancel(cancel)?;
        let n = remaining.min(buffer.len() as u64) as usize;
        input.read_exact(&mut buffer[..n])?;
        hash.update(&buffer[..n]);
        remaining -= n as u64;
    }
    check_cancel(cancel)?;
    Ok(hash.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, os::unix::fs::FileExt};

    #[test]
    fn short_ranges_and_interrupts_resume_at_the_reported_offset() {
        let mut calls = Vec::new();
        let mut progressed = Vec::new();
        assert!(
            ranges(
                8,
                &AtomicBool::new(false),
                |at, n| {
                    calls.push((at, n));
                    match calls.len() {
                        1 => Err(Errno::INTR),
                        2 => Ok(3),
                        _ => Ok(5),
                    }
                },
                |n| progressed.push(n),
            )
            .unwrap()
        );
        assert_eq!(calls, [(0, 8), (0, 8), (3, 5)]);
        assert_eq!(progressed, [3, 8]);
    }

    #[test]
    fn capability_failure_after_progress_truncates_and_rewinds_the_stage() {
        for reason in [Errno::XDEV, Errno::OPNOTSUPP, Errno::NOSYS] {
            let mut tmp = tempfile::tempfile().unwrap();
            assert!(
                !stage(
                    &mut tmp,
                    4,
                    &AtomicBool::new(false),
                    |out, at, _| {
                        if at == 0 {
                            out.write_at(b"ab", at).map_err(|_| Errno::IO)
                        } else {
                            Err(reason)
                        }
                    },
                    |_| {},
                )
                .unwrap()
            );
            assert_eq!(tmp.metadata().unwrap().len(), 0);
            assert_eq!(tmp.stream_position().unwrap(), 0);
            tmp.write_all(b"new").unwrap();
            assert_eq!(tmp.metadata().unwrap().len(), 3);
        }
    }

    #[test]
    fn real_errors_and_early_eof_are_not_fallback() {
        for reason in [Errno::NOSPC, Errno::IO, Errno::ACCESS, Errno::INVAL] {
            let error = ranges(4, &AtomicBool::new(false), |_, _| Err(reason), |_| {}).unwrap_err();
            assert_eq!(error.raw_os_error(), Some(reason.raw_os_error()));
        }
        assert_eq!(
            ranges(4, &AtomicBool::new(false), |_, _| Ok(0), |_| {})
                .unwrap_err()
                .kind(),
            io::ErrorKind::UnexpectedEof
        );
    }

    #[test]
    fn opt_in_preserves_bytes_rejects_links_and_never_overwrites() {
        use std::{fs, os::unix::fs::symlink};
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source");
        let target = temp.path().join("target");
        let content: Vec<_> = (0..CHUNK + 13)
            .map(|i| ((i ^ (i >> 11)) & 255) as u8)
            .collect();
        fs::write(&source, &content).unwrap();
        let cancel = AtomicBool::new(true);
        assert_eq!(
            super::super::verified_copy_allow_sharing(&source, &target, &cancel)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        assert!(!target.exists());
        let link = temp.path().join("link");
        symlink(&source, &link).unwrap();
        cancel.store(false, Ordering::Relaxed);
        assert!(super::super::verified_copy_allow_sharing(&link, &target, &cancel).is_err());
        assert!(!target.exists());
        assert_eq!(
            super::super::verified_copy_allow_sharing(&source, &target, &cancel).unwrap(),
            content.len() as u64
        );
        assert_eq!(fs::read(&target).unwrap(), content);
        assert_eq!(
            super::super::verified_copy_allow_sharing(&source, &target, &cancel)
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&source).unwrap(), content);
        assert_eq!(fs::read(&target).unwrap(), content);
    }

    #[test]
    fn cancellation_stops_before_another_range() {
        let cancel = AtomicBool::new(false);
        let mut calls = 0;
        assert_eq!(
            ranges(
                CHUNK + 1,
                &cancel,
                |_, n| {
                    calls += 1;
                    assert_eq!(n as u64, CHUNK);
                    Ok(n)
                },
                |_| cancel.store(true, Ordering::Relaxed),
            )
            .unwrap_err()
            .kind(),
            io::ErrorKind::Interrupted
        );
        assert_eq!(calls, 1);
    }
}
