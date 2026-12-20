//! Explicit whole physical disk inventory and OS-reported SMART summary.
//!
//! Only the fixed read-only list and info verbs run. No repair, self-test,
//! raw-device access, elevation, retries, or polls. A status read may wake a
//! sleeping disk. `diskN` is a current BSD identifier, not a stable identity.
//! Sources: macOS diskutil(8), list/info; Apple Disk Utility Info guide.

use roxmltree::{Document, Node, ParsingOptions};
use std::{collections::HashSet, fmt};

const MAX_DISKS: usize = 64;
const APPLE_DOCTYPE: &str = r#"<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">"#;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PhysicalDisk {
    pub identifier: String,
    pub capacity_bytes: Option<u64>,
}

impl PhysicalDisk {
    /// A BSD identifier can be reused. Require a second matching field from
    /// inventory before offering a status lookup, without calling it a stable ID.
    pub fn can_read_status(&self) -> bool {
        whole_identifier(&self.identifier) && self.capacity_bytes.is_some_and(|size| size > 0)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReportedStatus {
    Verified,
    Failing,
    NotSupported,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InventoryError {
    Unavailable,
    PermissionDenied,
    TimedOut,
    ReadFailed,
    InvalidResult,
    UnconfirmedDisk,
}

impl fmt::Display for InventoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unavailable => "macOS disk information is unavailable.",
            Self::PermissionDenied => "macOS did not allow Pira to read the disk list.",
            Self::TimedOut => "macOS did not return the disk list in time.",
            Self::ReadFailed => "macOS could not list physical drives.",
            Self::InvalidResult => "macOS returned a disk list Pira couldn’t verify.",
            Self::UnconfirmedDisk => "macOS did not report enough information to match this disk.",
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
    if !whole_identifier(label) {
        return Err(InventoryError::InvalidResult);
    }
    Ok(label)
}

fn whole_identifier(label: &str) -> bool {
    label.strip_prefix("disk").is_some_and(|digits| {
        !digits.is_empty()
            && digits.len() <= 10
            && digits.bytes().all(|byte| byte.is_ascii_digit())
            && !(digits.len() > 1 && digits.starts_with('0'))
            && digits.parse::<u32>().is_ok()
    })
}

fn byte_count(node: Node<'_, '_>) -> ParseResult<u64> {
    if !node.has_tag_name("integer") {
        return Err(InventoryError::InvalidResult);
    }
    let raw = text(node)?;
    if !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(InventoryError::InvalidResult);
    }
    raw.parse().map_err(|_| InventoryError::InvalidResult)
}

fn with_plist<T>(
    data: &[u8],
    parse: impl FnOnce(Node<'_, '_>) -> ParseResult<T>,
) -> ParseResult<T> {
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
    if !plist.has_tag_name("plist") || !dict.has_tag_name("dict") || root.next().is_some() {
        return Err(InventoryError::InvalidResult);
    }
    parse(dict)
}

fn parse_inventory(data: &[u8]) -> ParseResult<Vec<PhysicalDisk>> {
    with_plist(data, parse_inventory_dict)
}

fn parse_inventory_dict(dict: Node<'_, '_>) -> ParseResult<Vec<PhysicalDisk>> {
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
        let capacity_bytes = value(row, "Size")?
            .map(byte_count)
            .transpose()?
            .filter(|&size| size > 0);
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

fn parse_status(data: &[u8], expected: &PhysicalDisk) -> ParseResult<ReportedStatus> {
    if !expected.can_read_status() {
        return Err(InventoryError::UnconfirmedDisk);
    }
    with_plist(data, |dict| {
        let id = value(dict, "DeviceIdentifier")?.ok_or(InventoryError::InvalidResult)?;
        let whole = value(dict, "WholeDisk")?.ok_or(InventoryError::InvalidResult)?;
        let physical = value(dict, "VirtualOrPhysical")?.ok_or(InventoryError::InvalidResult)?;
        if identifier(id)? != expected.identifier
            || !whole.has_tag_name("true")
            || whole.children().next().is_some()
            || !physical.has_tag_name("string")
            || text(physical)? != "Physical"
        {
            return Err(InventoryError::InvalidResult);
        }
        let current_capacity = value(dict, "TotalSize")?.map(byte_count).transpose()?;
        if expected.capacity_bytes != current_capacity {
            return Err(InventoryError::UnconfirmedDisk);
        }
        match value(dict, "SMARTStatus")? {
            Some(node) if node.has_tag_name("string") => Ok(match text(node)? {
                "Verified" => ReportedStatus::Verified,
                "Failing" => ReportedStatus::Failing,
                "Not Supported" => ReportedStatus::NotSupported,
                _ => ReportedStatus::Unavailable,
            }),
            Some(_) => Err(InventoryError::InvalidResult),
            None => Ok(ReportedStatus::Unavailable),
        }
    })
}

#[cfg(target_os = "macos")]
fn diskutil_info(args: &[&str]) -> ParseResult<Vec<u8>> {
    use crate::smart::ProbeError;
    use std::{process::Command, time::Duration};

    let mut command = Command::new("/usr/sbin/diskutil");
    command.env_clear().args(args);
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
    Ok(output)
}

#[cfg(target_os = "macos")]
pub fn read_inventory() -> ParseResult<Vec<PhysicalDisk>> {
    read_inventory_with(diskutil_info)
}

#[cfg(target_os = "macos")]
pub fn read_status(disk: &PhysicalDisk) -> ParseResult<ReportedStatus> {
    read_status_with(diskutil_info, disk)
}

fn read_inventory_with(
    run: impl FnOnce(&[&str]) -> ParseResult<Vec<u8>>,
) -> ParseResult<Vec<PhysicalDisk>> {
    parse_inventory(&run(&["list", "-plist", "physical"])?)
}

fn read_status_with(
    run: impl FnOnce(&[&str]) -> ParseResult<Vec<u8>>,
    disk: &PhysicalDisk,
) -> ParseResult<ReportedStatus> {
    if !disk.can_read_status() {
        return Err(InventoryError::UnconfirmedDisk);
    }
    parse_status(&run(&["info", "-plist", &disk.identifier])?, disk)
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

    fn status_fixture(status: &str) -> String {
        format!(
            "<plist><dict><key>DeviceIdentifier</key><string>disk7</string>          <key>WholeDisk</key><true/><key>VirtualOrPhysical</key><string>Physical</string>          <key>TotalSize</key><integer>4096</integer>{status}</dict></plist>"
        )
    }

    #[test]
    fn adapter_lists_once_and_queries_only_the_selected_whole_disk() {
        let disks = read_inventory_with(|args| {
            assert_eq!(args, ["list", "-plist", "physical"]);
            Ok(fixture(
                "<string>disk6</string><string>disk7</string>",
                concat!(
                    "<dict><key>DeviceIdentifier</key><string>disk6</string>",
                    "<key>Size</key><integer>4096</integer></dict>",
                    "<dict><key>DeviceIdentifier</key><string>disk7</string>",
                    "<key>Size</key><integer>4096</integer></dict>",
                ),
            )
            .into_bytes())
        })
        .unwrap();
        assert_eq!(disks.len(), 2);
        let selected = disks
            .iter()
            .find(|disk| disk.identifier == "disk7")
            .unwrap();
        assert_eq!(
            read_status_with(
                |args| {
                    assert_eq!(args, ["info", "-plist", "disk7"]);
                    Ok(
                        status_fixture("<key>SMARTStatus</key><string>Failing</string>")
                            .into_bytes(),
                    )
                },
                selected
            ),
            Ok(ReportedStatus::Failing)
        );
        assert_eq!(
            read_status_with(|_| Err(InventoryError::PermissionDenied), selected),
            Err(InventoryError::PermissionDenied)
        );
    }

    #[test]
    fn incomplete_or_partition_selection_never_invokes_diskutil() {
        for (identifier, capacity_bytes) in [("disk7", None), ("disk7s1", Some(4096))] {
            let selected = PhysicalDisk {
                identifier: identifier.into(),
                capacity_bytes,
            };
            assert_eq!(
                read_status_with(|_| panic!("unconfirmed disk reached diskutil"), &selected),
                Err(InventoryError::UnconfirmedDisk)
            );
        }
    }

    #[test]
    fn status_is_explicit_and_never_inferred() {
        let disk = PhysicalDisk {
            identifier: "disk7".into(),
            capacity_bytes: Some(4096),
        };
        for (provider, expected) in [
            ("Verified", ReportedStatus::Verified),
            ("Failing", ReportedStatus::Failing),
            ("Not Supported", ReportedStatus::NotSupported),
            ("FutureAppleValue", ReportedStatus::Unavailable),
        ] {
            let xml = status_fixture(&format!(
                "<key>SMARTStatus</key><string>{provider}</string>"
            ));
            assert_eq!(parse_status(xml.as_bytes(), &disk), Ok(expected));
        }
        assert_eq!(
            parse_status(status_fixture("").as_bytes(), &disk),
            Ok(ReportedStatus::Unavailable)
        );
    }

    #[test]
    fn rejects_wrong_devices_unexpected_shapes_and_changed_capacity() {
        let disk = PhysicalDisk {
            identifier: "disk7".into(),
            capacity_bytes: Some(4096),
        };
        let xml = status_fixture("<key>SMARTStatus</key><string>Verified</string>");
        for bad in [
            xml.replace("disk7", "disk8"),
            xml.replace("disk7", "disk7s1"),
            xml.replace("<true/>", "<false/>"),
            xml.replace("Physical</string>", "Virtual</string>"),
            xml.replace("Physical</string>", "Unknown</string>"),
            xml.replace("<string>Verified</string>", "<true/>"),
            xml.replace(
                "</dict>",
                "<key>SMARTStatus</key><string>Failing</string></dict>",
            ),
        ] {
            assert_eq!(
                parse_status(bad.as_bytes(), &disk),
                Err(InventoryError::InvalidResult)
            );
        }
        assert!(!whole_identifier("-all"));
        assert!(!whole_identifier("/dev/rdisk7"));
    }

    #[test]
    fn does_not_bind_disk_status_by_recyclable_identifier_alone() {
        let xml = status_fixture("<key>SMARTStatus</key><string>Verified</string>");
        let mut disk = PhysicalDisk {
            identifier: "disk7".into(),
            capacity_bytes: None,
        };
        for capacity in [None, Some(0), Some(4097)] {
            disk.capacity_bytes = capacity;
            assert_eq!(
                parse_status(xml.as_bytes(), &disk),
                Err(InventoryError::UnconfirmedDisk)
            );
        }
        disk.capacity_bytes = Some(4096);
        for xml in [
            xml.replace("<key>TotalSize</key><integer>4096</integer>", ""),
            xml.replace("4096", "0"),
        ] {
            assert_eq!(
                parse_status(xml.as_bytes(), &disk),
                Err(InventoryError::UnconfirmedDisk)
            );
        }
        for xml in [xml.replace("4096", "+4096"), xml.replace("4096", "-4096")] {
            assert_eq!(
                parse_status(xml.as_bytes(), &disk),
                Err(InventoryError::InvalidResult)
            );
        }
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
