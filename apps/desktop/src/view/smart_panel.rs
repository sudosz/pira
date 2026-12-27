//! Health dashboard. Automatic discovery never runs a hardware check.
use super::{FullPathTip, Palette, action, caption, heading, label, panel};
use crate::smart_review::LiveState;
use crate::{typography, workspace::Workspace};
use gpui::{
    Anchor, Context, Div, Edges, FontWeight, LineCap, LineJoin, PathBuilder, PathStyle, Role,
    StrokeOptions, Toggled, anchored, canvas, div, point, prelude::*, px, relative, rgb,
};
use pira_core::smart::{DeviceKind, Facts, ListedDevice, ProbeError, Verdict};

fn reading_values(facts: &Facts) -> Vec<(&'static str, String)> {
    [
        (
            "Temperature",
            facts.temperature_celsius.map(|v| format!("{v} °C")),
        ),
        (
            "Power-on hours",
            facts.power_on_hours.map(|v| v.to_string()),
        ),
        (
            "NVMe percentage used",
            facts.nvme_percentage_used.map(|v| format!("{v}%")),
        ),
        (
            "NVMe available spare",
            facts.nvme_available_spare_percent.map(|v| format!("{v}%")),
        ),
        (
            "NVMe media errors",
            facts.nvme_media_errors.map(|v| v.to_string()),
        ),
        (
            "NVMe critical warning bits",
            facts
                .nvme_critical_warning_bits
                .map(|v| format!("0x{v:02X}")),
        ),
    ]
    .into_iter()
    .filter_map(|(name, value)| value.map(|value| (name, value)))
    .collect()
}

fn verdict(facts: &Facts) -> &'static str {
    match facts.verdict {
        Verdict::Passed => "Disk reports passed",
        Verdict::Failing => "Disk reports a warning",
        Verdict::Unknown => "Not determined",
    }
}

fn reading(name: &str, value: &str, p: Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w(px(145.))
        .gap_1()
        .child(label(name.to_owned(), p.muted))
        .child(
            label(value.to_owned(), p.text)
                .text_size(px(25.))
                .line_height(px(31.))
                .font(typography::mono())
                .font_weight(FontWeight::SEMIBOLD)
                .font_features(typography::tabular()),
        )
}

fn nvme_endurance_detail(used: u64) -> String {
    match used {
        0..=99 => format!("{used}% of rated endurance used. Not a prediction of failure."),
        255 => "Rated endurance consumed (more than 254% reported). This alone does not indicate failure.".into(),
        _ => format!("Rated endurance consumed ({used}% reported). This alone does not indicate failure."),
    }
}

fn nvme_endurance(facts: &Facts, p: Palette) -> Option<Div> {
    let used = facts.nvme_percentage_used?;
    let remaining = facts.estimated_nvme_endurance_remaining()?;
    let detail = nvme_endurance_detail(used);
    let summary = reading(
        "Rated endurance remaining · estimate",
        &format!("{remaining}%"),
        p,
    );
    Some(
        div()
            .flex()
            .flex_col()
            .gap_2()
            .min_w_0()
            .max_w(px(410.))
            .child(summary)
            .child(
                div()
                    .w_full()
                    .h(px(4.))
                    .bg(rgb(p.active))
                    .overflow_hidden()
                    .rounded(px(2.))
                    .child(
                        div()
                            .h_full()
                            .w(relative(remaining as f32 / 100.))
                            .bg(rgb(p.text)),
                    ),
            )
            .child(label(detail, p.dim)),
    )
}

fn kind_label(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Sata => "SATA disk",
        DeviceKind::Nvme => "NVMe controller",
    }
}

fn media_label(device: &ListedDevice) -> &'static str {
    match (device.kind, device.rotational) {
        (DeviceKind::Sata, Some(true)) => "SATA HDD",
        (DeviceKind::Sata, Some(false)) => "SATA SSD",
        (kind, _) => kind_label(kind),
    }
}

