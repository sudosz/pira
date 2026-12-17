# Measuring scan performance

Pira's scan benchmark runs the real release CLI over disposable sparse files, without touching user data. Run as a normal user on Linux with GNU time and enough free inodes and disk space. The script reserves 1024 MiB by default; use `--reserve-mib` to increase that floor:

```sh
cargo build --release --locked -p pira-cli
python3 scripts/benchmark-scan.py target/release/pira --files 100000 --runs 9
```

The script checks mixed-case categorization, static symlink skipping, hardlink accounting, denied-directory reporting, entry limits, and refusal to compare an incomplete inventory. It reports per-run wall time, process CPU times and peak RSS as JSON. For an A/B on one host, pass another release CLI with `--against`. Do not run the permission case as root.

## Initial baseline

On a Linux x86-64 host (Xeon Platinum 8488C, two available CPUs, ext-family filesystem), the pre-warmed mixed fixture had 100,000 sparse files in 789 directories. The baseline release CLI at `4c76e87` took a **535.8 ms median** (516.2–788.8 ms across nine samples); median peak RSS was **116.93 MiB**. This includes process launch, enumeration, metadata and category work, sorting, and JSON serialization to `/dev/null`.

This is not a cold-drive, pure traversal, remote-storage or desktop interaction benchmark. Permission-denied handling and no-link behavior are tested against static fixtures; they are not evidence of behavior under concurrent filesystem changes. Do not use this number as a cross-runner CI threshold.


## Measuring verified copies

Run the release CLI against generated files in disposable scratch. The
benchmark independently compares SHA-256 before and after copying and checks
that a batch review does not create any destination entries.

```sh
cargo build --release --locked -p pira-cli
python3 scripts/benchmark-copy.py target/release/pira --scratch /path/to/scratch --mode single --size-mib 1 --files 24
python3 scripts/benchmark-copy.py target/release/pira --scratch /path/to/scratch --mode job --size-mib 1 --files 24
```

`single` launches the existing verified Copy command once per file. `job`
measures a reviewed batch and also reports preview latency separately. Its
execution measurement includes process launch, fresh review, and per-file
readback verification. Both are warm-cache, same-volume measurements, not
raw disk throughput or comparisons against other applications.
