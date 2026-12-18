use super::{Palette, action, label};
use crate::{
    saved_backup::{RetentionGroup, RetentionPreview},
    typography,
    workspace::Workspace,
};
use gpui::{ClipboardItem, Context, Div, div, prelude::*, rgb};
use std::path::Path;

fn group_label(group: &RetentionGroup, p: Palette) -> Div {
    let extra_paths = group.path_count.saturating_sub(1);
    let mut scope = typography::path_label(Path::new(&group.first_path));
    if extra_paths > 0 {
        scope.push_str(&format!(" · +{extra_paths} more paths"));
    }
    let (kept, candidates) = group.counts();
    div()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_1()
        .child(label(typography::path_label(Path::new(&group.host)), p.text).truncate())
        .child(label(scope, p.muted).truncate())
        .child(label(
            format!("{kept} kept · {candidates} older candidates"),
            p.muted,
        ))
}

fn pager(current: usize, pages: usize, detail: bool, p: Palette, cx: &Context<Workspace>) -> Div {
    let move_page = move |this: &mut Workspace, step, cx: &mut Context<Workspace>| {
        if let Some(preview) = this.saved_backup.retention.as_mut()
            && detail == preview.details().is_some()
        {
            if detail {
                preview.move_id_page(step);
            } else {
                preview.move_group_page(step);
            }
            cx.notify();
        }
    };
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(label(format!("{} / {pages}", current + 1), p.muted))
        .when(current > 0, |row| {
            row.child(action(
                ("backup-retention-prev", usize::from(detail)),
                "Previous",
                p,
                false,
                move |this, _, _, cx| move_page(this, -1, cx),
                cx,
            ))
        })
        .when(current + 1 < pages, |row| {
            row.child(action(
                ("backup-retention-next", usize::from(detail)),
                "Next",
                p,
                false,
                move |this, _, _, cx| move_page(this, 1, cx),
                cx,
            ))
        })
}

pub(super) fn report(
    preview: &RetentionPreview,
    mut card: Div,
    p: Palette,
    cx: &Context<Workspace>,
) -> Div {
    if preview.group_count() == 0 {
        return card.child(label("No snapshots found for this preview.", p.text));
    }
    if let Some((group_index, group, id_page)) = preview.details() {
        card = card
            .child(action(
                "backup-retention-groups",
                "Back to groups",
                p,
                false,
                |this, _, _, cx| {
                    if let Some(preview) = this.saved_backup.retention.as_mut() {
                        preview.close_group();
                        cx.notify();
                    }
                },
                cx,
            ))
            .child(group_label(group, p))
            .child(label(
                "A newer snapshot may be incomplete. Verify a restore before relying on it.",
                p.muted,
            ));
        for (index, id, kept) in group.ids(id_page) {
            let exact = id.to_owned();
            card = card.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .border_t_1()
                    .border_color(rgb(p.border))
                    .pt_2()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(label(if kept { "Keep" } else { "Older candidate" }, p.text))
                            .child(label(format!("{} {}", &id[..32], &id[32..]), p.muted)),
                    )
                    .child(action(
                        ("backup-retention-copy-id", index),
                        "Copy snapshot ID",
                        p,
                        false,
                        move |this, _, _, cx| {
                            let active_row = this
                                .saved_backup
                                .retention
                                .as_ref()
                                .and_then(|preview| preview.details())
                                .is_some_and(|(active, current, page)| {
                                    active == group_index
                                        && current
                                            .ids(page)
                                            .any(|(i, id, _)| i == index && id == exact)
                                });
                            if active_row {
                                cx.write_to_clipboard(ClipboardItem::new_string(exact.clone()));
                                this.saved_backup.notice = Some("Snapshot ID copied.");
                                cx.notify();
                            }
                        },
                        cx,
                    )),
            );
        }
        let pages = group.id_pages();
        if pages > 1 {
            card = card.child(pager(id_page, pages, true, p, cx));
        }
        return card;
    }
    card = card.child(label(
        format!(
            "{} kept · {} older candidates · {} groups",
            preview.kept,
            preview.candidates,
            preview.group_count()
        ),
        p.text,
    ));
    for (index, group) in preview.visible_groups() {
        card = card.child(
            div()
                .flex()
                .flex_wrap()
                .justify_between()
                .items_center()
                .gap_2()
                .border_t_1()
                .border_color(rgb(p.border))
                .pt_2()
                .child(group_label(group, p).flex_1())
                .child(action(
                    ("backup-retention-view-ids", index),
                    "View snapshot IDs",
                    p,
                    false,
                    move |this, _, _, cx| {
                        if let Some(preview) = this.saved_backup.retention.as_mut() {
                            preview.open_group(index);
                            cx.notify();
                        }
                    },
                    cx,
                )),
        );
    }
    let pages = preview.group_pages();
    if pages > 1 {
        card = card.child(pager(preview.group_page(), pages, false, p, cx));
    }
    card
}
