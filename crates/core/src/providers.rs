//! Capability discovery only. Never installs or runs a manager automatically.
use serde::Serialize;
use std::path::PathBuf;
#[derive(Debug, Serialize)]
pub struct Provider {
    pub name: &'static str,
    pub executable: PathBuf,
}
pub fn discover() -> Vec<Provider> {
    let Some(path) = std::env::var_os("PATH") else {
        return Vec::new();
    };
    let names = [
        "pacman", "apt-get", "dnf", "zypper", "brew", "flatpak", "snap", "nix", "winget", "scoop",
        "choco", "cargo", "npm", "pnpm", "uv", "docker", "podman", "restic", "kopia", "rclone",
        "ssh", "sftp", "smartctl",
    ];
    let dirs: Vec<_> = std::env::split_paths(&path)
        .filter(|p| p.is_absolute())
        .collect();
    names
        .into_iter()
        .filter_map(|name| {
            dirs.iter()
                .flat_map(|d| {
                    let p = d.join(name);
                    if cfg!(windows) {
                        vec![
                            p.with_extension("exe"),
                            p.with_extension("cmd"),
                            p.with_extension("bat"),
                        ]
                    } else {
                        vec![p]
                    }
                })
                .find(|p| p.is_file())
                .map(|executable| Provider { name, executable })
        })
        .collect()
}
