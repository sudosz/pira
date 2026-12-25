//! Explicit, cancellable, identity-guarded checksums in indexed Properties.
use super::{FileInspection, Item, Palette, Workspace, control, label, section};
use gpui::{ClipboardItem, Context, Div, FocusHandle, Role, Window, div, prelude::*};
use pira_core::{
    integrity_manifest::{self, Algorithm, IndexedChecksum},
    scan::Entry,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

pub(super) struct State {
    generation: u64,
    pending: Option<(Algorithm, Arc<AtomicBool>, Arc<AtomicU64>)>,
    observed_bytes: u64,
    result: Option<Result<IndexedChecksum, &'static str>>,
    copied: bool,
    algorithm_focus: [FocusHandle; 2],
    action_focus: FocusHandle,
}

impl State {
    pub(super) fn new(cx: &mut Context<Workspace>) -> Self {
        Self {
            generation: 0,
            pending: None,
            observed_bytes: 0,
            result: None,
            copied: false,
            algorithm_focus: [cx.focus_handle(), cx.focus_handle()],
            action_focus: cx.focus_handle(),
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn is_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn controls(&self, entry: &Entry) -> [Option<&FocusHandle>; 3] {
        if self.pending.is_some() {
            [None, None, Some(&self.action_focus)]
        } else if integrity_manifest::indexed_checksum_available(entry) {
            [
                Some(&self.algorithm_focus[0]),
                Some(&self.algorithm_focus[1]),
                self.result
                    .as_ref()
                    .is_some_and(Result::is_ok)
                    .then_some(&self.action_focus),
            ]
        } else {
            [None, None, None]
        }
    }

    fn stop(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if let Some((_, cancel, _)) = self.pending.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.result = Some(Err("Checksum stopped. No digest is shown."));
        self.copied = false;
    }
}

impl Drop for State {
    fn drop(&mut self) {
        if let Some((_, cancel, _)) = &self.pending {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

fn friendly(error: &std::io::Error) -> &'static str {
    match error.kind() {
        std::io::ErrorKind::Interrupted => "Checksum stopped. No digest is shown.",
        std::io::ErrorKind::InvalidInput | std::io::ErrorKind::NotFound => {
            "The current file no longer matches the scan or is not an eligible single-link file. Scan again."
        }
        std::io::ErrorKind::InvalidData => {
            "The file changed while reading. No digest is shown; scan again."
        }
        std::io::ErrorKind::PermissionDenied => {
            "Read-only checksum access is unavailable with current permissions."
        }
        _ => "Could not read this file safely. No digest is shown.",
    }
}

fn calculate(
    this: &mut Workspace,
    algorithm: Algorithm,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(details) = this.file_inspection.as_mut() else {
        return;
    };
    let Item::File(entry) = &details.item else {
        return;
    };
    #[cfg(target_os = "linux")]
    if details.archive_verify.active() {
        return;
    }
    if details.checksum.pending.is_some() || !integrity_manifest::indexed_checksum_available(entry)
    {
        return;
    }
    let entry = entry.clone();
    let state = &mut details.checksum;
    state.generation = state.generation.wrapping_add(1);
    let generation = state.generation;
    let epoch = this.inspector_epoch;
    let cancel = Arc::new(AtomicBool::new(false));
    let latest = Arc::new(AtomicU64::new(0));
    state.pending = Some((algorithm, cancel.clone(), latest.clone()));
    state.observed_bytes = 0;
    let worker_progress = latest.clone();
    state.result = None;
    state.copied = false;
    let read = cx.background_spawn(async move {
        integrity_manifest::checksum_indexed_with_progress(&entry, algorithm, &cancel, |bytes| {
            worker_progress.store(bytes, Ordering::Relaxed);
        })
        .map_err(|error| friendly(&error))
    });
    cx.spawn(async move |weak, cx| {
        let result = read.await;
        let _ = weak.update(cx, |this, cx| {
            if this.inspector_epoch == epoch
                && let Some(details) = this.file_inspection.as_mut()
                && details.checksum.generation == generation
                && details.checksum.pending.is_some()
            {
                details.checksum.pending = None;
                details.checksum.result = Some(result);
                cx.notify();
            }
        });
    })
    .detach();
    sample_progress(latest, cx);
    window.focus(&this.inspector_close_focus, cx);
    cx.notify();
}

fn sample_progress(latest: Arc<AtomicU64>, cx: &mut Context<Workspace>) {
    let timer = cx
        .background_executor()
        .timer(std::time::Duration::from_millis(180));
    cx.spawn(async move |weak, cx| {
        timer.await;
        let _ = weak.update(cx, |this, cx| {
            let Some(details) = this.file_inspection.as_mut() else {
                return;
            };
            let state = &mut details.checksum;
            let Some((_, _, active)) = &state.pending else {
                return;
            };
            // A stale worker/callback may not publish progress into another checksum.
            if !Arc::ptr_eq(active, &latest) {
                return;
            }
            let bytes = latest.load(Ordering::Relaxed);
            if state.observed_bytes != bytes {
                state.observed_bytes = bytes;
                cx.notify();
            }
            sample_progress(latest, cx);
        });
    })
    .detach();
}

fn algorithm_label(algorithm: Algorithm) -> &'static str {
    match algorithm {
        Algorithm::Sha256 => "SHA-256",
        Algorithm::Blake3 => "BLAKE3",
    }
}

fn status(text: impl Into<gpui::SharedString>, p: Palette) -> impl IntoElement {
    let text = text.into();
    label(text.clone(), p.text)
        .id("checksum-status")
        .role(Role::Status)
        .aria_label(text)
}

fn copy(this: &mut Workspace, cx: &mut Context<Workspace>) {
    if let Some(details) = this.file_inspection.as_mut()
        && let Some(Ok(report)) = &details.checksum.result
    {
        cx.write_to_clipboard(ClipboardItem::new_string(report.digest.clone()));
        details.checksum.copied = true;
        cx.notify();
    }
}

pub(super) fn render(
    details: &FileInspection,
    entry: &Entry,
    p: Palette,
    cx: &Context<Workspace>,
) -> Div {
    let card=section(p).child(label("Checksum",p.text))
        .child(label("Read this file only when requested. The current local file must still match its live scan metadata. A checksum describes the bytes read, not a signature, historical identity or durability check.",p.muted));
    if !integrity_manifest::indexed_checksum_available(entry) {
        return card.child(status(
            if !cfg!(target_os = "linux") {
                "Indexed checksum is currently available on Linux only."
            } else if entry.bytes > integrity_manifest::MAX_INDEXED_CHECKSUM_BYTES {
                "This file exceeds the 8 GiB indexed checksum limit."
            } else {
                "Scan again to checksum an eligible UTF-8, single-link local file."
            },
            p,
        ));
    }
    let state = &details.checksum;
    if let Some((algorithm, _, _)) = &state.pending {
        let bytes = state.observed_bytes.min(entry.bytes);
        return card
            .child(status(
                format!(
                    "Calculating {} · {} / {} bytes read",
                    algorithm_label(*algorithm),
                    bytes,
                    entry.bytes
                ),
                p,
            ))
            .child(super::super::operation_progress::known(
                "checksum-read-progress",
                "Checksum bytes read",
                bytes,
                entry.bytes,
                p,
            ))
            .when(bytes == entry.bytes, |card| {
                card.child(label(
                    "Checking file identity before showing digest…",
                    p.muted,
                ))
            })
            .child(div().flex().child(control(
                "stop-indexed-checksum",
                "Stop checksum",
                &state.action_focus,
                p,
                cx,
                |this, _, window, cx| {
                    if let Some(details) = this.file_inspection.as_mut() {
                        details.checksum.stop();
                    }
                    window.focus(&this.inspector_close_focus, cx);
                    cx.notify();
                },
            )));
    }
    let card = card.child(
        div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(control(
                "sha256-indexed-checksum",
                "Calculate SHA-256",
                &state.algorithm_focus[0],
                p,
                cx,
                |this, _, window, cx| calculate(this, Algorithm::Sha256, window, cx),
            ))
            .child(control(
                "blake3-indexed-checksum",
                "Calculate BLAKE3",
                &state.algorithm_focus[1],
                p,
                cx,
                |this, _, window, cx| calculate(this, Algorithm::Blake3, window, cx),
            )),
    );
    match &state.result {
        None => card,
        Some(Err(message)) => card.child(status(*message, p)),
        Some(Ok(report)) => {
            let name = algorithm_label(report.algorithm);
            // Display can wrap, but clipboard and accessibility retain the
            // exact lowercase 64-digit result without added whitespace.
            let displayed = report
                .digest
                .as_bytes()
                .chunks(32)
                .map(|chunk| std::str::from_utf8(chunk).expect("hex digest"))
                .collect::<Vec<_>>()
                .join("\n");
            card.child(status(format!("{name} · {} bytes read", report.bytes), p))
                .child(
                    label(displayed, p.text)
                        .id("indexed-checksum-digest")
                        .role(Role::Group)
                        .aria_label(format!("{name} checksum: {}", report.digest))
                        .whitespace_normal(),
                )
                .child(div().flex().child(control(
                    "copy-indexed-checksum",
                    if state.copied {
                        "Copied checksum"
                    } else {
                        "Copy checksum"
                    },
                    &state.action_focus,
                    p,
                    cx,
                    |this, _, _, cx| copy(this, cx),
                )))
        }
    }
}
