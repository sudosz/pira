# Native installer rehearsal (not a published installer)

`Pira.wxs` uses the existing verified Windows x64 portable ZIP as input. It builds
an embedded-cab MSI with per-user limited privileges, a distinct alpha upgrade
code, and a Start menu shortcut. It does not install drivers, run custom actions,
edit PATH, or touch Pira's user settings. Windows Installer's MajorUpgrade gate
rejects a lower MSI version. Alpha numbers map to `major.minor.(patch*100+alpha)`
with bounds checked; this is the separate alpha installer track, not the future
stable version scheme. The exact semantic version remains in the installed CLI
and bundled build metadata. MSI product metadata uses the required numeric version.

The opt-in manual `Native installer rehearsal` workflow builds the input from the
same exact source commit, reruns native portable verification, checks the reviewed
WiX runner version and builds the MSI with normal validation enabled. It installs,
compares every packaged byte, tests the CLI version, repeats the same-version
install, and uninstalls on a disposable hosted Windows runner. Native results are
not yet available. Standard-user privilege behavior and cross-version upgrades
still need a separately provisioned real Windows desktop test. The candidate is
not Authenticode signed and does not bypass native security policy.
