# Platform support

Pira is an early alpha. A passing compilation job is not an installer test or evidence that the desktop UI runs properly on that OS.

| Platform | What we verify | Distribution |
| --- | --- | --- |
| **Linux x86-64** | Hosted tests and native desktop launch; desktop interactions tested under X11 on synthetic folders | Unsigned Debian and tar artifacts are verified and launched after extraction. A separate clean Ubuntu 24.04 amd64 rehearsal installs the package with APT, opens its desktop entry as a non-root user, and purges it while preserving synthetic preferences. A separate opt-in rehearsal verified alpha.1 → alpha.2 on Ubuntu 24.04 amd64. The user-local one-command installer targets Linux x86-64 with glibc 2.39+ and libxcb/libxkbcommon/libxkbcommon-x11; other Linux architectures and older glibc fail closed. |
| **Windows x64** | Hosted CLI/core/desktop tests; selected native desktop flows on an interactive Windows runner | Independently verified unsigned portable debug ZIP and corresponding source. The one-command Windows installer stages the reviewed portable ZIP per user, keeps older versions, and exposes `-Rollback`; native Windows execution of this bootstrap, Authenticode, and MSI installation remain unverified here. |
| **macOS Intel** | Hosted CLI/core/desktop builds and tests, with a separate executable architecture check | Independent CI verifies an unsigned x86-64 debug app bundle and its source, then runs the extracted CLI and exercises the desktop argument parser. The one-command installer verifies the signed release metadata and portable archive, links `Pira.app` into `~/Applications`, and does not bypass Gatekeeper. No native macOS bootstrap installation, GUI launch, distribution signing, or notarization verification here. |
| **macOS Apple Silicon** | Separate opt-in workflow; Intel results do not establish ARM64 support | No hosted Apple Silicon result established by the standard matrix. |

The Linux packaging results above do not cover other distribution releases or architectures. The unsigned Linux binaries require glibc 2.39 or newer; the user-local installer fails closed on older glibc and missing runtime libraries instead of installing an unverified or broken payload. The same CI run does not certify a software stack outside the environment shown above. The [offline Debian signature verifier](release-verification.md) is a release prerequisite, not signed distribution or an installer. The public Alpha.4 prerelease and its companion unsigned installers are linked from the README; no AUR, Homebrew, or Windows package-manager listing is required by the one-command installer.

For workflow scope, artifacts and release boundaries, see [CI and packaging](ci.md). Check the run for the commit you are testing rather than treating a different branch's badge as evidence.

## Windows x64 evidence

