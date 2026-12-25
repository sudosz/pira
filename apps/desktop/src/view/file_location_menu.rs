//! Secondary commands for the current indexed folder. Navigation and search
//! remain direct, while infrequent location operations occupy one control.
use super::{FullPathTip, Palette, file_properties, label, named_action};
use crate::workspace::{Page, Workspace};
use gpui::{
    Anchor, Context, Edges, Role, Window, anchored, canvas, div, point, prelude::*, px, rgb,
};
use std::path::{Path, PathBuf};

// The scope derives exclusively from the indexed folder, not a selected file.
pub(super) fn location_path(this: &Workspace) -> Option<PathBuf> {
    let scan = this.scan.as_ref()?;
    Some(match this.folder_path.as_deref() {
        Some(relative) if !relative.as_os_str().is_empty() => scan.root.join(relative),
        _ => scan.root.clone(),
    })
}

fn available_actions(this: &Workspace) -> Vec<usize> {
    let mut actions = vec![0];
    if location_path(this)
        .as_deref()
        .is_some_and(file_properties::can_copy)
    {
        actions.push(1);
    }
    if !this.picker_open && this.cancel.is_none() {
        actions.push(2);
    }
    #[cfg(target_os = "linux")]
    if super::live_browse::can_choose(this) {
        actions.push(3);
    }
    actions
}

fn next_action(actions: &[usize], focused: Option<usize>, backward: bool) -> usize {
    let index = focused.and_then(|id| actions.iter().position(|value| *value == id));
    match index {
        Some(i) if backward => actions[(i + actions.len() - 1) % actions.len()],
        Some(i) => actions[(i + 1) % actions.len()],
        None if backward => *actions.last().expect("Properties is always available"),
        None => actions[0],
    }
}

pub(super) fn cycle_focus(
    this: &Workspace,
    backward: bool,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let actions = available_actions(this);
    let focused = actions
        .iter()
        .copied()
        .find(|id| this.file_location_action_focus[*id].is_focused(window));
    let next = next_action(&actions, focused, backward);
    window.focus(&this.file_location_action_focus[next], cx);
}

fn focus_edge(this: &Workspace, last: bool, window: &mut Window, cx: &mut Context<Workspace>) {
    let actions = available_actions(this);
    let next = next_action(&actions, None, last);
    window.focus(&this.file_location_action_focus[next], cx);
}

// The first callback is dispatched before the dirty frame; the second
// runs after that frame has published its new focus and accessibility tree.
fn after_popup_frame(
    window: &mut Window,
    cx: &Context<Workspace>,
    action: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
) {
    cx.on_next_frame(window, move |_, window, cx| {
        cx.on_next_frame(window, action);
    });
}

