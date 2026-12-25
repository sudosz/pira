//! Explicit ZIP metadata preview in the existing Properties inspector.
use super::{FileInspection, Item, Palette, Workspace, control, label, section};
use gpui::{Context, Div, Role, Window, div, prelude::*, rgb};
use pira_core::{
    scan::Entry,
    zip_inventory::{self, Concern, Kind, Member, Report},
};

const PAGE_SIZE: usize = 4;

#[derive(Default)]
pub(super) struct State {
    status: Status,
    page: usize,
}

#[derive(Default)]
enum Status {
    #[default]
    Idle,
    Loading,
    Finished(Result<Report, &'static str>),
}

impl State {
    pub(super) fn can_inspect(&self, entry: &Entry) -> bool {
        matches!(self.status, Status::Idle) && zip_inventory::indexed_preview_available(entry)
    }

    pub(super) fn report(&self) -> Option<&Report> {
        match &self.status {
            Status::Finished(Ok(report)) => Some(report),
            _ => None,
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn visible_members(&self) -> &[Member] {
        self.report().map_or(&[], |report| {
            let start = self.page * PAGE_SIZE;
            &report.members[start..(start + PAGE_SIZE).min(report.members.len())]
        })
    }

    pub(super) fn controls(&self) -> (bool, bool) {
        self.report().map_or((false, false), |report| {
            (
                self.page > 0,
                (self.page + 1) * PAGE_SIZE < report.members.len(),
            )
        })
    }
}

fn friendly(error: &std::io::Error) -> &'static str {
    use std::io::ErrorKind::*;
    match error.kind() {
        InvalidInput | NotFound => {
            "Current archive no longer matches the live scan. Scan the folder again."
        }
        PermissionDenied => {
            "Read-only archive access is unavailable with current permissions. No metadata was shown."
        }
        Unsupported => {
            "This ZIP format or location is outside the supported metadata-only scope. No results are shown."
        }
        _ => {
            "Could not read a consistent ZIP central directory. The archive may have changed or be malformed. No results are shown."
        }
    }
}

fn inspect(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let Some(details) = this.file_inspection.as_mut() else {
        return;
    };
    let Item::File(entry) = &details.item else {
        return;
    };
    if !details.archive.can_inspect(entry) {
        return;
    }
    let entry = entry.clone();
    details.archive.status = Status::Loading;
    details.archive.page = 0;
    let epoch = this.inspector_epoch;
    let read = cx.background_spawn(async move {
        zip_inventory::inspect_indexed(&entry).map_err(|err| friendly(&err))
    });
    cx.spawn(async move |weak, cx| {
        let result = read.await;
        let _ = weak.update(cx, |this, cx| {
            if this.inspector_epoch == epoch
                && let Some(details) = this.file_inspection.as_mut()
            {
                details.archive.status = Status::Finished(result);
                cx.notify();
            }
        });
    })
    .detach();
    window.focus(&this.inspector_close_focus, cx);
    cx.notify();
}

fn turn_page(this: &mut Workspace, next: bool, window: &mut Window, cx: &mut Context<Workspace>) {
    let Some(details) = this.file_inspection.as_mut() else {
        return;
    };
    let (previous, following) = details.archive.controls();
    if next && following {
        details.archive.page += 1;
    } else if !next && previous {
        details.archive.page -= 1;
    } else {
        return;
    }
    #[cfg(target_os = "linux")]
    details.archive_verify.cancel();
    let (previous, following) = details.archive.controls();
    // Keep focus on the invoked direction unless that button vanished.
    window.focus(
        if next && following || !previous {
            &this.inspector_archive_page_focus[1]
        } else if !next && previous || !following {
            &this.inspector_archive_page_focus[0]
        } else {
            &this.inspector_close_focus
        },
        cx,
    );
    cx.notify();
}

fn kind_label(kind: Kind) -> &'static str {
    match kind {
        Kind::Regular => "Regular-file hint",
        Kind::Directory => "Directory hint",
        Kind::SymbolicLink => "Symbolic-link hint",
        Kind::Special => "Special-file hint",
        Kind::Unknown => "Type unknown",
    }
}
fn concern_label(concern: Concern) -> &'static str {
    match concern {
        Concern::AbsolutePath => "Absolute path",
        Concern::Traversal => "Parent traversal",
        Concern::UnsafePath => "Unsafe portable path",
        Concern::UnknownEncoding => "Unknown name encoding",
        Concern::UnsafeDisplay => "Unsafe text display",
        Concern::UnknownType => "Unknown member type",
        Concern::SymbolicLink => "Symbolic link",
        Concern::SpecialFile => "Special file",
        Concern::TypeConflict => "Conflicting type hint",
        Concern::Encrypted => "Encryption flag",
        Concern::UnknownExtraMetadata => "Uninterpreted extra metadata",
        Concern::UnknownFlags => "Uninterpreted flags",
        Concern::DuplicateName => "Duplicate exact name",
        Concern::PortableNameCollision => "Possible portable name collision",
        Concern::PossiblePrefixConflict => "Possible path prefix conflict",
        Concern::ImpossibleDeclaredRange => "Impossible declared range",
        Concern::OverlappingDeclaredRange => "Overlapping declared ranges",
    }
}

