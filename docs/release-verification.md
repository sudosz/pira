# Offline signed release verification

There is no public Pira signing identity, signed release, or one-command installer yet. The [CI dry runs](ci.md) produce unsigned artifacts and are not a release channel. This verifier is a prerequisite, not an installer or permission to publish.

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

The detached signature is the raw 64-byte Ed25519 signature over the exact manifest bytes. No reformatting is permitted after signing. The verifier checks the key pin and signature before reading the package, then hashes a private snapshot and checks its Debian name, version and architecture. It also refuses package hooks, triggers, unapproved dependency relations and other unexpected control entries or fields. The unsigned Linux package rehearsal uses the same metadata guard. It does not treat a successful check as approval to install. A future installer must consume the same verified bytes from its own private staging area, not reopen a mutable user path after verification.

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

The preparer checks that the approved inventory binds both the explicit package and BUILD-INFO.txt, that the lockfile bytes match the recorded digest, and that the build and native package identities agree. It does not read or verify the other listed artifacts, create a signing key, sign, publish, install, or contact GitHub. Older BUILD-INFO.txt files without a lockfile digest still work with the existing CI checks but are ineligible for this signing handoff. Rebuild rather than editing historical evidence.

## Rehearse the unsigned Linux package

Once you have a complete bundle from a trusted build run and its exact checkout, run
`bash scripts/ci/verify-linux-install.sh review "$bundle" "$commit"` without root.
It stages a private copy, checks the unsigned inventory and build identity, rejects
Debian hooks, and compares the Debian and portable payloads, including checked-in
notices and desktop assets. It does not install, execute or authenticate the software.
The clean Ubuntu 24.04 APT rehearsal repeats this review on its own staged bytes
and compares the installed executables and desktop entry/icon to the same package.

Run `python3 scripts/ci/test-verify-linux-install.py` for the synthetic preflight
fixtures. The actual APT install, launcher and purge phases still need an
explicitly disposable Ubuntu 24.04 container.

## Before a real release

- Approve and protect a release identity and its key distribution, rotation and revocation procedures. Test fixture keys are not production identities.
- Define a protected tag/release workflow. Require cross-platform validation for the exact commit and record source and build provenance. Do not grant signing credentials or publication permissions to untrusted CI runs.
- Define the corresponding native package identities and checks before adding other targets. A manifest signature does not replace macOS Developer ID/Gatekeeper/notarization or Windows Authenticode. Linux repository distribution, if added, also needs its native signed repository metadata.
- Test one-command installation and uninstall/upgrade on clean supported platforms after trusted packages exist. Keep prerelease versions opt-in and fail closed on a mismatch or missing signature.

Run the offline test with `python3 scripts/ci/test-verify-release.py`. It prepares a synthetic candidate, signs only with temporary throwaway keys, and checks the exact manifest through the verifier without installing anything.
