//! Read-only, bounded Windows installed-program registry metadata.
//! Native FFI is confined to the Windows-only adapter.
#![deny(unsafe_op_in_unsafe_fn)]
#![cfg_attr(not(windows), forbid(unsafe_code))]

#[cfg(any(windows, test))]
use std::{
    collections::BTreeSet,
    io,
    sync::atomic::{AtomicBool, Ordering},
};

#[cfg(any(windows, test))]
const MAX_KEYS: u32 = 1024;
#[cfg(any(windows, test))]
const MAX_KEY_UNITS: usize = 255;
#[cfg(any(windows, test))]
const MAX_VALUE_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    CurrentUser,
    Machine64,
    Machine32,
}

impl Source {
    pub const fn label(self) -> &'static str {
        match self {
            Self::CurrentUser => "Current user (default view)",
            Self::Machine64 => "Machine (64-bit view requested)",
            Self::Machine32 => "Machine (32-bit view requested)",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceStatus {
    Read,
    Missing,
    Unavailable,
    Partial,
    Limited,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub source: Source,
    pub key_id: String,
    pub name: String,
    pub version: Option<String>,
    pub publisher: Option<String>,
    pub reported_bytes: Option<u64>,
    pub system_component: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub source: Source,
    pub status: SourceStatus,
    pub observed: usize,
    pub skipped: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Inventory {
    pub programs: Vec<Program>,
    pub sources: Vec<Summary>,
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReadError {
    Missing,
    Unavailable,
    Invalid,
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Field {
    Name,
    Version,
    Publisher,
    EstimatedSize,
    SystemComponent,
}

#[cfg(any(windows, test))]
impl Field {
    const fn registry_name(self) -> &'static str {
        match self {
            Self::Name => "DisplayName",
            Self::Version => "DisplayVersion",
            Self::Publisher => "Publisher",
            Self::EstimatedSize => "EstimatedSize",
            Self::SystemComponent => "SystemComponent",
        }
    }
}

#[cfg(any(windows, test))]
#[derive(Clone, Debug)]
struct Value {
    // Registry value types: REG_SZ=1, REG_DWORD=4. Other types stay inert.
    kind: u32,
    bytes: Vec<u8>,
}

#[cfg(any(windows, test))]
trait Registry {
    type SourceReader: SourceReader;
    fn source(&self, source: Source) -> Result<Self::SourceReader, ReadError>;
}

#[cfg(any(windows, test))]
trait SourceReader {
    type EntryReader: EntryReader;
    fn next(&self, index: u32) -> Result<Option<Vec<u16>>, ReadError>;
    fn entry(&self, key: &[u16]) -> Result<Self::EntryReader, ReadError>;
}

#[cfg(any(windows, test))]
trait EntryReader {
    fn value(&self, field: Field) -> Result<Value, ReadError>;
}

#[cfg(any(windows, test))]
fn safe_label(value: String) -> Option<String> {
    if value.is_empty()
        || value.len() > MAX_VALUE_BYTES
        || value.trim().is_empty()
        || value.chars().any(|ch| {
            ch.is_control()
                || matches!(ch, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return None;
    }
    Some(value)
}

#[cfg(any(windows, test))]
fn key_id(units: &[u16]) -> Option<String> {
    if units.is_empty() || units.len() > MAX_KEY_UNITS {
        return None;
    }
    let key = safe_label(String::from_utf16(units).ok()?)?;
    (!key.contains('\\')).then_some(key)
}

#[cfg(any(windows, test))]
fn text(value: Value) -> Option<String> {
    if value.kind != 1
        || value.bytes.len() > MAX_VALUE_BYTES
        || !value.bytes.len().is_multiple_of(2)
    {
        return None;
    }
    let mut units = value
        .bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect::<Vec<_>>();
    // Registry strings can be malformed even when their declared type is REG_SZ.
    // Require one terminator, no embedded NULs, and valid UTF-16.
    if units.pop() != Some(0) || units.contains(&0) {
        return None;
    }
    safe_label(String::from_utf16(&units).ok()?)
}

#[cfg(any(windows, test))]
fn dword(value: Value) -> Option<u32> {
    if value.kind != 4 {
        return None;
    }
    Some(u32::from_le_bytes(value.bytes.try_into().ok()?))
}

#[cfg(any(windows, test))]
fn read_program(entry: impl EntryReader, source: Source, key_id: String) -> Option<Program> {
    let name = text(entry.value(Field::Name).ok()?)?;
    // No paths, commands, uninstall strings, icons, or arbitrary value names
    // are queried. Optional malformed/absent fields stay unknown.
    let version = entry.value(Field::Version).ok().and_then(text);
    let publisher = entry.value(Field::Publisher).ok().and_then(text);
    let reported_bytes = entry
        .value(Field::EstimatedSize)
        .ok()
        .and_then(dword)
        .map(|v| u64::from(v) * 1024);
    let system_component = entry
        .value(Field::SystemComponent)
        .ok()
        .and_then(dword)
        .and_then(|v| match v {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        });
    Some(Program {
        source,
        key_id,
        name,
        version,
        publisher,
        reported_bytes,
        system_component,
    })
}

#[cfg(any(windows, test))]
fn read_inventory(registry: impl Registry, cancel: &AtomicBool) -> io::Result<Inventory> {
    let check = || {
        if cancel.load(Ordering::Relaxed) {
            Err(io::Error::from(io::ErrorKind::Interrupted))
        } else {
            Ok(())
        }
    };
    let mut result = Inventory {
        programs: vec![],
        sources: vec![],
    };
    for source in [Source::CurrentUser, Source::Machine64, Source::Machine32] {
        check()?;
        let mut summary = Summary {
            source,
            status: SourceStatus::Read,
            observed: 0,
            skipped: 0,
        };
        match registry.source(source) {
            Err(ReadError::Missing) => summary.status = SourceStatus::Missing,
            Err(_) => summary.status = SourceStatus::Unavailable,
            Ok(view) => {
                // Exact identity retained per registry view. Do not merge across
                // hives/views or conflate equal display names.
                let mut seen = BTreeSet::new();
                for index in 0..MAX_KEYS {
                    check()?;
                    let key = match view.next(index) {
                        Ok(None) => break,
                        Ok(Some(key)) => key,
                        Err(ReadError::Invalid) => {
                            summary.skipped += 1;
                            continue;
                        }
                        Err(_) => {
                            summary.status = SourceStatus::Partial;
                            break;
                        }
                    };
                    let Some(id) = key_id(&key) else {
                        summary.skipped += 1;
                        continue;
                    };
                    if !seen.insert(id.clone()) {
                        summary.skipped += 1;
                        continue;
                    }
                    let program = view
                        .entry(&key)
                        .ok()
                        .and_then(|entry| read_program(entry, source, id));
                    if let Some(program) = program {
                        result.programs.push(program);
                        summary.observed += 1;
                    } else {
                        summary.skipped += 1;
                    }
                }
                if summary.status == SourceStatus::Read
                    && summary.observed + summary.skipped == MAX_KEYS as usize
                {
                    summary.status = SourceStatus::Limited;
                }
            }
        }
        result.sources.push(summary);
    }
    check()?;
    result.programs.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.source.cmp(&b.source))
            .then_with(|| a.key_id.cmp(&b.key_id))
    });
    Ok(result)
}

#[cfg(windows)]
mod native;

/// Explicit Windows current-user and non-elevated machine views; no writes.
#[cfg(windows)]
pub fn inventory(cancel: &AtomicBool) -> io::Result<Inventory> {
    read_inventory(native::Native, cancel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};

    // Deliberately not part of ordinary local tests. The explicit CircleCI
    // invocation runs real bounded registry reads on a disposable Windows
    // worker, never emitting application names, key IDs, versions or publishers.
    #[cfg(windows)]
    #[test]
    #[ignore = "requires disposable native Windows CircleCI worker"]
    fn native_inventory_disposable_ci() {
        assert_eq!(std::env::var("CIRCLECI").as_deref(), Ok("true"));
        assert_eq!(
            std::env::var("CIRCLE_JOB").as_deref(),
            Ok("native-copy-windows")
        );
        let model = inventory(&AtomicBool::new(false)).expect("bounded Windows inventory");
        assert_eq!(model.sources.len(), 3);
        assert_eq!(
            model.sources.iter().map(|s| s.source).collect::<Vec<_>>(),
            [Source::CurrentUser, Source::Machine64, Source::Machine32]
        );
        let mut identities = BTreeSet::new();
        assert!(
            !model.programs.is_empty(),
            "no native installed-program witness"
        );
        for item in &model.programs {
            assert!(
                identities.insert((item.source, &item.key_id)),
                "duplicate source/key identity"
            );
            assert!(!item.name.is_empty() && !item.key_id.is_empty());
            assert!(item.reported_bytes.is_none_or(|n| n % 1024 == 0));
        }
        for source in &model.sources {
            assert!(source.observed + source.skipped <= MAX_KEYS as usize);
            assert_eq!(
                source.observed,
                model
                    .programs
                    .iter()
                    .filter(|p| p.source == source.source)
                    .count()
            );
        }
        assert!(
            model.sources.iter().any(
                |s| matches!(s.source, Source::Machine64 | Source::Machine32)
                    && matches!(
                        s.status,
                        SourceStatus::Read | SourceStatus::Partial | SourceStatus::Limited
                    )
                    && s.observed > 0
            ),
            "no positive native machine-view witness"
        );
        assert!(
            matches!(inventory(&AtomicBool::new(true)), Err(error)
            if error.kind() == io::ErrorKind::Interrupted),
            "pre-cancel did not interrupt"
        );

        println!(
            "Native Windows Apps: three scoped registry views, {} named records, bounded read-only metadata and pre-cancel.",
            model.programs.len()
        );
    }

    fn sz(s: &str) -> Value {
        Value {
            kind: 1,
            bytes: s
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect(),
        }
    }
    fn dw(v: u32) -> Value {
        Value {
            kind: 4,
            bytes: v.to_le_bytes().to_vec(),
        }
    }

    type Calls = Rc<RefCell<Vec<(Source, String, &'static str)>>>;
    #[derive(Clone)]
    struct Mock {
        calls: Calls,
        source: Source,
        count: u32,
    }
    impl Registry for Mock {
        type SourceReader = Self;
        fn source(&self, source: Source) -> Result<Self, ReadError> {
            if source == Source::Machine32 {
                return Err(ReadError::Unavailable);
            }
            Ok(Self {
                source,
                ..self.clone()
            })
        }
    }
    impl SourceReader for Mock {
        type EntryReader = (Self, String);
        fn next(&self, index: u32) -> Result<Option<Vec<u16>>, ReadError> {
            if index >= self.count {
                return Ok(None);
            }
            if index == 2 {
                return Err(ReadError::Invalid);
            }
            Ok(Some(if index == 0 {
                "{same-id}".encode_utf16().collect()
            } else if index == 1 {
                vec![0xd800]
            } else {
                format!("id-{index}").encode_utf16().collect()
            }))
        }
        fn entry(&self, key: &[u16]) -> Result<Self::EntryReader, ReadError> {
            Ok((self.clone(), String::from_utf16(key).unwrap()))
        }
    }
    impl EntryReader for (Mock, String) {
        fn value(&self, field: Field) -> Result<Value, ReadError> {
            self.0
                .calls
                .borrow_mut()
                .push((self.0.source, self.1.clone(), field.registry_name()));
            Ok(match field {
                Field::Name => sz("گزارش"),
                Field::Version => Value {
                    kind: 2,
                    bytes: vec![1],
                }, // expandable strings never expanded
                Field::Publisher => sz("Fixture publisher"),
                Field::EstimatedSize if self.0.source == Source::CurrentUser => dw(42),
                Field::EstimatedSize => return Err(ReadError::Missing),
                Field::SystemComponent => dw(1),
            })
        }
    }
    fn mock(count: u32) -> Mock {
        Mock {
            calls: Default::default(),
            source: Source::CurrentUser,
            count,
        }
    }

    #[test]
    fn exact_scopes_and_allowed_fields_only_unknown_estimated_size_not_zero() {
        let registry = mock(2);
        let results = read_inventory(registry.clone(), &AtomicBool::new(false)).unwrap();
        assert_eq!(results.programs.len(), 2);
        assert_eq!(results.programs[0].source, Source::CurrentUser);
        assert_eq!(results.programs[1].source, Source::Machine64);
        assert!(results.programs.iter().all(|p| p.key_id == "{same-id}"
            && p.name == "گزارش"
            && p.version.is_none()
            && p.publisher.as_deref() == Some("Fixture publisher")
            && p.system_component == Some(true)));
        assert_eq!(results.programs[0].reported_bytes, Some(42 * 1024));
        assert_eq!(results.programs[1].reported_bytes, None);
        assert_eq!(results.sources[0].skipped, 1);
        assert_eq!(results.sources[1].skipped, 1);
        assert_eq!(results.sources[2].status, SourceStatus::Unavailable);
        let names = registry
            .calls
            .borrow()
            .iter()
            .map(|(_, _, name)| *name)
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                "DisplayName",
                "DisplayVersion",
                "Publisher",
                "EstimatedSize",
                "SystemComponent"
            ]
            .repeat(2)
        );
    }

    #[test]
    fn bounded_and_cancelled_no_unapproved_reads() {
        let registry = mock(MAX_KEYS + 1);
        let result = read_inventory(registry.clone(), &AtomicBool::new(false)).unwrap();
        assert_eq!(result.programs.len(), (MAX_KEYS as usize - 2) * 2);
        assert_eq!(result.sources[0].status, SourceStatus::Limited);
        assert_eq!(result.sources[1].status, SourceStatus::Limited);
        assert_eq!(
            registry.calls.borrow().len(),
            (MAX_KEYS as usize - 2) * 2 * 5
        );
        let cancelled = mock(2);
        assert_eq!(
            read_inventory(cancelled.clone(), &AtomicBool::new(true))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        assert!(cancelled.calls.borrow().is_empty());
    }

    #[test]
    fn rejects_malformed_utf16_types_control_and_unterminated_values() {
        assert!(
            text(Value {
                kind: 1,
                bytes: vec![65, 0]
            })
            .is_none()
        );
        assert!(
            text(Value {
                kind: 1,
                bytes: vec![0, 216, 0, 0]
            })
            .is_none()
        );
        assert!(
            text(Value {
                kind: 1,
                bytes: vec![65, 0, 0, 0, 66, 0, 0, 0]
            })
            .is_none()
        );
        assert!(
            text(Value {
                kind: 2,
                bytes: sz("%APPDATA%").bytes
            })
            .is_none()
        );
        assert!(text(sz("x\u{202e}y")).is_none());
        assert!(text(sz(&"a".repeat(MAX_VALUE_BYTES))).is_none());
        assert!(key_id(&"A\\B".encode_utf16().collect::<Vec<_>>()).is_none());
        assert_eq!(dword(dw(u32::MAX)), Some(u32::MAX));
        assert!(
            dword(Value {
                kind: 11,
                bytes: vec![0; 8]
            })
            .is_none()
        );
    }
}
