//! Tools-page access to the existing read-only native package queries.
use super::{Palette, action, heading, label, panel};
use crate::{
    search_input::SearchInput,
    workspace::{Page, Workspace},
};
use gpui::{
    AppContext, Context, Div, Entity, FontWeight, Role, div, prelude::*, px, rgb, uniform_list,
};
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
    Ready {
        inventory: Inventory,
        query: Entity<SearchInput>,
    },
    Failed(&'static str),
}

impl State {
    pub(crate) fn set_dark(&self, dark: bool, cx: &mut Context<Workspace>) {
        if let Self::Ready { query, .. } = self {
            query.update(cx, |field, cx| {
                field.dark = dark;
                cx.notify();
            });
        }
    }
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
            && !matches!(&self.package_inventory, State::Ready { inventory, .. } if matches!(inventory.manager, Manager::Pacman))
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
                    Ok(inventory) => {
                        let query = cx.new(|cx| {
                            SearchInput::with_placeholder(this.dark, "Search packages", cx)
                                .with_accessible_name("Search installed packages")
                        });
                        cx.observe(&query, |_, _, cx| cx.notify()).detach();
                        State::Ready { inventory, query }
                    }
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
        State::Ready { inventory, .. } => Some(inventory),
        _ => None,
    };
    let card = panel(p)
        .child(heading("Installed packages", p))
        .child(label(
            "Read your Linux package database. Sizes are package-reported, not measured app storage. No updates or removals.",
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
        State::Loading => card.child(status("Reading package database…", p)).child(
            super::operation_progress::unknown(
                "package-read-progress",
                "Reading package database",
                p,
                this.motion && !cx.reduce_motion(),
            ),
        ),
        State::Failed(reason) => card.child(status(reason, p)),
        State::Ready {
            inventory: result,
            query,
        } => {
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
            let filter = query.read(cx).query().trim().to_lowercase();
            let visible: Vec<usize> = result
                .packages
                .iter()
                .enumerate()
                .filter(|(_, entry)| {
                    filter.is_empty()
                        || entry.name.to_lowercase().contains(&filter)
                        || entry.version.to_lowercase().contains(&filter)
                        || entry
                            .architecture
                            .as_ref()
                            .is_some_and(|arch| arch.to_lowercase().contains(&filter))
                })
                .map(|(index, _)| index)
                .collect();
            let count = visible.len();
            let card = card
                .child(query.clone())
                .child(label(format!("{count} matching packages"), p.muted));
            if count == 0 {
                return card.child(label("No matching packages. Try another search.", p.text));
            }
            let show_size = result
                .packages
                .iter()
                .any(|entry| entry.installed_bytes.is_some());
            let rows = cx.processor(move |this, range: std::ops::Range<usize>, _, _| {
                let State::Ready {
                    inventory: result, ..
                } = &this.package_inventory
                else {
                    return Vec::new();
                };
                range
                    .filter_map(|i| visible.get(i).copied())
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
                            .w_full()
                            .role(Role::Group)
                            .aria_label(format!("{} · {detail} · {size}", entry.name))
                            .h(px(38.))
                            .px_3()
                            .flex()
                            .gap_3()
                            .items_center()
                            .border_b_1()
                            .border_color(rgb(p.border))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(label(entry.name.clone(), p.text)),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .child(label(detail, p.muted)),
                            )
                            .when(show_size, |row| {
                                row.child(
                                    div()
                                        .flex_none()
                                        .w(px(96.))
                                        .text_align(gpui::TextAlign::Right)
                                        .child(label(size, p.muted)),
                                )
                            })
                    })
                    .collect::<Vec<_>>()
            });
            card.when(!show_size, |card| {
                card.child(label(
                    "Installed sizes are unavailable from this package query.",
                    p.muted,
                ))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .border_1()
                    .border_color(rgb(p.border))
                    .rounded(px(7.))
                    .child(
                        div()
                            .h(px(34.))
                            .px_3()
                            .flex()
                            .items_center()
                            .gap_3()
                            .bg(rgb(p.bg))
                            .border_b_1()
                            .border_color(rgb(p.border))
                            .child(div().flex_1().min_w_0().child(super::caption("PACKAGE", p)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(super::caption("VERSION / ARCH", p)),
                            )
                            .when(show_size, |row| {
                                row.child(
                                    div()
                                        .flex_none()
                                        .w(px(96.))
                                        .text_align(gpui::TextAlign::Right)
                                        .child(super::caption("REPORTED SIZE", p)),
                                )
                            }),
                    )
                    .child(
                        super::nested_list_viewport(count > 9)
                            .h(px(38. * count.min(9) as f32))
                            .child(
                                uniform_list("package-results", count, rows)
                                    .flex_1()
                                    .min_w_0(),
                            ),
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
