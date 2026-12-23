use super::{Palette, action, label, named_action};
use crate::{
    saved_backup::{RetentionGroup, RetentionPreview},
    typography,
    workspace::Workspace,
};
use gpui::{ClipboardItem, Context, Div, Role, div, prelude::*, rgb};
use std::path::Path;

fn group_label(group: &RetentionGroup, p: Palette) -> Div {
    let extra_paths = group.path_count().saturating_sub(1);
    let mut scope = typography::path_label(Path::new(group.first_path()));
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
            format!("Would keep {kept} · {candidates} older candidates"),
            p.muted,
        ))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PageKind {
    Groups,
    Sources,
    Ids,
}

fn pager(current: usize, pages: usize, kind: PageKind, p: Palette, cx: &Context<Workspace>) -> Div {
    let (title, previous, next) = match kind {
        PageKind::Groups => ("Groups", "Previous groups", "Next groups"),
        PageKind::Sources => ("Source paths", "Previous source paths", "Next source paths"),
        PageKind::Ids => ("Snapshot IDs", "Previous snapshot IDs", "Next snapshot IDs"),
    };
    let move_page = move |this: &mut Workspace, step, cx: &mut Context<Workspace>| {
        if let Some(preview) = this.saved_backup.retention.as_mut()
            && (kind != PageKind::Groups) == preview.details().is_some()
        {
            match kind {
                PageKind::Groups => preview.move_group_page(step),
                PageKind::Sources => preview.move_source_page(step),
                PageKind::Ids => preview.move_id_page(step),
            }
            cx.notify();
        }
    };
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            label(format!("{} / {pages}", current + 1), p.muted)
                .id(("backup-retention-page-status", kind as usize))
                .role(Role::Status)
                .aria_label(format!("{title} page {} of {pages}", current + 1)),
        )
        .when(current > 0, |row| {
            row.child(action(
                ("backup-retention-prev", kind as usize),
                previous,
                p,
                false,
                move |this, _, _, cx| move_page(this, -1, cx),
                cx,
            ))
        })
        .when(current + 1 < pages, |row| {
            row.child(action(
                ("backup-retention-next", kind as usize),
                next,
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
        let source_page = preview.source_page();
        card = card.child(label("Source paths", p.text));
        for (index, path) in group.sources(source_page) {
            let exact = path.to_owned();
            card = card.child(
                div()
                    .id(("backup-retention-source-row", index))
                    .role(Role::Group)
                    .aria_label(format!(
                        "Source path {}: {}",
                        index + 1,
                        typography::path_label(Path::new(path))
                    ))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(
                        label(typography::path_label(Path::new(path)), p.muted)
                            .min_w_0()
                            .flex_1()
                            .truncate(),
                    )
                    .child(named_action(
                        ("backup-retention-copy-source", index),
                        "Copy source path",
                        format!("Copy source path {}", index + 1),
                        p,
                        false,
                        move |this, _, _, cx| {
                            let active_row =
                                this.saved_backup.retention.as_ref().is_some_and(|preview| {
                                    preview.details().is_some_and(|(active, current, _)| {
                                        active == group_index
                                            && current
                                                .sources(preview.source_page())
                                                .any(|(i, path)| i == index && path == exact)
                                    })
                                });
                            if active_row {
                                cx.write_to_clipboard(ClipboardItem::new_string(exact.clone()));
                                this.saved_backup.notice = Some("Source path copied.");
                                cx.notify();
                            }
                        },
                        cx,
                    )),
            );
        }
        if group.source_pages() > 1 {
            card = card.child(pager(
                source_page,
                group.source_pages(),
                PageKind::Sources,
                p,
                cx,
            ));
        }
        card = card.child(label("Snapshot IDs", p.text));
        for (index, id, kept) in group.ids(id_page) {
            let exact = id.to_owned();
            card = card.child(
                div()
                    .id(("backup-retention-id-row", index))
                    .role(Role::Group)
                    .aria_label(format!(
                        "Snapshot {}: {} — {id}",
                        index + 1,
                        if kept {
                            "Would keep"
                        } else {
                            "Older candidate"
                        }
                    ))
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
                            .child(label(
                                if kept {
                                    "Would keep"
                                } else {
                                    "Older candidate"
                                },
                                p.text,
                            ))
                            .child(label(format!("{} {}", &id[..32], &id[32..]), p.muted)),
                    )
                    .child(named_action(
                        ("backup-retention-copy-id", index),
                        "Copy snapshot ID",
                        format!("Copy snapshot ID {}", index + 1),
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
            card = card.child(pager(id_page, pages, PageKind::Ids, p, cx));
        }
        return card;
    }
    card = card.child(label(
        format!(
            "Would keep {} · {} older candidates · {} groups",
            preview.kept,
            preview.candidates,
            preview.group_count()
        ),
        p.text,
    ));
    for (index, group) in preview.visible_groups() {
        card = card.child(
            div()
                .id(("backup-retention-group-row", index))
                .role(Role::Group)
                .aria_label(format!(
                    "Retention group {} · {} · {} source paths",
                    index + 1,
                    typography::path_label(Path::new(&group.host)),
                    group.path_count()
                ))
                .flex()
                .flex_wrap()
                .justify_between()
                .items_center()
                .gap_2()
                .border_t_1()
                .border_color(rgb(p.border))
                .pt_2()
                .child(group_label(group, p).flex_1())
                .child(named_action(
                    ("backup-retention-view-ids", index),
                    "View group details",
                    format!("View group {} details", index + 1),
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
        card = card.child(pager(preview.group_page(), pages, PageKind::Groups, p, cx));
    }
    card
}
