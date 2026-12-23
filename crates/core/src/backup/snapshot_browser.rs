//! Explicit metadata-only browsing of a single directory in an exact restic snapshot.
//! Never restore, read file payloads, lock, cache, traverse links, or claim recoverability.
use super::{invalid, local_command, preview_output};
use serde::Serialize;
use serde_json::Value;
use std::{collections::BTreeSet, io, path::Path, time::Duration};

const LIMIT: usize = 4096;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowseKind {
    Folder,
    File,
    SymbolicLink,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BrowseEntry {
    pub name: String,
    pub path: String,
    pub kind: BrowseKind,
    pub logical_bytes: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct SnapshotListing {
    pub snapshot: String,
    pub folder: String,
    pub entries: Vec<BrowseEntry>,
    pub recursive: bool,
    pub file_contents_read: bool,
    pub recovery_verified: bool,
}

fn valid_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && name.len() <= 4096
        && !name.contains(['/', '\\', '\u{fffd}'])
        && !name.chars().any(|ch| ch.is_control()
            || matches!(ch, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
}

fn valid_folder(folder: &str) -> bool {
    folder.len() <= 4096
        && folder.starts_with('/')
        && (folder == "/" || folder[1..].split('/').all(valid_name))
}

fn valid_snapshot(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn bad_listing() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "unexpected or ambiguous snapshot directory metadata",
    )
}

fn message_type(row: &Value) -> io::Result<&str> {
    match (row.get("message_type"), row.get("struct_type")) {
        (Some(new), Some(old)) if new == old => new.as_str().ok_or_else(bad_listing),
        (Some(new), None) => new.as_str().ok_or_else(bad_listing),
        (None, Some(old)) => old.as_str().ok_or_else(bad_listing),
        _ => Err(bad_listing()),
    }
}

fn parse_listing(snapshot: &str, folder: &str, bytes: &[u8]) -> io::Result<SnapshotListing> {
    let text = std::str::from_utf8(bytes).map_err(|_| bad_listing())?;
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    let header: Value =
        serde_json::from_str(lines.next().ok_or_else(bad_listing)?).map_err(|_| bad_listing())?;
    if message_type(&header)? != "snapshot" || header["id"].as_str() != Some(snapshot) {
        return Err(bad_listing());
    }
    let mut found = folder == "/";
    let mut entries = Vec::new();
    let mut seen = BTreeSet::new();
    for line in lines {
        let row: Value = serde_json::from_str(line).map_err(|_| bad_listing())?;
        if message_type(&row)? != "node" {
            return Err(bad_listing());
        }
        let name = row["name"]
            .as_str()
            .filter(|name| valid_name(name))
            .ok_or_else(bad_listing)?;
        let path = row["path"]
            .as_str()
            .filter(|path| valid_folder(path))
            .ok_or_else(bad_listing)?;
        let kind = match row["type"].as_str().ok_or_else(bad_listing)? {
            "dir" => BrowseKind::Folder,
            "file" => BrowseKind::File,
            "symlink" => BrowseKind::SymbolicLink,
            _ => BrowseKind::Other,
        };
        if !seen.insert(path.to_owned()) {
            return Err(bad_listing());
        }
        if path == folder {
            if found || kind != BrowseKind::Folder || folder.rsplit('/').next() != Some(name) {
                return Err(invalid("the requested snapshot path is not a directory"));
            }
            found = true;
            continue;
        }
        // Restic may emit the selected directory plus direct children only.
        // Never treat an unrelated or deep row as if it were an immediate child.
        if path != format!("{}/{}", folder.trim_end_matches('/'), name) || entries.len() == LIMIT {
            return Err(bad_listing());
        }
        let logical_bytes = if kind == BrowseKind::File {
            match row.get("size") {
                None | Some(Value::Null) => None,
                Some(value) => Some(value.as_u64().ok_or_else(bad_listing)?),
            }
        } else {
            None
        };
        entries.push(BrowseEntry {
            name: name.to_owned(),
            path: path.to_owned(),
            kind,
            logical_bytes,
        });
    }
    // Older restic returns success plus only the snapshot record for a
    // missing directory. Distinguish this from a positively present empty folder.
    if !found {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "snapshot directory not found",
        ));
    }
    entries.sort_unstable_by(|a, b| {
        (a.kind != BrowseKind::Folder)
            .cmp(&(b.kind != BrowseKind::Folder))
            .then(a.name.cmp(&b.name))
    });
    Ok(SnapshotListing {
        snapshot: snapshot.to_owned(),
        folder: folder.to_owned(),
        entries,
        recursive: false,
        file_contents_read: false,
        recovery_verified: false,
    })
}

