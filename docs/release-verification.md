# Offline signed release verification

Pira’s Linux alpha.2 prerelease has an Ed25519-signed Debian manifest. Native Windows Authenticode and macOS Developer ID/notarization are separate and are not provided by that signature. The [CI dry runs](ci.md) produce unsigned artifacts and are not themselves a release channel. This verifier is not an installer or permission to publish.

The first supported tuple is `linux-amd64-deb`. On Linux with Python 3.9 or newer, OpenSSL 3 and `dpkg-deb`, `scripts/release/verify-linux-deb.py` verifies a local candidate without network access, elevated privileges, package extraction or execution. Obtain the DER Ed25519 public key and its expected SHA-256 fingerprint through an independently approved trust channel. The expected version and full lowercase commit SHA likewise come from the selected, reviewed release. Do not use a key, fingerprint or expected version supplied only by the download itself.

The manifest is a UTF-8 JSON object with exactly these fields:

| Field | Required value |
| --- | --- |
| `schema` | `pira.release.v1` |
| `repository` | `sudosz/pira` |
| `version` | Exact version selected by the caller, such as `0.1.0-alpha.1` |
| `commit` | Exact 40-character lowercase commit SHA selected by the caller |
| `target` | `linux-amd64-deb` |
| `artifact` | `pira-<version>-linux-amd64.deb`, matching the local basename |
| `sha256` | 64-character lowercase SHA-256 of the exact package bytes |
| `size_bytes` | Exact positive size in bytes, capped at 1 GiB |

The detached signature is the raw 64-byte Ed25519 signature over the exact manifest bytes. No reformatting is permitted after signing. The verifier checks the key pin and signature before reading the package, then hashes a private snapshot and checks its Debian name, version and architecture. It also refuses package hooks, triggers, unapproved dependency relations and other unexpected control entries or fields. The same private package snapshot must also contain exactly the expected Linux payload paths, root ownership and file modes. The verifier streams that inventory without extracting any files; it does not compare the embedded notices to a checkout or execute the binaries. The unsigned Linux package rehearsal shares the path inventory and separately checks the packaged notices against the checkout and compares the portable payload. It does not treat a successful check as approval to install. A future installer must consume the same verified bytes from its own private staging area, not reopen a mutable user path after verification.

For a candidate whose trust inputs have already been approved, run:

```bash
python3 scripts/release/verify-linux-deb.py \
  --manifest "$manifest" --signature "$signature" --artifact "$deb" \
  --trusted-key "$approved_der_key" --trusted-key-sha256 "$approved_key_sha256" \
  --version "$selected_version" --commit "$selected_commit"
```

A missing verifier dependency, invalid signature or mismatch exits nonzero.

## Prepare the unsigned manifest

A release reviewer selects one successful trusted Linux package run and an exact commit and version. The newer producer records a SHA-256 for the committed Cargo.lock in BUILD-INFO.txt; the package consumer displays the checksum of the verified SHA256SUMS inventory. Approve the expected inventory hash separately from the downloaded files, after checking the selected run, its workflow identity and results. The summary checksum is an integrity reference, not independent provenance or an authorization to sign.

Use the exact Cargo.lock from that reviewed commit. This command prepares only JSON and writes it to stdout; keep the resulting bytes unchanged if an approved signer later accepts them:

```bash
python3 scripts/release/prepare-linux-deb.py \
  --artifact "$deb" --build-info "$build_info" --cargo-lock "$cargo_lock" \
  --checksums "$sha256sums" --checksums-sha256 "$reviewed_inventory_sha256" \
  --version "$selected_version" --commit "$selected_commit" > manifest.unsigned.json
```

The preparer checks that the approved inventory binds both the explicit package and BUILD-INFO.txt, that the lockfile bytes match the recorded digest, and that the build and native package identities agree. It applies the same Debian payload layout checks as the signed verifier. It does not read or verify the other listed artifacts, create a signing key, sign, publish, install, or contact GitHub. Older BUILD-INFO.txt files without a lockfile digest still work with the existing CI checks but are ineligible for this signing handoff. Rebuild rather than editing historical evidence.

## Rehearse the unsigned Linux package

Once you have a complete bundle from a trusted build run and its exact checkout, run
`bash scripts/ci/verify-linux-install.sh review "$bundle" "$commit"` without root.
It stages a private copy, checks the unsigned inventory and build identity, rejects
Debian hooks, and compares the Debian and portable payloads, including checked-in
notices and desktop assets. It does not install, execute or authenticate the software.
The clean Ubuntu 24.04 APT rehearsal repeats this review on its own staged bytes
and compares the installed executables and desktop entry/icon to the same package in
one bounded stream, without writing an uncompressed payload tar to disk. The same
comparison is used before and after the upgrade.