fn display_name(device: &ListedDevice) -> &str {
    device
        .model
        .as_deref()
        .unwrap_or_else(|| media_label(device))
}

fn health_status(error: ProbeError) -> (&'static str, &'static str) {
    match error {
        ProbeError::Sleeping => (
            "Drive asleep",
            "Pira skipped SMART to avoid waking the disk. Check again when it’s active.",
        ),
        ProbeError::PermissionDenied => (
            "Access denied",
            "Linux didn’t let Pira read SMART. The disk’s health is unknown.",
        ),
        ProbeError::ProviderUnavailable => (
            "SMART reader unavailable",
            "This check needs smartmontools (smartctl) installed on your system.",
        ),
        ProbeError::UnsupportedDevice | ProbeError::InvalidDevice => (
            "Drive not supported",
            "This connection doesn’t expose the checks Pira needs.",
        ),
        ProbeError::TimedOut => (
            "Check timed out",
            "The disk didn’t return telemetry in time. You can try again.",
        ),
        ProbeError::SystemReaderUnavailable => (
            "System reader unavailable",
            "Linux could not start or reach UDisks. No SMART verdict was recorded.",
        ),
        ProbeError::SystemCheckUnconfirmed => (
            "System check not completed",
            "No new SMART report was confirmed. Permission may have been declined or the system check may have failed.",
        ),
        ProbeError::NoTelemetry => (
            "No SMART data",
            "The device didn’t report usable telemetry.",
        ),
        _ => (
            "Check unavailable",
            "No health reading was recorded. Try again if the disk is connected and active.",
        ),
    }
}

fn device_kind_may_wake(kind: DeviceKind) -> bool {
    kind == DeviceKind::Nvme
}

const CARD_ACTION_SIZE: f32 = 34.;

fn card_action(
    id: impl Into<gpui::ElementId>,
    description: impl Into<gpui::SharedString>,
    p: Palette,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(description)
        .tab_index(0)
        .size(px(CARD_ACTION_SIZE))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.))
        .border_1()
        .border_color(rgb(p.border))
        .hover(move |style| style.bg(rgb(p.active)))
        .active(|style| style.opacity(0.72))
        .focus_visible(move |style| style.border_color(rgb(p.focus)))
        .cursor_pointer()
}

fn disk_check_verb(has_report: bool) -> &'static str {
    if has_report {
        "Refresh disk health reading"
    } else {
        "Check disk health"
    }
}

fn check_disk(
    id: impl Into<gpui::ElementId>,
    name: &str,
    has_report: bool,
    hold: Option<&'static str>,
    p: Palette,
    handler: impl Fn(&mut Workspace, &gpui::ClickEvent, &mut gpui::Window, &mut Context<Workspace>)
    + 'static,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let description = format!("{}: {name}", disk_check_verb(has_report));
    let tip = hold.map_or_else(
        || description.clone(),
        |reason| format!("{description} · {reason}"),
    );
    card_action(id, description, p)
        .when_some(hold, |button, reason| {
            button.aria_description(reason).tab_stop(false)
        })
        .tooltip(move |_, cx| {
            cx.new(|_| FullPathTip {
                value: tip.clone(),
                palette: p,
            })
            .into()
        })
        .when(hold.is_none(), |button| {
            button.on_click(cx.listener(handler))
        })
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let at = |x, y| point(bounds.origin.x + px(x), bounds.origin.y + px(y));
                    let mut ink =
                        PathBuilder::stroke(px(1.4)).with_style(PathStyle::Stroke(StrokeOptions {
                            line_width: 1.4,
                            line_cap: LineCap::Round,
                            line_join: LineJoin::Round,
                            ..Default::default()
                        }));
                    ink.move_to(at(1., 8.5));
                    for (x, y) in [(4.5, 8.5), (6.5, 3.), (9.5, 13.), (11.5, 7.5), (15., 7.5)] {
                        ink.line_to(at(x, y));
                    }
                    if let Ok(path) = ink.build() {
                        window.paint_path(path, rgb(p.text));
                    }
                },
            )
            .size(px(16.))
            .flex_none(),
        )
}