pub fn browse(
    repository: &Path,
    password_file: &Path,
    snapshot: &str,
    folder: &str,
) -> io::Result<SnapshotListing> {
    if !valid_snapshot(snapshot) || !valid_folder(folder) {
        return Err(invalid(
            "choose a full lowercase 64-character snapshot ID and exact absolute snapshot directory",
        ));
    }
    let (mut command, _, _) = local_command(repository, password_file)?;
    command.args(["--no-lock", "ls", "--", snapshot, folder]);
    parse_listing(
        snapshot,
        folder,
        &preview_output(command, Duration::from_secs(30))?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn fixture(id: &str, nodes: Vec<Value>) -> Vec<u8> {
        std::iter::once(json!({"struct_type":"snapshot","id":id}))
            .chain(nodes)
            .map(|v| v.to_string())
            .collect::<Vec<_>>()
            .join("\n")
            .into_bytes()
    }
    fn node(name: &str, path: &str, kind: &str, size: Option<u64>) -> Value {
        json!({"struct_type":"node","message_type":"node","name":name,"path":path,"type":kind,"size":size})
    }
    #[test]
    fn exact_direct_rows_empty_missing_link_and_header() {
        let id = "a".repeat(64);
        let parent = node("folder", "/folder", "dir", None);
        let listing = parse_listing(
            &id,
            "/folder",
            &fixture(
                &id,
                vec![
                    parent.clone(),
                    node("گزارش.txt", "/folder/گزارش.txt", "file", Some(17)),
                    node("empty", "/folder/empty", "dir", None),
                    node("link", "/folder/link", "symlink", None),
                    node("unknown.txt", "/folder/unknown.txt", "file", None),
                ],
            ),
        )
        .unwrap();
        assert_eq!(listing.entries[0].kind, BrowseKind::Folder);
        assert_eq!(
            listing
                .entries
                .iter()
                .find(|e| e.name == "گزارش.txt")
                .unwrap()
                .logical_bytes,
            Some(17)
        );
        assert_eq!(
            listing
                .entries
                .iter()
                .find(|e| e.name == "link")
                .unwrap()
                .kind,
            BrowseKind::SymbolicLink
        );
        assert_eq!(
            listing
                .entries
                .iter()
                .find(|e| e.name == "unknown.txt")
                .unwrap()
                .logical_bytes,
            None
        );
        assert!(!listing.recursive && !listing.file_contents_read && !listing.recovery_verified);
        assert!(
            parse_listing(&id, "/folder", &fixture(&id, vec![parent.clone()]))
                .unwrap()
                .entries
                .is_empty()
        );
        assert_eq!(
            parse_listing(&id, "/folder", &fixture(&id, vec![]))
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
        assert!(
            parse_listing(
                &id,
                "/folder",
                &fixture(&id, vec![node("folder", "/folder", "symlink", None)])
            )
            .is_err()
        );
        for invalid_node in [
            node("escape", "/else/escape", "file", Some(1)),
            node("deep", "/folder/other/deep", "file", Some(1)),
            node("..", "/folder/..", "dir", None),
            node("bad\u{202e}", "/folder/bad\u{202e}", "file", Some(1)),
        ] {
            assert!(
                parse_listing(
                    &id,
                    "/folder",
                    &fixture(&id, vec![parent.clone(), invalid_node])
                )
                .is_err()
            );
        }
        assert!(
            parse_listing(&id, "/folder", &fixture(&id, vec![parent.clone(), parent])).is_err()
        );
        assert!(parse_listing(&id, "/", &fixture(&"b".repeat(64), vec![])).is_err());
        assert!(
            parse_listing(&id, "/", &fixture(&id, vec![]))
                .unwrap()
                .entries
                .is_empty()
        );
        let over = (0..=LIMIT)
            .map(|n| node(&n.to_string(), &format!("/{n}"), "file", Some(0)))
            .collect();
        assert!(parse_listing(&id, "/", &fixture(&id, over)).is_err());
        assert!(!valid_snapshot("latest"));
        assert!(!valid_folder("/../wrong"));
        assert!(!valid_folder("/a//b"));
    }
}
