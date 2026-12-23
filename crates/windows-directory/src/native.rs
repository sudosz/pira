//! Native metadata-only calls, confined to one selected drive root.
//! Microsoft Naming a Volume documents that the trailing backslash opens
//! the root directory rather than raw volume access.
use std::{
    io,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_TAG_INFO, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
        FILE_SHARE_WRITE, FILE_TYPE_DISK, FileAttributeTagInfo, FileIdBothDirectoryInfo,
        FileIdBothDirectoryRestartInfo, GetDriveTypeW, GetFileInformationByHandleEx, GetFileType,
        GetFinalPathNameByHandleW, GetVolumeInformationByHandleW,
        GetVolumeNameForVolumeMountPointW, OPEN_EXISTING, QueryDosDeviceW, VOLUME_NAME_GUID,
    },
};

const BUFFER_BYTES: usize = 64 * 1024;
// Only known ordinary directory attributes; all provider/reparse/offline
// and unknown attributes fail closed. Matches the core record policy.
const ORDINARY: u32 = 0x1 | 0x2 | 0x10 | 0x20 | 0x80 | 0x100 | 0x200 | 0x800 | 0x2000;

fn refused(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
fn nul_string(buffer: &[u16]) -> io::Result<String> {
    let end = buffer
        .iter()
        .position(|c| *c == 0)
        .ok_or_else(|| refused("Unterminated volume metadata"))?;
    String::from_utf16(&buffer[..end]).map_err(|_| refused("Invalid volume metadata"))
}

#[derive(Debug, PartialEq, Eq)]
struct Mapping {
    guid: String,
    device: String,
}

fn dos_device(name: &str) -> io::Result<String> {
    let name = wide(name);
    let mut buffer = [0u16; 1024];
    // SAFETY: name is NUL-terminated, output is an initialized writable
    // buffer of exactly the supplied WCHAR capacity; no files are opened.
    let count = unsafe { QueryDosDeviceW(name.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) };
    if count == 0 {
        return Err(io::Error::last_os_error());
    }
    let data = buffer
        .get(..count as usize)
        .ok_or_else(|| refused("Invalid device mapping length"))?;
    super::single_device_mapping(data)
        .ok_or_else(|| refused("Only a direct, unambiguous local volume mapping is supported"))
}

fn mapping(drive: &str) -> io::Result<Mapping> {
    let drive_wide = wide(drive);
    let device = dos_device(&drive[..2])?;
    // SAFETY: a verified literal NUL-terminated drive root, not NULL or a
    // provider path. DRIVE_FIXED (3) is the documented fixed-media result.
    if unsafe { GetDriveTypeW(drive_wide.as_ptr()) } != 3 {
        return Err(refused("Only a local fixed volume is supported"));
    }
    let mut buffer = [0u16; 64];
    // SAFETY: initialized bounded writable WCHAR buffer, input above.
    if unsafe {
        GetVolumeNameForVolumeMountPointW(
            drive_wide.as_ptr(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let guid = nul_string(&buffer)?;
    if !super::volume_guid(&guid) {
        return Err(refused(
            "Mount Manager did not return an exact volume GUID root",
        ));
    }
    if dos_device(&guid[4..48])? != device || dos_device(&drive[..2])? != device {
        return Err(refused("Volume mapping changed or is ambiguous"));
    }
    Ok(Mapping { guid, device })
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: only successful uniquely owned CreateFileW handles are wrapped.
        unsafe { CloseHandle(self.0) };
    }
}

/// One explicitly selected local volume root, pinned for enumeration.
/// No child open or arbitrary-path API is exposed.
pub struct VolumeRoot {
    handle: Handle,
    drive: String,
    mapping: Mapping,
    queries: u8,
}

impl VolumeRoot {
    pub fn open(drive: &str) -> io::Result<Self> {
        let drive = super::drive_root(drive)
            .ok_or_else(|| refused("Choose only a literal drive root, such as C:\\"))?;
        let mapping = mapping(&drive)?;
        let path = wide(&mapping.guid);
        // SAFETY: exact validated Mount Manager GUID root with trailing slash.
        // OPEN_EXISTING only; list/read attributes, no write/delete/elevation,
        // no inheritance. Final reparse handling disabled.
        let raw = unsafe {
            CreateFileW(
                path.as_ptr(),
                FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                null_mut(),
            )
        };
        if raw == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let root = Self {
            handle: Handle(raw),
            drive,
            mapping,
            queries: 0,
        };
        root.validate()?;
        Ok(root)
    }

    fn validate(&self) -> io::Result<()> {
        let h = self.handle.0;
        if mapping(&self.drive)? != self.mapping {
            return Err(refused("Selected drive mapping changed"));
        }
        // SAFETY: handle remains owned and open.
        if unsafe { GetFileType(h) } != FILE_TYPE_DISK {
            return Err(refused("Expected an ordinary disk directory"));
        }
        let mut attrs = FILE_ATTRIBUTE_TAG_INFO::default();
        // SAFETY: repr(C) output object and precise size for FileAttributeTagInfo.
        if unsafe {
            GetFileInformationByHandleEx(
                h,
                FileAttributeTagInfo,
                (&mut attrs as *mut FILE_ATTRIBUTE_TAG_INFO).cast(),
                std::mem::size_of_val(&attrs) as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        if attrs.FileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0
            || attrs.FileAttributes & !ORDINARY != 0
            || attrs.ReparseTag != 0
        {
            return Err(refused(
                "Selected root is not an ordinary non-reparse directory",
            ));
        }
        let mut path = [0u16; 64];
        // SAFETY: owned handle; initialized fixed WCHAR buffer. Normalized
        // GUID result must be precisely the original volume root, not a child.
        let count = unsafe {
            GetFinalPathNameByHandleW(h, path.as_mut_ptr(), path.len() as u32, VOLUME_NAME_GUID)
        };
        if count == 0 {
            return Err(io::Error::last_os_error());
        }
        let count = count as usize;
        if count >= path.len()
            || path[count] != 0
            || !nul_string(&path)?.eq_ignore_ascii_case(&self.mapping.guid)
        {
            return Err(refused(
                "Opened handle does not identify the selected volume root",
            ));
        }
        let mut fs_name = [0u16; 16];
        // SAFETY: only filesystem name requested; other output pointers NULL.
        if unsafe {
            GetVolumeInformationByHandleW(
                h,
                null_mut(),
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                fs_name.as_mut_ptr(),
                fs_name.len() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        if nul_string(&fs_name)? != "NTFS" {
            return Err(refused("Experimental root listing supports NTFS only"));
        }
        Ok(())
    }

    /// Exactly one bounded, metadata-only directory-record query.
    /// Caller owns the fixed query/row limit and parses only successful output.
    pub fn query(&mut self, restart: bool, bytes: &mut [u8]) -> io::Result<()> {
        if bytes.len() != BUFFER_BYTES || !(bytes.as_ptr() as usize).is_multiple_of(8) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Expected aligned 64 KiB record buffer",
            ));
        }
        if self.queries >= 32 || restart != (self.queries == 0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "One first-page enumeration of at most 32 queries is supported",
            ));
        }
        self.queries += 1;
        bytes.fill(0);
        self.validate()?;
        let class = if restart {
            FileIdBothDirectoryRestartInfo
        } else {
            FileIdBothDirectoryInfo
        };
        // SAFETY: owned validated directory handle and initialized exact-size
        // aligned writable buffer. Directory enumeration only, no child opens.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                self.handle.0,
                class,
                bytes.as_mut_ptr().cast(),
                bytes.len() as u32,
            )
        };
        let result = if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        };
        // Capture OS error before any further calls; never publish stale data.
        self.validate()?;
        result
    }
}
