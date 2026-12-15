# Optional CLI tools and safety

These commands are not required to use the desktop or scan local folders.

- **Backup and restore:** `pira backup --help`. Pira supports a local encrypted restic repository, integrity checks and restore by explicit snapshot ID. Keep both the repository and password file outside the source. Restore to a fresh destination. If a restore fails after creating that folder, inspect it as unverified data; use a different new folder to retry. An incomplete snapshot may still appear in the list after a source read failure. A repository integrity check covers stored data, not unreadable files that were omitted.
- **Remote inventory:** `pira remote --help`. Supports a direct SFTP connection through rclone with a pinned host key in a `known_hosts` file. Pinned browsing hides directory entries the server reports as symbolic links. This is a listing filter, not a guarantee that an explicit remote path or an ancestor is link-free or confined to a selected folder. Remote transfers and writes are not enabled.
- **Linux copy-new sync:** `pira sync SRC DST` previews missing, non-hidden regular files immediately inside SRC. Only after reviewing the plan, rerun the same command with `--approve TOKEN`. It does not recurse, overwrite, mirror or delete. It refuses a changed plan and requires filesystem support for scoped file opening and anonymous temporary files.
- **Linux Cargo quarantine:** `pira quarantine-cargo PROJECT file.d` previews one generated dep-info file directly under a conventional Cargo `target/debug`. To move it, rerun the command with `--approve TOKEN` after review. `pira restore-cargo PROJECT RECEIPT` restores it if the name is free. Quarantine is reversible, is not general cache cleanup, and does not claim reclaimed space.
- **Package inventory:** `pira packages` lists installed packages through dpkg or pacman on Linux. `--orphans` can report pacman candidates; Pira neither updates nor removes packages.

Do not put passwords, repository keys, private paths, or host details in screenshots or issue reports. When reporting a problem, reproduce it with a synthetic folder and copy only the relevant output.