fn drive_list(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let discovery = &this.smart_discovery;
    let active = this.smart_review.device.as_ref().map(|d| d.path.as_path());
    let mut controls = div().flex().flex_wrap().items_center().gap_2();
    if discovery.result.is_some() {
        controls = controls.child(action(
            "health-refresh-drives",
            "Rescan disks",
            p,
            false,
            |this, _, _, cx| {
                if !this.smart_review.pending() {
                    this.find_smart_devices(cx);
                }
            },
            cx,
        ));
    }
    if this.smart_manual || discovery.visible().is_empty() {
        controls = controls.child(action(
            "health-manual-entry",
            if this.smart_manual {
                "Hide manual entry"
            } else {
                "Manual entry"
            },
            p,
            false,
            |this, _, _, cx| {
                this.smart_manual = !this.smart_manual;
                cx.notify();
            },
            cx,
        ));
    }
    let top = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(caption("PHYSICAL DISKS", p))
        .child(controls);
    let mut list = div().flex().flex_col().gap_2().child(top);
    match discovery.result.as_ref() {
        None => list
            .child(label("Detecting compatible disks…", p.muted))
            .when(discovery.pending(), |list| {
                list.child(super::operation_progress::unknown(
                    "health-disk-list-progress",
                    "Detecting compatible disks",
                    p,
                    this.motion && !cx.reduce_motion(),
                ))
            }),
        Some(Ok(devices)) if devices.is_empty() => list
            .child(label("No compatible disks found.", p.text))
            .child(label(
                "This view lists direct SATA and NVMe, not USB bridges, RAID or virtual disks.",
                p.muted,
            )),
        Some(Err(error)) => list.child(label(
            if *error == ProbeError::PermissionDenied {
                "Linux denied access to the disk list."
            } else {
                "Couldn’t load the Linux disk list."
            },
            p.text,
        )),
        Some(Ok(_)) => {
            let mut strip = div().flex().flex_wrap().items_start().gap_3();
            for (index, device) in discovery.visible().iter().enumerate() {
                if active == Some(device.path.as_path()) {
                    strip = strip.child(drive_detail(this, p, cx));
                    continue;
                }
                let name = display_name(device).to_owned();
                let path = typography::path_label(&device.path);
                let identity = format!("{} · {path}", media_label(device));
                let previous = this.smart_review.previous_for(device);
                let has_report = matches!(previous, Some(Ok(_)));
                let owned_disk = device.clone();
                // Other disks retain the same action and last result while one
                // provider is active. Only the selected card reports progress.
                let hold = if this.smart_review.live.active() {
                    Some("Stop live updates on the other disk before checking this disk")
                } else {
                    this.smart_review
                        .pending()
                        .then_some("Another disk is being checked")
                };
                let actions = div().flex().items_center().gap_2().child(check_disk(
                    ("health-check-device", index),
                    &name,
                    has_report,
                    hold,
                    p,
                    move |this, _, _, cx| {
                        if this.review_found_smart_device(&owned_disk, cx) {
                            this.read_smart(cx);
                        }
                    },
                    cx,
                ));
                strip = strip.child(
                    drive_card(p)
                        .child(drive_header(name, identity, actions, p))
                        .child(drive_divider(p))
                        .child(previous_status(previous, device.kind, p))
                        .when(device_kind_may_wake(device.kind), |card| {
                            card.child(label("Checking may wake the SSD.", p.dim))
                        }),
                );
            }
            list = list.child(strip);
            if discovery.pages() > 1 {
                list = list.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(label(
                            format!("Page {} of {}", discovery.page + 1, discovery.pages()),
                            p.muted,
                        ))
                        .when(discovery.page > 0, |row| {
                            row.child(action(
                                "health-previous",
                                "Previous",
                                p,
                                false,
                                |this, _, _, cx| {
                                    this.smart_discovery.change_page(-1);
                                    cx.notify();
                                },
                                cx,
                            ))
                        })
                        .when(discovery.page + 1 < discovery.pages(), |row| {
                            row.child(action(
                                "health-next",
                                "Next",
                                p,
                                false,
                                |this, _, _, cx| {
                                    this.smart_discovery.change_page(1);
                                    cx.notify();
                                },
                                cx,
                            ))
                        }),
                );
            }
            list
        }
    }
}

