//! Experimental read-only Windows fixed NTFS volume-root boundary.
//! No subdirectory opens, no content, no write or elevation APIs.
#![deny(unsafe_op_in_unsafe_fn)]
#![cfg_attr(not(windows), forbid(unsafe_code))]

#[cfg(any(windows, test))]
fn drive_root(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    if bytes.len() == 3 && bytes[0].is_ascii_alphabetic() && bytes[1..] == *b":\\" {
        Some(s.to_ascii_uppercase())
    } else {
        None
    }
}

#[cfg(any(windows, test))]
fn volume_guid(s: &str) -> bool {
    let bytes = s.as_bytes();
    // Exact Mount Manager syntax; importantly WITH the trailing backslash so
    // CreateFile opens the directory, not a direct-access volume device.
    if bytes.len() != 49
        || !bytes[..11].eq_ignore_ascii_case(b"\\\\?\\Volume{")
        || bytes[47..] != *b"}\\"
    {
        return false;
    }
    bytes[11..47].iter().enumerate().all(|(i, c)| {
        if [8, 13, 18, 23].contains(&i) {
            *c == b'-'
        } else {
            c.is_ascii_hexdigit()
        }
    })
}

#[cfg(any(windows, test))]
fn device_mapping(s: &str) -> bool {
    let Some(suffix) = s.strip_prefix("\\Device\\HarddiskVolume") else {
        return false;
    };
    !suffix.is_empty() && suffix.bytes().all(|c| c.is_ascii_digit())
}

#[cfg(any(windows, test))]
fn single_device_mapping(data: &[u16]) -> Option<String> {
    let end = data.iter().position(|c| *c == 0)?;
    let device = String::from_utf16(&data[..end]).ok()?;
    (device_mapping(&device) && data[end..].iter().all(|c| *c == 0)).then_some(device)
}

#[cfg(windows)]
mod native;
#[cfg(windows)]
pub use native::VolumeRoot;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_literal_absolute_drive_roots_are_permitted() {
        assert_eq!(drive_root("c:\\"), Some("C:\\".into()));
        for name in [
            "C:",
            "C:/",
            "C:\\folder",
            "C:\\.",
            "C:\\\\",
            "\\\\server\\share",
            "\\\\?\\C:\\",
            "\\\\.\\PhysicalDrive0",
            "1:\\",
            " C:\\",
            "Ｃ:\\",
        ] {
            assert_eq!(drive_root(name), None, "{name}");
        }
    }

    #[test]
    fn device_output_requires_one_unambiguous_terminated_mapping() {
        let one: Vec<u16> = "\\Device\\HarddiskVolume12".encode_utf16().collect();
        assert_eq!(single_device_mapping(&one), None);
        let mut terminated = one;
        terminated.extend([0, 0]);
        assert_eq!(
            single_device_mapping(&terminated).as_deref(),
            Some("\\Device\\HarddiskVolume12")
        );
        terminated.extend("\\Device\\HarddiskVolume13".encode_utf16());
        terminated.push(0);
        assert_eq!(single_device_mapping(&terminated), None);
        assert_eq!(single_device_mapping(&[0xd800, 0]), None);
    }

    #[cfg(windows)]
    #[test]
    fn native_provider_rejects_invalid_scope_before_windows_queries() {
        for scope in [
            "C:",
            "C:/",
            "C:\\folder",
            "\\\\server\\share",
            "\\\\.\\PhysicalDrive0",
        ] {
            let result = VolumeRoot::open(scope);
            assert!(matches!(result, Err(e) if e.kind() == std::io::ErrorKind::Unsupported));
        }
    }

    #[test]
    fn mount_guid_and_device_are_strict() {
        assert!(volume_guid(
            "\\\\?\\Volume{01234567-89ab-cdef-0123-456789abcdef}\\"
        ));
        for value in [
            "\\\\?\\Volume{01234567-89ab-cdef-0123-456789abcdef}",
            "\\\\?\\Volume{01234567-89ab-cdef-0123-456789abcdeg}\\",
            "\\\\?\\Volume{01234567-89ab-cdef-0123-456789abcdef}\\folder",
            "\\\\?\\C:\\",
            "\\Device\\HarddiskVolume1",
        ] {
            assert!(!volume_guid(value), "{value}");
        }
        assert!(device_mapping("\\Device\\HarddiskVolume123"));
        for link in [
            "\\??\\C:\\folder",
            "\\Device\\Mup\\server",
            "\\Device\\HarddiskVolume",
            "\\Device\\HarddiskVolume1\\folder",
        ] {
            assert!(!device_mapping(link), "{link}");
        }
    }
}