pub(super) fn tab_focus(
    this: &mut Workspace,
    backward: bool,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let actions = available_actions(this);
    let edge = next_action(&actions, None, !backward);
    if this.file_location_action_focus[edge].is_focused(window) {
        close(this, window, cx);
        after_popup_frame(window, cx, move |this, window, cx| {
            if this.page == Page::Files
                && !this.file_location_menu_open
                && this.folder_properties_focus.is_focused(window)
            {
                if backward {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
            }
        });
    } else {
        cycle_focus(this, backward, window, cx);
    }
}

pub(super) fn handle_key(
    this: &mut Workspace,
    event: &gpui::KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> bool {
    if !this.file_location_menu_open {
        return false;
    }
    let key = event.keystroke.key.as_str();
    if key == "tab"
        && event.keystroke.modifiers.number_of_modifiers()
            == u8::from(event.keystroke.modifiers.shift)
    {
        tab_focus(this, event.keystroke.modifiers.shift, window, cx);
    } else if event.keystroke.modifiers.number_of_modifiers() == 0 {
        match key {
            "escape" => close(this, window, cx),
            "up" => cycle_focus(this, true, window, cx),
            "down" => cycle_focus(this, false, window, cx),
            "home" => focus_edge(this, false, window, cx),
            "end" => focus_edge(this, true, window, cx),
            _ => return false,
        }
    } else {
        return false;
    }
    cx.stop_propagation();
    true
}

pub(super) fn close(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if this.file_location_menu_open {
        this.file_location_menu_open = false;
        window.focus(&this.folder_properties_focus, cx);
        cx.notify();
    }
}

pub(super) fn render(
    this: &Workspace,
    relative: &Path,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let active = this.file_location_menu_open;
    let mut trigger = div()
        .id("indexed-location-actions")
        .role(Role::Button)
        .aria_label("Folder actions")
        .aria_expanded(active)
        .track_focus(&this.folder_properties_focus)
        .tab_index(0)
        .size(px(34.))
        .relative()
        .flex_none()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(2.))
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(p.border))
        .when(active, |button| button.bg(rgb(p.active)))
        .hover(move |button| button.bg(rgb(p.active)))
        .focus_visible(move |button| button.border_color(rgb(p.focus)))
        .cursor_pointer()
        .tooltip(move |_, cx| {
            cx.new(|_| FullPathTip {
                value: "Folder actions".into(),
                palette: p,
            })
            .into()
        })
        .on_click(cx.listener(|this, _, window, cx| {
            if this.file_location_menu_open {
                close(this, window, cx);
            } else {
                this.largest_file_menu = None;
                this.categories_open = false;
                this.file_location_menu_open = true;
                // GPUI next-frame callbacks run before drawing, including the
                // AccessKit tree update. Publish the popup with its anchor still
                // focused first; only then move focus to the registered child.
                window.focus(&this.folder_properties_focus, cx);
                after_popup_frame(window, cx, |this, window, cx| {
                    if this.page == Page::Files
                        && this.file_location_menu_open
                        && this.folder_properties_focus.is_focused(window)
                    {
                        focus_edge(this, false, window, cx);
                    }
                });
                cx.notify();
            }
        }));
    for _ in 0..3 {
        trigger = trigger.child(div().size(px(3.)).rounded_full().bg(rgb(p.text)));
    }
    if !active {
        return trigger;
    }
    let mut menu = div()
        .id("indexed-location-menu")
        .role(Role::Group)
        .aria_label("Folder actions menu")
        .key_context("Pira")
        .on_key_down(cx.listener(|this, event, window, cx| {
            handle_key(this, event, window, cx);
        }))
        .on_action(cx.listener(|this, _: &super::NextControl, window, cx| {
            if this.file_location_menu_open {
                cx.stop_propagation();
                tab_focus(this, false, window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &super::PreviousControl, window, cx| {
            if this.file_location_menu_open {
                cx.stop_propagation();
                tab_focus(this, true, window, cx);
            }
        }))
        .block_mouse_except_scroll()
        .w(px(220.))
        .p_2()
        .flex()
        .flex_col()
        .gap_1()
        .rounded(px(9.))
        .border_1()
        .border_color(rgb(p.border))
        .bg(rgb(p.panel))
        .shadow_md()
        .child(label("Folder", p.muted).text_size(px(11.)))
        .child(file_properties::folder_button(this, relative, p, cx));
    if let Some(path) = location_path(this).filter(|path| file_properties::can_copy(path)) {
        menu = menu.child(
            named_action(
                "copy-indexed-folder-path",
                "Copy folder path",
                "Copy folder path",
                p,
                false,
                move |this, _, window, cx| {
                    if this.page == Page::Files
                        && this.file_location_menu_open
                        && location_path(this).as_ref() == Some(&path)
                    {
                        if file_properties::copy_path(&path, cx) {
                            this.message = "Folder path copied.".into();
                        }
                        close(this, window, cx);
                    }
                },
                cx,
            )
            .track_focus(&this.file_location_action_focus[1]),
        );
    }
    if !this.picker_open && this.cancel.is_none() {
        menu = menu.child(
            named_action(
                "choose-indexed-folder",
                "Choose folder",
                "Choose folder",
                p,
                false,
                |this, _, window, cx| {
                    if this.page == Page::Files && this.file_location_menu_open {
                        close(this, window, cx);
                        this.choose(cx);
                    }
                },
                cx,
            )
            .track_focus(&this.file_location_action_focus[2]),
        );
    }
    #[cfg(target_os = "linux")]
    if super::live_browse::can_choose(this) {
        menu = menu.child(
            named_action(
                "files-live-choose",
                "Browse live",
                "Browse live",
                p,
                false,
                |this, _, window, cx| {
                    if this.page == Page::Files && this.file_location_menu_open {
                        close(this, window, cx);
                        super::live_browse::choose(this, window, cx);
                    }
                },
                cx,
            )
            .track_focus(&this.file_location_action_focus[3]),
        );
    }
    let dismiss = cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| {
        close(this, window, cx);
    });
    trigger.child(
        canvas(
            move |bounds, window, cx| {
                let menu = menu.on_mouse_down_out(move |event, window, cx| {
                    if !bounds.contains(&event.position) {
                        dismiss(event, window, cx);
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

#[cfg(test)]
mod tests {
    use super::next_action;
    #[test]
    fn keyboard_focus_wraps_and_skips_unavailable_actions() {
        let actions = [0, 2, 3];
        assert_eq!(next_action(&actions, None, false), 0);
        assert_eq!(next_action(&actions, None, true), 3);
        assert_eq!(next_action(&actions, Some(0), false), 2);
        assert_eq!(next_action(&actions, Some(3), false), 0);
        assert_eq!(next_action(&actions, Some(0), true), 3);
        assert_eq!(next_action(&actions, Some(1), false), 0);
    }
}
