//! A portable envelope for *intent*, not proof that any file has been copied.
//! Decoding only inspects bytes. To retry, obtain a new CopyJob review and approval.
use crate::transfer::MAX_COPY_FILES;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    ffi::{OsStr, OsString},
    io::{self, Read},
    path::{Component, Path, PathBuf},
};

const KIND: &str = "pira-transfer-intent";
const VERSION: u32 = 1;
const MAX_DOCUMENT: usize = 1024 * 1024;
const MAX_PATH_BYTES: usize = 64 * 1024;
#[cfg(unix)]
pub(crate) const NATIVE: &str = "unix-bytes";
#[cfg(windows)]
pub(crate) const NATIVE: &str = "windows-utf16le";

#[derive(Debug, PartialEq, Eq)]
pub struct TransferIntent {
    destination: PathBuf,
    sources: Vec<PathBuf>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    kind: String,
    version: u32,
    path_encoding: String,
    destination: String,
    sources: Vec<String>,
}

impl TransferIntent {
    /// Checks only path syntax and the number of entries. No filesystem is accessed.
    pub fn new(destination: PathBuf, sources: Vec<PathBuf>) -> io::Result<Self> {
        if sources.is_empty() || sources.len() > MAX_COPY_FILES {
            return Err(invalid("invalid transfer intent file count"));
        }
        check_path(&destination)?;
        let mut seen = HashSet::with_capacity(sources.len());
        for path in &sources {
            check_path(path)?;
            if path.file_name().is_none() || !seen.insert(path) {
                return Err(invalid("invalid or repeated transfer source"));
            }
        }
        Ok(Self {
            destination,
            sources,
        })
    }

    pub fn destination(&self) -> &Path {
        &self.destination
    }

    pub fn sources(&self) -> &[PathBuf] {
        &self.sources
    }

    /// Produces bytes only. The caller owns storage, privacy and atomic writes.
    pub fn encode(&self) -> io::Result<Vec<u8>> {
        // Bound allocations before building the encoded strings. Hex doubles
        // the byte count; the final check also accounts for JSON framing.
        let mut budget = MAX_DOCUMENT / 2;
        let mut path = |path: &Path| -> io::Result<String> {
            let raw = native_bytes(path.as_os_str());
            if raw.len() > MAX_PATH_BYTES || raw.len() > budget {
                return Err(invalid("transfer intent path exceeds size limit"));
            }
            budget -= raw.len();
            Ok(hex(&raw))
        };
        let envelope = Envelope {
            kind: KIND.into(),
            version: VERSION,
            path_encoding: NATIVE.into(),
            destination: path(&self.destination)?,
            sources: self
                .sources
                .iter()
                .map(|value| path(value))
                .collect::<io::Result<_>>()?,
        };
        let document = serde_json::to_vec(&envelope).map_err(io::Error::other)?;
        if document.len() > MAX_DOCUMENT {
            return Err(invalid("transfer intent exceeds size limit"));
        }
        Ok(document)
    }

    /// Reads at most one MiB plus one byte; does not open paths from the document.
    pub fn inspect(reader: impl Read) -> io::Result<Self> {
        let mut document = Vec::new();
        reader
            .take(MAX_DOCUMENT as u64 + 1)
            .read_to_end(&mut document)?;
        if document.len() > MAX_DOCUMENT {
            return Err(invalid("transfer intent exceeds size limit"));
        }
        let envelope: Envelope = serde_json::from_slice(&document)
            .map_err(|_| invalid("invalid transfer intent JSON"))?;
        if envelope.kind != KIND
            || envelope.version != VERSION
            || envelope.path_encoding != NATIVE
            || envelope.sources.is_empty()
            || envelope.sources.len() > MAX_COPY_FILES
        {
            return Err(invalid("unsupported transfer intent format or file count"));
        }
        Self::new(
            decode_path(&envelope.destination)?,
            envelope
                .sources
                .iter()
                .map(|value| decode_path(value))
                .collect::<io::Result<_>>()?,
        )
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub(crate) fn check_path(path: &Path) -> io::Result<()> {
    let bytes = native_bytes(path.as_os_str());
    if !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
        || bytes.len() > MAX_PATH_BYTES
        || contains_nul(&bytes)
    {
        return Err(invalid(
            "expected a bounded absolute transfer path without parent traversal",
        ));
    }
    Ok(())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        encoded.push(DIGITS[usize::from(byte >> 4)] as char);
        encoded.push(DIGITS[usize::from(byte & 15)] as char);
    }
    encoded
}

pub(crate) fn decode_path(hex: &str) -> io::Result<PathBuf> {
    fn digit(ch: u8) -> io::Result<u8> {
        match ch {
            b'0'..=b'9' => Ok(ch - b'0'),
            b'a'..=b'f' => Ok(ch - b'a' + 10),
            _ => Err(invalid("invalid transfer path encoding")),
        }
    }

    if hex.is_empty() || hex.len() > MAX_PATH_BYTES * 2 || !hex.len().is_multiple_of(2) {
        return Err(invalid("invalid encoded transfer path length"));
    }
    let bytes = hex
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| Ok(digit(pair[0])? << 4 | digit(pair[1])?))
        .collect::<io::Result<Vec<_>>>()?;
    if contains_nul(&bytes) {
        return Err(invalid("transfer path contains NUL"));
    }
    os_string(bytes).map(PathBuf::from)
}

