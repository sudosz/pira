#![forbid(unsafe_code)]
use clap::{Parser, Subcommand};
use pira_core::{
    duplicate, plan, providers,
    scan::{self, ScanOptions},
    snapshot::{self, Snapshot},
    transfer,
};
use std::{fs, io::Write, path::PathBuf, sync::atomic::AtomicBool};

#[derive(Parser)]
#[command(
    name = "pira",
    version,
    about = "Understand your storage. Keep what matters."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Scan a directory without following links.
    Scan {
        root: PathBuf,
        #[arg(long, default_value_t = 1_000_000)]
        max_entries: usize,
    },
    /// Identify hash-equal file candidates; never delete.
    Duplicates { root: PathBuf },
    /// Generate an unselected, review-only cleanup proposal.
    Clean {
        root: PathBuf,
        #[arg(long)]
        dry_run: bool,
    },
    /// Save a storage inventory, not file contents.
    Snapshot { root: PathBuf, output: PathBuf },
    /// Compare complete inventories of the same root.
    Diff { before: PathBuf, after: PathBuf },
    /// Copy a file, verify its bytes, never overwrite.
    Copy {
        source: PathBuf,
        destination: PathBuf,
    },
    /// Detect available optional tools without executing them.
    Doctor,
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cancel = AtomicBool::new(false);
    let value = match Cli::parse().command {
        Command::Scan { root, max_entries } => serde_json::to_value(scan::scan(
            &root,
            &ScanOptions {
                max_entries,
                ..Default::default()
            },
            &cancel,
        )?)?,
        Command::Duplicates { root } => serde_json::to_value(duplicate::find_duplicates(
            &scan::scan(&root, &ScanOptions::default(), &cancel)?,
            &cancel,
        ))?,
        Command::Clean { root, dry_run: _ } => serde_json::to_value(plan::propose(&scan::scan(
            &root,
            &ScanOptions::default(),
            &cancel,
        )?))?,
        Command::Snapshot { root, output } => {
            let data = Snapshot::from(&scan::scan(&root, &ScanOptions::default(), &cancel)?);
            let parent = output
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(std::path::Path::new("."));
            let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
            serde_json::to_writer(&mut tmp, &data)?;
            tmp.flush()?;
            tmp.as_file().sync_all()?;
            tmp.persist_noclobber(&output).map_err(|e| e.error)?;
            serde_json::json!({"snapshot": output, "complete":data.complete})
        }
        Command::Diff { before, after } => {
            let a: Snapshot = serde_json::from_reader(fs::File::open(before)?)?;
            let b: Snapshot = serde_json::from_reader(fs::File::open(after)?)?;
            serde_json::to_value(snapshot::diff(&a, &b)?)?
        }
        Command::Copy {
            source,
            destination,
        } => {
            serde_json::json!({"copied_bytes":transfer::verified_copy(&source,&destination,&cancel)?,"verified":true})
        }
        Command::Doctor => serde_json::to_value(providers::discover())?,
    };
    serde_json::to_writer_pretty(std::io::stdout().lock(), &value)?;
    println!();
    Ok(())
}
