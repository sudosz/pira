use super::{MORE_PAGES, Palette, STORAGE_PAGES, caption, heading, label, panel, sidebar_icon};
use crate::{
    search_input::SearchInput,
    workspace::{Page, Workspace},
};
use gpui::{
    Context, Entity, FocusHandle, Focusable, FontWeight, Role, Window, div, prelude::*, px, rgb,
    transparent_black,
};

const VISIBLE: usize = 5;

pub(super) fn header_button(
    group: &super::tooltip_group::TooltipGroup,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let (keys, accessible_name) = if cfg!(target_os = "macos") {
        ("⌘K", "Open command palette (⌘K)")
    } else {
        ("Ctrl+K", "Open command palette (Ctrl+K)")
    };
    let button = div()
        .id("open-navigation-palette")
        .role(Role::Button)
        .aria_label(accessible_name)
        .tab_index(0)
        .h(px(26.))
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(rgb(p.border))
        .focus_visible(move |el| el.border_color(rgb(p.focus)))
        .rounded(px(5.))
        .px_2()
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(p.muted))
        .bg(transparent_black())
        .hover(move |el| el.bg(rgb(p.active)).text_color(rgb(p.text)))
        .cursor_pointer()
        .on_click(cx.listener(|this, _, window, cx| toggle(this, window, cx)))
        .aria_description("Find and open any workspace section.")
        .child(keys);
    group.tip(button, accessible_name, p)
}

pub(crate) struct NavigationPalette {
    pub query: Entity<SearchInput>,
    return_focus: Option<FocusHandle>,
    previous_query: String,
    index: usize,
}

// This fold belongs only to the section picker. Never apply it to filenames,
// paths, displayed text or the user's actual input buffer.
fn search_terms(input: &str) -> String {
    input
        .chars()
        .map(|ch| match ch {
            'ي' | 'ى' => 'ی',
            'ك' => 'ک',
            '\u{200c}' => ' ',
            _ => ch,
        })
        .collect::<String>()
        .to_lowercase()
}

fn aliases(page: Page) -> &'static str {
    // Keep aliases lowercase and use the same Persian letter forms as the
    // query fold. Joined spellings are intentional entries, not a global rule.
    match page {
        Page::Overview => "dashboard نمای کلی فضای دیسک",
        Page::Files => "explorer فایل فایل ها فایلها پوشه مرور",
        Page::Cleanup => "declutter clean junk پاک سازی پاکسازی پاک کردن فایل های موقت",
        Page::Duplicates => "duplicate فایل های تکراری فایلهای تکراری فایل تکراری",
        Page::Compare => "diff مقایسه تفاوت",
        Page::Health => "smart s.m.a.r.t. nvme sata سلامت دیسک دما",
        Page::Tools => {
            "utilities app apps application applications package packages pacman dpkg ابزار ابزارها بسته بسته‌ها"
        }
        Page::Catalog => "inventory index saved file metadata فهرست کاتالوگ ایندکس",
        Page::Backups => "backup restic بکاپ پشتیبان پشتیبان گیری پشتیبانگیری",
        Page::Remote => "sftp سرور اتصال راه دور",
        Page::Organizer => "rename دسته بندی دستهبندی مرتب سازی تغییر نام",
        Page::History => "timeline تاریخچه سابقه فضای ذخیره سازی",
    }
}

fn matches(input: &str) -> Vec<Page> {
    let normalized = search_terms(input);
    let terms = normalized.split_whitespace().collect::<Vec<_>>();
    STORAGE_PAGES
        .into_iter()
        .chain(MORE_PAGES)
        .filter(|page| {
            let haystack = format!("{} {}", page.title(), page.description()).to_lowercase();
            let aliases = aliases(*page);
            terms
                .iter()
                .all(|term| haystack.contains(term) || aliases.contains(term))
        })
        .collect()
}

fn step(index: usize, len: usize, backward: bool) -> usize {
    if len == 0 {
        return 0;
    }
    let index = index.min(len - 1);
    if backward {
        (index + len - 1) % len
    } else {
        (index + 1) % len
    }
}

pub(super) fn toggle(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if this.navigation_palette.is_some() {
        close(this, window, cx);
        return;
    }
    if this.scan_coverage_dialog.is_some()
        || this.compare_scope_dialog.is_some()
        || this.file_inspection.is_some()
        || this.add_server_open()
        || this.picker_open
    {
        return;
    }
    #[cfg(target_os = "linux")]
    if this.overview_delete.open()
        || this.overview_trash.open()
        || this.organizer.actions.committing
        || this.manual_hold.committing
    {
        return;
    }
    let return_focus = window.focused(cx);
    let query = cx.new(|cx| {
        SearchInput::with_placeholder(this.dark, "Find a section", cx)
            .with_accessible_name("Find a section")
    });
    cx.observe(&query, |this, field, cx| {
        if let Some(state) = &mut this.navigation_palette {
            let value = field.read(cx).query();
            if state.previous_query != value {
                state.previous_query = value.to_owned();
                state.index = 0;
            }
            cx.notify();
        }
    })
    .detach();
    this.largest_file_menu = None;
    this.file_location_menu_open = false;
    this.categories_open = false;
    window.focus(&query.read(cx).focus_handle(cx), cx);
    this.begin_modal_motion();
    this.navigation_palette = Some(NavigationPalette {
        query,
        return_focus,
        previous_query: String::new(),
        index: 0,
    });
    cx.notify();
}

