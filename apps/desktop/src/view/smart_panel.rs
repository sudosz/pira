//! Health dashboard. Automatic discovery never runs a hardware check.
use super::{Palette, action, caption, heading, human_bytes, label, panel, sidebar_icon};
use crate::smart_review::LiveState;
use crate::{
    typography,
    workspace::{Page, Workspace},
};
use gpui::{Context, Div, FontWeight, Role, Toggled, div, prelude::*, px, relative, rgb};
use pira_core::smart::{DeviceKind, Facts, ListedDevice, ProbeError, Verdict};

fn wake_consent(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> impl IntoElement {
    let allowed = this.smart_review.allow_wake;
    div()
        .id("smart-wake-consent")
        .role(Role::CheckBox)
        .aria_label("Allow this one check to wake the SSD")
        .aria_toggled(if allowed {
            Toggled::True
        } else {
            Toggled::False
        })
        .tab_index(0)
        .min_h(px(36.))
        .px_2()
        .py_1()
        .flex()
        .items_center()
        .gap_2()
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(p.border))
        .cursor_pointer()
        .hover(move |style| style.bg(rgb(p.active)))
        .focus_visible(move |style| style.border_color(rgb(p.focus)))
        .child(
            div()
                .flex_none()
                .size(px(15.))
                .rounded(px(3.))
                .border_1()
                .border_color(rgb(if allowed { p.text } else { p.dim }))
                .flex()
                .items_center()
                .justify_center()
                .when(allowed, |mark| {
                    mark.child(div().size(px(7.)).rounded(px(2.)).bg(rgb(p.text)))
                }),
        )
        .child(label("Allow this one check to wake the SSD", p.text))
        .on_click(cx.listener(|this, _, _, cx| this.toggle_smart_wake(cx)))
}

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
        Verdict::Passed => "Device reports passed",
        Verdict::Failing => "Device reports a warning",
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
            "Pira skipped SMART to avoid waking the drive. Check again when it’s active.",
        ),
        ProbeError::PermissionDenied => (
            "Access denied",
            "Linux didn’t let Pira read SMART. The drive’s health is unknown.",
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
            "The drive didn’t return telemetry in time. You can try again.",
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
            "No health reading was recorded. Try again if the drive is connected and active.",
        ),
    }
}

