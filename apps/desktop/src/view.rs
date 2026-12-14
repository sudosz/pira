use crate::{
    typography,
    workspace::{Page, Workspace},
};
use gpui::{
    Animation, AnimationExt, Context, Div, FontWeight, Window, div, ease_in_out, prelude::*, px,
    relative, rgb, uniform_list,
};
use pira_core::{compare::Difference, human_bytes};

#[derive(Clone, Copy)]
struct Palette {
    bg: u32,
    side: u32,
    panel: u32,
    border: u32,
    text: u32,
    muted: u32,
    dim: u32,
    active: u32,
    button: u32,
    button_text: u32,
}
impl Palette {
    fn new(dark: bool) -> Self {
        if dark {
            Self {
                bg: 0x101010,
                side: 0x161616,
                panel: 0x1a1a1a,
                border: 0x303030,
                text: 0xf2f2f2,
                muted: 0xb0b0b0,
                dim: 0x8c8c8c,
                active: 0x2a2a2a,
                button: 0xe8e8e8,
                button_text: 0x141414,
            }
        } else {
            Self {
                bg: 0xf7f7f5,
                side: 0xefefed,
                panel: 0xffffff,
                border: 0xdcdcd9,
                text: 0x191919,
                muted: 0x565656,
                dim: 0x6d6d6d,
                active: 0xe3e3df,
                button: 0x222222,
                button_text: 0xffffff,
            }
        }
    }
}
fn label(text: impl Into<gpui::SharedString>, color: u32) -> Div {
    div()
        .text_size(px(13.))
        .text_color(rgb(color))
        .child(text.into())
}
fn panel(p: Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .bg(rgb(p.panel))
        .border_1()
        .border_color(rgb(p.border))
        .rounded(px(7.))
}
fn heading(text: impl Into<gpui::SharedString>, p: Palette) -> Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(16.))
        .text_color(rgb(p.text))
        .child(text.into())
}
fn action(
    id: &'static str,
    text: &'static str,
    p: Palette,
    primary: bool,
    handler: impl Fn(&mut Workspace, &gpui::ClickEvent, &mut Window, &mut Context<Workspace>) + 'static,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    div()
        .id(id)
        .cursor_pointer()
        .rounded(px(5.))
        .px_4()
        .py_2()
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .bg(rgb(if primary { p.button } else { p.active }))
        .text_color(rgb(if primary { p.button_text } else { p.text }))
        .hover(|s| s.opacity(0.88))
        .active(|s| s.opacity(0.72))
        .on_click(cx.listener(handler))
        .child(text)
}
fn metric(name: &str, value: String, detail: String, p: Palette) -> Div {
    panel(p)
        .flex_1()
        .min_w_0()
        .child(label(name.to_owned(), p.muted))
        .child(
            div()
                .text_size(px(30.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(value),
        )
        .child(label(detail, p.dim))
}
fn empty(message: &str, p: Palette) -> Div {
    panel(p)
        .min_h(px(130.))
        .justify_center()
        .items_center()
        .child(label(message.to_owned(), p.muted))
}
fn file_row(name: String, kind: String, bytes: u64, p: Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .h(px(38.))
        .border_b_1()
        .border_color(rgb(p.border))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(13.))
                .truncate()
                .child(name),
        )
        .child(
            div()
                .w(px(105.))
                .text_size(px(12.))
                .text_color(rgb(p.dim))
                .truncate()
                .child(kind),
        )
        .child(
            div()
                .w(px(104.))
                .text_size(px(13.))
                .text_right()
                .font_features(typography::tabular())
                .child(human_bytes(bytes)),
        )
}
fn table_header(p: Palette) -> Div {
    div()
        .flex()
        .gap_3()
        .pb_2()
        .border_b_1()
        .border_color(rgb(p.border))
        .child(div().flex_1().child(label("NAME / PATH", p.dim)))
        .child(div().w(px(105.)).child(label("CATEGORY", p.dim)))
        .child(
            div()
                .w(px(104.))
                .text_right()
                .child(label("LOGICAL SIZE", p.dim)),
        )
}
impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::new(self.dark);
        let mut nav = div()
            .w(px(210.))
            .flex_none()
            .flex()
            .flex_col()
            .bg(rgb(p.side))
            .border_r_1()
            .border_color(rgb(p.border))
            .p_4()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .h(px(48.))
                    .child(
                        div()
                            .size(px(34.))
                            .bg(rgb(p.button))
                            .text_color(rgb(p.button_text))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(23.))
                            .child("P"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(22.))
                                    .font_weight(FontWeight::BOLD)
                                    .child("Pira"),
                            )
                            .child(label("STORAGE WORKSPACE", p.dim)),
                    ),
            )
            .child(div().h(px(22.)))
            .child(label("WORKSPACE", p.dim));
        for (index, page, mark) in [
            (0, Page::Overview, "01"),
            (1, Page::Files, "02"),
            (2, Page::Cleanup, "03"),
            (3, Page::Duplicates, "04"),
            (4, Page::Compare, "05"),
            (5, Page::Tools, "06"),
        ] {
            nav = nav.child(
                div()
                    .id(("nav", index as usize))
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .bg(rgb(if self.page == page { p.active } else { p.side }))
                    .hover(move |s| s.bg(rgb(p.active)))
                    .child(div().text_size(px(11.)).text_color(rgb(p.dim)).child(mark))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(if self.page == page {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .child(page.title()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.page != page {
                            this.page = page;
                            this.motion_epoch = this.motion_epoch.wrapping_add(1);
                            cx.notify();
                        }
                    })),
            );
        }
        nav = nav.child(div().flex_1()).child(
            div()
                .border_t_1()
                .border_color(rgb(p.border))
                .pt_4()
                .flex()
                .flex_col()
                .gap_2()
                .child(label("LOCAL & PRIVATE", p.dim))
                .child(label("Read-only alpha", p.muted))
                .child(action(
                    "theme",
                    if self.dark {
                        "Light appearance"
                    } else {
                        "Dark appearance"
                    },
                    p,
                    false,
                    |this, _, _, cx| {
                        this.dark = !this.dark;
                        this.motion_epoch = this.motion_epoch.wrapping_add(1);
                        cx.notify();
                    },
                    cx,
                ))
                .child(action(
                    "motion",
                    if self.motion {
                        "Reduce motion"
                    } else {
                        "Enable motion"
                    },
                    p,
                    false,
                    |this, _, _, cx| {
                        this.motion = !this.motion;
                        cx.notify();
                    },
                    cx,
                ))
                .child(label("Pira 0.1.0-alpha.1", p.dim)),
        );
        let mut body = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_4()
            .p(px(28.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(label("LOCAL STORAGE / WORKSPACE", p.dim))
                            .child(
                                div()
                                    .text_size(px(34.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(self.page.title()),
                            )
                            .child(label(self.page.description(), p.muted)),
                    )
                    .child(action(
                        "choose",
                        "Choose folder",
                        p,
                        true,
                        |this, _, _, cx| this.choose(cx),
                        cx,
                    ))
                    .when(self.cancel.is_some(), |d| {
                        d.child(action(
                            "cancel",
                            "Cancel",
                            p,
                            false,
                            |this, _, _, cx| this.stop(cx),
                            cx,
                        ))
                    })
                    .when(self.cancel.is_none() && self.root.is_some(), |d| {
                        d.child(action(
                            "rescan",
                            "Rescan",
                            p,
                            false,
                            |this, _, _, cx| {
                                if let Some(root) = this.root.clone() {
                                    this.scan_root(root, cx);
                                }
                            },
                            cx,
                        ))
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .rounded(px(5.))
                    .px_3()
                    .py_2()
                    .border_1()
                    .border_color(rgb(p.border))
                    .child(label("LOCATION", p.dim))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .child(
                                self.root
                                    .as_ref()
                                    .map(|r| r.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| "No folder selected".into()),
                            ),
                    ),
            );
        match self.page {
            Page::Overview => {
                if let Some(s) = &self.scan {
                    let candidates = self
                        .cleanup
                        .as_ref()
                        .map(|c| c.candidate_logical_bytes)
                        .unwrap_or(0);
                    body = body.child(
                        div()
                            .flex()
                            .gap_3()
                            .child(metric(
                                "LOGICAL FILE SIZE",
                                human_bytes(s.logical_bytes),
                                format!("{} files indexed", s.files.len()),
                                p,
                            ))
                            .child(metric(
                                "ALLOCATED FILE SIZE",
                                s.allocated_bytes
                                    .map(human_bytes)
                                    .unwrap_or_else(|| "Unknown".into()),
                                "Not a reclaim guarantee".into(),
                                p,
                            ))
                            .child(metric(
                                "REVIEW CANDIDATES",
                                human_bytes(candidates),
                                "Unverified · nothing selected".into(),
                                p,
                            )),
                    );
                    let mut categories: Vec<_> = s.category_bytes.iter().collect();
                    categories.sort_by_key(|(_, bytes)| std::cmp::Reverse(**bytes));
                    let shades = if self.dark {
                        [0xe1e1e1, 0xbcbcbc, 0x909090, 0x6a6a6a, 0x4f4f4f, 0x3d3d3d]
                    } else {
                        [0x202020, 0x4a4a4a, 0x6a6a6a, 0x909090, 0xb8b8b8, 0xd0d0d0]
                    };
                    let mut band = div()
                        .flex()
                        .w_full()
                        .h(px(18.))
                        .overflow_hidden()
                        .rounded(px(3.));
                    let mut legend = div().flex().flex_wrap().gap_3();
                    for (i, (c, bytes)) in categories.iter().enumerate() {
                        if **bytes == 0 {
                            continue;
                        }
                        let frac = **bytes as f32 / s.logical_bytes.max(1) as f32;
                        band = band.child(div().h_full().w(relative(frac)).bg(rgb(shades[i % 6])));
                        legend = legend.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().size(px(8.)).bg(rgb(shades[i % 6])))
                                .child(label(format!("{c:?}  {}", human_bytes(**bytes)), p.muted)),
                        );
                    }
                    body = body.child(
                        panel(p)
                            .child(heading("Storage composition", p))
                            .child(label("Logical size by file category", p.dim))
                            .child(band)
                            .child(legend),
                    );
                    let mut largest = panel(p)
                        .child(heading("Largest files", p))
                        .child(table_header(p));
                    for e in s.files.iter().take(5) {
                        largest = largest.child(file_row(
                            e.path
                                .strip_prefix(&s.root)
                                .unwrap_or(&e.path)
                                .to_string_lossy()
                                .into_owned(),
                            format!("{:?}", e.category),
                            e.bytes,
                            p,
                        ));
                    }
                    body = body.child(largest);
                } else {
                    body = body.child(empty(
                        "Select a local folder to see its storage breakdown.",
                        p,
                    ));
                }
            }
            Page::Files => {
                if let Some(s) = &self.scan {
                    body = body.child(
                        panel(p)
                            .h(px(440.))
                            .child(heading(format!("{} files", s.files.len()), p))
                            .child(table_header(p))
                            .child(
                                uniform_list(
                                    "files",
                                    s.files.len(),
                                    cx.processor(
                                        move |this, range: std::ops::Range<usize>, _, _| {
                                            let Some(s) = &this.scan else {
                                                return Vec::new();
                                            };
                                            range
                                                .filter_map(|i| s.files.get(i))
                                                .map(|e| {
                                                    file_row(
                                                        e.path
                                                            .strip_prefix(&s.root)
                                                            .unwrap_or(&e.path)
                                                            .to_string_lossy()
                                                            .into_owned(),
                                                        format!("{:?}", e.category),
                                                        e.bytes,
                                                        p,
                                                    )
                                                })
                                                .collect::<Vec<_>>()
                                        },
                                    ),
                                )
                                .flex_1()
                                .w_full(),
                            ),
                    );
                } else {
                    body = body.child(empty("Scan a folder first.", p));
                }
            }
            Page::Cleanup => {
                if let Some(plan) = &self.cleanup {
                    let mut list = panel(p)
                        .child(heading(
                            format!(
                                "{} potential candidates · {}",
                                plan.candidates.len(),
                                human_bytes(plan.candidate_logical_bytes)
                            ),
                            p,
                        ))
                        .child(label(
                            "Read-only suggestions. Cleanup execution is not yet available.",
                            p.muted,
                        ));
                    for c in plan.candidates.iter().take(50) {
                        list = list.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .py_2()
                                .border_b_1()
                                .border_color(rgb(p.border))
                                .child(file_row(
                                    c.path
                                        .strip_prefix(&plan.root)
                                        .unwrap_or(&c.path)
                                        .to_string_lossy()
                                        .into_owned(),
                                    "Unverified".into(),
                                    c.logical_bytes,
                                    p,
                                ))
                                .child(label(c.reason, p.dim)),
                        );
                    }
                    if plan.candidates.len() > 50 {
                        list = list.child(label(
                            "Showing 50 candidates. Use the CLI for the full list.",
                            p.dim,
                        ));
                    }
                    body = body.child(list);
                } else {
                    body = body.child(empty("Scan a folder first.", p));
                }
            }
            Page::Duplicates => {
                if self.scan.is_some() {
                    body = body.child(action(
                        "find-dupes",
                        "Compare file content",
                        p,
                        true,
                        |this, _, _, cx| this.find_duplicates(cx),
                        cx,
                    ));
                }
                if let Some(d) = &self.duplicates {
                    let mut list = panel(p)
                        .child(heading(format!("{} matching groups", d.groups.len()), p))
                        .child(label(
                            "Hash-equal candidates only. No files will be removed.",
                            p.dim,
                        ));
                    for g in d.groups.iter().take(30) {
                        list = list.child(
                            div()
                                .pt_2()
                                .border_t_1()
                                .border_color(rgb(p.border))
                                .child(heading(
                                    format!(
                                        "{} copies · {} each",
                                        g.paths.len(),
                                        human_bytes(g.bytes_per_file)
                                    ),
                                    p,
                                ))
                                .children(g.paths.iter().take(10).map(|path| {
                                    label(path.to_string_lossy().into_owned(), p.muted)
                                })),
                        );
                    }
                    body = body.child(list);
                } else {
                    body = body.child(empty(
                        "Choose a scanned folder, then compare file content.",
                        p,
                    ));
                }
            }
            Page::Compare => {
                if self.root.is_some() {
                    let right = self
                        .compare_right
                        .as_ref()
                        .map(|path| path.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "No folder selected".into());
                    body = body.child(
                        panel(p)
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(label("SECOND FOLDER", p.dim))
                                    .child(div().truncate().child(right)),
                            )
                            .when(self.cancel.is_none(), |panel| {
                                panel.child(action(
                                    "compare-folder",
                                    if self.compare_right.is_some() {
                                        "Change folder"
                                    } else {
                                        "Choose second folder"
                                    },
                                    p,
                                    false,
                                    |this, _, _, cx| this.choose_compare_folder(cx),
                                    cx,
                                ))
                            }),
                    );
                }
                if let Some(rows) = &self.comparison {
                    let mut results = panel(p)
                        .child(heading(format!("{} file paths", rows.len()), p))
                        .child(label(
                            "Metadata only. Equal size does not prove equal contents.",
                            p.muted,
                        ));
                    if rows.is_empty() {
                        results = results
                            .child(label("Neither folder contains comparable files.", p.dim));
                    } else {
                        results =
                            results
                                .h(px(360.))
                                .child(
                                    div()
                                        .flex()
                                        .gap_3()
                                        .border_b_1()
                                        .border_color(rgb(p.border))
                                        .pb_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .child(label("RELATIVE PATH", p.dim)),
                                        )
                                        .child(
                                            div()
                                                .w(px(150.))
                                                .flex_none()
                                                .child(label("STATUS", p.dim)),
                                        )
                                        .child(
                                            div()
                                                .w(px(156.))
                                                .flex_none()
                                                .text_right()
                                                .child(label("FIRST / SECOND", p.dim)),
                                        ),
                                )
                                .child(
                                    uniform_list(
                                        "compare-rows",
                                        rows.len(),
                                        cx.processor(
                                            move |this, range: std::ops::Range<usize>, _, _| {
                                                let Some(rows) = &this.comparison else {
                                                    return Vec::new();
                                                };
                                                range
                                                    .filter_map(|i| rows.get(i))
                                                    .map(|row| {
                                                        let state = match row.difference {
                                                            Difference::LeftOnly => "First only",
                                                            Difference::RightOnly => "Second only",
                                                            Difference::SizeChanged => {
                                                                "Size differs"
                                                            }
                                                            Difference::SameSizeUnverified => {
                                                                "Same size, unverified"
                                                            }
                                                        };
                                                        let size = |bytes: Option<u64>| {
                                                            bytes
                                                                .map(human_bytes)
                                                                .unwrap_or_else(|| "—".into())
                                                        };
                                                        div()
                                                            .w_full()
                                                            .h(px(38.))
                                                            .flex()
                                                            .items_center()
                                                            .gap_3()
                                                            .border_b_1()
                                                            .border_color(rgb(p.border))
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .child(typography::path_label(
                                                                        &row.relative_path,
                                                                    )),
                                                            )
                                                            .child(
                                                                div()
                                                                    .w(px(150.))
                                                                    .flex_none()
                                                                    .child(label(state, p.muted)),
                                                            )
                                                            .child(
                                                                div()
                                                                    .w(px(156.))
                                                                    .flex_none()
                                                                    .text_right()
                                                                    .font_features(
                                                                        typography::tabular(),
                                                                    )
                                                                    .child(label(
                                                                        format!(
                                                                            "{} / {}",
                                                                            size(row.left_bytes),
                                                                            size(row.right_bytes)
                                                                        ),
                                                                        p.dim,
                                                                    )),
                                                            )
                                                    })
                                                    .collect::<Vec<_>>()
                                            },
                                        ),
                                    )
                                    .flex_1()
                                    .w_full(),
                                );
                    }
                    body = body.child(results);
                } else if self.compare_right.is_none() {
                    body = body.child(empty(
                        "Choose the first folder, then select a second folder to compare.",
                        p,
                    ));
                }
            }
            Page::Tools => {
                body = body.child(
                    panel(p)
                        .child(heading(format!("{} available tools", self.tools.len()), p))
                        .children(self.tools.iter().map(|tool| {
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .py_2()
                                .border_b_1()
                                .border_color(rgb(p.border))
                                .child(div().w(px(120.)).child(tool.name))
                                .child(div().flex_1().min_w_0().truncate().child(label(
                                    tool.executable.to_string_lossy().into_owned(),
                                    p.muted,
                                )))
                        })),
                );
            }
        }
        let body = if self.motion {
            body.with_animation(
                ("page-transition", self.motion_epoch),
                Animation::new(std::time::Duration::from_millis(150))
                    .with_easing(ease_in_out)
                    .with_max_fps(45.0),
                |body, progress| body.opacity(0.78 + 0.22 * progress),
            )
            .into_any_element()
        } else {
            body.into_any_element()
        };
        div()
            .size_full()
            .flex()
            .font(typography::ui(self.bundled_fonts))
            .bg(rgb(p.bg))
            .text_color(rgb(p.text))
            .child(nav)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("workspace-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(body),
                    )
                    .child(
                        div()
                            .h(px(35.))
                            .flex()
                            .items_center()
                            .px_4()
                            .border_t_1()
                            .border_color(rgb(p.border))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(label(self.message.clone(), p.muted)),
                            )
                            .child(label("NO CHANGES MADE", p.dim)),
                    ),
            )
    }
}
