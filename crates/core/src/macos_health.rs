//! On-demand whole physical drive inventory from macOS diskutil. Not SMART.
//!
//! Only fixed `diskutil list -plist physical` runs, never a volume or raw
//! device open. `diskN` labels are current BSD identifiers, not stable IDs.
//! Source: macOS diskutil(8), list verb.

use roxmltree::{Document, Node, ParsingOptions};
use std::{collections::HashSet, fmt};

const MAX_DISKS: usize = 64;
const APPLE_DOCTYPE: &str = r#"<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">"#;

#[derive(Debug, Eq, PartialEq)]
pub struct PhysicalDisk {
    pub identifier: String,
    pub capacity_bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InventoryError {
    Unavailable,
    PermissionDenied,
    TimedOut,
    ReadFailed,
    InvalidResult,
}

impl fmt::Display for InventoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unavailable => "macOS disk information is unavailable.",
            Self::PermissionDenied => "macOS did not allow Pira to read the disk list.",
            Self::TimedOut => "macOS did not return the disk list in time.",
            Self::ReadFailed => "macOS could not list physical drives.",
            Self::InvalidResult => "macOS returned a disk list Pira couldn’t verify.",
        })
    }
}

impl std::error::Error for InventoryError {}

type ParseResult<T> = Result<T, InventoryError>;

fn value<'a, 'input>(dict: Node<'a, 'input>, name: &str) -> ParseResult<Option<Node<'a, 'input>>> {
    if !dict.has_tag_name("dict") {
        return Err(InventoryError::InvalidResult);
    }
    let mut result = None;
    let mut entries = dict.children().filter(Node::is_element);
    while let Some(key) = entries.next() {
        let value = entries.next().ok_or(InventoryError::InvalidResult)?;
        if !key.has_tag_name("key") || value.has_tag_name("key") {
            return Err(InventoryError::InvalidResult);
        }
        if text(key)? == name && result.replace(value).is_some() {
            return Err(InventoryError::InvalidResult);
        }
    }
    Ok(result)
}

fn text<'a>(node: Node<'a, '_>) -> ParseResult<&'a str> {
    // Do not read the first fragment of a malformed scalar.
    let mut children = node.children();
    let scalar = children
        .next()
        .filter(Node::is_text)
        .and_then(|child| child.text())
        .ok_or(InventoryError::InvalidResult)?;
    if children.next().is_some() {
        return Err(InventoryError::InvalidResult);
    }
    Ok(scalar)
}

fn identifier<'a>(node: Node<'a, '_>) -> ParseResult<&'a str> {
    if !node.has_tag_name("string") {
        return Err(InventoryError::InvalidResult);
    }
    let label = text(node)?;
    let digits = label
        .strip_prefix("disk")
        .ok_or(InventoryError::InvalidResult)?;
    if digits.is_empty()
        || digits.len() > 10
        || !digits.bytes().all(|byte| byte.is_ascii_digit())
        || (digits.len() > 1 && digits.starts_with('0'))
        || digits.parse::<u32>().is_err()
    {
        return Err(InventoryError::InvalidResult);
    }
    Ok(label)
}

fn parse_inventory(data: &[u8]) -> ParseResult<Vec<PhysicalDisk>> {
    let xml = std::str::from_utf8(data).map_err(|_| InventoryError::InvalidResult)?;
    // Apple's standard external declaration is not fetched. Reject all other
    // document types and internal entity declarations using the parser default.
    let clean = xml.replacen(APPLE_DOCTYPE, "", 1);
    let doc = Document::parse_with_options(
        &clean,
        ParsingOptions {
            nodes_limit: 24_000,
            ..ParsingOptions::default()
        },
    )
    .map_err(|_| InventoryError::InvalidResult)?;
    let plist = doc.root_element();
    let mut root = plist.children().filter(Node::is_element);
    let dict = root.next().ok_or(InventoryError::InvalidResult)?;
    if !plist.has_tag_name("plist") || root.next().is_some() {
        return Err(InventoryError::InvalidResult);
    }

    let array = |name| {
        value(dict, name)?
            .filter(|node| node.has_tag_name("array"))
            .ok_or(InventoryError::InvalidResult)
    };
    let mut whole = HashSet::new();
    for entry in array("WholeDisks")?.children().filter(Node::is_element) {
        if whole.len() >= MAX_DISKS || !whole.insert(identifier(entry)?) {
            return Err(InventoryError::InvalidResult);
        }
    }
    let mut disks = Vec::with_capacity(whole.len());
    for row in array("AllDisksAndPartitions")?
        .children()
        .filter(Node::is_element)
    {
        let id = identifier(value(row, "DeviceIdentifier")?.ok_or(InventoryError::InvalidResult)?)?;
        // WholeDisks and the top-level records must identify the same set. Never
        // reinterpret a nested slice or APFS volume as a physical disk.
        if !whole.remove(id) {
            return Err(InventoryError::InvalidResult);
        }
        let capacity_bytes = match value(row, "Size")? {
            Some(node) if node.has_tag_name("integer") => {
                let raw = text(node)?;
                if !raw.bytes().all(|byte| byte.is_ascii_digit()) {
                    return Err(InventoryError::InvalidResult);
                }
                let size = raw.parse().map_err(|_| InventoryError::InvalidResult)?;
                (size > 0).then_some(size)
            }
            Some(_) => return Err(InventoryError::InvalidResult),
            None => None,
        };
        disks.push(PhysicalDisk {
            identifier: id.to_owned(),
            capacity_bytes,
        });
    }
    if !whole.is_empty() {
        return Err(InventoryError::InvalidResult);
    }
    Ok(disks)
}