#[cfg(unix)]
pub(crate) fn native_bytes(value: &OsStr) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    value.as_bytes().to_vec()
}

#[cfg(windows)]
pub(crate) fn native_bytes(value: &OsStr) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    value.encode_wide().flat_map(u16::to_le_bytes).collect()
}

#[cfg(unix)]
fn contains_nul(raw: &[u8]) -> bool {
    raw.contains(&0)
}

#[cfg(windows)]
fn contains_nul(raw: &[u8]) -> bool {
    raw.as_chunks::<2>().0.contains(&[0, 0])
}

fn os_string(raw: Vec<u8>) -> io::Result<OsString> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        Ok(OsString::from_vec(raw))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        if !raw.len().is_multiple_of(2) {
            return Err(invalid("invalid UTF-16LE transfer path length"));
        }
        let wide: Vec<_> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        Ok(OsString::from_wide(&wide))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths() -> TransferIntent {
        let root = if cfg!(windows) {
            r"C:\not-present"
        } else {
            "/not-present"
        };
        let root = Path::new(root);
        #[cfg(unix)]
        let raw = os_string(b"bad-\xff".to_vec()).unwrap();
        #[cfg(windows)]
        let raw = os_string([b'x' as u16, 0xd800].map(u16::to_le_bytes).concat()).unwrap();
        TransferIntent::new(
            root.join("target"),
            vec![root.join("گزارش.txt"), root.join(raw)],
        )
        .unwrap()
    }

    #[test]
    fn round_trip_exact_native_names_without_probing() {
        let intent = paths();
        let data = intent.encode().unwrap();
        let read = TransferIntent::inspect(data.as_slice()).unwrap();
        assert_eq!(read, intent);
        for (a, b) in read.sources().iter().zip(intent.sources()) {
            assert_eq!(native_bytes(a.as_os_str()), native_bytes(b.as_os_str()));
        }
    }

    #[test]
    fn unsupported_or_execution_bearing_documents_are_refused() {
        let original: serde_json::Value =
            serde_json::from_slice(&paths().encode().unwrap()).unwrap();
        for (key, value) in [
            ("kind", serde_json::json!("other-intent")),
            ("version", serde_json::json!(2)),
            ("path_encoding", serde_json::json!("foreign")),
            ("approval", serde_json::json!("old approval")),
            ("complete", serde_json::json!(true)),
            ("sources", serde_json::json!([])),
            ("sources", serde_json::json!(vec!["aa"; MAX_COPY_FILES + 1])),
            ("sources", serde_json::json!(["ffg0"])),
            (
                "sources",
                serde_json::json!([hex(&native_bytes(OsStr::new("relative")))]),
            ),
            (
                "sources",
                serde_json::json!([hex(&native_bytes(OsStr::new("NUL\0")))]),
            ),
        ] {
            let mut changed = original.clone();
            changed[key] = value;
            let bytes = serde_json::to_vec(&changed).unwrap();
            assert!(TransferIntent::inspect(bytes.as_slice()).is_err(), "{key}");
        }
    }

    #[test]
    fn bounded_reader_never_drains_an_oversized_stream() {
        let mut reader = io::repeat(b' ');
        let mut counted = (&mut reader).take(MAX_DOCUMENT as u64 + 10);
        assert!(TransferIntent::inspect(&mut counted).is_err());
        assert_eq!(counted.limit(), 9);
    }
}
