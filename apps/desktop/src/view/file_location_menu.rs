//! Secondary commands for the current indexed folder. Navigation and search
//! remain direct, while infrequent location operations occupy one control.
use super::{FullPathTip, Palette, action, file_properties, label};
use crate::workspace::{Page, Workspace};
use gpui::{
    Anchor, Context, Edges, Role, Window, anchored, canvas, div, point, prelude::*, px, rgb,
};
use std::path::Path;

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
            this.largest_file_menu = None;
            this.file_location_menu_open = !this.file_location_menu_open;
            window.focus(&this.folder_properties_focus, cx);
            cx.notify();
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
    if let Some(path) = this
        .scan
        .as_ref()
        .map(|scan| scan.root.join(relative))
        .filter(|path| file_properties::can_copy(path))
    {
        menu = menu.child(action(
            "copy-indexed-folder-path",
            "Copy folder path",
            p,
            false,
            move |this, _, window, cx| {
                if this.page == Page::Files && this.file_location_menu_open {
                    if file_properties::copy_path(&path, cx) {
                        this.message = "Folder path copied.".into();
                    }
                    close(this, window, cx);
                }
            },
            cx,
        ));
    }
    if !this.picker_open && this.cancel.is_none() {
        menu = menu.child(action(
            "choose-indexed-folder",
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
        ));
    }
    #[cfg(target_os = "linux")]
    if super::live_browse::can_choose(this) {
        menu = menu.child(action(
            "files-live-choose",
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
        ));
    }
    let dismiss = cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
        if this.file_location_menu_open {
            this.file_location_menu_open = false;
            cx.notify();
        }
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
