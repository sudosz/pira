# Implementation status

This table is intentionally conservative. A specification, a visible control, or a dependency is not a completed feature.

| Surface | Current evidence |
| --- | --- |
| Local scan, extension category, logical bytes, Unix allocated bytes | Linux core tests |
| Full-content BLAKE3 duplicate candidate groups | Linux core tests; no deletion or byte-by-byte confirmation yet |
| Cleanup suggestions | Linux core tests; unselected, non-executable proposals |
| Metadata inventory and size diff | Linux core tests |
| Local copy to a new destination | Linux core tests; no overwrite, content verification |
| Optional tool discovery | CLI implementation; not a package manager |
| Native desktop | Linux GPUI build and Xvfb screenshots from synthetic data |
| Windows/macOS | Unverified |
| Remote, backup, restore, synchronization, package actions, drive health, Jev | In scope, not yet implemented |
| Signed installers, registry distribution, releases | Not yet available |

No performance targets have been established by a representative benchmark. The screenshot data is synthetic; sparse files intentionally occupy less physical storage than logical size.
