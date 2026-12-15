# Platform support

Pira is an early alpha. A passing compilation job is not an installer test or evidence that the desktop UI runs properly on that OS.

| Platform | What we verify | Distribution |
| --- | --- | --- |
| **Linux x86-64** | Hosted tests and native desktop launch; desktop interactions tested under X11 on synthetic folders | Unsigned Ubuntu 24.04 CI rehearsal creates a Debian package and a tar archive. A fresh runner checks the hashes, unpacks them, and launches the extracted program. This does not verify a clean APT installation or compatibility with older distributions. |
| **Windows x64** | Hosted CLI/core/desktop builds and tests | No verified GUI launch or installer yet |
| **macOS Intel** | Hosted CLI/core/desktop builds and tests, with a separate executable architecture check | No verified GUI launch, app bundle or notarized installer yet |
| **macOS Apple Silicon** | Separate opt-in workflow; Intel results do not establish ARM64 support | No verified installer yet |

The unsigned Debian package requires glibc 2.39 or newer. The same CI run does not certify a software stack outside the environment shown above. No public release, Homebrew, AUR or Windows package-manager listing is available yet.

For workflow scope, artifacts and release boundaries, see [CI and packaging](ci.md). Check the run for the commit you are testing rather than treating a different branch's badge as evidence.
