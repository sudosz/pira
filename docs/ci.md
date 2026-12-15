# CI and release dry-runs

Pira separates CI orchestration, platform workloads, supply-chain checks and release rehearsals. One stable merge gate stays in the orchestrator:

- `ci.yml`: entry point for PRs, merge queues, main and the current alpha branch. It owns the required check and invokes local reusable workflows; no cross-run trusted handoffs.
- `platform.yml`: reusable core, CLI and native workload, called once per platform with separate job results.
- `supply-chain.yml`: advisory/license/source policy and redacted history checks. A manually triggered or weekly default-branch audit scans the full reachable history; CI scans the proven change range.
- `alpha-linux.yml`: locked release build, immutable upload and independent consumption of the unsigned Linux packages.

Reference points: [Hydra](https://github.com/ja7ad/hydra/tree/73bfb796daf9599beadd7c80016f77897ca11cac/.github/workflows) isolates signing and publication; [agent-desktop](https://github.com/vercel-labs/agent-desktop/tree/e0f9adf237f3027f9799e4cc00e83e481758c799/.github/workflows) separates supply chain, E2E, package rehearsal and release; [Zed](https://github.com/zed-industries/zed/blob/635c316ad0416d98d06e4d6f2262bb8b85fc6e43/.github/workflows/run_tests.yml#L1014-L1094) has a stable aggregate check; [Helix](https://github.com/helix-editor/helix/tree/ffcec2edeb996a0169ca50e5d3e707cf1a1fb4b4/.github/workflows) separates release preview from publication; [ripgrep](https://github.com/BurntSushi/ripgrep/tree/3e85c6c148fdce38a99ceeb9d2780dc7b03b4a4f/.github/workflows) uses artifact attestations and distinct publication scopes. Pira does not inherit their architecture coverage or signing setup.

| Gate | Evidence |
| --- | --- |
| Source and workflow policy | Locked Rust toolchain, one workspace formatting check, shell syntax, Actionlint, immutable action commits, tracked public Markdown links, and no current tracked internal plans |
| Cross-platform core and CLI | Tests and warnings-as-errors Clippy on Linux amd64, macOS Intel (x86-64) and Windows x64; real restic and loopback SFTP on Linux |
| Native desktop | Desktop test, build and lint on the three platforms above; actual Xvfb window launch on Linux |
| Supply chain | Cargo advisory, license and source checks, plus redacted secret scanning of new commits; the explicitly documented RustSec exceptions are maintenance-only notices from GPUI dependencies |
| Required cross-platform checks | A single stable merge-check name that fails if a required job fails, is skipped or is cancelled |
| Linux delivery rehearsal | An optimized build produces an unsigned Debian package and tar archive with SHA-256, build metadata, and the exact corresponding source with vendored Cargo dependencies. An independent consumer job downloads them by commit, verifies both formats, and launches the packaged desktop. |

Pull requests and merge-queue checks never use paths or commit-message filters for the required run. Push runs are restricted to main and the current alpha branch; remove the alpha exception once it is covered by an open PR to avoid duplicate runners. The core/CLI and desktop checks share one runner per platform to avoid duplicate checkout, setup and scheduling. The required macOS check uses the [standard GitHub-hosted macOS 15 Intel runner](https://docs.github.com/en/actions/reference/runners/github-hosted-runners) to avoid the ARM64 pool that cancelled the prior jobs before startup. This gate checks Intel macOS only. When available in GitHub's manual-dispatch interface, dispatch Pira CI with `verify_macos_arm64` enabled to add a separate Apple Silicon test and build on a `macos-15` ARM64 runner. That opt-in job checks the architecture of both the runner and the built binary. It is not part of the normal required check, and a queued or cancelled run does not validate Apple Silicon.

Pushing the alpha branch or main, or manually dispatching Pira CI, also runs the **unsigned Linux-only packaging rehearsal** after source policy, dependency policy and Linux checks pass. It can finish while macOS or Windows is queued. A Linux artifact does not satisfy **Required cross-platform checks**, which still fails if macOS or Windows fails, is skipped or is cancelled. Artifacts are retained for seven days.

On the GitHub repository, maintainers can configure **Required cross-platform checks** as a required check for main. The workflow does not configure branch protection. The current main branch was observed as unprotected; configure the required check separately before relying on it to block merges. Keep release access separate: these workflows do not create tags, releases, or publish to a registry. For a future approved release, require a green candidate for the exact commit, review third-party notices and platform coverage, then sign and upload through the separate release process. Native Windows/macOS build and test evidence is distinct from GUI smoke, installers, signing and notarization; those remain unverified.

Locally run `cargo fmt --all -- --check`, `cargo test --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and `python3 scripts/ci/verify-tree.py`. On Linux use `scripts/smoke-linux-desktop.sh` for a window smoke test. The package consumer `scripts/ci/verify-linux-package.sh` checks artifacts without installing anything into the host OS.