fn drive_card(p: Palette) -> Div {
    panel(p).flex_1().min_w(px(280.)).p_4()
}

fn drive_header(title: String, identity: String, actions: Div, p: Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(heading(title, p).truncate())
                .child(label(identity, p.dim).truncate()),
        )
        .child(actions.flex_none())
}

fn drive_divider(p: Palette) -> Div {
    div().h(px(1.)).w_full().bg(rgb(p.border))
}

fn drive_status(status: &str, detail: &str, ink: u32, p: Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().size(px(7.)).flex_none().rounded_full().bg(rgb(ink)))
                .child(label(status.to_owned(), ink).font_weight(FontWeight::SEMIBOLD)),
        )
        .child(label(detail.to_owned(), p.muted))
}

fn previous_status(
    previous: Option<&Result<Facts, ProbeError>>,
    kind: DeviceKind,
    p: Palette,
) -> Div {
    match previous {
        Some(Ok(facts)) => div()
            .flex()
            .flex_col()
            .gap_2()
            .child(drive_status(
                if facts.verdict == Verdict::Failing {
                    "Last reading: SMART warning"
                } else {
                    "Last reading"
                },
                "Not updating. Check this disk again to refresh.",
                p.text,
                p,
            ))
            .child(disk_metrics(facts, kind, p)),
        Some(Err(error)) => {
            let (title, detail) = health_status(*error);
            drive_status(title, detail, p.text, p)
        }
        None => drive_status("Not checked", "Check for SMART readings.", p.text, p),
    }
}

fn disk_metrics(facts: &Facts, kind: DeviceKind, p: Palette) -> Div {
    let mut summary = div().flex().flex_col().gap_2();
    let rows: Vec<_> = reading_values(facts)
        .into_iter()
        .filter(|(name, _)| matches!(*name, "Temperature" | "Power-on hours"))
        .collect();
    if !rows.is_empty() {
        summary = summary.child(
            div().flex().flex_wrap().gap_4().children(
                rows.into_iter()
                    .map(|(name, value)| reading(name, &value, p)),
            ),
        );
    }
    if kind == DeviceKind::Nvme
        && let Some(endurance) = nvme_endurance(facts, p)
    {
        summary = summary.child(endurance);
    }
    summary
}

fn sharing_copy(
    live_running: bool,
    sharing: bool,
    recent: bool,
    failed: bool,
) -> (&'static str, &'static str) {
    if failed {
        (
            "Sharing couldn’t start",
            "Pira couldn’t save a local reading. You can still see it here.",
        )
    } else if sharing && recent {
        (
            "Sharing is on",
            "Other apps can now read the latest sample. Sharing stops when you leave Health.",
        )
    } else if sharing {
        (
            "Sharing is on · waiting for a reading",
            "Other apps won’t see an old sample as live.",
        )
    } else if !live_running {
        (
            "Start live updates first",
            "Then turn on sharing. You can use live updates without sharing.",
        )
    } else {
        (
            "Sharing is off",
            "Turn it on to let other apps read the latest sample from Pira.",
        )
    }
}