#[cfg(target_os = "macos")]
pub fn read_inventory() -> Result<Vec<PhysicalDisk>, InventoryError> {
    use crate::smart::ProbeError;
    use std::{process::Command, time::Duration};

    let mut command = Command::new("/usr/sbin/diskutil");
    command.env_clear().args(["list", "-plist", "physical"]);
    let (output, status) = crate::smart::capture(&mut command, Duration::from_secs(8)).map_err(
        |error| match error {
            ProbeError::PermissionDenied => InventoryError::PermissionDenied,
            ProbeError::ProviderUnavailable => InventoryError::Unavailable,
            ProbeError::TimedOut => InventoryError::TimedOut,
            _ => InventoryError::ReadFailed,
        },
    )?;
    if status != 0 {
        return Err(InventoryError::ReadFailed);
    }
    parse_inventory(&output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(whole: &str, rows: &str) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n{APPLE_DOCTYPE}\n<plist version=\"1.0\"><dict>\
             <key>WholeDisks</key><array>{whole}</array>\
             <key>AllDisksAndPartitions</key><array>{rows}</array></dict></plist>"
        )
    }

    #[test]
    fn only_whole_records_and_same_row_size_are_returned() {
        let xml = fixture(
            "<string>disk3</string><string>disk0</string><string>disk5</string>",
            "<dict><key>DeviceIdentifier</key><string>disk0</string>             <key>Size</key><integer>9007199254740993</integer>             <key>Partitions</key><array><dict><key>DeviceIdentifier</key><string>disk0s1</string>             <key>Size</key><integer>42</integer><key>VolumeName</key><string>private</string>             </dict></array></dict>             <dict><key>DeviceIdentifier</key><string>disk3</string></dict>             <dict><key>DeviceIdentifier</key><string>disk5</string><key>Size</key><integer>0</integer></dict>",
        );
        let disks = parse_inventory(xml.as_bytes()).unwrap();
        assert_eq!(disks.len(), 3);
        assert_eq!(disks[0].identifier, "disk0");
        assert_eq!(disks[0].capacity_bytes, Some(9_007_199_254_740_993));
        assert_eq!(disks[1].identifier, "disk3");
        assert_eq!(disks[1].capacity_bytes, None);
        assert_eq!(disks[2].capacity_bytes, None);
        assert!(!format!("{disks:?}").contains("private"));
    }

    #[test]
    fn empty_is_distinct_from_inconsistent_or_malformed() {
        let row = "<dict><key>DeviceIdentifier</key><string>disk0</string></dict>";
        assert_eq!(parse_inventory(fixture("", "").as_bytes()), Ok(vec![]));
        for xml in [
            fixture("<string>disk0</string>", ""),
            fixture("", row),
            fixture("<string>disk0</string><string>disk0</string>", row),
            fixture("<string>disk0</string>", &row.repeat(2)),
            fixture("<string>disk0s1</string>", row),
            fixture("<string>disk00</string>", row),
            fixture("<string>disk4294967296</string>", row),
            fixture(
                "<string>disk0</string>",
                &row.replace("</dict>", "<key>Size</key><integer>-1</integer></dict>"),
            ),
            fixture(
                "<string>disk0</string>",
                &row.replace(
                    "</dict>",
                    "<key>Size</key><integer>18446744073709551616</integer></dict>",
                ),
            ),
            fixture(
                "<string>disk0</string>",
                &row.replace(
                    "</dict>",
                    "<key>Size</key><integer>1</integer><key>Size</key><integer>2</integer></dict>",
                ),
            ),
        ] {
            assert_eq!(
                parse_inventory(xml.as_bytes()),
                Err(InventoryError::InvalidResult)
            );
        }
    }

    #[test]
    fn rejects_inline_dtd_and_excessive_inventory() {
        let xml =
            fixture("", "").replace(APPLE_DOCTYPE, "<!DOCTYPE plist [<!ENTITY sample 'disk0'>]>");
        assert_eq!(
            parse_inventory(xml.as_bytes()),
            Err(InventoryError::InvalidResult)
        );
        let whole = (0..65)
            .map(|i| format!("<string>disk{i}</string>"))
            .collect::<Vec<_>>()
            .join("");
        assert_eq!(
            parse_inventory(fixture(&whole, "").as_bytes()),
            Err(InventoryError::InvalidResult)
        );
    }
}
