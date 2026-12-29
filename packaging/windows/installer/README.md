# Native installer rehearsal (not a published installer)

`Pira.wxs` uses the existing verified Windows x64 portable ZIP as input. It builds
an embedded-cab MSI with per-user limited privileges, a distinct alpha upgrade
code, and a Start menu shortcut. It does not install drivers, run custom actions,
edit PATH, or touch Pira's user settings. Windows Installer's MajorUpgrade gate
rejects a lower MSI version. Alpha numbers map to `major.minor.(patch*100+alpha)`
with bounds checked; this is the separate alpha installer track, not the future
stable version scheme. The exact semantic version remains in the installed CLI
and bundled build metadata. MSI product metadata uses the required numeric version.

The opt-in `Native installer rehearsal` workflow authenticates the already
published immutable Alpha.4 portable asset and its Ed25519 inventory (source
commit d330c138), independently records the packaging checkout commit, checks
the hosted WiX 3.14 family and builds with normal validation enabled. It installs
a private synthetic older registration-version MSI built from the same verified
payload, upgrades to the actual Alpha.4 MSI, requires explicit downgrade refusal,
checks the Start menu shortcut and every installed byte, tests the CLI, repeats
the same-version install, and uninstalls on a disposable hosted Windows runner.
The synthetic fixture is never uploaded; this is not a test of old binary or user
data migration. Native results are not yet available. Standard-user privilege
behavior and real cross-version binary upgrades need a separate Windows desktop test. The candidate is
not Authenticode signed and does not bypass native security policy.