- [Validation #65](https://app.circleci.com/pipelines/circleci/M1sPbQXusraSSUT38BQX9F/535e96f9-e3ba-4e83-a8ce-df217d11b203/65?useNewPipelines=false), job 217 at `081ce30`: launched the packaged desktop and used native UI Automation to switch to Verify only and find both named file pickers; no files were selected or copied.
- [Validation #68](https://app.circleci.com/pipelines/circleci/M1sPbQXusraSSUT38BQX9F/535e96f9-e3ba-4e83-a8ce-df217d11b203/68?useNewPipelines=false), job 233 at `b31c208`: repeated Verify and confirmed explicit Apps inventory.
- [Validation #73](https://app.circleci.com/pipelines/circleci/M1sPbQXusraSSUT38BQX9F/535e96f9-e3ba-4e83-a8ce-df217d11b203/73?useNewPipelines=false), job 264 at `adcac19`: confirmed actual indexed file size order in both directions through UI Automation, without changes to synthetic file bytes or modification times; Modified was hidden in the compact layout.
- [Validation #76](https://app.circleci.com/pipelines/circleci/M1sPbQXusraSSUT38BQX9F/535e96f9-e3ba-4e83-a8ce-df217d11b203/76?useNewPipelines=false), job 285 at `552758e`: after the compact Modified column change, verified both size and indexed timestamp sorting in both directions, unchanged synthetic files, Verify and Apps. The Apps workspace used the standard UIA maximize action; the sort workspace did not.
- [Validation #86](https://app.circleci.com/pipelines/circleci/M1sPbQXusraSSUT38BQX9F/535e96f9-e3ba-4e83-a8ce-df217d11b203/86?useNewPipelines=false), consumer job 355 at `410520555d7a2179899f15c3252b8d367a7759df`: verified the extracted portable CLI, native Verify, Apps inventory and size/date sorting; checked every tracked corresponding source blob and mode. A separate offline review confirmed the exact unsigned portable ZIP's inventory, PE architecture, CRCs and notices, and corresponding source blobs and modes, against the checksums retrieved from that CI run. Those checksums are test evidence, not a trusted release signature.

These results exercise selected workflows on a disposable runner, not full GUI coverage, physical-disk behavior, installer or upgrade support, or Authenticode signing.

## Feature-specific boundaries

On macOS, **Health** can list physical disks and read one whole disk's operating-system SMART summary on request. These are read-only queries, not disk self-tests or repairs. Reading can wake a sleeping device. Pira does not infer a healthy state when macOS does not identify the device as physical or does not report a recognized status. This does not expose detailed attributes or measure endurance, and behavior on physical Macs and USB enclosures has not been verified.

On Windows, **Health** can request Windows Storage reliability counters for one reviewed physical disk using the current account. The provider may not report temperature, power-on hours, wear or uncorrected read/write error counts, or may deny access; Pira reports those cases without elevation, a retry, or a health estimate. Reading is explicit and may wake a sleeping device. No counters are reset. Support on physical Windows systems and across storage providers has not been verified.

**Apps in Tools:** Linux lists bounded desktop descriptors only after an explicit request; this does not establish installed size or package ownership. Windows can read bounded installed-program registry metadata using the current account's access, with separate source views and unknown or installer-reported sizes. A disposable native Windows runner verified three bounded registry views and 889 named records in [validation #64](https://app.circleci.com/pipelines/circleci/M1sPbQXusraSSUT38BQX9F/535e96f9-e3ba-4e83-a8ce-df217d11b203/64?useNewPipelines=false), job 212 at `a458b55`. [Validation #68](https://app.circleci.com/pipelines/circleci/M1sPbQXusraSSUT38BQX9F/535e96f9-e3ba-4e83-a8ce-df217d11b203/68?useNewPipelines=false), job 233 at `b31c208`, additionally confirmed the native desktop started with no inventory, returned 889 observed program records only after activation, and discarded the list on leaving and reopening Tools. This verifies the scoped UI on that runner, not all real-user configurations. macOS includes an experimental shallow directory-name inventory of /Applications, /System/Applications and the current user’s Applications folder, on explicit request. It refuses symlinked source ancestors and does not open any bundle or nested folder. Versions, sizes, bundle identifiers, installation state and localized names are unknown; a folder ending in .app is only an observed directory, not proof of a valid bundle. The bounded provider has synthetic tests and the desktop compiles in the native Intel macOS validation; an interactive macOS Apps launch, observed applications and physical-device behavior have not been verified. None of the providers launches or removes software.

**Backup restore:** safe pinned repository and new-target restore requires Linux. Windows and macOS may browse snapshots but do not execute restore until equivalent pinning and native validation are implemented.

**Archive and integrity:** Bounded ZIP32 central metadata inspection (CLI and indexed Properties), reviewed single-member ZIP CRC32 checks (CLI and indexed Properties), and scoped checksum manifests (CLI) are currently Linux-only. Other platforms report unsupported rather than falling back to path-based or unbounded content reads. None of these paths writes user files or extracts archive members.

**Windows Live Files (experimental CLI boundary):** an explicit first-page
listing is limited to one fixed NTFS volume root, on a retained read-only
directory handle with verified mapping. No child opens or generic path
fallback. In job 212 of the same native Windows validation, the disposable runner returned
26 bounded exact UTF-16 names from its fixed NTFS system root, including an
independently observed system-directory witness. This does not establish
support on other filesystem types, removable volumes, user devices, child
traversal, or the desktop Live Files UI.
