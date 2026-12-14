use crate::scan::Scan;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub root: PathBuf,
    pub complete: bool,
    pub files: BTreeMap<PathBuf, u64>,
}
impl From<&Scan> for Snapshot {
    fn from(s: &Scan) -> Self {
        Self {
            root: s.root.clone(),
            complete: !s.cancelled && !s.truncated && s.error_count == 0,
            files: s.files.iter().map(|e| (e.path.clone(), e.bytes)).collect(),
        }
    }
}
#[derive(Debug, Serialize)]
pub struct Change {
    pub path: PathBuf,
    pub before: Option<u64>,
    pub after: Option<u64>,
    pub delta: i128,
}
pub fn diff(before: &Snapshot, after: &Snapshot) -> Result<Vec<Change>, &'static str> {
    if before.root != after.root || !before.complete || !after.complete {
        return Err("snapshots must be complete and cover the same root");
    }
    let mut keys = std::collections::BTreeSet::new();
    keys.extend(before.files.keys());
    keys.extend(after.files.keys());
    let mut changes: Vec<_> = keys
        .into_iter()
        .filter_map(|p| {
            let a = before.files.get(p).copied();
            let b = after.files.get(p).copied();
            (a != b).then(|| Change {
                path: p.clone(),
                before: a,
                after: b,
                delta: i128::from(b.unwrap_or(0)) - i128::from(a.unwrap_or(0)),
            })
        })
        .collect();
    changes.sort_by_key(|c| std::cmp::Reverse(c.delta.abs()));
    Ok(changes)
}
