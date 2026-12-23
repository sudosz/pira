//! Tools-page access to the existing read-only native package queries.
use super::{Palette, action, heading, label, panel};
use crate::workspace::{Page, Workspace};
use gpui::{AppContext, Context, Div, Role, div, prelude::*, px, uniform_list};
use pira_core::{
    human_bytes,
    packages::{self, Inventory, Manager},
};
use std::io;

#[derive(Default)]
pub(crate) enum State {
    #[default]
    Idle,
    Loading,
    Ready(Inventory),
    Failed(&'static str),
}

fn friendly(error: &io::Error) -> &'static str {
    match error.kind() {
        io::ErrorKind::Unsupported => "No supported package manager was found for this query.",
        io::ErrorKind::PermissionDenied => {
            "The package database could not be read with your current permissions."
        }
        _ => "The package query failed. No package changes were made.",
    }
}

fn description(inventory: &Inventory) -> &'static str {
    match (inventory.manager, inventory.orphan_candidates) {
        (Manager::Dpkg, _) => "Installed packages · dpkg",
        (Manager::Pacman, false) => "Installed packages · pacman",
        (Manager::Pacman, true) => "Orphan candidates · pacman",
    }
}

fn empty_result(orphan_candidates: bool) -> &'static str {
    if orphan_candidates {
        "No orphan candidates reported by pacman."
    } else {
        "No installed packages reported."
    }
}

impl Workspace {
    fn query_packages(&mut self, orphans: bool, cx: &mut Context<Self>) {
        if self.page != Page::Tools || matches!(self.package_inventory, State::Loading) {
            return;
        }
        if orphans
            && !matches!(&self.package_inventory, State::Ready(result) if matches!(result.manager, Manager::Pacman))
        {
            return;
        }
        self.package_inventory = State::Loading;
        let work = cx.background_spawn(async move {
            let manager = orphans.then_some(Manager::Pacman);
            packages::inventory(manager, orphans).map_err(|error| friendly(&error))
        });
        cx.spawn(async move |weak, cx| {
            let result = work.await;
            let _ = weak.update(cx, |this, cx| {
                this.package_inventory = match result {
                    Ok(result) => State::Ready(result),
                    Err(error) => State::Failed(error),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

pub(super) fn render(this: &Workspace, p: Palette, cx: &mut Context<Workspace>) -> Div {
    let ready = match &this.package_inventory {
        State::Ready(result) => Some(result),
        _ => None,
    };
    let card = panel(p)
        .child(heading("Installed packages", p))
        .child(label(
            "Review your Linux package database. Sizes are package-reported, not measured app storage. Pira won’t update or remove packages.",
            p.muted,
        ))
        .when(!matches!(this.package_inventory, State::Loading), |card| {
            card.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(action(
                        "packages-inventory",
                        "List installed packages",
                        p,
                        ready.is_none(),
                        |this, _, _, cx| this.query_packages(false, cx),
                        cx,
                    ))
                    .when(
                        ready.is_some_and(|result| {
                            matches!(result.manager, Manager::Pacman) && !result.orphan_candidates
                        }),
                        |row| {
                            row.child(action(
                                "packages-orphans",
                                "Review orphan candidates",
                                p,
                                false,
                                |this, _, _, cx| this.query_packages(true, cx),
                                cx,
                            ))
                        },
                    ),
            )
        });
    match &this.package_inventory {
        State::Idle => card,
        State::Loading => card.child(status("Reading package database…", p)),
        State::Failed(reason) => card.child(status(reason, p)),
        State::Ready(result) => {
            let card = card
                .child(
                    heading(description(result), p)
                        .id("packages-result-heading")
                        .role(Role::Heading)
                        .aria_label(description(result)),
                )
                .child(status(&format!("{} results", result.packages.len()), p))
                .when(result.orphan_candidates, |card| {
                    card.child(label(
                    "These are candidates reported by pacman, not recommendations to remove them.",
                    p.muted,
                ))
                });
            if result.packages.is_empty() {
                let message = empty_result(result.orphan_candidates);
                return card.child(
                    label(message, p.text)
                        .id("packages-empty-status")
                        .role(Role::Status)
                        .aria_label(message),
                );
            }
            let rows = cx.processor(move |this, range: std::ops::Range<usize>, _, _| {
                let State::Ready(result) = &this.package_inventory else {
                    return Vec::new();
                };
                range
                    .filter_map(|i| result.packages.get(i).map(|entry| (i, entry)))
                    .map(|(i, entry)| {
                        let detail = match &entry.architecture {
                            Some(arch) => format!("{} · {}", entry.version, arch),
                            None => entry.version.clone(),
                        };
                        let size = entry
                            .installed_bytes
                            .map(human_bytes)
                            .unwrap_or_else(|| "Size unknown".into());
                        div()
                            .id(("package-row", i))
                            .role(Role::Group)
                            .aria_label(format!("{} · {detail} · {size}", entry.name))
                            .h(px(32.))
                            .flex()
                            .gap_3()
                            .items_center()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .child(label(entry.name.clone(), p.text)),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .child(label(detail, p.muted)),
                            )
                            .child(div().flex_none().child(label(size, p.muted)))
                    })
                    .collect::<Vec<_>>()
            });
            card.child(
                div()
                    .h(px(32. * result.packages.len().min(6) as f32))
                    .flex()
                    .child(
                        uniform_list("package-results", result.packages.len(), rows)
                            .flex_1()
                            .min_w_0(),
                    ),
            )
        }
    }
}

fn status(text: &str, p: Palette) -> impl IntoElement {
    label(text.to_owned(), p.text)
        .id("packages-status")
        .role(Role::Status)
        .aria_label(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_candidates_is_distinct_from_query_error_and_never_implies_safe_removal() {
        let result = Inventory {
            manager: Manager::Pacman,
            orphan_candidates: true,
            packages: vec![],
        };
        assert_eq!(description(&result), "Orphan candidates · pacman");
        assert_eq!(
            empty_result(true),
            "No orphan candidates reported by pacman."
        );
        assert_ne!(
            empty_result(true),
            friendly(&io::ErrorKind::Unsupported.into())
        );
        assert!(friendly(&io::ErrorKind::PermissionDenied.into()).contains("current permissions"));
    }
}
