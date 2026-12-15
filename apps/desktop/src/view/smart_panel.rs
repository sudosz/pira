//! The device review is intentionally independent of the selected filesystem.
use super::{Palette, action, caption, heading, label, panel};
use crate::{typography, workspace::Workspace};
use gpui::{Context, Div, Focusable, FontWeight, Role, Toggled, div, prelude::*, px, rgb};
use pira_core::smart::{DeviceKind, Facts, ProbeError, Verdict};

fn wake_consent(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> impl IntoElement {
    let allowed = this.smart_review.allow_wake;
    div()
        .id("smart-wake-consent")
        .role(Role::CheckBox)
        .aria_label("Allow this check to wake the NVMe controller")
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
        .child(label(
            "Allow this check to wake the NVMe controller",
            p.text,
        ))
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

fn measurements(facts: &Facts, p: Palette) -> Div {
    let mut card = div().flex().flex_col().gap_2();
    card = card.child(heading(verdict(facts), p));
    if facts.verdict == Verdict::Failing {
        card = card.child(label("Back up important data.", p.text));
    }
    let readings = reading_values(facts);
    if !readings.is_empty() {
        let mut grid = div().flex().flex_wrap().gap_2();
        for (name, value) in readings {
            grid = grid.child(
                div()
                    .flex()
                    .flex_col()
                    .min_w(px(138.))
                    .p_2()
                    .border_1()
                    .border_color(rgb(p.border))
                    .rounded(px(6.))
                    .child(label(name, p.muted))
                    .child(
                        label(value, p.text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .font_features(typography::tabular()),
                    ),
            );
        }
        card = card.child(grid);
    }
    card = card.child(label(
        "Reported at check time. Unreported values aren’t shown.",
        p.dim,
    ));
    if facts.reported_command_errors {
        card = card.child(label("Some measurements could not be read.", p.muted));
    }
    card
}

fn kind_label(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Sata => "SATA disk",
        DeviceKind::Nvme => "NVMe controller",
    }
}

fn candidate_picker(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let discovery = &this.smart_discovery;
    let mut buttons = div().flex().flex_wrap().gap_2().items_center();
    let mut picker = div().flex().flex_col().gap_2();
    if discovery.result.is_some() && !discovery.open {
        return picker.child(buttons.child(action(
            "show-smart-candidates",
            "Show device candidates",
            p,
            false,
            |this, _, _, cx| {
                this.smart_discovery.open = true;
                cx.notify();
            },
            cx,
        )));
    }
    buttons = buttons.child(action(
        "find-smart-candidates",
        if discovery.result.is_some() {
            "Refresh candidates"
        } else {
            "Find compatible devices"
        },
        p,
        false,
        |this, _, _, cx| this.find_smart_devices(cx),
        cx,
    ));
    if discovery.pending() {
        return picker.child(buttons.child(label("Reading Linux device metadata…", p.muted)));
    }
    let Some(result) = &discovery.result else {
        return picker.child(buttons.child(label(
            "Reads Linux metadata only. No SMART checks or device wakes.",
            p.muted,
        )));
    };
    buttons = buttons.child(action(
        "hide-smart-candidates",
        "Hide candidates",
        p,
        false,
        |this, _, window, cx| {
            this.smart_discovery.open = false;
            window.focus(&this.smart_input.read(cx).focus_handle(cx), cx);
            cx.notify();
        },
        cx,
    ));
    picker = picker.child(buttons);
    let devices = match result {
        Ok(devices) if devices.is_empty() => {
            return picker.child(label("No compatible candidates found in Linux metadata. You can still enter a device path.", p.muted));
        }
        Ok(devices) => devices,
        Err(error) => {
            return picker.child(label(
                if *error == ProbeError::PermissionDenied {
                    "Linux denied access to device metadata. You can still enter an exact path."
                } else {
                    "Could not read Linux device metadata. You can still enter an exact path."
                },
                p.muted,
            ));
        }
    };
    let mut list = div()
        .flex()
        .flex_col()
        .gap_1()
        .p_2()
        .bg(rgb(p.bg))
        .border_1()
        .border_color(rgb(p.border))
        .rounded(px(7.))
        .child(label(
            format!("{} candidates · choose a path to review it", devices.len()),
            p.muted,
        ));
    if discovery.pages() > 1 {
        let mut pagination = div().flex().flex_wrap().items_center().gap_2().child(label(
            format!("Page {} of {}", discovery.page + 1, discovery.pages()),
            p.muted,
        ));
        if discovery.page > 0 {
            pagination = pagination.child(action(
                "previous-smart-candidates",
                "Previous",
                p,
                false,
                |this, _, window, cx| {
                    this.smart_discovery.change_page(-1);
                    window.focus(&this.focus, cx);
                    cx.notify();
                },
                cx,
            ));
        }
        if discovery.page + 1 < discovery.pages() {
            pagination = pagination.child(action(
                "next-smart-candidates",
                "Next",
                p,
                false,
                |this, _, window, cx| {
                    this.smart_discovery.change_page(1);
                    window.focus(&this.focus, cx);
                    cx.notify();
                },
                cx,
            ));
        }
        list = list.child(pagination);
    }
    for (index, device) in discovery.visible().iter().enumerate() {
        let device = device.clone();
        let path = typography::path_label(&device.path);
        let accessible = format!("Review {path}, {}", kind_label(device.kind));
        let editable = !this.smart_review.pending();
        list = list.child(
            div()
                .id(("smart-candidate", index))
                .role(Role::Button)
                .aria_label(accessible)
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .min_h(px(35.))
                .px_2()
                .border_1()
                .border_color(rgb(p.border))
                .rounded(px(5.))
                .child(label(path, p.text).font_weight(FontWeight::MEDIUM))
                .child(label(kind_label(device.kind), p.muted).flex_1())
                .child(label("Review", p.muted).flex_none())
                .when(editable, |row| {
                    row.tab_index(0)
                        .cursor_pointer()
                        .hover(move |style| style.bg(rgb(p.active)))
                        .focus_visible(move |style| style.border_color(rgb(p.focus)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.review_found_smart_device(&device, cx) {
                                window.focus(&this.smart_input.read(cx).focus_handle(cx), cx);
                            }
                        }))
                }),
        );
    }
    picker.child(list)
}

pub(super) fn render(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> Div {
    let state = &this.smart_review;
    let input_has_text = !this.smart_input.read(cx).query().trim().is_empty();
    let mut card = panel(p)
        .child(heading("Drive diagnostics", p))
        .child(label("Hardware-reported SMART facts, separate from filesystem capacity. Not a prediction of drive life.", p.muted))
        .child(label("Enter a whole, directly attached SATA disk or an NVMe controller. Checking requires a system installation of smartctl.", p.muted))
        .child(div().flex().flex_wrap().gap_2().items_center()
            .child(div().flex_1().min_w(px(200.)).child(this.smart_input.clone()))
            .when(input_has_text && !state.pending(), |row| row.child(action(
                "review-device-smart", "Review device", p, false,
                |this, _, _, cx| this.review_smart_target(cx), cx,
            ))))
        .child(label("No automatic checks, self-tests or administrator prompts.", p.dim))
        .child(candidate_picker(this, p, cx));
    if let Some(error) = state.selection_error {
        card = card.child(label(format!("Device not selected: {error}"), p.text));
    }
    if state.pending() && state.device.is_none() {
        card = card.child(label(
            "The previous check is finishing. Its result won’t be shown.",
            p.muted,
        ));
    }
    if let Some(device) = &state.device {
        let kind = kind_label(device.kind);
        let mut review = div()
            .bg(rgb(p.bg))
            .border_1()
            .border_color(rgb(p.border))
            .rounded(px(7.))
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(caption("SELECTED FOR THIS CHECK", p))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_3()
                    .child(
                        label(typography::path_label(&device.path), p.text)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(label(kind, p.muted)),
            );
        if state.pending() {
            review = review.child(label("Reading device-reported facts…", p.muted));
        } else {
            review = review.child(label(match device.kind {
                DeviceKind::Sata => "Pira requests the standby guard and won’t request telemetry if the provider reports sleep or standby.",
                DeviceKind::Nvme => "This check may wake the controller. Approval applies to one check only.",
            }, p.muted));
            if device.kind == DeviceKind::Nvme {
                review = review.child(wake_consent(this, p, cx));
            }
            review = review.child(div().flex().when_else(
                state.can_read(),
                |row| {
                    row.child(action(
                        "read-device-smart",
                        "Read SMART facts",
                        p,
                        true,
                        |this, _, window, cx| {
                            if this.read_smart(cx) {
                                window.focus(&this.smart_input.read(cx).focus_handle(cx), cx);
                            }
                        },
                        cx,
                    ))
                },
                |row| {
                    row.child(
                        label("Read SMART facts", p.dim)
                            .border_1()
                            .border_color(rgb(p.border))
                            .rounded(px(7.))
                            .px_4()
                            .py_2(),
                    )
                },
            ));
        }
        if let Some(result) = &state.result {
            review = match result {
                Ok(facts) => review.child(measurements(facts, p)),
                Err(error) => review.child(label(format!("Not measured: {error}"), p.text)),
            };
        }
        card = card.child(review);
    }
    card
}

#[cfg(test)]
mod tests {
    use super::*;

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
