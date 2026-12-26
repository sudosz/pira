# Security analysis

Pira handles local files, so an analyzer finding is a lead to investigate, not
permission to delete or restore files. The [native CI](ci.md) remains the
verification gate for actual behavior and the release process still requires
the signing and packaging checks in [release verification](release-verification.md).

The separate **Security Analysis** workflow runs on the same push, pull
request, merge queue and manual events as native CI, with an additional
weekly run. It uses standard public-repository GitHub-hosted Linux runners
and does not require a separate paid scanner subscription. It does not
publish packages. New jobs:

| Check | Coverage and outcome |
| --- | --- |
| CodeQL | Rust, Python and GitHub Actions source analysis without a build; publishes code-scanning alerts. Job success means analysis/upload succeeded, not that alerts are absent. Review security alerts before release. |
| Semgrep CE | Two reviewed, local rules: no unreviewed recursive directory deletion in Rust and no Python shell-string execution. Rule fixtures run first, then findings and scan errors fail the check. Source is mounted read-only and the scanner has no network access; no service login or remote registry rules. |
| Trivy | Independent high/critical vulnerability check on the Cargo dependency lockfile, including unfixed findings. Uses the current advisory database and fails on findings or scanner failure. Secrets are already checked by Gitleaks. |
| ShellCheck and Ruff | Shell warnings/errors and high-signal Python syntax/undefined-name/correctness rules on scripts and packaging. This is intentionally not an automatic broad style rewrite. |

Existing Clippy, rustfmt, cargo-deny (advisories, licenses and allowed sources),
Gitleaks (redacted), actionlint, package checks and native tests are not
replaced. CodeQL and Semgrep cannot prove file identity or race safety;
regression fixtures and native tests remain necessary. The only configured
CodeQL exclusion is the two deliberately unsafe Semgrep rule-test examples
under `scripts/ci/semgrep`; this directory is not executable product code.
The rule tests are separately verified before scanning. All executable tool
downloads are pinned with a release hash, all Actions with a full commit
SHA, and the Semgrep image with the immutable registry digest. Advisory data
is intentionally fetched anew to catch newly published vulnerabilities.

Use failures and the exact run SHA to investigate. Do not hide a high/critical
finding with a blanket exclusion, ignore-unfixed flag or continue-on-error.
If a finding is demonstrated to be false positive, document its exact scope,
reason and follow-up review in the same change.

GitHub code scanning is free for this public repository; default setup must not
be enabled alongside this advanced workflow. If you want the alerts
themselves to block merges, configure a repository ruleset after the new
workflow has run on the intended base branch and confirm the valid check
names. This workflow does not modify repository settings.

## Optional SonarQube Cloud

[SonarQube Cloud supports Rust](https://docs.sonarsource.com/sonarqube-cloud/analyzing-source-code/languages)
and offers an
[OSS plan for public projects](https://docs.sonarsource.com/sonarqube-cloud/administering-sonarcloud/managing-subscription/subscription-plans).
Enable it only after the maintainer authorizes a SonarQube Cloud project linked
to **this repository only**, using the
[official GitHub setup](https://docs.sonarsource.com/sonarqube-cloud/getting-started/github).
Select the OSS plan, confirm the real organization/project identifiers and,
for CI-based analysis, store a project-scoped token in the GitHub Actions secret
named `SONAR_TOKEN`. Do not commit credentials or transmit them to a fork PR.
If automatic analysis is supported for the project, prefer it to a duplicate
token-bearing workflow. Otherwise use the documented CI configuration with an
immutable scanner action pin; scope it to trusted events and disable duplicate
Clippy analysis where appropriate. There is deliberately no SonarQube workflow
or status badge yet: no project or token has been provisioned and no SonarQube
analysis has run.

## References

- [GitHub CodeQL build modes and compiled languages](https://docs.github.com/en/code-security/concepts/code-scanning/codeql/codeql-for-compiled-languages)
- [Semgrep Community Edition in CI](https://docs.semgrep.dev/deployment/oss-deployment)
- [Trivy Cargo lockfile analysis](https://www.trivy.dev/docs/v0.61/guide/coverage/language/rust/)
