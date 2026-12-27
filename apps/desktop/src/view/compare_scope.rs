//! Exact path exclusions for one pair of selected roots. Editing is inert;
//! only the explicit Apply and compare action starts a new metadata scan.
use super::{Palette, chart_control, heading, label, panel};
use crate::{
    search_input::SearchInput,
    typography,
    workspace::{Page, Workspace},
};
use gpui::{
    Context, Div, Entity, FocusHandle, Focusable, FontWeight, Pixels, Role, ScrollHandle, Window,
    div, prelude::*, px, rgb,
};
use std::path::PathBuf;

pub(crate) struct ScopeDialog {
    left: PathBuf,
    right: PathBuf,
    pub input: Entity<SearchInput>,
    draft: Vec<(PathBuf, FocusHandle)>,
    add: FocusHandle,
    cancel: FocusHandle,
    apply: FocusHandle,
    scroll: ScrollHandle,
    message: Option<&'static str>,
}

fn control(
    id: impl Into<gpui::ElementId>,
    focus: &FocusHandle,
    title: &str,
    primary: bool,
    p: Palette,
    handler: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + Clone + 'static,
    cx: &Context<Workspace>,
) -> gpui::Stateful<Div> {
    let click = handler.clone();
    let keyboard = handler.clone();
    let owner = cx.weak_entity();
    chart_control()
        .id(id)
        .role(Role::Button)
        .aria_label(title.to_owned())
        .track_focus(focus)
        .tab_index(0)
        .cursor_pointer()
        .bg(rgb(if primary { p.button } else { p.panel }))
        .border_color(rgb(p.border))
        .focus_visible(move |style| style.border_color(rgb(p.focus)))
        .hover(move |style| style.opacity(0.87))
        .on_click(cx.listener(move |this, _, window, cx| click(this, window, cx)))
        .on_key_down(
            cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.number_of_modifiers() == 0
                    && matches!(event.keystroke.key.as_str(), "enter" | "space")
                {
                    keyboard(this, window, cx);
                    cx.stop_propagation();
                }
            }),
        )
        .on_a11y_action(gpui::AccessibleAction::Click, move |_, window, app| {
            let _ = owner.update(app, |this, cx| handler(this, window, cx));
        })
        .child(
            label(
                title.to_owned(),
                if primary { p.button_text } else { p.text },
            )
            .font_weight(FontWeight::MEDIUM),
        )
}

fn open(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if this.page != Page::Compare
        || this.compare_scope_dialog.is_some()
        || this.cancel.is_some()
        || this.picker_open
        || this.quick_start.is_some()
        || this.navigation_palette.is_some()
        || this.scan_coverage_dialog.is_some()
        || this.file_inspection.is_some()
        || this.add_server_open()
    {
        return;
    }
    #[cfg(target_os = "linux")]
    if this.overview_delete.open() || this.overview_trash.open() {
        return;
    }
    let (Some(left), Some(right)) = (this.root.clone(), this.compare_right.clone()) else {
        return;
    };
    let input = cx.new(|cx| {
        SearchInput::with_path_placeholder(this.dark, "e.g. cache or build/output", cx)
            .with_accessible_name("Exact relative path to exclude")
    });
    cx.observe(&input, |this, _, cx| {
        if let Some(state) = &mut this.compare_scope_dialog {
            state.message = None;
            cx.notify();
        }
    })
    .detach();
    let draft = this
        .compare_exclusions
        .iter()
        .map(|path| (path.clone(), cx.focus_handle()))
        .collect();
    window.focus(&input.read(cx).focus_handle(cx), cx);
    this.begin_modal_motion();
    this.compare_scope_dialog = Some(ScopeDialog {
        left,
        right,
        input,
        draft,
        add: cx.focus_handle(),
        cancel: cx.focus_handle(),
        apply: cx.focus_handle(),
        scroll: ScrollHandle::new(),
        message: None,
    });
    cx.notify();
}

pub(super) fn trigger(this: &Workspace, p: Palette, cx: &Context<Workspace>) -> impl IntoElement {
    let title = if this.compare_exclusions.is_empty() {
        "Exclude paths".to_owned()
    } else {
        format!("Skip paths · {}", this.compare_exclusions.len())
    };
    control(
        "compare-scope-trigger",
        &this.compare_scope_focus,
        &title,
        false,
        p,
        open,
        cx,
    )
    .aria_expanded(this.compare_scope_dialog.is_some())
}

pub(super) fn close(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if this.compare_scope_dialog.take().is_some() {
        window.focus(&this.compare_scope_focus, cx);
        cx.notify();
    }
}

fn add(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let Some(state) = this.compare_scope_dialog.as_mut() else {
        return;
    };
    let input = state.input.clone();
    let raw = PathBuf::from(input.read(cx).query());
    let validated = pira_core::compare::normalized_exclusions(&[raw]);
    let Some(path) = validated.ok().and_then(|mut paths| paths.pop_first()) else {
        state.message = Some(
            "Enter an exact relative path inside both folders, not an absolute path or parent path.",
        );
        cx.notify();
        return;
    };
    if state.draft.iter().any(|(existing, _)| existing == &path) {
        state.message = Some("This path is already in the list.");
        cx.notify();
        return;
    }
    if state.draft.len() >= 64 {
        state.message = Some("Up to 64 exact paths can be excluded.");
        cx.notify();
        return;
    }
    state.draft.push((path, cx.focus_handle()));
    state.message = None;
    input.update(cx, |input, cx| {
        input.set_exact_line("", cx);
    });
    window.focus(&input.read(cx).focus_handle(cx), cx);
    cx.notify();
}

