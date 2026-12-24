# Cleanup safety and scope

Pira's ordinary Cleanup view and `pira clean` propose possible generated files. They do not select, move, or delete them. A path match is a hint, not proof that a file is disposable or that an application is idle. The observed sizes are not a promise of free space.

| Reference | Takeaway for Pira | What we do not adopt |
| --- | --- | --- |
| [Ballast](https://github.com/reloadlife/ballast/tree/2c213b24765d214d97cdb9db1e12b57702b7c53a) | Explain why each artifact appeared, prefer project evidence over folder names, and make blocked and review-only states obvious. | Preselecting candidates, blanket browser-cache cleanup, automatic or permanent purge, and generic tool commands. |
| [BleachBit](https://github.com/bleachbit/bleachbit) and [CleanerML](https://docs.bleachbit.org/cml/cleanerml/) | Preview before action and apply exclusions consistently. Keep proposed detector rules declarative and versioned. | Executable or downloaded cleaner scripts and an optional approval step. |
| [Mole](https://github.com/tw93/Mole/blob/main/docs/SECURITY_DESIGN.md) | Separate developer tools and system data, with a fail-closed scope. | Emptying Trash as part of general cleaning. |
| [Czkawka](https://github.com/qarmin/czkawka/blob/master/instructions/FAQ.md) | Keep duplicate detection and actual byte verification separate from ordinary cleanup; preserve a chosen reference copy. | Falling back to permanent deletion when Trash is unavailable. |
| [CCleaner Custom Clean](https://support.ccleaner.com/articles/en_US/Master_Article/custom-clean-s-analysis-and-results-function) | Summarize candidate counts and sizes by category, then let users inspect exact items. | A drive wiper or registry cleaner inside Cleanup. |

## Storage by purpose

Overview uses purpose as a separate, read-only axis from file-format categories. The approach is informed by [Ballast's location breakdown](https://github.com/reloadlife/ballast/tree/f2292bba822a004d33da40308833c35d1be7a27b), [Magnifico's plan and path deduplication](https://github.com/wfpaisa/Magnifico/tree/292fdf71b6f75ff30ecf82ed3d94de99b5f0a3be), and [Purge's categorized space and unclassified group](https://github.com/jithin-sabu/purge-app/tree/80d85c5e388d988593626fb650128573c31fe029). Pira independently partitions only its existing indexed logical file sizes, reusing the normal review-only cleanup planner's evidence and known native folder locations. The most specific compatible location can win; ambiguous or protected scopes remain unclassified, except the explicitly recognized Trash location. No file ownership, physical allocation, or reclaimable amount is inferred. Unsupported locations are unavailable rather than zero, and missing inventory bytes never become a fabricated “system data” remainder. Nothing in this view grants cleanup permissions or creates new filesystem operations.

## Implemented versus planned

- **Now:** Cleanup recognizes a narrow set of Cargo, CPython, npm, Vite, Ruff and pytest layouts. It omits known browser, version-control metadata, key and Trash namespaces from normal review. This protection is based on known names, not detection of every relocated application profile. The separate explicit Firefox inspection is read-only and is not in the desktop Cleanup view.
- **Now:** Cargo, Vite, Ruff and pytest project markers come exclusively from the selected scan's immutable inventory. Building or filtering suggestions does not issue a new manifest metadata syscall or reopen a file; a marker outside the scanned scope will not qualify. Rescan explicitly for changes.
- **Now:** Copy summary exports a plain-text report of every visible suggestion group (not just the active filter or first 50 rows), including counts, indexed logical bytes and scan coverage. It excludes all paths, raw file names and rule text, and never performs cleanup.
- **Now:** On supported Linux filesystems, inspect the logical and allocated size of a specific suggestion. Allocated bytes are not guaranteed reclaimable; multiple hard links, shared extents and snapshots matter. The manual Linux Hold flow keeps the data on disk and does not free space.
- **Now:** Linux single-file and batch holds reject known browser/profile locations, familiar browser state filenames, and protected Trash or recovery namespaces. New Cargo holds also reject known protected project locations. These checks do not detect every relocated profile and do not disable restoration of previously held files.
- **Next:** Expand read-only detection only when there is positive platform or project evidence. Show why an item was skipped. Before enabling an action, add an exact per-item plan and explicit approval, current identity and active-use checks where reliable, a durable recovery receipt, and post-action reporting. Keep unsupported cases blocked, not silently permanent.

[Media sanitization](https://csrc.nist.gov/pubs/sp/800/88/r2/final) is separate from storage cleanup, ordinary permanent deletion, and moving to Trash. Pira Cleanup neither sends drive erase commands nor promises secure erasure or recovery. Copy-on-write, flash wear-leveling and inaccessible device regions make overwrite-based claims inappropriate for a generic cleaner.


## Vite dependency prebundle review

The [Vite dependency optimizer guide](https://vite.dev/guide/dep-pre-bundling#file-system-cache) documents the default dependency cache. Pira suggests individual direct JavaScript and source-map files in `node_modules/.vite/deps` only when the same scan includes the adjacent project manifest, optimizer cache package manifest and optimizer metadata marker. These are names observed in the index, not validated contents. No additional filesystem probe is needed, custom cache locations and protected paths are ignored, and nothing is selected or moved. Stop the development server before reviewing; rebuilding can affect offline work and development time.


## Ruff lint and format cache review

[Ruff’s settings](https://docs.astral.sh/ruff/settings/#cache-dir) document the default project-local `.ruff_cache`, and its [cache implementation](https://github.com/astral-sh/ruff/blob/main/crates/ruff/src/cache.rs) uses stable version directories, decimal package/settings keys and cache markers. Pira suggests direct files in `.ruff_cache/<major.minor.patch>/<u64 key>` only when the same scan includes an adjacent project configuration (`pyproject.toml`, `ruff.toml` or `.ruff.toml`), `CACHEDIR.TAG` and `.gitignore`. Those are names in the inventory, not proof of contents or active use. It does not inspect custom cache paths, prerelease layouts or plugin data, and never suggests the marker or configuration files. Stop active lint/format checks before reviewing. Nothing is selected, moved or removed; a repeat check may be slower after external cleanup. Use `pira clean /path/to/project --kind ruff-cache` for scoped inspection.


## pytest test-state cache review

The [pytest cache documentation](https://docs.pytest.org/en/stable/how-to/cache.html) and [cache provider implementation](https://docs.pytest.org/en/stable/_modules/_pytest/cacheprovider.html) describe the default project-local `.pytest_cache`, its support files and built-in `nodeids` and `lastfailed` values. Pira suggests only those two direct files under `.pytest_cache/v/cache` when the same scan contains adjacent `pytest.ini`, `.pytest.ini` or `pyproject.toml` plus the cache’s `CACHEDIR.TAG`, `.gitignore` and `README.md`. Their names are inventory evidence, not verified contents or proof of project ownership. Known protected or browser paths, nested dependency/virtual-environment/build trees, other cache keys, plugin data, markers and custom layouts are omitted. Nothing is selected or removed; external removal can reset remembered test IDs and last-failed or failed-first behavior. Stop active tests before review. Use `pira clean /path/to/project --kind pytest-cache` to inspect only these hints.