fn drive_detail(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let state = &this.smart_review;
    let mut card = drive_card(p);
    let Some(device) = &state.device else {
        return card.child(heading("Disk overview", p)).child(label(
            if state.pending() {
                "The previous check is finishing."
            } else {
                "Choose a disk to see its details and check its condition."
            },
            p.muted,
        ));
    };
    let found = this
        .smart_discovery
        .result
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .and_then(|devices| devices.iter().find(|row| row.path == device.path));
    let title = found.map_or_else(|| kind_label(device.kind), display_name);
    let status = match (&state.result, state.pending()) {
        (_, true) if state.system_pending => (
            "Waiting for Linux…",
            "Approve the system prompt if it appears. Pira never asks you to enter a password here.",
        ),
        (_, true) if state.live == LiveState::Running => (
            "Updating live report…",
            "The previous reading stays visible while Linux refreshes it.",
        ),
        (_, true) => (
            "Checking disk…",
            "Waiting for the selected disk to respond.",
        ),
        (Some(Ok(_)), _) if state.live == LiveState::Paused => (
            "Last confirmed readings",
            "Live access stopped. These values have not been refreshed.",
        ),
        (Some(Ok(facts)), _) if facts.refreshed_by_udisks => (
            match facts.verdict {
                Verdict::Failing => "SMART warning",
                Verdict::Passed => "No SMART warning reported",
                Verdict::Unknown => "SMART verdict unknown",
            },
            "Linux refreshed the selected disk’s SMART report for this check.",
        ),
        (Some(Ok(facts)), _) if facts.cached_at_unix.is_some() => (
            match facts.verdict {
                Verdict::Failing => "Cached SMART warning",
                Verdict::Passed => "No warning in the cached report",
                Verdict::Unknown => "Saved SMART readings",
            },
            "These readings come from the system’s last SMART report, not a new disk check.",
        ),
        (Some(Ok(facts)), _) if facts.temperature_only => (
            "Temperature available",
            "Linux reported the SSD temperature. SMART health and wear are unavailable.",
        ),
        (Some(Ok(facts)), _) => (
            verdict(facts),
            match facts.verdict {
                Verdict::Passed => {
                    "The disk’s SMART self-assessment passed. This is not a prediction of disk life."
                }
                Verdict::Failing => "Back up important data. The disk reported a SMART warning.",
                Verdict::Unknown => "The disk did not provide a conclusive SMART verdict.",
            },
        ),
        (Some(Err(error)), _) => health_status(*error),
        (None, false) => ("Not checked", "Check for SMART readings."),
    };
    let status_ink = match (&state.result, this.dark) {
        (Some(Ok(facts)), true) if facts.verdict == Verdict::Failing => 0xffc583,
        (Some(Ok(facts)), false) if facts.verdict == Verdict::Failing => 0x7d420c,
        (Some(Ok(facts)), true) if facts.verdict == Verdict::Passed => 0xa2dfb6,
        (Some(Ok(facts)), false) if facts.verdict == Verdict::Passed => 0x23603b,
        _ => p.text,
    };
    let subtitle = format!(
        "{} · {}",
        found.map_or_else(|| kind_label(device.kind), media_label),
        typography::path_label(&device.path)
    );
    let facts = state
        .result
        .as_ref()
        .and_then(|result| result.as_ref().ok());
    let readings = facts.map(reading_values).unwrap_or_default();
    // Keep the direct action in the same trailing slot before, during and
    // after reading. The anchored options are secondary and sit to its left.
    let has_report = matches!(&state.result, Some(Ok(_)));
    let actions = div()
        .flex()
        .items_center()
        .gap_2()
        .child(drive_options(this, device.kind, facts, &readings, p, cx))
        .child(check_disk(
            "health-check-smart",
            title,
            has_report,
            if state.live.active() {
                Some("Live updates are active")
            } else if state.pending() {
                Some("This disk is being checked")
            } else {
                None
            },
            p,
            |this, _, _, cx| {
                this.read_smart(cx);
            },
            cx,
        ));
    card = card
        .child(drive_header(title.to_owned(), subtitle, actions, p))
        .child(drive_divider(p))
        .child(drive_status(status.0, status.1, status_ink, p))
        .when(state.pending(), |card| {
            card.child(super::operation_progress::unknown(
                "health-smart-progress",
                status.0,
                p,
                this.motion && !cx.reduce_motion(),
            ))
        });
    if device.kind == DeviceKind::Nvme && state.can_read() {
        card = card.child(label(
            "Checking may wake the SSD. Linux may ask for permission.",
            p.dim,
        ));
    }
    if facts.is_some_and(|facts| facts.refreshed_by_udisks) {
        let stamp = super::indexed_modified(facts.and_then(|facts| facts.cached_at_unix));
        let source = format!("UDisks · last confirmed {stamp}");
        card = card.child(label(source, p.dim));
    }
    if let Some(timestamp) = facts
        .filter(|facts| !facts.refreshed_by_udisks)
        .and_then(|facts| facts.cached_at_unix)
    {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|elapsed| elapsed.as_secs());
        if let Some(age) = now.and_then(|now| now.checked_sub(timestamp)) {
            card = card.child(label(
                if age < 60 {
                    "UDisks cache · less than a minute old".into()
                } else {
                    format!("UDisks cache · {} min old", age / 60)
                },
                p.dim,
            ));
        }
    }
    if let Some(facts) = facts {
        card = card.child(disk_metrics(facts, device.kind, p));
    }

    if state.live.active() || state.status_sharing() {
        card = card.child(label(
            if state.status_sharing() {
                "Live updates · Sharing on"
            } else {
                "Live updates on"
            },
            p.dim,
        ));
    }

    card
}