fn member_name(row: &Member) -> String {
    row.name.clone().unwrap_or_else(|| {
        format!(
            "Raw name hex: {}",
            row.raw_name_hex.as_deref().unwrap_or("Unavailable")
        )
    })
}

// Deliberately break long archive-controlled unspaced strings for display.
// The accessible row retains the exact original text without inserted breaks.
pub(super) fn wrapped_name(name: &str) -> String {
    let mut result = String::new();
    for (index, ch) in name.chars().enumerate() {
        if index > 0 && index.is_multiple_of(28) {
            result.push('\n');
        }
        result.push(ch);
    }
    result
}

fn row_details(row: &Member) -> String {
    format!(
        "{} · {} compressed bytes · {} uncompressed bytes · method {} · {}",
        kind_label(row.kind_hint),
        row.declared_compressed_bytes,
        row.declared_uncompressed_bytes,
        row.compression_method,
        if row.encrypted_flag {
            "Encryption flag set"
        } else {
            "Encryption flag not set"
        }
    )
}

fn row_concerns(row: &Member) -> String {
    if row.concerns.is_empty() {
        "No flags in this metadata".into()
    } else {
        row.concerns
            .iter()
            .copied()
            .map(concern_label)
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

fn row_label(row: &Member) -> String {
    format!(
        "Member {} · {} · {} · {}",
        row.index + 1,
        member_name(row),
        row_details(row),
        row_concerns(row)
    )
}

fn status_label(text: impl Into<gpui::SharedString>, p: Palette) -> impl IntoElement {
    let text = text.into();
    label(text.clone(), p.text)
        .id("archive-metadata-status")
        .role(Role::Status)
        .aria_label(text)
}

pub(super) fn render(
    this: &Workspace,
    details: &FileInspection,
    entry: &Entry,
    p: Palette,
    cx: &Context<Workspace>,
) -> Div {
    let section=section(p)
        .child(label("ZIP metadata",p.text))
        .child(label("Reads declared metadata from the current file at this path only if its live scan metadata still matches. This is not proof of file identity, contents or integrity.",p.muted))
        .child(label("Metadata view: ZIP32 only, up to 4 MiB central directory and 4,096 members. No local headers, member data, extraction or passwords are read by this inspection.",p.muted));
    match &details.archive.status {
        Status::Idle if details.archive.can_inspect(entry) => {
            section.child(div().flex().child(control(
                "inspect-zip-metadata",
                "Inspect ZIP metadata",
                &this.inspector_preview_focus,
                p,
                cx,
                |this, _, window, cx| inspect(this, window, cx),
            )))
        }
        Status::Idle => section.child(status_label(
            if cfg!(target_os = "linux") {
                "Scan this folder again to inspect ZIP metadata."
            } else {
                "Pinned ZIP metadata inspection is currently available on Linux only."
            },
            p,
        )),
        Status::Loading => section
            .child(status_label("Reading ZIP central directory…", p))
            .child(super::super::operation_progress::unknown(
                "archive-preview-progress",
                "Reading ZIP central directory",
                p,
                this.motion && !cx.reduce_motion(),
            )),
        Status::Finished(Err(message)) => section.child(status_label(*message, p)),
        Status::Finished(Ok(report)) => {
            let total = report.members.len();
            let first = details.archive.page * PAGE_SIZE;
            let end = (first + PAGE_SIZE).min(total);
            let summary = format!(
                "{total} declared members · {} compressed bytes · {} uncompressed bytes · {} with metadata flags",
                report.declared_compressed_bytes,
                report.declared_uncompressed_bytes,
                report.members_with_concerns
            );
            let (previous, next) = details.archive.controls();
            section.child(status_label(summary,p))
                .child(label("Declared sizes and flags are unverified, including rows without flags. Extraction is not available.",p.muted))
                .when(cfg!(target_os = "linux") && report.members_with_concerns>0, |section| section.child(label("Member CRC32 checks require an archive with no flagged metadata.",p.muted)))
                .when(total==0,|section|section.child(label("The central directory declares no members.",p.text)))
                .when(total>0,|section|section.child(
                    div().flex().flex_wrap().items_center().gap_2()
                        .child(label(format!("Members {}–{} of {total}",first+1,end),p.muted)
                            .id("archive-page-status").role(Role::Status).aria_label(format!("Members {}–{} of {total}",first+1,end)))
                        .when(previous,|row|row.child(control("archive-previous-page","Previous members",&this.inspector_archive_page_focus[0],p,cx,
                            |this,_,window,cx|turn_page(this,false,window,cx))))
                        .when(next,|row|row.child(control("archive-next-page","Next members",&this.inspector_archive_page_focus[1],p,cx,
                            |this,_,window,cx|turn_page(this,true,window,cx))))
                ).children(report.members[first..end].iter().enumerate().map(|(slot,row)|{
                    #[cfg(not(target_os = "linux"))]
                    let _=slot;
                    let card=div().id(("archive-member",row.index)).role(Role::Group).aria_label(row_label(row))
                        .min_w_0().flex().flex_col().gap_1().border_t_1().border_color(rgb(p.border)).pt_2()
                        .child(label(format!("{} · {}",row.index+1,wrapped_name(&member_name(row))),p.text).whitespace_normal())
                        .child(label(row_details(row),p.muted).whitespace_normal())
                        .child(label(row_concerns(row),if row.concerns.is_empty(){p.muted}else{p.text}).whitespace_normal());
                    #[cfg(target_os = "linux")]
                    let card=card.when_some(super::archive_verification::member_section(details,report,row,slot,p,this.motion && !cx.reduce_motion(),cx),|card,check|card.child(check));
                    card
                })))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_accessible_hex_and_declared_bytes_survive_visual_wrap() {
        let hex = "ab".repeat(100);
        let row = Member {
            index: 5,
            name: None,
            raw_name_hex: Some(hex.clone()),
            kind_hint: Kind::Unknown,
            declared_compressed_bytes: 17,
            declared_uncompressed_bytes: 31,
            declared_ratio: Some(1.8),
            compression_method: 8,
            encrypted_flag: false,
            local_header_offset: 0,
            concerns: vec![Concern::UnknownEncoding, Concern::UnknownType],
        };
        let name = member_name(&row);
        assert_eq!(wrapped_name(&name).replace('\n', ""), name);
        let label = row_label(&row);
        assert!(
            label.contains(&hex)
                && label.contains("17 compressed bytes")
                && label.contains("31 uncompressed bytes")
                && label.contains("Unknown name encoding")
        );
    }
}
