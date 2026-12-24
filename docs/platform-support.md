# Platform support

Pira is an early alpha. A passing compilation job is not an installer test or evidence that the desktop UI runs properly on that OS.

| Platform | What we verify | Distribution |
| --- | --- | --- |
| **Linux x86-64** | Hosted tests and native desktop launch; desktop interactions tested under X11 on synthetic folders | Unsigned Debian and tar artifacts are verified and launched after extraction. A separate clean Ubuntu 24.04 amd64 rehearsal installs the package with APT, opens its desktop entry as a non-root user, and purges it while preserving synthetic preferences. A separate opt-in rehearsal verified alpha.1 → alpha.2 on Ubuntu 24.04 amd64. |
| **Windows x64** | Hosted CLI/core/desktop builds and tests | Independent CI verifies an unsigned debug ZIP and its source, runs the extracted CLI, and exercises the desktop argument parser. [Validation #65](https://app.circleci.com/pipelines/circleci/M1sPbQXusraSSUT38BQX9F/535e96f9-e3ba-4e83-a8ce-df217d11b203/65?useNewPipelines=false), job 217 at `081ce30`, also launched the packaged desktop on an interactive Windows runner and used native UI Automation to switch to Verify only and find both separately named file pickers. No files were selected or copied. [Validation #68](https://app.circleci.com/pipelines/circleci/M1sPbQXusraSSUT38BQX9F/535e96f9-e3ba-4e83-a8ce-df217d11b203/68?useNewPipelines=false), job 233 at `b31c208`, also passed that check and the explicit Apps inventory GUI flow. [Validation #73](https://app.circleci.com/pipelines/circleci/M1sPbQXusraSSUT38BQX9F/535e96f9-e3ba-4e83-a8ce-df217d11b203/73?useNewPipelines=false), job 264 at `adcac19`, additionally confirmed the actual indexed file size order (both directions) through native UI Automation and unchanged synthetic file bytes and modification times. Date sorting was not exercised because the inactive Modified column was hidden in the runner's compact layout. Full GUI coverage, installer and signing are not verified. |
| **macOS Intel** | Hosted CLI/core/desktop builds and tests, with a separate executable architecture check | Independent CI verifies an unsigned x86-64 debug app bundle and its source, then runs the extracted CLI and exercises the desktop argument parser. No GUI launch, distribution signing, Gatekeeper, notarization or installer verification. |
| **macOS Apple Silicon** | Separate opt-in workflow; Intel results do not establish ARM64 support | No hosted Apple Silicon result established by the standard matrix. |

The Linux packaging results above do not cover other distribution releases or architectures. The unsigned Debian package requires glibc 2.39 or newer. The same CI run does not certify a software stack outside the environment shown above. The [offline Debian signature verifier](release-verification.md) is a release prerequisite, not signed distribution or an installer. No public release or Homebrew, AUR or Windows package-manager listing is available yet.

For workflow scope, artifacts and release boundaries, see [CI and packaging](ci.md). Check the run for the commit you are testing rather than treating a different branch's badge as evidence.

On macOS, **Health** can list physical disks and read one whole disk's operating-system SMART summary on request. These are read-only queries, not disk self-tests or repairs. Reading can wake a sleeping device. Pira does not infer a healthy state when macOS does not identify the device as physical or does not report a recognized status. This does not expose detailed attributes or measure endurance, and behavior on physical Macs and USB enclosures has not been verified.

On Windows, **Health** can request Windows Storage reliability counters for one reviewed physical disk using the current account. The provider may not report temperature, power-on hours, wear or uncorrected read/write error counts, or may deny access; Pira reports those cases without elevation, a retry, or a health estimate. Reading is explicit and may wake a sleeping device. No counters are reset. Support on physical Windows systems and across storage providers has not been verified.

**Apps in Tools:** Linux lists bounded desktop descriptors only after an explicit request; this does not establish installed size or package ownership. Windows can read bounded installed-program registry metadata using the current account's access, with separate source views and unknown or installer-reported sizes. A disposable native Windows runner verified three bounded registry views and 889 named records in [validation #64](https://app.circleci.com/pipelines/circleci/M1sPbQXusraSSUT38BQX9F/535e96f9-e3ba-4e83-a8ce-df217d11b203/64?useNewPipelines=false), job 212 at `a458b55`. [Validation #68](https://app.circleci.com/pipelines/circleci/M1sPbQXusraSSUT38BQX9F/535e96f9-e3ba-4e83-a8ce-df217d11b203/68?useNewPipelines=false), job 233 at `b31c208`, additionally confirmed the native desktop started with no inventory, returned 889 observed program records only after activation, and discarded the list on leaving and reopening Tools. This verifies the scoped UI on that runner, not all real-user configurations. macOS Apps inventory is unavailable. Neither provider launches or removes software.

**Archive and integrity:** Bounded ZIP32 central metadata inspection (CLI and indexed Properties), reviewed single-member ZIP CRC32 checks (CLI and indexed Properties), and scoped checksum manifests (CLI) are currently Linux-only. Other platforms report unsupported rather than falling back to path-based or unbounded content reads. None of these paths writes user files or extracts archive members.

**Windows Live Files (experimental CLI boundary):** an explicit first-page
listing is limited to one fixed NTFS volume root, on a retained read-only
directory handle with verified mapping. No child opens or generic path
fallback. In job 212 of the same native Windows validation, the disposable runner returned
26 bounded exact UTF-16 names from its fixed NTFS system root, including an
independently observed system-directory witness. This does not establish
support on other filesystem types, removable volumes, user devices, child
traversal, or the desktop Live Files UI.