pub(super) fn render(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let mut dashboard = div()
        .flex()
        .flex_col()
        .gap_3()
        .child(drive_list(this, p, cx));
    if this.smart_manual {
        let mut manual = panel(p)
            .child(label(
                "Enter a whole SATA disk or NVMe controller path, such as /dev/sda or /dev/nvme0.",
                p.muted,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(160.))
                            .child(this.smart_input.clone()),
                    )
                    .when(
                        !this.smart_input.read(cx).query().trim().is_empty()
                            && !this.smart_review.pending(),
                        |row| {
                            row.child(action(
                                "health-select-path",
                                "Select disk",
                                p,
                                false,
                                |this, _, _, cx| this.review_smart_target(cx),
                                cx,
                            ))
                        },
                    ),
            );
        if let Some(error) = this.smart_review.selection_error {
            manual = manual.child(label(format!("Device not selected: {error}"), p.text));
        }
        dashboard = dashboard.child(manual);
    }
    if this.smart_review.device.as_ref().is_some_and(|device| {
        !this
            .smart_discovery
            .visible()
            .iter()
            .any(|row| row.path == device.path)
    }) {
        dashboard = dashboard.child(drive_detail(this, p, cx));
    }
    dashboard
}

fn drive_options(
    this: &Workspace,
    kind: DeviceKind,
    facts: Option<&Facts>,
    readings: &[(&str, String)],
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let state = &this.smart_review;
    let mut trigger = card_action("health-drive-options", "Disk options", p)
        .aria_toggled(if state.drive_options_open {
            Toggled::True
        } else {
            Toggled::False
        })
        .relative()
        .flex_col()
        .gap(px(2.))
        .on_click(cx.listener(|this, _, _, cx| this.toggle_smart_drive_options(cx)))
        .on_key_down(cx.listener(close_drive_options_on_escape));
    for _ in 0..3 {
        trigger = trigger.child(div().size(px(3.)).rounded_full().bg(rgb(p.text)));
    }
    if !state.drive_options_open {
        return trigger;
    }

    let mut menu = div()
        .id("health-drive-menu")
        .block_mouse_except_scroll()
        .w(px(272.))
        .max_h(px(300.))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_2()
        .p_2()
        .rounded(px(9.))
        .border_1()
        .border_color(rgb(p.border))
        .bg(rgb(p.panel))
        .shadow_md();
    let mut buttons = div().flex().flex_col().gap_1();
    if state.can_read() {
        buttons = buttons.child(action(
            "health-refresh-check",
            "Refresh reading",
            p,
            false,
            |this, _, _, cx| {
                this.read_smart(cx);
            },
            cx,
        ));
    }
    if cfg!(target_os = "linux") && kind == DeviceKind::Nvme {
        if state.live.active() {
            buttons = buttons.child(action(
                "health-stop-live",
                "Stop live updates",
                p,
                false,
                |this, _, _, cx| this.stop_smart_live(cx),
                cx,
            ));
        } else if state.can_start_live() {
            buttons = buttons.child(action(
                "health-start-live",
                if state.live == LiveState::Paused {
                    "Resume live updates"
                } else {
                    "Start live updates"
                },
                p,
                false,
                |this, _, _, cx| this.start_smart_live(cx),
                cx,
            ));
        }
        buttons = buttons.child(action(
            "health-sharing-options",
            if state.sharing_options_open {
                "Hide sharing"
            } else {
                "Use readings in another app"
            },
            p,
            false,
            |this, _, _, cx| this.toggle_smart_sharing_options(cx),
            cx,
        ));
        menu = menu.child(buttons).child(label(
            "Checks may wake the SSD. Live updates apply to this disk while Health is open.",
            p.dim,
        ));
        if state.sharing_options_open || state.status_sharing_failed {
            let sharing = state.status_sharing();
            let stamp = facts
                .filter(|facts| facts.refreshed_by_udisks)
                .and_then(|facts| facts.cached_at_unix);
            let recent = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .is_ok_and(|now| pira_core::health_status::is_recent(stamp, now.as_secs()));
            let (status, detail) = sharing_copy(
                state.live == LiveState::Running,
                sharing,
                recent,
                state.status_sharing_failed,
            );
            menu = menu.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .rounded(px(7.))
                    .bg(rgb(p.active))
                    .child(label(status, p.text).font_weight(FontWeight::SEMIBOLD))
                    .child(label(detail, p.muted))
                    .child(label(
                        "This does not add a panel item. Matching CLI: pira health-status.",
                        p.dim,
                    ))
                    .when(state.live == LiveState::Running, |section| {
                        section.child(action(
                            "health-toggle-status-sharing",
                            if sharing {
                                "Stop sharing"
                            } else {
                                "Turn on sharing"
                            },
                            p,
                            false,
                            |this, _, _, cx| this.toggle_smart_status_sharing(cx),
                            cx,
                        ))
                    }),
            );
        }
    } else {
        menu = menu.child(buttons);
    }
    if let Some(facts) = facts {
        let mut attributes = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(caption("ADDITIONAL SMART DATA", p));
        let mut count = 0;
        for (name, value) in readings.iter().filter(|(name, _)| {
            !matches!(
                *name,
                "Temperature" | "Power-on hours" | "NVMe percentage used"
            )
        }) {
            count += 1;
            attributes = attributes.child(label(format!("{name}: {value}"), p.muted));
        }
        if facts.reported_command_errors {
            attributes = attributes.child(label("Some measurements could not be read.", p.muted));
            count += 1;
        }
        if count > 0 {
            menu = menu.child(attributes);
        }
    }

    let close = cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
        if this.smart_review.drive_options_open {
            this.toggle_smart_drive_options(cx);
        }
    });
    let menu = menu.on_key_down(cx.listener(close_drive_options_on_escape));
    trigger.child(
        canvas(
            move |bounds, window, cx| {
                let menu = menu.on_mouse_down_out(move |event, window, cx| {
                    if !bounds.contains(&event.position) {
                        close(event, window, cx);
                    }
                });
                let mut overlay = anchored()
                    .anchor(Anchor::TopRight)
                    .attach(bounds, Anchor::BottomRight)
                    .offset(point(px(0.), px(5.)))
                    .snap_to_window_with_margin(Edges::all(px(10.)))
                    .child(menu)
                    .into_any_element();
                overlay.layout_as_root(gpui::AvailableSpace::min_size(), window, cx);
                window.defer_draw(overlay, gpui::Point::default(), 1, None);
            },
            |_, (), _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full(),
    )
}

