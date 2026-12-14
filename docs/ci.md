# CI and release dry-runs

Pira follows the job separation used in [agent-desktop's workflows](https://github.com/vercel-labs/agent-desktop/tree/main/.github/workflows), without copying its platform credentials or assuming equivalent runner coverage.

| Gate | Evidence |
| --- | --- |
| Source and workflow policy | Locked Rust toolchain, one workspace formatting check, shell syntax, Actionlint, immutable action commits, and no current tracked internal plans |
| Cross-platform core and CLI | Tests and warnings-as-errors Clippy on Linux, macOS and Windows; real restic and loopback SFTP on Linux |
| Native desktop | Desktop test, build and lint on all three systems; actual Xvfb window launch on Linux |
| Supply chain | Cargo advisory, license and source checks, plus redacted secret scanning of new commits; the explicitly documented RustSec exceptions are maintenance-only notices from GPUI dependencies |
| Required cross-platform checks | A single stable merge-check name that fails if a required job fails, is skipped or is cancelled |
| Linux delivery rehearsal | An optimized build produces an unsigned Debian package and tar archive with SHA-256 and source metadata. An independent consumer job downloads them by commit, verifies both formats, and launches the packaged desktop. |

Pull requests, merge-queue checks and feature pushes run the validation gates. Pushing the alpha branch or main, or manually dispatching Pira CI, also runs the Linux packaging rehearsal **after** all required gates pass. Artifacts are retained for seven days.

On the GitHub repository, maintainers can configure **Required cross-platform checks** as a required check for main. A passed workflow alone does not establish that branch protection has been configured. Keep release access separate: these workflows do not create tags, releases, or publish to a registry. For a future approved release, require a green candidate for the exact commit, review third-party notices and platform coverage, then sign and upload through the separate release process. Native Windows/macOS build and test evidence is distinct from GUI smoke, installers, signing and notarization; those remain unverified.

Locally run `cargo fmt --all -- --check`, `cargo test --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and `python3 scripts/ci/verify-tree.py`. On Linux use `scripts/smoke-linux-desktop.sh` for a window smoke test. The package consumer `scripts/ci/verify-linux-package.sh` checks artifacts without installing anything into the host OS.