pub(super) fn close(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if let Some(state) = this.navigation_palette.take() {
        window.focus(state.return_focus.as_ref().unwrap_or(&this.focus), cx);
        cx.notify();
    }
}

pub(super) fn move_cursor(this: &mut Workspace, backward: bool, cx: &mut Context<Workspace>) {
    if let Some(state) = &mut this.navigation_palette {
        state.index = step(
            state.index,
            matches(state.query.read(cx).query()).len(),
            backward,
        );
        cx.notify();
    }
}

fn open_page(this: &mut Workspace, page: Page, window: &mut Window, cx: &mut Context<Workspace>) {
    let old = this.page;
    close(this, window, cx);
    this.navigate_page(page, window, cx);
    if this.page != old {
        window.focus(&this.focus, cx);
    }
}

pub(super) fn accept(this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if let Some(state) = &this.navigation_palette
        && let Some(&page) = matches(state.query.read(cx).query()).get(state.index)
    {
        open_page(this, page, window, cx);
    }
}

pub(super) fn dialog(
    this: &Workspace,
    state: &NavigationPalette,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let pages = matches(state.query.read(cx).query());
    let start = (state.index / VISIBLE) * VISIBLE;
    let overlay = div()
        .id("navigation-palette-layer")
        .absolute()
        .inset_0()
        .occlude()
        .bg(rgb(0x000000).alpha(if this.dark { 0.63 } else { 0.40 }))
        .flex()
        .items_center()
        .justify_center()
        .p_4()
        .child(
            panel(p)
                .id("navigation-palette")
                .role(Role::Dialog)
                .aria_label("Go to section")
                .w_full()
                .max_w(px(520.))
                .max_h_full()
                .overflow_y_scroll()
                .shadow_lg()
                .child(heading("Go to section", p))
                .child(state.query.clone())
                .when(pages.is_empty(), |body| {
                    body.child(
                        label("No sections match. Change or clear the search.", p.muted)
                            .id("navigation-empty-results")
                            .role(Role::Status)
                            .aria_label("No sections match. Change or clear the search."),
                    )
                })
                .when(!pages.is_empty(), |body| {
                    body.child(
                        div()
                            .id("navigation-results")
                            .role(Role::ListBox)
                            .aria_label("Matching sections")
                            .flex()
                            .flex_col()
                            .children(pages.iter().enumerate().skip(start).take(VISIBLE).map(
                                |(index, &page)| {
                                    let active = index == state.index;
                                    div()
                                        .id(("navigation-result", page as usize))
                                        .role(Role::ListBoxOption)
                                        .aria_selected(active)
                                        .aria_label(page.title())
                                        .flex()
                                        .items_center()
                                        .gap_3()
                                        .px_3()
                                        .py_2()
                                        .rounded(px(7.))
                                        .cursor_pointer()
                                        .when(active, |row| row.bg(rgb(p.active)))
                                        .hover(move |row| row.bg(rgb(p.active)))
                                        .child(sidebar_icon::icon(page, p.muted))
                                        .child(label(page.title(), p.text).font_weight(if active {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        }))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            open_page(this, page, window, cx)
                                        }))
                                },
                            )),
                    )
                })
                .child(caption("↑ ↓  Choose    Enter  Open    Esc  Close", p)),
        );
    super::motion::modal(overlay, "navigation-palette-enter", this, cx)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_is_case_insensitive_and_matches_all_words() {
        assert_eq!(matches("").len(), 12);
        assert!(matches(" SSH FILES ") == vec![Page::Remote]);
        assert!(matches("space HISTORY") == vec![Page::History]);
        assert!(matches("saved file metadata") == vec![Page::Catalog]);
        assert!(matches("previously indexed files") == vec![Page::Catalog]);
        assert!(matches("no realistic match here").is_empty());
    }
    #[test]
    fn persian_aliases_match_without_rewriting_the_input_or_page_order() {
        for (query, page) in [
            ("SMART", Page::Health),
            ("سلامت دیسک", Page::Health),
            ("پاک\u{200c}سازی", Page::Cleanup),
            ("پاکسازی", Page::Cleanup),
            ("فايل هاي تكراري", Page::Duplicates),
            ("فایل\u{200c}های تکراری", Page::Duplicates),
            ("SFTP", Page::Remote),
            ("سرور SSH", Page::Remote),
            ("بکاپ", Page::Backups),
            ("تغییر نام", Page::Organizer),
        ] {
            assert!(
                matches(query) == vec![page],
                "unexpected results for {query}"
            );
        }
        assert!(matches("چیزی‌که‌نیست").is_empty());
        assert!(matches("سلامت Backup").is_empty());
        assert!(matches("\u{200c}\t") == matches(""));
        assert!(matches(" فایل ").first() == Some(&Page::Files));
    }

    #[test]
    fn cursor_wraps_and_handles_filtered_empty_sets() {
        assert_eq!(step(0, 0, true), 0);
        assert_eq!(step(0, 12, true), 11);
        assert_eq!(step(11, 12, false), 0);
        assert_eq!(step(10, 2, true), 0);
    }
}
