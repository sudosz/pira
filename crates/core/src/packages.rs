//! Explicit read-only inventory from trusted native package managers.
use serde::Serialize;
use std::{
    io,
    path::Path,
    process::{Command, Stdio},
};

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Manager {
    Dpkg,
    Pacman,
}

#[derive(Debug, Serialize)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub architecture: Option<String>,
    pub installed_bytes: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct Inventory {
    pub manager: Manager,
    pub orphan_candidates: bool,
    pub packages: Vec<Package>,
}

const DPKG_FORMAT: &str = r"--showformat=${db:Status-Abbrev}\t${binary:Package}\t${Version}\t${Architecture}\t${Installed-Size}\n";
const DPKG: &str = "/usr/bin/dpkg-query";
const PACMAN: &str = "/usr/bin/pacman";

fn unsupported(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}
fn malformed() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "unexpected package inventory output",
    )
}
fn dpkg_rows(text: &str) -> io::Result<Vec<Package>> {
    let mut entries = Vec::new();
    for line in text.lines() {
        let fields = line.split('\t').collect::<Vec<_>>();
        if fields.len() != 5 || fields[0].len() != 3 {
            return Err(malformed());
        }
        // Query reports residual config and partially installed states as well.
        if fields[0].as_bytes()[1] != b'i' {
            continue;
        }
        let [_, name, version, arch, size] = fields.as_slice() else {
            unreachable!()
        };
        if name.is_empty() || version.is_empty() || arch.is_empty() {
            return Err(malformed());
        }
        let installed_bytes = if size.is_empty() {
            None
        } else {
            Some(
                size.parse::<u64>()
                    .ok()
                    .and_then(|kib| kib.checked_mul(1024))
                    .ok_or_else(malformed)?,
            )
        };
        entries.push(Package {
            name: (*name).into(),
            version: (*version).into(),
            architecture: Some((*arch).into()),
            installed_bytes,
        });
    }
    Ok(entries)
}
fn pacman_rows(text: &str) -> io::Result<Vec<Package>> {
    text.lines()
        .map(|line| {
            let mut fields = line.split_ascii_whitespace();
            let name = fields.next().ok_or_else(malformed)?;
            let version = fields.next().ok_or_else(malformed)?;
            if fields.next().is_some() {
                return Err(malformed());
            }
            Ok(Package {
                name: name.into(),
                version: version.into(),
                architecture: None,
                installed_bytes: None,
            })
        })
        .collect()
}

pub fn inventory(requested: Option<Manager>, orphan_candidates: bool) -> io::Result<Inventory> {
    if !cfg!(target_os = "linux") {
        return Err(unsupported(
            "package inventory is currently supported only on Linux",
        ));
    }
    let manager = requested
        .or_else(|| {
            if Path::new(PACMAN).is_file() {
                Some(Manager::Pacman)
            } else if Path::new(DPKG).is_file() {
                Some(Manager::Dpkg)
            } else {
                None
            }
        })
        .ok_or_else(|| unsupported("no supported native package provider found"))?;
    let (program, args) = match (manager, orphan_candidates) {
        (Manager::Dpkg, false) => (DPKG, ["--show", DPKG_FORMAT].as_slice()),
        (Manager::Pacman, false) => (PACMAN, ["-Q"].as_slice()),
        (Manager::Pacman, true) => (PACMAN, ["-Qdt"].as_slice()),
        (Manager::Dpkg, true) => {
            return Err(unsupported(
                "orphan candidates are supported only by the pacman provider",
            ));
        }
    };
    if !Path::new(program).is_file() {
        return Err(unsupported(
            "the selected native package provider is not installed",
        ));
    }
    let output = Command::new(program)
        .args(args)
        .env_clear()
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()?;
    let empty_orphans = matches!(manager, Manager::Pacman)
        && orphan_candidates
        && output.status.code() == Some(1)
        && output.stdout.is_empty()
        && output.stderr.is_empty();
    if !output.status.success() && !empty_orphans {
        return Err(io::Error::other(format!(
            "package query failed ({})",
            output.status
        )));
    }
    let data = std::str::from_utf8(&output.stdout).map_err(|_| malformed())?;
    let mut packages = match manager {
        Manager::Dpkg => dpkg_rows(data)?,
        Manager::Pacman => pacman_rows(data)?,
    };
    packages.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    Ok(Inventory {
        manager,
        orphan_candidates,
        packages,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpkg_keeps_installed_hold_and_multiarch_but_not_residual_config() {
        let rows =
            dpkg_rows("ii \tfoo:amd64\t1:2\tamd64\t16\nrc \told\t1\tall\t4\nhi \theld\t3\tall\t\n")
                .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "foo:amd64");
        assert_eq!(rows[0].installed_bytes, Some(16384));
        assert_eq!(rows[1].installed_bytes, None);
        assert!(dpkg_rows("ii \tbroken\n").is_err());
        assert!(dpkg_rows("ii \toverflow\t1\tall\t18446744073709551615\n").is_err());
    }

    #[test]
    fn pacman_does_not_invent_size_or_architecture() {
        let rows = pacman_rows("alpha 1:2.0-3\nbeta 4-2\n").unwrap();
        assert_eq!(rows[0].version, "1:2.0-3");
        assert!(rows[0].architecture.is_none() && rows[0].installed_bytes.is_none());
        assert!(pacman_rows("").unwrap().is_empty());
        assert!(pacman_rows("odd extra field").is_err());
    }
}
