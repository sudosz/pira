use super::{
    LISTING_TIMEOUT, Listing, OUTPUT_LIMIT, PreparedSftp, browse_prepared,
    inspect_destination::LocalDestination, invalid,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{io, path::Path};

/// Offline selection of one exact child. Never authorizes transfer or mutation.
pub struct ReviewedFile {
    remote: PreparedSftp,
    path: String,
    parent_end: usize,
    local_destination: Option<LocalDestination>,
}

#[derive(Serialize)]
pub struct ListedFile {
    path: String,
    logical_bytes: Option<u64>,
    server_modified: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    local_destination: Option<LocalDestination>,
    #[serde(flatten)]
    scope: InspectionScope,
}

// Review and result deliberately share one non-authorizing contract. A host
// pin authenticates the server, not a path, an opened object, or a root policy.
#[derive(Serialize)]
struct InspectionScope {
    operation: &'static str,
    identity_verified: bool,
    confinement_verified: bool,
    content_read: bool,
    transfer_authorized: bool,
}

const LISTING_ONLY: InspectionScope = InspectionScope {
    operation: "parent_metadata_listing",
    identity_verified: false,
    confinement_verified: false,
    content_read: false,
    transfer_authorized: false,
};

#[derive(Serialize)]
struct FileReview<'a> {
    status: &'static str,
    profile: &'a str,
    account: &'a str,
    host: &'a str,
    port: u16,
    path: &'a str,
    list_parent: &'a str,
    max_listing_bytes: u64,
    listing_timeout_seconds: u64,
    approval: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    local_destination: Option<&'a LocalDestination>,
    #[serde(flatten)]
    scope: InspectionScope,
}

impl ReviewedFile {
    pub fn prepare(config: &Path, name: &str, path: &str, known_hosts: &Path) -> io::Result<Self> {
        let parent_end = file_parent_end(path)?;
        let remote = super::prepare_reviewed_sftp(config, name, known_hosts)?;
        Ok(Self {
            remote,
            path: path.into(),
            parent_end,
            local_destination: None,
        })
    }

    /// Attach an advisory check for one new local file without creating it.
    /// This changes the metadata-only approval but never permits transfer.
    pub fn with_local_destination(mut self, path: &str) -> io::Result<Self> {
        self.local_destination = Some(LocalDestination::review(path)?);
        Ok(self)
    }

    fn approval(&self) -> String {
        let mut hash = blake3::Hasher::new_derive_key(if self.local_destination.is_some() {
            "pira one-file listing and local destination review v1"
        } else {
            "pira one-file listing review v1"
        });
        for part in [
            self.remote.name.as_bytes(),
            self.remote.review_fingerprint().as_bytes(),
            self.path.as_bytes(),
        ] {
            hash.update(&(part.len() as u64).to_be_bytes());
            hash.update(part);
        }
        if let Some(destination) = &self.local_destination {
            let path = destination.path().as_bytes();
            hash.update(&(path.len() as u64).to_be_bytes());
            hash.update(path);
        }
        hash.finalize().to_hex().to_string()
    }

    pub fn review(&self) -> Value {
        json!(FileReview {
            status: "review",
            profile: &self.remote.name,
            account: self.remote.user(),
            host: self.remote.host(),
            port: self.remote.port(),
            path: &self.path,
            list_parent: &self.path[..self.parent_end],
            max_listing_bytes: OUTPUT_LIMIT,
            listing_timeout_seconds: LISTING_TIMEOUT.as_secs(),
            approval: self.approval(),
            local_destination: self.local_destination.as_ref(),
            scope: LISTING_ONLY,
        })
    }

    pub fn inspect(self, approval: &str) -> io::Result<ListedFile> {
        if self.approval() != approval {
            return Err(invalid(
                "SFTP review does not match; run inspect-file without --approve",
            ));
        }
        if let Some(destination) = &self.local_destination {
            destination.recheck()?;
        }
        let listing = browse_prepared(
            &self.remote.name,
            &self.path[..self.parent_end],
            &self.remote.profile,
            Some(&self.remote.pins),
            Listing::Metadata,
        )?;
        let name = &self.path[self.parent_end..];
        let (logical_bytes, server_modified) = exact_child(name, &listing)?;
        Ok(ListedFile {
            path: self.path,
            logical_bytes,
            server_modified,
            local_destination: self.local_destination,
            scope: LISTING_ONLY,
        })
    }
}

fn file_parent_end(path: &str) -> io::Result<usize> {
    if !path.starts_with('/')
        || path.ends_with('/')
        || path.contains("//")
        || !super::valid_path(path)
    {
        return Err(invalid("enter one explicit absolute SFTP file path"));
    }
    Ok(path.rfind('/').expect("absolute path") + 1)
}

fn exact_child(name: &str, listing: &Value) -> io::Result<(Option<u64>, Option<String>)> {
    let bad_listing = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid or ambiguous SFTP file listing",
        )
    };
    let rows = listing.as_array().ok_or_else(bad_listing)?;
    let mut matching = rows
        .iter()
        .filter(|row| row.get("Path").and_then(Value::as_str) == Some(name));
    let row = matching.next().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "exact file not present in the parent listing",
        )
    })?;
    if matching.next().is_some() || row.get("Name").and_then(Value::as_str) != Some(name) {
        return Err(bad_listing());
    }
    match row.get("IsDir").and_then(Value::as_bool) {
        Some(false) => {}
        Some(true) => return Err(invalid("selected path is listed as a folder")),
        None => return Err(bad_listing()),
    }
    let bytes = row.get("Size").ok_or_else(bad_listing)?;
    if bytes.as_u64().is_none() && bytes.as_i64() != Some(-1) {
        return Err(bad_listing());
    }
    let modified = row
        .get("ModTime")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty() && *value != "0001-01-01T00:00:00Z");
    if modified.is_some_and(|value| value.len() > 64 || value.chars().any(char::is_control)) {
        return Err(bad_listing());
    }
    Ok((bytes.as_u64(), modified.map(str::to_owned)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_remote_child_rejects_ambiguous_names_folders_and_bad_sizes() {
        let valid = json!({"Path":"read me.txt","Name":"read me.txt","IsDir":false,"Size":17,
            "ModTime":"2026-01-01T02:03:04Z"});
        assert_eq!(
            exact_child("read me.txt", &json!([valid])).unwrap().0,
            Some(17)
        );
        assert!(exact_child("Read me.txt", &json!([valid])).is_err());
        assert!(exact_child("read me.txt", &json!([valid, valid])).is_err());
        let mut invalid = valid.clone();
        invalid["IsDir"] = json!(true);
        assert!(exact_child("read me.txt", &json!([invalid])).is_err());
        let mut invalid = valid.clone();
        invalid["Size"] = json!(-2);
        assert!(exact_child("read me.txt", &json!([invalid])).is_err());
        invalid["Size"] = json!(-1);
        assert_eq!(
            exact_child("read me.txt", &json!([invalid])).unwrap().0,
            None
        );
    }
}