fn drive_list(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let discovery = &this.smart_discovery;
    let active = this.smart_review.device.as_ref().map(|d| d.path.as_path());
    let mut controls = div().flex().flex_wrap().items_center().gap_2();
    if discovery.result.is_some() && !this.smart_review.pending() {
        controls = controls.child(action(
            "health-refresh-drives",
            "Refresh",
            p,
            false,
            |this, _, _, cx| this.find_smart_devices(cx),
            cx,
        ));
    }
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
    let top = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(caption("PHYSICAL DRIVES", p))
        .child(controls);
    let mut list = div().flex().flex_col().gap_2().child(top);
    match discovery.result.as_ref() {
        None => list.child(label("Detecting compatible drives…", p.muted)),
        Some(Ok(devices)) if devices.is_empty() => list
            .child(label("No compatible drives found.", p.text))
            .child(label(
                "This view lists direct SATA and NVMe, not USB bridges, RAID or virtual disks.",
                p.muted,
            )),
        Some(Err(error)) => list.child(label(
            if *error == ProbeError::PermissionDenied {
                "Linux denied access to the drive list."
            } else {
                "Couldn’t load the Linux drive list."
            },
            p.text,
        )),
        Some(Ok(devices)) => {
            let mut strip = div().flex().flex_wrap().gap_2();
            for (index, device) in discovery.visible().iter().enumerate() {
                let device = device.clone();
                let selected = active == Some(device.path.as_path());
                let path = typography::path_label(&device.path);
                let protocol = match device.kind {
                    DeviceKind::Sata => media_label(&device),
                    DeviceKind::Nvme => "NVMe",
                };
                let matches = devices
                    .iter()
                    .filter(|other| display_name(other) == display_name(&device))
                    .take(2)
                    .count();
                let subtitle = match (&device.model, device.capacity_bytes, matches) {
                    (_, _, 2) | (None, None, _) => path.to_string(),
                    (_, Some(size), _) => format!("{protocol} · {}", human_bytes(size)),
                    (Some(_), None, _) => protocol.to_owned(),
                };
                strip = strip.child(
                    div()
                        .id(("health-drive", index))
                        .role(Role::Button)
                        .aria_label(format!("Select {}, {path}", display_name(&device)))
                        .aria_toggled(if selected {
                            Toggled::True
                        } else {
                            Toggled::False
                        })
                        .flex()
                        .items_center()
                        .min_h(px(52.))
                        .w(px(215.))
                        .gap_2()
                        .px_3()
                        .py_1()
                        .border_1()
                        .border_color(rgb(if selected { p.focus } else { p.border }))
                        .rounded(px(8.))
                        .bg(rgb(if selected { p.active } else { p.panel }))
                        .child(sidebar_icon::icon(
                            Page::Health,
                            if selected { p.text } else { p.dim },
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    label(display_name(&device).to_owned(), p.text)
                                        .truncate()
                                        .font_weight(FontWeight::SEMIBOLD),
                                )
                                .child(label(subtitle, p.dim).truncate()),
                        )
                        .when(!this.smart_review.pending(), |row| {
                            row.tab_index(0)
                                .cursor_pointer()
                                .hover(move |style| style.bg(rgb(p.active)))
                                .focus_visible(move |style| style.border_color(rgb(p.text)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !selected {
                                        this.review_found_smart_device(&device, cx);
                                    }
                                }))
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

fn drive_detail(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let state = &this.smart_review;
    let mut card = panel(p).min_w_0().p_5();
    let Some(device) = &state.device else {
        return card.child(heading("Drive overview", p)).child(label(
            if state.pending() {
                "The previous check is finishing."
            } else {
                "Select a drive to view its details and check SMART."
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
            "Checking SMART…",
            "Waiting for telemetry from the selected drive.",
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
            "Linux refreshed the selected drive’s SMART report for this check.",
        ),
        (Some(Ok(facts)), _) if facts.cached_at_unix.is_some() => (
            match facts.verdict {
                Verdict::Failing => "Cached SMART warning",
                Verdict::Passed => "No warning in the cached report",
                Verdict::Unknown => "Saved SMART readings",
            },
            "These readings come from the system’s last SMART report, not a new drive check.",
        ),
        (Some(Ok(facts)), _) if facts.temperature_only => (
            "Temperature available",
            "Linux reported the SSD temperature. SMART health and wear are unavailable.",
        ),
        (Some(Ok(facts)), _) => (
            verdict(facts),
            match facts.verdict {
                Verdict::Passed => {
                    "The drive’s SMART self-assessment passed. This is not a prediction of drive life."
                }
                Verdict::Failing => "Back up important data. The drive reported a SMART warning.",
                Verdict::Unknown => "The drive did not provide a conclusive SMART verdict.",
            },
        ),
        (Some(Err(error)), _) => health_status(*error),
        (None, false) => (
            "Not checked",
            "No SMART measurements have been taken for this selection.",
        ),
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
    let primary = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .flex_1()
                .min_w(px(210.))
                .child(
                    heading(title.to_owned(), p)
                        .text_size(px(27.))
                        .line_height(px(33.))
                        .truncate(),
                )
                .child(label(subtitle, p.muted)),
        )
        .when_else(
            state.can_read(),
            |row| {
                row.child(action(
                    "health-check-smart",
                    "Check SMART",
                    p,
                    true,
                    |this, _, _, cx| {
                        this.read_smart(cx);
                    },
                    cx,
                ))
            },
            |row| {
                row.child(
                    label(
                        if state.pending() {
                            "Checking…"
                        } else {
                            "Check SMART"
                        },
                        p.dim,
                    )
                    .bg(rgb(p.active))
                    .border_1()
                    .border_color(rgb(p.border))
                    .rounded(px(7.))
                    .px_4()
                    .py_2(),
                )
            },
        );
    card = card
        .child(primary)
        .child(div().h(px(1.)).w_full().bg(rgb(p.border)))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .size(px(7.))
                                .flex_none()
                                .rounded(px(7.))
                                .bg(rgb(status_ink)),
                        )
                        .child(label(status.0, status_ink).font_weight(FontWeight::SEMIBOLD)),
                )
                .child(label(status.1, p.muted)),
        );
    let facts = state
        .result
        .as_ref()
        .and_then(|result| result.as_ref().ok());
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
    let readings = facts.map(reading_values).unwrap_or_default();
    let mut metrics = div().flex().flex_wrap().gap_4();
    let mut count = 0;
    for (name, value) in &readings {
        let title = match *name {
            "Temperature" | "Power-on hours" => *name,
            _ => continue,
        };
        metrics = metrics.child(reading(title, value, p));
        count += 1;
    }
    if count > 0 {
        card = card.child(metrics);
    }
    if let Some(facts) = facts {
        if device.kind == DeviceKind::Nvme
            && let Some(endurance) = nvme_endurance(facts, p)
        {
            card = card.child(endurance);
        }
        let mut attributes = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(caption("ADDITIONAL SMART DATA", p));
        let mut count = 0;
        for (name, value) in readings.into_iter().filter(|(name, _)| {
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
            card = card.child(attributes);
        }
    }
    if cfg!(target_os = "linux") && device.kind == DeviceKind::Nvme {
        let live_panel = div().flex().flex_col().gap_1().child(label(
            match state.live {
                LiveState::Off => "Live checks this SSD about once a minute while Health is open. Checks can wake it.",
                LiveState::Starting => "Starting live checks. Linux may ask once to authorize this session.",
                LiveState::Running => "Live checks are on. If Linux stops allowing access, Pira pauses without asking again.",
                LiveState::Paused => "Live checks paused. The last confirmed reading is not live. Restart to ask Linux for access again.",
            },
            p.muted,
        ));
        card = card.child(if state.live.active() {
            live_panel.child(action(
                "health-stop-live",
                "Stop live checks",
                p,
                false,
                |this, _, _, cx| this.stop_smart_live(cx),
                cx,
            ))
        } else if state.can_start_live() {
            live_panel.child(action(
                "health-start-live",
                if state.live == LiveState::Paused {
                    "Resume live checks"
                } else {
                    "Start live checks"
                },
                p,
                false,
                |this, _, _, cx| this.start_smart_live(cx),
                cx,
            ))
        } else {
            live_panel
        });
    }
    if cfg!(target_os = "linux") && state.live == LiveState::Running {
        let sharing = state.status_sharing();
        let stamp = facts
            .filter(|facts| facts.refreshed_by_udisks)
            .and_then(|facts| facts.cached_at_unix);
        let recent = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .is_ok_and(|now| pira_core::health_status::is_recent(stamp, now.as_secs()));
        let (title, detail) = if state.status_sharing_failed {
            (
                "Local status not published",
                "Pira couldn’t write a private status snapshot. Live checks are still on.",
            )
        } else if sharing && recent {
            (
                "Local status published",
                "Matching CLI: pira health-status. This doesn’t add a panel item; publishing stops when you leave Health.",
            )
        } else if sharing {
            (
                "Publishing enabled",
                "Waiting for a fresh sample. Local tools show no recent reading until then.",
            )
        } else {
            (
                "Local status",
                "Let local tools read the latest sample without checking the drive again.",
            )
        };
        card = card.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_3()
                .border_1()
                .border_color(rgb(p.border))
                .rounded(px(9.))
                .p_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(220.))
                        .gap_1()
                        .child(label(title, p.text).font_weight(FontWeight::SEMIBOLD))
                        .child(label(detail, p.muted)),
                )
                .child(action(
                    "health-toggle-status-sharing",
                    if sharing {
                        "Stop publishing"
                    } else {
                        "Publish local status"
                    },
                    p,
                    false,
                    |this, _, _, cx| this.toggle_smart_status_sharing(cx),
                    cx,
                )),
        );
    }
    if !state.pending() && !state.live.active() && device.kind == DeviceKind::Nvme {
        card = card.child(div().flex().flex_wrap().child(wake_consent(this, p, cx)));
        if cfg!(target_os = "linux") {
            let alternative = div().flex().flex_col().gap_1().child(label(
                "For a fresh report, Linux may start its disk service and ask you to authorize this check.",
                p.muted,
            ));
            card = card.child(if state.can_read_with_system() {
                alternative.child(action(
                    "health-check-smart-system",
                    "Check with system access",
                    p,
                    false,
                    |this, _, _, cx| {
                        this.read_smart_with_system(cx);
                    },
                    cx,
                ))
            } else {
                alternative.child(label(
                    "Allow this check to wake the SSD to use system access.",
                    p.dim,
                ))
            });
        }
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
                                "Select drive",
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
    dashboard.child(drive_detail(this, p, cx))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(verdict(&facts), "Device reports a warning");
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
