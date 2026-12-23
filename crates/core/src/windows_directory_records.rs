#![forbid(unsafe_code)]
//! Private bounded parser for a successful FileIdBothDirectory[Restart]Info query.
//! Reference: https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_id_both_dir_info
//! No handles, pathname construction, traversal, or permissions are handled here.
//! Success must be established by the caller. An unsuccessful query is never an
//! empty directory. Zero the output buffer before each OS query.

const FILE_NAME: usize = 104;
const MAX_BUFFER: usize = 64 * 1024;
const MAX_ROWS: usize = 256;
const MAX_NAME_BYTES: usize = 510;
const DIRECTORY: u32 = 0x10;
// Only display known ordinary attributes as regular files or folders. A future
// or unexpected flag (including reparse, offline, placeholder/recall, device,
// encrypted or system attributes) keeps the row inert instead of guessing.
const ORDINARY: u32 = 0x1 | 0x2 | DIRECTORY | 0x20 | 0x80 | 0x100 | 0x200 | 0x800 | 0x2000;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    File,
    Directory,
    Inert,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) name_utf16: Vec<u16>,
    pub(crate) kind: Kind,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Batch {
    pub(crate) rows: Vec<Row>,
    pub(crate) more_than_budget: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct Malformed;

fn field(bytes: &[u8], range: std::ops::Range<usize>) -> Result<u32, Malformed> {
    Ok(u32::from_le_bytes(
        bytes
            .get(range)
            .ok_or(Malformed)?
            .try_into()
            .map_err(|_| Malformed)?,
    ))
}

fn parse_successful_batch(mut bytes: &[u8], budget: usize) -> Result<Batch, Malformed> {
    if bytes.len() > MAX_BUFFER || budget > MAX_ROWS {
        return Err(Malformed);
    }
    let mut batch = Batch {
        rows: Vec::new(),
        more_than_budget: false,
    };
    loop {
        let next = usize::try_from(field(bytes, 0..4)?).map_err(|_| Malformed)?;
        let attrs = field(bytes, 56..60)?;
        let name_len = usize::try_from(field(bytes, 60..64)?).map_err(|_| Malformed)?;
        if name_len == 0 || !name_len.is_multiple_of(2) || name_len > MAX_NAME_BYTES {
            return Err(Malformed);
        }
        let end = FILE_NAME.checked_add(name_len).ok_or(Malformed)?;
        let name_bytes = bytes.get(FILE_NAME..end).ok_or(Malformed)?;
        if next != 0
            && (!next.is_multiple_of(8)
                || next < end
                || bytes
                    .len()
                    .checked_sub(next)
                    .is_none_or(|left| left < FILE_NAME + 2))
        {
            return Err(Malformed);
        }
        let (pairs, remainder) = name_bytes.as_chunks::<2>();
        debug_assert!(remainder.is_empty(), "validated even byte count");
        let units = || pairs.iter().copied().map(u16::from_le_bytes);
        // These are single directory record names, never paths, streams or C strings.
        if units().any(|c| matches!(c, 0 | 0x2f | 0x5c | 0x3a)) {
            return Err(Malformed);
        }
        let dot = name_bytes == [b'.', 0] || name_bytes == [b'.', 0, b'.', 0];
        if !dot {
            if batch.rows.len() < budget {
                let kind = if attrs == 0 || attrs & !ORDINARY != 0 {
                    Kind::Inert
                } else if attrs & DIRECTORY != 0 {
                    Kind::Directory
                } else {
                    Kind::File
                };
                batch.rows.push(Row {
                    name_utf16: units().collect(),
                    kind,
                });
            } else {
                // Continue validating the remainder of this one bounded batch.
                batch.more_than_budget = true;
            }
        }
        if next == 0 {
            return Ok(batch);
        }
        bytes = bytes.get(next..).ok_or(Malformed)?;
    }
}

// Common bounded query driver, with no Windows handles or paths. The Win32 adapter obtains an independently reviewed volume-root handle
// once and keeps it owned. No arbitrary directory navigation is supported. TRUE from Win32 -> Ok(()),
// FALSE -> io::Error::last_os_error(), captured immediately.
#[repr(align(8))]
pub(crate) struct AlignedBuffer(pub(crate) [u8; MAX_BUFFER]);

// This is an upper bound on I/O requests even if a driver returns tiny batches.
// Hitting it is an error, not an empty or complete listing.
const MAX_QUERIES: usize = 32;
const ERROR_NO_MORE_FILES: i32 = 18;

pub(crate) fn list_names(
    query: impl FnMut(bool, &mut AlignedBuffer) -> std::io::Result<()>,
) -> std::io::Result<Batch> {
    list_names_bounded(query, MAX_QUERIES)
}

fn list_names_bounded(
    mut query: impl FnMut(bool, &mut AlignedBuffer) -> std::io::Result<()>,
    max_queries: usize,
) -> std::io::Result<Batch> {
    use std::io::{Error, ErrorKind};
    let mut buffer = AlignedBuffer([0; MAX_BUFFER]);
    let mut rows = Vec::new();
    for index in 0..max_queries {
        // Only fresh bytes belong to this particular reply; a shorter result
        // must never accidentally be parsed using the previous batch's tail.
        buffer.0.fill(0);
        match query(index == 0, &mut buffer) {
            Ok(()) => {}
            Err(e) if e.raw_os_error() == Some(ERROR_NO_MORE_FILES) => {
                return Ok(Batch {
                    rows,
                    more_than_budget: false,
                });
            }
            Err(e) => return Err(e),
        }

        // At an exact cap, continue with zero row budget until we establish
        // one additional real entry (truncated), or end-of-enumeration (exact).
        let next = parse_successful_batch(&buffer.0, MAX_ROWS - rows.len())
            .map_err(|_| Error::new(ErrorKind::InvalidData, "Invalid Windows directory record"))?;
        rows.extend(next.rows);
        if next.more_than_budget {
            return Ok(Batch {
                rows,
                more_than_budget: true,
            });
        }
    }
    Err(Error::new(
        ErrorKind::InvalidData,
        "Windows directory query limit reached",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(rows: &[(Vec<u16>, u32)]) -> Vec<u8> {
        let mut data = Vec::new();
        for (i, (name, attrs)) in rows.iter().enumerate() {
            let len = name.len() * 2;
            let span = (FILE_NAME + len).next_multiple_of(8);
            let mut row = vec![0; span];
            let next = if i + 1 == rows.len() { 0 } else { span as u32 };
            row[0..4].copy_from_slice(&next.to_le_bytes());
            row[56..60].copy_from_slice(&attrs.to_le_bytes());
            row[60..64].copy_from_slice(&(len as u32).to_le_bytes());
            let (pairs, remainder) = row[FILE_NAME..FILE_NAME + len].as_chunks_mut::<2>();
            assert!(remainder.is_empty());
            for (out, unit) in pairs.iter_mut().zip(name) {
                out.copy_from_slice(&unit.to_le_bytes());
            }
            data.extend(row);
        }
        data
    }

    fn name(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn preserves_units_and_keeps_provider_objects_inert() {
        let mixed = name("گزارش-2026.txt");
        let unusual_on_disk = vec![b'x' as u16, 0xd800];
        let records = fixture(&[
            (name("."), DIRECTORY),
            (name(".."), DIRECTORY),
            (mixed.clone(), 0x20),
            (unusual_on_disk.clone(), 0x80),
            (name("folder"), DIRECTORY),
            (name("junction"), DIRECTORY | 0x400),
            (name("offline"), 0x1000),
            (name("recall"), 0x400000),
            (name("unknown"), 0x80000000),
        ]);
        let batch = parse_successful_batch(&records, MAX_ROWS).unwrap();
        assert_eq!(batch.rows[0].name_utf16, mixed);
        assert_eq!(batch.rows[1].name_utf16, unusual_on_disk);
        assert_eq!(batch.rows[2].kind, Kind::Directory);
        assert!(batch.rows[3..].iter().all(|row| row.kind == Kind::Inert));
        assert!(!batch.more_than_budget);
    }

    #[test]
    fn cap_is_exact_and_dot_records_do_not_count() {
        let records = fixture(&[
            (name("."), DIRECTORY),
            (name("one"), 0x20),
            (name("two"), 0x20),
        ]);
        assert!(
            !parse_successful_batch(&records, 2)
                .unwrap()
                .more_than_budget
        );
        let limited = parse_successful_batch(&records, 1).unwrap();
        assert_eq!(limited.rows.len(), 1);
        assert!(limited.more_than_budget);
        assert!(
            parse_successful_batch(&records, 0)
                .unwrap()
                .more_than_budget
        );
        let dot_only = fixture(&[(name("."), DIRECTORY), (name(".."), DIRECTORY)]);
        assert_eq!(
            parse_successful_batch(&dot_only, 0).unwrap(),
            Batch {
                rows: Vec::new(),
                more_than_budget: false
            }
        );
        assert_eq!(parse_successful_batch(&[], 1), Err(Malformed));
    }

    #[test]
    fn fails_closed_on_malformed_headers_offsets_and_names() {
        let good = fixture(&[(name("hello"), 0x20), (name("other"), 0x20)]);
        for offset in [1u32, 8, 105, 0xffff_fff8] {
            let mut bad = good.clone();
            bad[0..4].copy_from_slice(&offset.to_le_bytes());
            assert_eq!(parse_successful_batch(&bad, MAX_ROWS), Err(Malformed));
        }
        for n in [0u32, 1, 512, u32::MAX] {
            let mut bad = good.clone();
            bad[60..64].copy_from_slice(&n.to_le_bytes());
            assert_eq!(parse_successful_batch(&bad, MAX_ROWS), Err(Malformed));
        }
        for invalid in ["a/b", "a\\b", "a:b", "a\0b"] {
            assert_eq!(
                parse_successful_batch(&fixture(&[(name(invalid), 0x20)]), 1),
                Err(Malformed)
            );
        }
        assert_eq!(parse_successful_batch(&good[..105], 1), Err(Malformed));
        assert_eq!(
            parse_successful_batch(&vec![0; MAX_BUFFER + 1], 1),
            Err(Malformed)
        );
        assert_eq!(parse_successful_batch(&good, MAX_ROWS + 1), Err(Malformed));
        let mut broken_late = good.clone();
        broken_late[112 + 8 + 60..112 + 8 + 64].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(parse_successful_batch(&broken_late, 1), Err(Malformed));
    }

    #[test]
    fn full_over_capacity_fixture_is_bounded() {
        let records = (0..(MAX_ROWS + 1))
            .map(|i| (name(&format!("file-{i}")), 0x20))
            .collect::<Vec<_>>();
        let batch = parse_successful_batch(&fixture(&records), MAX_ROWS).unwrap();
        assert_eq!(batch.rows.len(), MAX_ROWS);
        assert!(batch.more_than_budget);
    }
    fn supply(buffer: &mut AlignedBuffer, reply: &[u8]) {
        assert_eq!(buffer.0.as_ptr().align_offset(8), 0);
        assert!(buffer.0.iter().all(|byte| *byte == 0));
        buffer.0[..reply.len()].copy_from_slice(reply);
    }

    fn exhausted() -> std::io::Error {
        std::io::Error::from_raw_os_error(ERROR_NO_MORE_FILES)
    }

    #[test]
    fn refresh_restarts_once_and_consumes_only_this_handles_later_batches() {
        let replies = [
            fixture(&[(name("."), DIRECTORY), (name("گزارش"), 0x20)]),
            fixture(&[(name("folder"), DIRECTORY)]),
        ];
        let mut history = Vec::new();
        // This mock intentionally retains the index between refreshes.
        let mut cursor = 0;
        let mut held_query = |restart, buffer: &mut AlignedBuffer| {
            history.push(restart);
            if restart {
                cursor = 0;
            }
            let reply = replies.get(cursor).ok_or_else(exhausted)?;
            cursor += 1;
            supply(buffer, reply);
            Ok(())
        };
        let first = list_names(&mut held_query).unwrap();
        let second = list_names(&mut held_query).unwrap();
        assert_eq!(first, second);
        assert_eq!(first.rows.len(), 2);
        assert_eq!(first.rows[0].name_utf16, name("گزارش"));
        assert_eq!(history, [true, false, false, true, false, false]);
    }

    #[test]
    fn no_results_is_distinct_from_denial_and_malformed_partial_results() {
        assert_eq!(
            list_names(|restart, _| {
                assert!(restart);
                Err(exhausted())
            })
            .unwrap()
            .rows
            .len(),
            0
        );

        for code in [2, 5, 6, 87, 234] {
            let error =
                list_names(|_, _| Err(std::io::Error::from_raw_os_error(code))).unwrap_err();
            assert_eq!(error.raw_os_error(), Some(code));
        }
        let good = fixture(&[(name("known"), 0x20)]);
        let invalid = list_names(|restart, buffer| {
            if restart {
                supply(buffer, &good);
            }
            Ok(()) // “success”, but no valid record returned on continuation.
        })
        .unwrap_err();
        assert_eq!(invalid.kind(), std::io::ErrorKind::InvalidData);
        let denied_late = list_names(|restart, buffer| {
            if restart {
                supply(buffer, &good);
                Ok(())
            } else {
                Err(std::io::Error::from_raw_os_error(5))
            }
        })
        .unwrap_err();
        assert_eq!(denied_late.raw_os_error(), Some(5));
    }

    #[test]
    fn exact_cap_requires_exhaustion_and_extra_row_means_limited() {
        let cap = fixture(
            &(0..MAX_ROWS)
                .map(|i| (name(&i.to_string()), 0x20))
                .collect::<Vec<_>>(),
        );
        let dot = fixture(&[(name("."), DIRECTORY)]);
        let one = fixture(&[(name("beyond"), 0x20)]);
        for extra in [false, true] {
            let mut count = 0;
            let result = list_names(|restart, buffer| {
                assert_eq!(restart, count == 0);
                assert!(count <= 2);
                count += 1;
                match count {
                    1 => supply(buffer, &cap),
                    2 => supply(buffer, &dot),
                    3 if extra => supply(buffer, &one),
                    _ => return Err(exhausted()),
                }
                Ok(())
            })
            .unwrap();
            assert_eq!(count, 3);
            assert_eq!(result.rows.len(), MAX_ROWS);
            assert_eq!(result.more_than_budget, extra);
        }
    }

    #[test]
    fn no_progress_is_bounded_even_on_repeated_success() {
        let dot = fixture(&[(name("."), DIRECTORY)]);
        let mut requests = 0;
        let error = list_names(|restart, buffer| {
            assert_eq!(restart, requests == 0);
            requests += 1;
            supply(buffer, &dot);
            Ok(())
        })
        .unwrap_err();
        assert_eq!(requests, MAX_QUERIES);
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    }
}