fn apply(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let Some(state) = this.compare_scope_dialog.as_mut() else {
        return;
    };
    if !state.input.read(cx).query().is_empty() {
        state.message = Some("Add the typed path to the list, or clear the field before applying.");
        cx.notify();
        return;
    }
    if this.page != Page::Compare
        || this.cancel.is_some()
        || this.picker_open
        || this.root.as_ref() != Some(&state.left)
        || this.compare_right.as_ref() != Some(&state.right)
    {
        close(this, window, cx);
        return;
    }
    let state = this
        .compare_scope_dialog
        .take()
        .expect("current scope dialog");
    this.compare_exclusions = state.draft.into_iter().map(|(path, _)| path).collect();
    window.focus(&this.focus, cx);
    this.compare_folders(state.left, state.right, cx);
}

pub(super) fn cycle_focus(
    this: &Workspace,
    backwards: bool,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(state) = &this.compare_scope_dialog else {
        return;
    };
    let input = state.input.read(cx).focus_handle(cx);
    let mut choices = vec![(&input, None), (&state.add, None)];
    choices.extend(
        state
            .draft
            .iter()
            .enumerate()
            .map(|(index, (_, focus))| (focus, Some(index))),
    );
    choices.extend([(&state.cancel, None), (&state.apply, None)]);
    let selected = choices
        .iter()
        .position(|(h, _)| h.is_focused(window))
        .map(|i| {
            if backwards {
                (i + choices.len() - 1) % choices.len()
            } else {
                (i + 1) % choices.len()
            }
        })
        .unwrap_or(if backwards { choices.len() - 1 } else { 0 });
    let (focus, index) = choices[selected];
    if let Some(index) = index {
        state.scroll.scroll_to_item(index);
    }
    window.focus(focus, cx);
    cx.notify();
}

pub(super) fn dialog(
    this: &Workspace,
    state: &ScopeDialog,
    height: Pixels,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let rows = div()
        .id("compare-excluded-paths")
        .track_scroll(&state.scroll)
        .max_h((height - px(300.)).max(px(96.)))
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_1()
        .flex_1()
        .min_w_0()
        .children(
            state
                .draft
                .iter()
                .enumerate()
                .map(|(index, (path, focus))| {
                    let expected = path.clone();
                    let description = typography::path_label(path);
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(
                            label(description.clone(), p.text)
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .id(("compare-excluded-path", index))
                                .role(Role::Group)
                                .aria_label(description.clone()),
                        )
                        .child(
                            control(
                                ("compare-exclusion-remove", index),
                                focus,
                                "Remove",
                                false,
                                p,
                                move |this, window, cx| {
                                    if let Some(state) = &mut this.compare_scope_dialog
                                        && state
                                            .draft
                                            .get(index)
                                            .is_some_and(|(path, _)| *path == expected)
                                    {
                                        state.draft.remove(index);
                                        window.focus(&state.input.read(cx).focus_handle(cx), cx);
                                        cx.notify();
                                    }
                                },
                                cx,
                            )
                            .aria_label(format!("Remove exclusion {description}")),
                        )
                }),
        );
    let count = format!("{} of 64 paths", state.draft.len());
    let overlay = div().id("compare-scope-layer").absolute().inset_0().occlude()
        .bg(rgb(0).alpha(if this.dark {0.63} else {0.40})).flex().items_center().justify_center().p_4()
        .child(panel(p).id("compare-scope-dialog").role(Role::Dialog).aria_label("Exclude paths from comparison")
            .w_full().max_w(px(620.)).max_h_full().shadow_lg()
            .child(heading("Exclude paths", p))
            .child(label("Skip exact files or folders relative to both comparison roots. Matching is case-sensitive; no wildcards.", p.muted).whitespace_normal())
            .child(div().flex().gap_2().items_center().child(div().flex_1().min_w_0().child(state.input.clone()))
                .child(control("compare-exclusion-add", &state.add, "Add path", false, p, add, cx)))
            .when_some(state.message, |card, message| card.child(label(message,p.text).whitespace_normal().id("compare-exclusion-error").role(Role::Status).aria_label(message)))
            .child(label(count.clone(),p.dim).id("compare-exclusion-count").role(Role::Status).aria_label(count))
            .when(!state.draft.is_empty(), |card| card.child(div().flex().min_h_0().child(rows)
                .child(super::files_interactions::named_scrollbar("compare-exclusion-scrollbar", state.scroll.clone(), p))))
            .child(div().flex().items_center().justify_end().gap_2().pt_2().border_t_1().border_color(rgb(p.border))
                .child(control("compare-exclusion-cancel", &state.cancel, "Cancel", false, p, close, cx))
                .child(control("compare-exclusion-apply", &state.apply, "Apply and compare", true, p, apply, cx))));
    super::motion::modal(overlay, "compare-scope-enter", this, cx)
}
