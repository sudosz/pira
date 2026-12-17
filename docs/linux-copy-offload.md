# Linux copy-offload experiment

The default Copy and reviewed batch copy continue to stage, verify, sync and
publish without overwriting. The desktop does not enable this experiment.

To explicitly allow the Linux filesystem to share copy-on-write data blocks,
use `pira copy --allow-shared-extents SOURCE DESTINATION`. This remains a
verified logical file copy, not a promise of two physically independent
copies. The kernel or filesystem can choose a normal copy instead of sharing.
Use the default copy or a separate physical destination if shared backing
blocks are undesirable.

The opt-in checks local file and directory identity; uses only regular files;
stages privately; verifies the original and staged bytes with BLAKE3; and
publishes without replacing an existing path. It never deletes the source.
If the kernel cannot perform range-copy, Pira discards all staged ranges and
restarts with verified buffered I/O. Device errors, short EOF, permission
failure and disk-full errors abort without publishing. This is only for
explicitly chosen local paths, not hostile trees or remote data. Readback
verification does not guarantee physical-media persistence or health.

It is possible for this to be slower: the native transfer cannot hash source
bytes inline, and the staged copy and opened source both still have to be
read for verification. Compare with the same policies when evaluating it.