fn close_drive_options_on_escape(
    this: &mut Workspace,
    event: &gpui::KeyDownEvent,
    _: &mut gpui::Window,
    cx: &mut Context<Workspace>,
) {
    if event.keystroke.key == "escape" && this.smart_review.drive_options_open {
        this.toggle_smart_drive_options(cx);
        cx.stop_propagation();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_check_distinguishes_initial_and_existing_readings() {
        assert_eq!(disk_check_verb(false), "Check disk health");
        assert_eq!(disk_check_verb(true), "Refresh disk health reading");
    }

    #[test]
    fn sharing_explains_the_next_step_and_never_calls_a_stale_sample_live() {
        assert_eq!(
            sharing_copy(false, false, false, false).0,
            "Start live updates first"
        );
        assert_eq!(sharing_copy(true, false, true, false).0, "Sharing is off");
        assert_eq!(sharing_copy(true, true, true, false).0, "Sharing is on");
        assert_eq!(
            sharing_copy(true, true, false, false).0,
            "Sharing is on · waiting for a reading"
        );
        assert_eq!(
            sharing_copy(true, false, true, true).0,
            "Sharing couldn’t start"
        );
    }

    #[test]
    fn endurance_saturation_is_not_an_exact_measurement() {
        assert!(nvme_endurance_detail(3).starts_with("3% of rated endurance used."));
        assert!(nvme_endurance_detail(125).contains("125% reported"));
        assert!(nvme_endurance_detail(255).contains("more than 254% reported"));
        assert!(!nvme_endurance_detail(255).contains("255%"));
    }

    #[test]
    fn drive_labels_do_not_guess_when_sata_medium_is_unknown() {
        let mut drive = ListedDevice {
            path: "/dev/sda".into(),
            kind: DeviceKind::Sata,
            model: None,
            capacity_bytes: None,
            rotational: None,
        };
        assert_eq!(display_name(&drive), "SATA disk");
        drive.rotational = Some(false);
        assert_eq!(display_name(&drive), "SATA SSD");
        drive.rotational = Some(true);
        assert_eq!(display_name(&drive), "SATA HDD");
        drive.model = Some("Test model".into());
        assert_eq!(display_name(&drive), "Test model");
        assert_eq!(media_label(&drive), "SATA HDD");
    }

    #[test]
    fn unavailable_telemetry_never_has_a_healthy_label() {
        for (error, name) in [
            (ProbeError::Sleeping, "Drive asleep"),
            (ProbeError::PermissionDenied, "Access denied"),
            (ProbeError::ProviderUnavailable, "SMART reader unavailable"),
            (ProbeError::NoTelemetry, "No SMART data"),
        ] {
            let (title, copy) = health_status(error);
            assert_eq!(title, name);
            assert!(!copy.is_empty());
        }
    }

    #[test]
    fn synthetic_nvme_values_and_warning_are_presented_without_identifiers_or_fake_zero() {
        let facts = pira_core::smart::parse_json(
            br#"{
            "smartctl":{"exit_status":0},"smart_status":{"passed":true},
            "serial_number":"PRIVATE-SYNTHETIC",
            "nvme_smart_health_information_log":{
                "critical_warning":2,"temperature":47,"percentage_used":105
            }
        }"#,
            0,
            DeviceKind::Nvme,
        )
        .unwrap();
        assert_eq!(verdict(&facts), "Disk reports a warning");
        assert_eq!(
            reading_values(&facts),
            [
                ("Temperature", "47 °C".to_owned()),
                ("NVMe percentage used", "105%".to_owned()),
                ("NVMe critical warning bits", "0x02".to_owned()),
            ]
        );
    }
}
