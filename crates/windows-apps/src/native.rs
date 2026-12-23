//! Fixed-buffer, query-only Win32 registry read boundary.
use super::*;
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_PATH_NOT_FOUND,
        ERROR_SUCCESS,
    },
    System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_ENUMERATE_SUB_KEYS, KEY_QUERY_VALUE,
        KEY_WOW64_32KEY, KEY_WOW64_64KEY, REG_OPTION_OPEN_LINK, RegCloseKey, RegEnumKeyExW,
        RegOpenKeyExW, RegQueryValueExW,
    },
};

pub(super) struct Native;

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: only a successful RegOpenKeyExW creates Key, with a fresh
        // non-null handle; this is its sole owner. Predefined keys aren't wrapped.
        unsafe { RegCloseKey(self.0) };
    }
}

fn error(code: u32) -> ReadError {
    match code {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => ReadError::Missing,
        ERROR_MORE_DATA => ReadError::Invalid,
        _ => ReadError::Unavailable,
    }
}

// MS-RRP §3.1.1.11 specifies that OPEN_LINK returns the source and
// SymbolicLinkValue names the target. It also prohibits subkeys on link
// sources. Refuse even a present marker of the wrong registry type, and
// refuse ambiguity; never obtain or interpret the target data.
fn marker_status(status: u32) -> Result<(), ReadError> {
    match status {
        ERROR_FILE_NOT_FOUND => Ok(()),
        ERROR_SUCCESS => Err(ReadError::Invalid),
        _ => Err(ReadError::Unavailable),
    }
}

fn require_unlinked(key: &Key) -> Result<(), ReadError> {
    let name = "SymbolicLinkValue"
        .encode_utf16()
        .chain([0])
        .collect::<Vec<_>>();
    let mut ignored_len = 0;
    // SAFETY: key owns a live handle with KEY_QUERY_VALUE, name is valid and
    // terminated, ignored_len is writable. Null type and data pointers
    // request only existence/length metadata, never the link target bytes.
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            name.as_ptr(),
            null(),
            null_mut(),
            null_mut(),
            &mut ignored_len,
        )
    };
    marker_status(status)
}

fn open(parent: HKEY, name: &[u16], flags: u32, access: u32) -> Result<Key, ReadError> {
    if key_id(name).is_none() {
        return Err(ReadError::Invalid);
    }
    let mut path = [0u16; MAX_KEY_UNITS + 1];
    path[..name.len()].copy_from_slice(name);
    let mut handle = null_mut();
    // SAFETY: parent is either a predefined local hive handle or an owned open
    // handle retained by caller. path is a valid terminated UTF-16 single
    // component, handle is writable. Flags and access are fixed read-only view
    // and query/enumeration constants. OPEN_LINK never follows the final link.
    let status = unsafe {
        RegOpenKeyExW(
            parent,
            path.as_ptr(),
            REG_OPTION_OPEN_LINK,
            access | flags | KEY_QUERY_VALUE,
            &mut handle,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(error(status));
    }
    if handle.is_null() {
        return Err(ReadError::Unavailable);
    }
    let key = Key(handle);
    require_unlinked(&key)?;
    Ok(key)
}

pub(super) struct View {
    key: Key,
    flag: u32,
}

impl Registry for Native {
    type SourceReader = View;

    fn source(&self, source: Source) -> Result<View, ReadError> {
        let (root, flag) = match source {
            Source::CurrentUser => (HKEY_CURRENT_USER, 0),
            Source::Machine64 => (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
            Source::Machine32 => (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
        };
        // Open a single fixed component at a time, require absent link marker
        // before using each handle, and preserve the same view flag every time.
        let mut key: Option<Key> = None;
        for leaf in [
            "Software",
            "Microsoft",
            "Windows",
            "CurrentVersion",
            "Uninstall",
        ] {
            let parent = key.as_ref().map_or(root, |key| key.0);
            key = Some(open(
                parent,
                &leaf.encode_utf16().collect::<Vec<_>>(),
                flag,
                KEY_ENUMERATE_SUB_KEYS,
            )?);
        }
        Ok(View {
            key: key.ok_or(ReadError::Unavailable)?,
            flag,
        })
    }
}

pub(super) struct Entry(Key);

impl SourceReader for View {
    type EntryReader = Entry;

    fn next(&self, index: u32) -> Result<Option<Vec<u16>>, ReadError> {
        let mut name = [0u16; MAX_KEY_UNITS + 1];
        let mut len = name.len() as u32;
        // SAFETY: owned live key; name is an initialized writable array with
        // exact length in UTF-16 units, len writable, all unused outputs null.
        let status = unsafe {
            RegEnumKeyExW(
                self.key.0,
                index,
                name.as_mut_ptr(),
                &mut len,
                null(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        match status {
            ERROR_NO_MORE_ITEMS => Ok(None),
            ERROR_SUCCESS if len as usize <= MAX_KEY_UNITS => {
                Ok(Some(name[..len as usize].to_vec()))
            }
            ERROR_SUCCESS => Err(ReadError::Invalid),
            _ => Err(error(status)),
        }
    }

    fn entry(&self, key: &[u16]) -> Result<Entry, ReadError> {
        open(self.key.0, key, self.flag, KEY_QUERY_VALUE).map(Entry)
    }
}

impl EntryReader for Entry {
    fn value(&self, field: Field) -> Result<Value, ReadError> {
        // Only names from the closed Field enum can be queried.
        let name = field
            .registry_name()
            .encode_utf16()
            .chain([0])
            .collect::<Vec<_>>();
        let mut bytes = [0u8; MAX_VALUE_BYTES];
        let mut len = bytes.len() as u32;
        let mut kind = 0;
        // SAFETY: owned live key, valid terminated field name, fixed initialized
        // byte buffer, len and kind writable, reserved pointer null. No
        // RegGetValue expansion, no size probe/unbounded allocation/retry.
        let status = unsafe {
            RegQueryValueExW(
                self.0.0,
                name.as_ptr(),
                null(),
                &mut kind,
                bytes.as_mut_ptr(),
                &mut len,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(error(status));
        }
        let data = bytes.get(..len as usize).ok_or(ReadError::Invalid)?;
        Ok(Value {
            kind,
            bytes: data.to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED;

    #[test]
    fn link_marker_probe_requires_explicit_absence_only() {
        assert_eq!(marker_status(ERROR_FILE_NOT_FOUND), Ok(()));
        assert_eq!(marker_status(ERROR_SUCCESS), Err(ReadError::Invalid));
        for ambiguous in [
            ERROR_ACCESS_DENIED,
            ERROR_MORE_DATA,
            ERROR_PATH_NOT_FOUND,
            ERROR_NO_MORE_ITEMS,
        ] {
            assert_eq!(marker_status(ambiguous), Err(ReadError::Unavailable));
        }
    }
}
