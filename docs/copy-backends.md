# Verified copy backends

Pira's verified Copy uses a private staging file in the destination directory.
It reads and hashes the source through the opened handle, writes the bytes to
the stage, syncs the stage and reads it back in full to compare hashes. On
success it publishes without replacing an existing destination. Reviewed batch
Copy also rechecks the source and destination directory identities before
publication. A failed or cancelled verification does not publish that file.

The default copies bytes rather than requesting a source hard link or
copy-on-write clone. It does not promise metadata parity with the system copy
tool, separate physical media, or crash-durable publication on every
filesystem. Stage sync is not a sync of the final directory entry.

| Platform | Candidate mechanisms | Default and what would justify a change |
| --- | --- | --- |
| Linux | Descriptor-based cache advice, kernel copy, reflink | Keep the buffered bytes-and-hash path. Measure advice or a bounded buffer change against the same verification contract. Kernel copy must account for how the source bytes are hashed. Reflink would be a separate operation, not a verified Copy shortcut. |
| macOS | Descriptor-based `fcopyfile`, `fclonefileat`, and cache hints | Keep the buffered path. Evaluate descriptor-local hints against the same readback, cancellation and staging behavior on real hardware. Do not replace the existing source hash with a clone or a trust in the OS copy result. |
| Windows | Native file-copy APIs, sequential-scan hints, and offloaded copy | Keep the buffered path unless a candidate preserves reviewed source identity, private staging, complete hash verification and no-clobber publication. Test NTFS and a supported removable filesystem separately. |

## Why macOS keeps the buffered path

- [Apple's copyfile API](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man3/fcopyfile.3.html) can copy between two open file descriptors. Apple's [cp implementation](https://raw.githubusercontent.com/apple-oss-distributions/file_cmds/main/cp/utils.c) uses it for data copying, with cache, progress and optional sparse handling. Its result is not a source hash. Using it would require another way to bind a source hash to the data copied and to retain cancellation and progress. The locked Rust wrapper also requires unsafe state handling, while Pira's core forbids unsafe code.
- [Apple's clonefile manual](https://raw.githubusercontent.com/apple-oss-distributions/xnu/main/bsd/man/man2/clonefile.2) describes a new path on the same filesystem that initially shares data blocks with the source. It cannot populate the already-created staging file; it also copies attributes that the data-only path does not promise. It is not an interchangeable backend for the default.
- [Darwin's descriptor controls](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man2/fcntl.2.html) provide local read-ahead and cache options. These are candidates to measure, not faster defaults. Turning off caching can penalize immediate verification. A stronger flush request is a durability policy change, not a speed hint.

## Proof gates

Compare on the same hardware and filesystem, with disposable, dense files and
separate many-small-file and few-large-file cases. Record filesystem, free
space, cache conditions, and median plus tail wall time and peak memory. Include
a same-volume APFS case and, where available, a supported cross-volume case
such as APFS to external exFAT. Run ordinary system copy as a separate baseline,
without requesting clones; label its lack of Pira's staging, sync and full
readback in the measured path. For a same-contract A/B, compare two Pira builds.

Before changing a default backend, verify the stage is cleaned up after
cancellation or failure, and that a late destination collision and a changed
source do not publish or alter an existing target. Verify full byte equality,
empty files, constrained disk space and cross-volume fallback where supported.
Do not infer native macOS results from a Linux benchmark or a Darwin compile.
