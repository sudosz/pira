# Contributing to Pira

Start with the [bug form](https://github.com/sudosz/pira/issues/new?template=bug_report.yml) or [feature form](https://github.com/sudosz/pira/issues/new?template=feature_request.yml) for proposed behavior changes. Use [private reporting](SECURITY.md) for vulnerabilities.

Pira is a Rust workspace. The CLI and core do not need a display server; the native desktop needs the [desktop build prerequisites](docs/build-from-source.md).

```sh
cargo fmt --all -- --check
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
# Optional integration tests, with restic and rclone on PATH:
cargo test --locked -p pira-cli --test cli -- --ignored
```

Keep commits focused and independently buildable. For UI changes, include native screenshots from synthetic folders and check keyboard navigation, compact windows, and reduced motion. For filesystem behavior, include a reproduction for denied permissions, links, cancellation or stale input when relevant. Never run cleanup or overwrite tests on real data.

Update the public README, platform support, and the Unreleased changelog when they affect how someone installs, uses, or trusts Pira. Don't make test or release claims beyond what was verified. Use the [interface language guide](docs/ux-writing.md) when changing desktop labels, errors or confirmations. See [CI and packaging](docs/ci.md) for workflow boundaries. For changes to a provider, safety boundary, platform contract or release process, record the decision and its evidence in the [architecture decision registry](docs/architecture-decisions.md).

Contribute original code under the [project license](LICENSE). Label any third-party code, preserve its notices, and identify its exact source and terms in the PR.
