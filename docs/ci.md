# CI and release dry-runs

Pira separates CI orchestration, platform workloads, supply-chain checks and release rehearsals. One stable merge gate stays in the orchestrator:

- `ci.yml`: entry point for PRs, merge queues, main and explicit manual dispatch. It owns the required cross-platform and package rehearsal checks and invokes local reusable workflows; no cross-run trusted handoffs.
- `platform.yml`: reusable core, CLI and native workload, called once per platform with separate job results.
- `supply-chain.yml`: advisory/license/source policy and redacted history checks. A manually triggered or weekly default-branch audit scans the full reachable history; CI scans the proven change range.
- `alpha-linux.yml`: locked release build, immutable upload and independent consumption of the unsigned Linux packages.
- `alpha-windows.yml`: independent Windows x64 runner consumes the unsigned optimized portable ZIP and corresponding source produced by the existing Windows platform job.
- `alpha-macos.yml`: independent same-architecture macOS runner consumes the native optimized portable app, CLI and corresponding source produced by the existing macOS platform job.

Reference points: [Hydra](https://github.com/ja7ad/hydra/tree/73bfb796daf9599beadd7c80016f77897ca11cac/.github/workflows) isolates signing and publication; [agent-desktop](https://github.com/vercel-labs/agent-desktop/tree/e0f9adf237f3027f9799e4cc00e83e481758c799/.github/workflows) separates supply chain, E2E, package rehearsal and release; [Zed](https://github.com/zed-industries/zed/blob/635c316ad0416d98d06e4d6f2262bb8b85fc6e43/.github/workflows/run_tests.yml#L1014-L1094) has a stable aggregate check; [Helix](https://github.com/helix-editor/helix/tree/ffcec2edeb996a0169ca50e5d3e707cf1a1fb4b4/.github/workflows) separates release preview from publication; [ripgrep](https://github.com/BurntSushi/ripgrep/tree/3e85c6c148fdce38a99ceeb9d2780dc7b03b4a4f/.github/workflows) uses artifact attestations and distinct publication scopes. Pira does not inherit their architecture coverage or signing setup.

| Gate | Evidence |
| --- | --- |
| Source and workflow policy | Locked Rust toolchain, one workspace formatting check, shell syntax, Actionlint, immutable action commits, tracked public Markdown links, and no current tracked internal plans |
| Cross-platform core and CLI | Tests and warnings-as-errors Clippy on Linux amd64, macOS Intel (x86-64) and Windows x64; real restic and loopback SFTP on Linux |
| Native desktop | Desktop test, build and lint on the three platforms above; actual Xvfb window launch and required Explorer, Transfer Verify and Cut/undo interaction fixtures on Linux |
| Supply chain | Cargo advisory, license and source checks, plus redacted secret scanning of new commits; the explicitly documented RustSec exceptions are maintenance-only notices from GPUI dependencies |
| Required cross-platform checks | A stable merge-check name; main, PR, merge-queue and manual runs fail unless source, dependency and all three native platform jobs succeed |
| Required package rehearsal checks | A separate release-candidate check on main pushes and explicit branch dispatch; requires the cross-platform gate and all three unsigned package consumers (plus Apple Silicon if requested) |
| Linux delivery rehearsal | An optimized build produces an unsigned Debian package and tar archive with SHA-256, build metadata, and the exact corresponding source with vendored Cargo dependencies. An independent consumer job downloads them by commit, verifies both formats, and launches the packaged desktop. A subsequent clean Ubuntu 24.04 amd64 container checks APT install, the installed CLI and launcher, and purge with preservation of a disposable user's preferences. |
| Windows delivery rehearsal | The existing Windows x64 build stages an optimized portable ZIP and checksum-bound exact source with vendored dependencies. A second native runner checks notices, metadata, Windows executable headers, an extracted CLI scan and the desktop executable's pre-GUI argument path. The optimized candidate also attempts the native UI Automation probe and explicitly reports a noninteractive runner as not tested. An additional independent CircleCI portable verifier launches the packaged Transfer window and checks Verify-only activation and distinct file pickers using native UI Automation when the runner is interactive; otherwise it reports the GUI check as not tested. [Job 217, #65](https://app.circleci.com/pipelines/circleci/M1sPbQXusraSSUT38BQX9F/535e96f9-e3ba-4e83-a8ce-df217d11b203/65?useNewPipelines=false) passed this narrow GUI check at `081ce30`. [Job 233, #68](https://app.circleci.com/pipelines/circleci/M1sPbQXusraSSUT38BQX9F/535e96f9-e3ba-4e83-a8ce-df217d11b203/68?useNewPipelines=false) at `b31c208` passed both that check and the explicit Apps inventory request (889 observed records) with reset on leave/reopen. Program names were not logged. |
| macOS delivery rehearsal | A portable tarball contains a standard `Pira.app` and a companion CLI. The checksum also binds exact vendored source and build metadata. A second macOS runner validates the bundle plist, thin executable architecture, the extracted CLI scan and desktop argument handling before graphics. This neither opens a window nor verifies Finder or Gatekeeper. |

The required runs never use documentation-only, path, or commit-message shortcuts. Push runs are restricted to main; open a PR for review-branch changes. This avoids duplicate full runners for each PR update. The core/CLI and desktop checks share one runner per platform to avoid duplicate checkout, setup and scheduling. The required macOS check uses the [standard GitHub-hosted macOS 15 Intel runner](https://docs.github.com/en/actions/reference/runners/github-hosted-runners) to avoid the ARM64 pool that cancelled the prior jobs before startup. This required gate checks Intel macOS only. The unsigned portable rehearsal runs on Intel by default. When available in GitHub's manual-dispatch interface, dispatch Pira CI with `verify_macos_arm64` enabled to add a separate Apple Silicon test and build on a `macos-15` ARM64 runner. That opt-in also runs a separate native Apple Silicon package consumer, checking the architecture of both the runner and the built binaries. It never uses an Intel artifact. It is not part of the normal required check, and a queued or cancelled run does not validate Apple Silicon.

On GitHub-hosted Ubuntu 24.04 VMs, native tests, Explorer tools and Linux package build/verification use only the runner’s signed Ubuntu archive for both APT update and install. The helper keeps Ubuntu mirror failover, excludes unrelated vendor feeds without editing system sources, and fails on unexpected archive configuration or download errors. Local and self-hosted runs keep their normal APT sources. The package builder installs compilation dependencies only. The independent consumer resolves the verified package’s declared dependencies and recommendations plus its headless window-test tools without installing Pira or a compiler. The clean install/purge container uses its own stock Ubuntu sources. GitHub Actions acquires the same immutable Ubuntu amd64 manifest from Docker Hub or its public ECR mirror, with one bounded pull attempt per registry. The acceptance test runs exactly once in a fresh container with read-only mounts for source and artifacts; a failed test or failure to acquire the image from both registries fails the job.

Main pushes or explicit maintainer dispatches of a branch also run the
**unsigned Linux packaging rehearsal** after source policy, dependency policy
and Linux checks pass. Windows and macOS producers wait for source and
dependency policy before any upload, and separate consumers use the current
run's artifacts. PR and merge-queue events do not publish package
rehearsal or screenshot artifacts. A **Required package rehearsal checks**
result is separate from the cross-platform merge gate; it requires all
applicable artifact consumers and the cross-platform gate. A skipped package
gate on a PR or merge-group run is not package evidence. For an exact
pre-merge candidate, dispatch its reviewed branch explicitly and check the
run's commit. Artifacts are retained for seven days.

All Linux native runs exercise Explorer, Transfer Verify-only and receipt-backed
Cut/undo on isolated X11 displays with synthetic files. Individual results are
recorded before a fail-closed gate requires success for all three. On trusted
main pushes and explicit branch dispatches, fixture-only screenshots may be
kept for seven days for visual QA.

On the GitHub repository, maintainers can configure **Required cross-platform checks** and the separately reviewed security analysis checks as required checks for main. Do not require the trusted-event-only package gate on PR/merge-group events; instead require a successful exact-commit package gate for release review. The workflow does not configure branch protection. Verify the live rule before relying on it to block merges; workflow status alone cannot establish protection. Keep release access separate: these workflows do not create tags, releases, or publish to a registry. For a future approved release, require a green candidate for the exact commit, review third-party notices and platform coverage, then sign and upload through the separate release process. Native Windows/macOS build and loader checks are distinct from GUI smoke, installers, signing and notarization. Narrow Windows Transfer and Apps UI smokes have passed; full Windows GUI usage, macOS GUI, installers, signing and notarization remain unverified. The macOS rehearsal does not distribution-sign or modify the linked binaries; ARM executables may carry the toolchain’s ad-hoc signature, which is not Developer ID or notarization.

### Native Windows MSI and macOS DMG companion rehearsal

The isolated `native-installers.yml` workflow wraps the exact signed, immutable Alpha.4 portable assets on standard hosted Windows x64, macOS Intel and macOS Apple Silicon runners; it does not rebuild the application or upload Actions artifacts. In its default mode it prints verified output hashes to the run logs and discards the native files when each runner exits. Passing evidence is not a distributable installer.

For an explicitly approved companion draft, the owner first creates a new unpublished prerelease with tag `v0.1.0-alpha.4-installers.1` targeting the full Alpha.4 source commit `d330c13828fecb23badfb53c9edabbecf35c2b2b`. Never alter the already published Alpha.4 release. Set the repository variables `PIRA_NATIVE_INSTALLERS_DRAFT_ID` (numeric existing draft ID) and `PIRA_NATIVE_INSTALLERS_COMMIT` (exact reviewed packaging commit) before pushing that commit to `review/native-installers-alpha4`. Do not run with an old or partial variable pair. The temporary per-target job token receives contents write only in this explicit mode, and is passed as an environment variable only to the draft preflight and upload steps. Each runner validates the draft state and owner before building, checks the exact output inventory and hashes, stages its installer and three target-specific receipts, and verifies the API-returned digest and size on the still-unpublished draft. Existing assets are never deleted or replaced. A partial failure leaves the draft unpublished; independently review the inventory before another action. No workflow creates or publishes a release. Once the approved run is over, clear both temporary variables. Publishing the companion is a separate owner decision after all native gates and independent digest checks. No Authenticode, Developer ID/notarization or native publisher trust is asserted.

After the first companion run, the Windows native installer lifecycle passed but the output inventory check failed before upload. The two verified macOS DMGs and their six receipts remain on the existing unpublished draft. If a separate Windows-only correction is authorized, use `review/native-installers-alpha4-windows` with that exact reviewed commit and the same two temporary variables. The correction pins the original companion draft ID and all eight Mac asset digests/sizes; it refuses any missing or changed asset, any Mac upload, and any overwrite. The MSI linker puts debug outputs in the dedicated disposable work directory (not the upload directory), and the verifier logs the exact output inventory while still rejecting unknown entries. This path does not rerun macOS or rebuild the application.

Standard public repository runner compute is documented as free by [GitHub](https://docs.github.com/en/actions/reference/runners/github-hosted-runners). Release asset size/bandwidth terms are separate from Actions artifact storage; see [GitHub Releases](https://docs.github.com/en/repositories/releasing-projects-on-github/about-releases). This workflow does not use Actions artifact or cache storage. Those terms do not authorize any spend or public release.

Locally run `cargo fmt --all -- --check`, `cargo test --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and `python3 scripts/ci/verify-tree.py`. On Linux use `scripts/smoke-linux-desktop.sh` for a window smoke test. The Linux consumer checks the exact unsigned bundle inventory, hashes, commit and lockfile before dependency installation or use of artifacts. Before extraction or launch, it also checks that the Debian and portable archives contain the same expected regular files and permissions, and that launcher, icon and notices match the checkout. Run `bash scripts/ci/verify-linux-package.sh ARTIFACT_DIRECTORY FULL_COMMIT_SHA` from a matching checkout to verify the artifact and run the native smoke test without installing Pira. The consumer also exercises the reviewed-copy and Verify commands from each extracted CLI, with Unicode and literal-percent paths, stale approval rejection, and no overwrite. The separate lifecycle check uses the digest-pinned official Ubuntu image, resolves package dependencies before installing test tools, and exercises the installed desktop entry and the same CLI transfer contract as an unprivileged user. Transfer fixtures are disposable and never target user files. The standard install/purge rehearsal is not the separate opt-in upgrade test. Both are unsigned checks on Ubuntu 24.04 amd64, not evidence for other distributions or permission to publish an installer.

See [offline signed release verification](release-verification.md) for the release trust contract and synthetic Linux candidate tests. The Linux package producer binds the exact committed Cargo.lock into BUILD-INFO.txt, and its independent consumer checks that binding against the committed lockfile before recording the verified inventory digest for later review. The digest is not signing or provenance attestation; unsigned CI dry runs do not satisfy the release trust contract.


### Optional CircleCI native copy validation

To validate Core and CLI on Linux and Windows without requesting a macOS
runner, trigger main with
`run_native_copy_linux_windows_only=true` and all other manual parameters
false. The workflow has no macOS job or dependency. Run macOS separately with
`run_native_copy_macos_only=true` when a runner is available. Both lanes are
opt-in. `run_native_copy_validation=true` still runs the full three-platform
matrix and suppresses both separate lanes so jobs cannot run twice.
The Windows job also tests reviewed transfers through the built CLI on
synthetic paths. These are test workflows, not benchmark, installer, GUI,
or release checks.
The two-platform workflow does not satisfy any required macOS check.

### Optional CircleCI Windows portable acceptance

On main, enable only `run_windows_portable_validation`.
An x64 Windows CircleCI runner builds the locked unsigned debug ZIP and corresponding
vendored source. A second x64 Windows runner verifies the exact revision, package
inventory and extracted executable headers before exercising the extracted CLI
and the desktop's pre-GUI argument path. The CLI checks a scan and a reviewed
transfer in disposable directories. Only the verification job retains the
candidate artifacts. On interactive runners the verifier also launches the
packaged desktop for the scoped Transfer/Verify and explicit Apps inventory UI Automation checks; a
noninteractive runner explicitly reports it as not tested. This is not an
installer, upgrade, full GUI acceptance, signed release, or Windows benchmark,
and it does not schedule a macOS job.

### Optional CircleCI desktop smoke

When GitHub-hosted tests aren't being used, run the main
CircleCI pipeline with `run_desktop_smoke_linux=true` and the other manual
workflow parameters false. Check that the configuration and checkout branches
both point to the intended main revision. The Linux job builds that
revision and runs separate Explorer, Properties, treemap, Transfer Verify,
Cut/undo and private transfer report fixtures. It also exercises accessible
navigation, Cleanup, live folder browsing, backup retention preview, scan
coverage, Apps inventory and first-run sample/Help. [Validation #66](https://app.circleci.com/pipelines/circleci/M1sPbQXusraSSUT38BQX9F/535e96f9-e3ba-4e83-a8ce-df217d11b203/66?useNewPipelines=false), job 225 at `255bf16`, passed grouped permission issues, indexed folder shares, exact path copying, rescan and Apps keyboard navigation on synthetic fixtures. Fixtures use private X11 displays and the relevant
tests use private D-Bus sessions. The retention fixture checks two independent
groups, paging and exact clipboard values against a synthetic read-only
provider, not a real repository or pruning. Button roles are compared by
AT-SPI enum rather than version-dependent display names. The job records
each result and retains only synthetic screenshots. This is not a package,
upgrade, or Windows/macOS GUI check; it does not replace the required release checks.

### Linux compilation caches

The optimized Linux job restores Cargo's locked download cache from the native
Linux checks. A separate bounded sccache store reuses compiler outputs for the
same Rust toolchain, lockfile, architecture, and Linux dependency setup. Builds
still run with `--locked`; timing and cache statistics are recorded per run.
Neither the artifact checks nor the clean APT lifecycle use these caches. The
lifecycle pulls the same digest-pinned Docker Official Ubuntu image from
its AWS public mirror.

### Linux upgrade acceptance

The standard alpha rehearsal does not test upgrades. A separate CircleCI rehearsal verified alpha.1 → alpha.2 on disposable Ubuntu 24.04 amd64. For another candidate, use an authentic, independently verified older amd64 Pira `.deb` and its trusted SHA-256. Do not repack a candidate under a lower version.

- Inspect the pair without installing: `bash scripts/ci/verify-linux-upgrade.sh review BASELINE_DEB BASELINE_SHA256 CANDIDATE_DIR FULL_COMMIT_SHA` from the candidate checkout.
- For read-only validation of the staged archive bytes, replace `review` with `preflight`. It does not run APT.
- Run the same command with `accept` only as root in a fresh disposable Ubuntu 24.04 amd64 container, with `PIRA_TEST_DISPOSABLE=1`. This uses APT to install the baseline and replace it in place, verifies the exact installed files and launches each version as an unprivileged test user. It launches both versions with separate legacy Light/reduced-motion and explicit System/reduced-motion fixtures, verifying both preference files stay byte-for-byte unchanged through upgrade and purge.

The upgrade run requires two distinct Debian versions. Review fixtures only check rejection and ordering; they do not supply an upgrade baseline, exercise real user data, or verify signing. On CircleCI, set both `run_debian_payload_validation` and `run_apt_upgrade_rehearsal` for a newer main build. This rebuilds the pinned alpha.1 source as the test baseline and runs APT inside a separate digest-pinned Ubuntu container. The rebuilt baseline is not asserted to be byte-identical to an earlier artifact.

### Optional CircleCI Debian package check

On main, enable only `run_debian_payload_validation` to
build the locked release binaries on Ubuntu 24.04 and hand the unsigned
Debian package, portable archive and corresponding source to a separate
machine. The consumer accepts a single producer for the current workflow
and exact commit. It verifies the manifest, package layout and public source
bundle before launching the extracted desktop. Only a verified bundle is
kept as a job artifact. This check does not install, sign or publish Pira;
clean installation, upgrade and distribution remain separate checks.

For a clean installation rehearsal without a prior version, enable both
`run_debian_payload_validation` and `run_apt_install_rehearsal`. The latter
defaults to off. The verifier passes only the exact checkout and reviewed
bundle into a fresh, digest-pinned Ubuntu 24.04 amd64 container, both
read-only. APT installs the package inside that container. The test verifies
the installed bytes, scans a fixture with the installed CLI and opens Pira
through its installed desktop entry as a non-root user. It then purges the
package and checks that the fixture's preference file is unchanged. This
does not install on the runner, test upgrades, or create a public release.

For the Linux backup scheduler smoke, set both
`run_debian_payload_validation=true` and `run_backup_scheduler_smoke=true`
on main. This is off by default. After package
verification, a disposable Ubuntu VM runs the exact extracted CLI as a
new unprivileged user. The check waits for a real calendar firing, restores
the one fixture snapshot, and compares its bytes. It then disables and
stops the timer, restarts that user manager and confirms that the next
due slot creates no backup. The job reports the commit, CLI digest and
scheduler/provider versions without exporting the test repository.
It does not install Pira, run timers on user machines, simulate a real
suspend, or verify backup support on other platforms.


## Branch cutover checklist

These are the intended policies for the cutover of an experimental branch
into main. They describe the coordinated configuration in this checkout, not
proof that the branch has been merged or repository protection is enabled.

1. Confirm push triggers for the native and [security analysis](security-analysis.md)
   workflows are main-only. PRs and merge queues run the full cross-platform
   gate, including Linux interaction checks, with no documentation-only fast
   lane. Keep artifact producers and consumers on trusted main pushes and
   explicit branch dispatches.
2. Keep the opt-in [CircleCI](../.circleci/config.yml) lanes aligned with main.
   Retain the exact-checkout, platform and disposable-runner constraints in
   [the APT install](../scripts/ci/circle-debian-install.sh),
   [upgrade](../scripts/ci/circle-debian-upgrade.sh) and
   [scheduler](../scripts/ci/circle-backup-scheduler.sh) scripts, and their
   [policy tests](../scripts/ci/test-verify-linux-install.py). Keep tags ignored.
3. Before merging, verify the live branch protection and required check names,
   and review the exact PR checks and security alerts. The workflow does not
   configure protection. An explicitly dispatched candidate must also pass the
   package rehearsal gate for the selected commit. After merging, check the
   exact new main commit; older branch artifacts are not its evidence.
4. Only use the [README quick start](../README.md#try-the-alpha) and
   [user guide](usage.md#try-the-alpha) as default-branch instructions once
   the intended revision is actually merged. If reviewing an unmerged change,
   build that reviewed checkout instead. Sign and publish only after satisfying
   the [release trust contract](release-verification.md).
