//! Explicit selected member review and approved CRC32 check in Properties.
mod flow;
use super::{FileInspection, Item, Palette, Tab, Workspace, control, label};
use flow::{Expected, Stage};
use gpui::{Context, Div, FocusHandle, Role, Window, div, prelude::*, px, rgb};
use pira_core::zip_inventory::{self, Kind, Member, Report};
use std::sync::{Arc, atomic::AtomicBool};

pub(super) const PAGE_SIZE: usize = 4;
pub(super) struct State {
    stage: Stage,
    rows: [FocusHandle; PAGE_SIZE],
    approve: FocusHandle,
    cancel: FocusHandle,
}
impl State {
    pub(super) fn new(cx: &mut Context<Workspace>) -> Self {
        Self {
            stage: Stage::Idle,
            rows: std::array::from_fn(|_| cx.focus_handle()),
            approve: cx.focus_handle(),
            cancel: cx.focus_handle(),
        }
    }
    pub(super) fn active(&self) -> bool {
        !matches!(self.stage, Stage::Idle)
    }
    pub(super) fn cancel(&mut self) {
        self.stage.cancel();
    }
    pub(super) fn controls<'a>(&'a self, details: &FileInspection) -> Vec<&'a FocusHandle> {
        match &self.stage {
            Stage::Idle => details.archive.report().map_or_else(Vec::new, |report| {
                if details.checksum.is_pending() {
                    return Vec::new();
                }
                details
                    .archive
                    .visible_members()
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| eligible(report, row))
                    .map(|(slot, _)| &self.rows[slot])
                    .collect()
            }),
            Stage::Reviewed { .. } => vec![&self.approve, &self.cancel],
            _ => vec![&self.cancel],
        }
    }
}
fn eligible(report: &Report, row: &Member) -> bool {
    report.members_with_concerns == 0
        && row.concerns.is_empty()
        && row.kind_hint == Kind::Regular
        && row.name.is_some()
        && !row.encrypted_flag
        && matches!(row.compression_method, 0 | 8)
        && row.declared_compressed_bytes <= zip_inventory::MAX_COMPRESSED
        && row.declared_uncompressed_bytes <= zip_inventory::MAX_UNCOMPRESSED
}
fn friendly(error: &std::io::Error) -> &'static str {
    use std::io::ErrorKind::*;
    match error.kind() {
        Interrupted => "Member check stopped. No CRC result is shown.",
        InvalidInput | NotFound => "Archive no longer matches the live scan or review. Scan again.",
        PermissionDenied => "Read-only member access is unavailable with current permissions.",
        Unsupported => "This archive is outside the supported plain ZIP32 verification scope.",
        _ => {
            "Could not verify this member safely. The archive may be malformed or changed; no CRC result is shown."
        }
    }
}
fn task(
    this: &mut Workspace,
    index: usize,
    approval: Option<String>,
    token: Arc<AtomicBool>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(details) = this.file_inspection.as_ref() else {
        return;
    };
    let Item::File(entry) = &details.item else {
        return;
    };
    let entry = entry.clone();
    let epoch = this.inspector_epoch;
    let worker_token = token.clone();
    let task = cx.background_spawn(async move {
        zip_inventory::verify_indexed(&entry, index, approval.as_deref(), &worker_token)
            .map_err(|error| friendly(&error))
    });
    cx.spawn(async move |weak, cx| {
        let result = task.await;
        let _ = weak.update(cx, |this, cx| {
            if this.inspector_epoch == epoch
                && let Some(details) = this.file_inspection.as_mut()
                && details.tab == Tab::General
            {
                details.archive_verify.stage.finish(&token, result);
                cx.notify();
            }
        });
    })
    .detach();
    window.focus(&details.archive_verify.cancel, cx);
    cx.notify();
}
fn review(this: &mut Workspace, index: usize, window: &mut Window, cx: &mut Context<Workspace>) {
    let Some(details) = this.file_inspection.as_mut() else {
        return;
    };
    if details.tab != Tab::General || details.checksum.is_pending() {
        return;
    }
    let Some(report) = details.archive.report() else {
        return;
    };
    let Some(row) = details
        .archive
        .visible_members()
        .iter()
        .find(|row| row.index == index && eligible(report, row))
    else {
        return;
    };
    let Some(expected) = Expected::from_member(row) else {
        return;
    };
    let Some(token) = details.archive_verify.stage.begin(expected) else {
        return;
    };
    task(this, index, None, token, window, cx);
}
fn approve(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let Some(details) = this.file_inspection.as_mut() else {
        return;
    };
    if details.tab != Tab::General || details.checksum.is_pending() {
        return;
    }
    let Some((index, approval, token)) = details.archive_verify.stage.approve() else {
        return;
    };
    task(this, index, Some(approval), token, window, cx);
}
fn dismiss(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if let Some(details) = this.file_inspection.as_mut() {
        details.archive_verify.cancel();
        window.focus(&this.inspector_close_focus, cx);
        cx.notify();
    }
}
fn status(message: impl Into<gpui::SharedString>, p: Palette) -> impl IntoElement {
    let message = message.into();
    label(message.clone(), p.text)
        .id("archive-member-check-status")
        .role(Role::Status)
        .aria_label(message)
}
pub(super) fn member_section(
    details: &FileInspection,
    report: &Report,
    row: &Member,
    slot: usize,
    p: Palette,
    animate: bool,
    cx: &Context<Workspace>,
) -> Option<Div> {
    let state = &details.archive_verify;
    if matches!(state.stage, Stage::Idle) {
        if details.checksum.is_pending() || !eligible(report, row) {
            return None;
        }
        let index = row.index;
        let name = row.name.as_deref().unwrap_or("");
        return Some(
            div().flex().child(
                control(
                    ("archive-member-review", index),
                    "Review member CRC32",
                    &state.rows[slot],
                    p,
                    cx,
                    move |this, _, window, cx| review(this, index, window, cx),
                )
                .aria_label(format!("Review CRC32 for member {}: {name}", index + 1)),
            ),
        );
    }
    let expected = state.stage.expected()?;
    if expected.index != row.index {
        return None;
    }
    let mut card=div().flex().flex_col().gap_2().p_3().rounded(px(6.)).border_1().border_color(rgb(p.border))
        .child(label(format!("Member {} · {}", expected.index+1, super::archive_preview::wrapped_name(&expected.name)),p.text).whitespace_normal())
        .child(label(format!("{} compressed bytes · {} uncompressed bytes",expected.compressed,expected.uncompressed),p.muted))
        .child(label("Selected member only. CRC32 is not a signature or archive-wide integrity check. Nothing is extracted.",p.muted));
    let cancel_label = match &state.stage {
        Stage::Running { approval, .. } => {
            card = card
                .child(status(
                    if approval.is_some() {
                        "Checking selected member CRC32…"
                    } else {
                        "Checking ZIP local metadata…"
                    },
                    p,
                ))
                .child(super::super::operation_progress::unknown(
                    "archive-member-progress",
                    if approval.is_some() { "Checking selected member CRC32" } else { "Checking ZIP local metadata" },
                    p,
                    animate,
                ))
                .child(label(
                    "Stop discards this result and stops further member reads after an active read returns.",
                    p.muted,
                ));
            "Stop member check"
        }
        Stage::Reviewed { report, .. } => {
            card=card.child(status(format!("Review ready · expected CRC32 {}",report.declared_crc32),p))
                .child(label("Local headers match. No member payload has been read. Approve to read this member only.",p.muted));
            "Cancel member review"
        }
        Stage::Finished { result, .. } => {
            card = match result {
                Ok(report) => card
                    .child(status(
                        if report.member_verified == Some(true) {
                            "Selected member CRC32 and length match"
                        } else {
                            "Selected member CRC32 or length does not match"
                        },
                        p,
                    ))
                    .child(
                        label(
                            format!(
                                "Expected CRC32: {} · computed CRC32: {}",
                                report.declared_crc32,
                                report.actual_crc32.as_deref().unwrap_or("Unavailable")
                            ),
                            p.text,
                        )
                        .id("archive-member-crc-result")
                        .role(Role::Group)
                        .aria_label(format!(
                            "Expected CRC32: {} · computed CRC32: {}",
                            report.declared_crc32,
                            report.actual_crc32.as_deref().unwrap_or("Unavailable")
                        )),
                    )
                    .child({
                        let length = format!(
                            "Expected {} bytes · checked {} uncompressed bytes",
                            report.declared_uncompressed_bytes,
                            report.actual_uncompressed_bytes.unwrap_or(0)
                        );
                        label(length.clone(), p.muted)
                            .id("archive-member-length-result")
                            .role(Role::Group)
                            .aria_label(length)
                    }),
                Err(error) => card.child(status(*error, p)),
            };
            "Dismiss member check"
        }
        Stage::Idle => return None,
    };
    Some(
        card.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .when(matches!(state.stage, Stage::Reviewed { .. }), |row| {
                    row.child(control(
                        "archive-member-approve",
                        "Verify selected member",
                        &state.approve,
                        p,
                        cx,
                        |this, _, window, cx| approve(this, window, cx),
                    ))
                })
                .child(control(
                    "archive-member-dismiss",
                    cancel_label,
                    &state.cancel,
                    p,
                    cx,
                    |this, _, window, cx| dismiss(this, window, cx),
                )),
        ),
    )
}