Run `python3 scripts/ci/test-verify-linux-install.py` for the synthetic preflight
fixtures or `python3 scripts/ci/test-verify-linux-installed-payload.py` to check
the streamed comparison using a disposable .deb and test files. The actual APT
install, launcher and purge phases still need an
explicitly disposable Ubuntu 24.04 amd64 container. The
[optional clean CircleCI lane](ci.md#optional-circleci-debian-package-check)
does this with the exact package from the independent verifier.

## Before a real release

- Approve and protect a release identity and its key distribution, rotation and revocation procedures. Test fixture keys are not production identities.
- Define a protected tag/release workflow. Require cross-platform validation for the exact commit and record source and build provenance. Do not grant signing credentials or publication permissions to untrusted CI runs. Follow the [branch cutover checklist](ci.md#branch-cutover-checklist) before changing the supported branch or publishing source-build instructions.
- Define the corresponding native package identities and checks before adding other targets. A manifest signature does not replace macOS Developer ID/Gatekeeper/notarization or Windows Authenticode. Linux repository distribution, if added, also needs its native signed repository metadata.
- Test one-command installation and uninstall/upgrade on clean supported platforms after trusted packages exist. Keep prerelease versions opt-in and fail closed on a mismatch or missing signature.

Run the offline test with `python3 scripts/ci/test-verify-release.py`. It prepares a synthetic candidate, signs only with temporary throwaway keys, and checks the exact manifest through the verifier without installing anything.

## Review an unsigned macOS portable candidate offline

With Python 3.9+ and Git on Linux or macOS, review a portable debug bundle from
the exact candidate checkout. The input is the directory containing
`Pira-macOS-<arch>-debug.tar.gz`, `Pira-Source.tar.gz`, `BUILD-INFO.json`, and
`SHA256SUMS`. Select the exact commit and target (`x86_64` or `arm64`), and
obtain the approved SHA-256 of **SHA256SUMS itself** independently of the
download. Do not derive the approved digest only from the directory under
review. Older builds that fail the exact source check should be rebuilt, not
modified to make the check pass.

```bash
python3 scripts/ci/macos-portable.py review "$bundle_dir" "$commit" x86_64 \
  --inventory-sha256 "$approved_inventory_sha256"
```

The review checks bounded private snapshots of the inventoried inputs. It
refuses linked or non-regular input members, checks the thin Mach-O headers,
bundle layout and identity, and verifies the notices and every committed source
blob against Git. Vendored dependency bytes are bound by the approved inventory;
this is not a dependency provenance audit. It does not extract or run the
application, install anything, or verify Developer ID, Gatekeeper, notarization,
GUI behavior, or upgrade. It does not certify a relationship between the
binary and source beyond the recorded identity and approved inventory. Use a
temporary filesystem with enough space for a private copy of the compressed
inputs. The verification is independent of the native CLI/argument smoke test.

`python3 scripts/ci/test-macos-release-review.py` exercises both architectures
with synthetic headers and checks mismatches and input refusals without
requiring macOS.


## Review an unsigned Windows portable candidate offline

On Linux or macOS, with Python 3.9+ and Git, inspect a local Windows x64
debug rehearsal bundle containing `Pira-Windows-x64-debug.zip`,
`Pira-Source.tar.gz`, `BUILD-INFO.json` and `SHA256SUMS`. Select the exact
trusted build commit and obtain an independently approved SHA-256 of
**SHA256SUMS itself**. The selected commit must be available in the local Git
object database; the verifier need not be checked out on that earlier revision.

```bash
python3 scripts/ci/windows-portable-review.py "$bundle" "$commit" \
  --inventory-sha256 "$approved_inventory_sha256"
```

The reviewer copies only the three named files from non-link, regular inputs
into a private temporary directory, verifies their exact pinned hashes,
bounds the ZIP directory and member expansion, checks the AMD64 PE32+
headers and verifies each member’s CRC as it streams. Bundle filenames,
metadata and notices must match the selected revision. Every tracked source
blob and Git permission mode is checked against that commit, with bounded
vendored-source expansion. No archive is extracted to runnable files and
nothing is executed or installed.

The Windows producer pins Git’s archive umask to 0022. Previously produced
debug source archives can have group-writable file modes; this review rejects
them even when content matches. Rebuild rather than modifying historical
artifacts. The native Windows consumer also checks the full tracked source,
not only the license and lockfile. Review does not prove Authenticode,
reproducibility, runtime compatibility or permission to publish; the native
CI smoke and future signing workflow remain separate gates.

## Optimized cross-platform prerelease candidates

Trusted main or explicit maintainer branch dispatch now builds optimized Windows
x64 and native macOS Intel/Apple Silicon portable packages. For the latter,
request `verify_macos_arm64` in the exact workflow dispatch. Use the same offline
review commands above with `--profile release`; expected portable payload names
are `Pira-Windows-x64-release.zip` and
`Pira-macOS-<arch>-release.tar.gz`. CircleCI's debug rehearsal remains distinct.

Review each exact same-run artifact by its independently reviewed SHA-256
inventory digest printed by the native consumer. The Windows ZIP contains
native PE executables and the macOS tar archive contains a thin Mach-O app and
CLI. A macOS release-profile consumer must actually map the exact packaged
Transfer window. The Windows consumer attempts native UI Automation on an
interactive runner and explicitly reports if this is not tested. These are
portable test packages, not installers, and no platform signing claim follows
from a successful smoke test.

Keep the per-platform checksum inventory, build metadata and corresponding
source when publishing. If signing with an independently controlled Pira
Ed25519 identity, sign the exact reviewed inventory bytes and verify that
signature with the separately pinned public key before checking payload hashes.
Do not reformat signed inventories or replace their bytes with a merged list.
This protects provenance and integrity, but does not confer Authenticode,
Gatekeeper, Developer ID or notarization. A missing native signature must be
clearly disclosed; never instruct a user to bypass their OS security policy.

## Signed Debian install/update candidate (Linux amd64)

This source helper is not a native installer for Windows or macOS. It requires
Python 3.11+, OpenSSL 3, Debian package tools, and a Debian-family system with
APT. Run it from a trusted checkout of this helper, not through a network-to-shell
pipeline. Select the exact version and full commit, and explicitly opt in to an
alpha release. The helper checks immutable GitHub release metadata, the pinned
Ed25519 public key, the signature, artifact size/digest, and the Debian control
and payload inventory before allowing installation.

Review the actual alpha.4 release without installing anything:

```sh
python3 scripts/release/install-linux-deb.py --version 0.1.0-alpha.4 --commit d330c13828fecb23badfb53c9edabbecf35c2b2b --allow-alpha
```

Apply exactly that reviewed release (administrator invocation, APT's normal
confirmation stays enabled):

```sh
sudo python3 scripts/release/install-linux-deb.py --version 0.1.0-alpha.4 --commit d330c13828fecb23badfb53c9edabbecf35c2b2b --allow-alpha --apply
```

A second apply at the installed version performs no installation. Downgrades
and incomplete package states are refused, and APT cannot remove packages. No
user configuration or data directory is accessed. `--bundle DIRECTORY` allows
an existing signed offline bundle to be reviewed or applied with the same
cryptographic checks; it cannot independently confirm online immutability.
Offline selections must come from a previously trusted immutable release.

The helper's positive live and offline review paths and fail-closed policy
checks are covered locally. Applying this helper in a clean disposable Ubuntu
installation remains to be verified. The existing exact release CI separately
passed the native APT package install, launch and purge test.

Windows and macOS alpha.4 currently have portable packages rather than native
installers. The owner-controlled [Scoop bucket](https://github.com/sudosz/scoop-pira)
and [Homebrew tap](https://github.com/sudosz/homebrew-pira) provide experimental
package-manager entry points with exact immutable asset hashes; native package-manager
installation remains unverified, and neither replaces native publisher signing.

## Direct portable bootstrap candidate (Windows and macOS)

The checked-in `install-portable.py` verifies the signed cross-platform inventory,
pinned Ed25519 key, selected immutable GitHub release, exact asset digest and
size, bounded safe extraction, native executable architecture, and build
metadata. It does not execute the application. Python 3.11+ and OpenSSL 3 must
already be installed and on PATH. Review defaults to no installation. From a
trusted complete checkout on Windows x64, PowerShell can download the named
immutable assets for review without evaluating downloaded code:

```powershell
.\scripts\release\Install-Pira.ps1 -Version 0.1.0-alpha.4 -Commit d330c13828fecb23badfb53c9edabbecf35c2b2b -AllowAlpha
```

On macOS, use the detected native architecture:

```sh
python3 scripts/release/install-portable.py --version 0.1.0-alpha.4 --commit d330c13828fecb23badfb53c9edabbecf35c2b2b --allow-alpha
```

The Python review also accepts `--target windows-x64`, `macos-arm64` or
`macos-x86_64` for a cross-platform inspection. All three actual alpha.4
portable assets pass the live and offline review on Linux. A future OS-trusted
package can use `--apply` (PowerShell `-Apply`) to copy into a new versioned
per-user directory, after native publisher trust is assessed through Windows
Authenticode or macOS Gatekeeper. The current alpha.4 portable binaries lack
native publisher signing/notarization, so direct apply is expected to refuse;
this feature does not bypass native trust. Older versioned directories and
settings are left untouched. Identical existing files are a no-op; changed
existing files are never overwritten. Native PowerShell/Windows/macOS bootstrap
apply remains unverified; this is neither an MSI nor a DMG/PKG installer.
For the current alpha, see exact upstream portable downloads and the separate
experimental Homebrew/Scoop recipes with their native trust caveats.

## Short install/update bootstraps

The root [install.sh](../install.sh) and [install.ps1](../install.ps1) are the
checksum-pinned installation and update entry points for the published immutable
Alpha.4 release. They are byte-identical to the reviewed published bootstraps at
`https://github.com/sudosz/pira-install/tree/701f9d5dae115748dd358e9b567e98f56b640f87`.
The intended canonical URLs after this revision reaches and is verified on main are:

- `https://raw.githubusercontent.com/sudosz/pira/main/install.sh`
- `https://raw.githubusercontent.com/sudosz/pira/main/install.ps1`
- `https://raw.githubusercontent.com/sudosz/pira/main/install-alpha.ps1` (explicit alpha opt-in by filename)

The compact PowerShell command buffers a successful, nonempty download before
execution, but still executes remote code in the session. Prefer saving and
inspecting the file first; do not use an execution-policy override. The Bash
command requires a successful download and the expected script header before
execution. See [README](../README.md#install-or-update) for the commands. The end-user
scripts pin checksums obtained from the independently verified signed release
inventory; they do not claim independent Ed25519 verification on the user's
machine. Explicit alpha selection is required. Use review mode before installing
and prefer a reviewed commit pin in place of `main` when desired. The existing
public helper URLs must remain live until these canonical URLs return the exact
reviewed bytes and the remote review entry point succeeds. Retire or redirect
that helper only as a separate, explicitly authorized decision; existing links
must not break silently. Native portable bootstrap installation on Windows/macOS
remains unverified. This migration does not modify the immutable release or
claim new MSI/DMG availability.

## Native installer rehearsal and simple Alpha.4 commands

Linux alpha.4 already has a native Debian package. On compatible Linux amd64,
this pinned command downloads the exact archive, verifies its known SHA-256,
and uses normal APT confirmation (no forced upgrade/removal). The hash comes
from the authenticated signed release inventory. For full signature verification
use the separate signed installer helper above.

```sh
( set -eu; set -o pipefail; test "$(dpkg --print-architecture)" = amd64; v=$(dpkg-query -W -f='${Version}' pira 2>/dev/null || true); if [ -n "$v" ]; then dpkg --compare-versions "$v" le '0.1.0~alpha.4'; fi; d=$(mktemp -d); trap 'rm -rf -- "$d"' EXIT; curl -fL --proto '=https' --proto-redir '=https' -o "$d/pira.deb" https://github.com/sudosz/pira/releases/download/v0.1.0-alpha.4/pira-0.1.0-alpha.4-linux-amd64.deb; printf '%s  %s\n' e9737bcce06dd194016334a768e1f06a16cff806b9cd3241081a741d34101c33 "$d/pira.deb" | sha256sum -c -; chmod 755 "$d"; chmod 644 "$d/pira.deb"; sudo apt-get --no-remove install "$d/pira.deb" )
```

On Windows with Scoop installed, first-time addition and install are available
through the owner-maintained third-party bucket:

```powershell
scoop bucket add pira https://github.com/sudosz/scoop-pira.git; if ($?) { scoop install pira/pira-alpha }
```

Update that installed package with `scoop update pira-alpha`. The corresponding
macOS third-party tap offers `brew install --cask sudosz/pira/pira-alpha` and
`brew upgrade --cask sudosz/pira/pira-alpha`. These package-manager entry points
are experimental; clean package-manager installation is unverified and native
OS trust limits still apply.

An opt-in native installer rehearsal workflow prepares an MSI for Windows
and DMGs for both macOS architectures by authenticating the already published
immutable Alpha.4 portable assets; it does not rebuild the application. Each
result records the original d330c138 source commit and separate packaging commit.
The first run is designed for a push only to `review/native-installers-alpha4`
(the workflow is not yet present on main for manual dispatch); it does not change
the existing main release matrix. A later manual dispatch is also available if
the workflow is adopted on main. See [Windows](../packaging/windows/installer/README.md) and
[macOS](../packaging/macos/installer/README.md). No native installer has yet been
built, signed, published, or tested through this new workflow. Immutable alpha.4
will not be modified to attach future installer artifacts.
