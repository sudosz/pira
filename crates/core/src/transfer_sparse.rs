//! Preserve some holes in independent copies of known-sparse Unix files.
//!
//! The usual streaming source hash and full destination readback remain in
//! the caller. This never shares blocks with the source and never changes the
//! logical length or byte values of the file.

use std::fs::Metadata;
use std::io::{self, Seek, SeekFrom, Write};

pub(super) struct SparseStage {
    enabled: bool,
    skipped: bool,
}

impl SparseStage {
    pub(super) fn from_source(metadata: &Metadata) -> Self {
        #[cfg(unix)]
        let enabled = {
            use std::os::unix::fs::MetadataExt;
            // Only sample chunks for holes when the source already occupies
            // fewer blocks than its logical length. Dense files skip the test.
            metadata.len() >= 64 * 1024 && metadata.blocks().saturating_mul(512) < metadata.len()
        };
        #[cfg(not(unix))]
        let enabled = {
            let _ = metadata;
            false
        };
        Self {
            enabled,
            skipped: false,
        }
    }

    pub(super) fn write_chunk(
        &mut self,
        output: &mut (impl Write + Seek),
        bytes: &[u8],
    ) -> io::Result<()> {
        if self.enabled && bytes.len() >= 4096 && bytes.iter().all(|byte| *byte == 0) {
            output.seek(SeekFrom::Current(
                i64::try_from(bytes.len()).map_err(io::Error::other)?,
            ))?;
            self.skipped = true;
            return Ok(());
        }
        output.write_all(bytes)
    }

    pub(super) fn finish(&self, output: &std::fs::File, logical_len: u64) -> io::Result<()> {
        // Seeking past the end alone does not extend the file. The final
        // ftruncate will also handle a trailing hole or an all-hole source.
        if self.skipped {
            output.set_len(logical_len)?;
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use crate::transfer::verified_copy;
    use std::{
        fs::File,
        io::{Read, Seek, SeekFrom, Write},
        os::unix::fs::MetadataExt,
        sync::atomic::AtomicBool,
    };

    #[test]
    fn staged_copy_verifies_sparse_bytes_and_a_trailing_hole() {
        let folder = tempfile::tempdir().unwrap();
        let input = folder.path().join("sparse");
        let output = folder.path().join("copy");
        let mut writer = File::create(&input).unwrap();
        let total = 16 * 1024 * 1024;
        writer.write_all(b"begin").unwrap();
        writer.seek(SeekFrom::Start(8 * 1024 * 1024)).unwrap();
        writer.write_all(b"middle").unwrap();
        writer.set_len(total).unwrap();
        drop(writer);

        assert_eq!(
            verified_copy(&input, &output, &AtomicBool::new(false)).unwrap(),
            total
        );
        let source = std::fs::metadata(&input).unwrap();
        let copied = std::fs::metadata(&output).unwrap();
        assert_eq!(copied.len(), total);
        if source.blocks().saturating_mul(512) < total {
            assert!(copied.blocks().saturating_mul(512) < total);
        }
        let mut file = File::open(output).unwrap();
        file.seek(SeekFrom::End(-16)).unwrap();
        let mut trailing = [1; 16];
        file.read_exact(&mut trailing).unwrap();
        assert_eq!(trailing, [0; 16]);
    }

    #[test]
    fn staged_copy_verifies_an_all_hole_file() {
        let folder = tempfile::tempdir().unwrap();
        let input = folder.path().join("all-holes");
        let output = folder.path().join("copy");
        let len = 1024 * 1024;
        File::create(&input).unwrap().set_len(len).unwrap();
        assert_eq!(
            verified_copy(&input, &output, &AtomicBool::new(false)).unwrap(),
            len
        );
        assert_eq!(std::fs::read(output).unwrap(), vec![0; len as usize]);
    }
}
