//! The package card. GPUI only constructs rows in and near the viewport.
use super::{
    header::BatchSelection, widgets::*, window::Window, Splitter, COMPACT_BELOW, MEDIUM_BELOW,
};
use crate::{
    app::App,
    model::{self, Column, Page, Row, RowState},
};
use gpui::{
    div, list, prelude::*, px, AnimationExt, AnyElement, ClickEvent, Div, FontWeight, Role,
    SpringAnimation, SpringPlayback, Toggled, Window as NativeWindow,
};
use std::collections::HashSet;

fn heading_text(app: &App) -> String {
    let count = app.items.len();
    // While writing, the card says what runs; the count stays.
    if app.busy && !app.writing {
        return format!("{}…", busy_word(app));
    }
    if app.page == Page::Search {
        if let Some(matches) = app.report.matches.filter(|m| *m > count as u64) {
            return format!("Best {count} of {matches} packages. Type more to narrow.");
        }
    }
    if app.page == Page::Updates {
        return app.updates_heading();
    }
    let noun = match app.page {
        Page::Clean => "cleanup task",
        _ => "package",
    };
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

/// What a section is doing while it loads, without the ellipsis that ends
/// the line.
fn busy_word(app: &App) -> &'static str {
    match app.page {
        Page::Search => "Searching",
        Page::Updates => "Checking for updates",
        _ if !app.items.is_empty() => "Refreshing",
        _ => "Loading",
    }
}

/// "APT", "APT and Snap", or a count past two, as in "{n} sources".
fn sources_text(names: &[String], many: &str) -> String {
    match names {
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        _ => format!("{} {many}", names.len()),
    }
}

/// "Waiting for APT", "Waiting for APT and Snap", or a count past two.
fn waiting_text(names: &[String]) -> String {
    format!("Waiting for {}…", sources_text(names, "sources"))
}

/// Past two, the line gives a count; hovering it names each source.
fn waiting_hover(names: &[String]) -> Option<String> {
    (names.len() > 2).then(|| names.join("\n"))
}

/// Whether the page has a list to talk about: its count, status and
/// reload sit beside the title.
pub fn list_shown(app: &App) -> bool {
    app.page != Page::Settings
        && app.opened.is_none()
        && (!app.items.is_empty() || app.busy || app.writing)
}

/// The line under the page title: how many, or what the page is doing,
/// and which sources it still waits for (named on hover past two).
pub fn subtitle(app: &App) -> (String, Option<String>) {
    if app.page == Page::Updates
        && app.opened.is_none()
        && !app.checking_updates
        && !app.busy
        && !app.refreshing
    {
        let line = match app.read_failures().is_empty() {
            false => "Some sources couldn't be checked".into(),
            true => app
                .report
                .checked_at
                .map(|at| {
                    format!(
                        "Last {}",
                        model::checked_ago(at, model::now()).to_lowercase()
                    )
                })
                .unwrap_or_default(),
        };
        let line = if !app.items.is_empty() && !line.is_empty() {
            format!("{} · {line}", heading_text(app))
        } else {
            line
        };
        return (line, None);
    }
    // A check runs with or without rows, and says so either way. While
    // updates install, the card says what runs and the count stays.
    let checking =
        app.page == Page::Updates && app.opened.is_none() && (app.checking_updates || !app.writing);
    if !checking && !list_shown(app) {
        return (String::new(), None);
    }
    let names = app.waiting_for();
    let heading = if checking {
        format!("{}…", busy_word(app))
    } else {
        heading_text(app)
    };
    let named = matches!(app.page, Page::Search | Page::Updates);
    let line = status_line(heading, named, &names);
    (line, waiting_hover(&names))
}

/// While waiting on sources, "Waiting for" already says the list is
/// loading, so it takes the place of "Refreshing" or "Loading".
/// "Searching" and "Checking for updates" stay, since they name their own
/// job; the line ends in one ellipsis.
fn status_line(heading: String, named: bool, names: &[String]) -> String {
    if names.is_empty() {
        heading
    } else if named {
        format!(
            "{} · {}",
            heading.strip_suffix('…').unwrap_or(&heading),
            waiting_text(names)
        )
    } else {
        waiting_text(names)
    }
}
/// What a row's button says it does.
fn action_tip(action: model::Action, title: &str, line: &str) -> String {
    match action {
        model::Action::Clean => format!("Run cleanup {title}"),
        model::Action::Adopt => format!("Manage {title} with Homebrew"),
        _ => format!("{} {title} from {line}", action.label()),
    }
}

/// The batch mark on a row: what the running batch does to it. Once the
/// batch ends, the rows it finished stay Done until the reload confirms them.
fn batch_mark(
    writing: bool,
    progress: &model::Progress,
    done: &HashSet<String>,
    identity: &str,
    source: &str,
) -> Option<model::RowState> {
    if !writing {
        return done.contains(identity).then_some(model::RowState::Done);
    }
    if progress.total > 1 {
        progress.for_row(identity, source)
    } else {
        None
    }
}

/// Whether the corner badge with the source shows. A batch mark takes that
/// corner while the row runs, so the two never stack.
fn source_badge_shown(row: &Row, size: f32, in_batch: bool) -> bool {
    row.kind == "package" && size >= 32.0 && !in_batch
}

/// "Cancel updating Beta App" for a change whose card reads "Updating Beta
/// App…".
fn cancel_tip(label: &str) -> String {
    let label = label.strip_suffix('…').unwrap_or(label);
    let mut chars = label.chars();
    match chars.next() {
        Some(first) => format!("Cancel {}{}", first.to_lowercase(), chars.as_str()),
        None => "Cancel the change".into(),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum EmptyAction {
    Details,
    ClearFilters,
}
impl EmptyAction {
    fn button(self) -> (&'static str, &'static str) {
        match self {
            Self::Details => ("Details", "info"),
            Self::ClearFilters => ("Clear filters", "cancel"),
        }
    }
}

/// Contextual empty-list action. Refresh always stays in the header.
fn empty_action(
    page: Page,
    failures: usize,
    cancelled: bool,
    filtered: bool,
) -> Option<EmptyAction> {
    if failures > 0 {
        return Some(EmptyAction::Details);
    }
    (filtered && !cancelled && page != Page::Search).then_some(EmptyAction::ClearFilters)
}

#[derive(Clone, Copy)]
struct Columns {
    check: bool,
    icon: bool,
    available: f32,
    name: f32,
    version: f32,
    summary: bool,
    action: f32,
}

impl Columns {
    fn new(app: &App, width: f32) -> Self {
        let check = matches!(app.page, Page::Updates | Page::Clean);
        let icon = width >= 420.;
        // Allow a 32-point status and a 30-point button beside the track.
        // The classic styles also leave room for their bevel at small zoom.
        let action = if width < 360. {
            62.
        } else if app.settings.style.family().flat() {
            76.
        } else {
            80.
        };
        let available =
            (width - 27. - if check { 32. } else { 0. } - if icon { 48. } else { 0. } - action)
                .max(60.);
        let share = |value: f32, default: f32| if value > 0. { value } else { default };
        let (name_share, version_share, medium_share, least) = if app.page == Page::Clean {
            (0.42, 0.18, 0.26, 104.)
        } else {
            (0.36, 0.2, 0.32, 80.)
        };
        let (name, version, summary) = if width >= MEDIUM_BELOW {
            let name = (available * share(app.settings.name_column, name_share))
                .clamp(120., (available - 200.).max(120.));
            let version = (available * share(app.settings.version_column, version_share))
                .clamp(least, (available - name - 64.).max(least));
            (name, version, available - name - version - 24. > 40.)
        } else if width >= COMPACT_BELOW {
            let version = (available * share(app.settings.version_column, medium_share))
                .clamp(least, available * 0.6);
            (available - version - 12., version, false)
        } else {
            (available, 0., false)
        };
        Self {
            check,
            icon,
            available,
            name,
            version,
            summary,
            action,
        }
    }
    fn compact(self) -> bool {
        self.version == 0.
    }
}

impl Window {
    fn headings(
        &self,
        cols: Columns,
        batch: Option<BatchSelection>,
        cx: &mut Context<Self>,
    ) -> Div {
        let app = &self.app;
        let p = self.skin.palette;
        let mut header = self
            .skin
            .header()
            .flex()
            .flex_row()
            .items_center()
            .flex_shrink_0()
            .h(unit(34.))
            .px(unit(12.));
        if cols.check {
            if let Some(selection) = batch {
                let all = !selection.missing;
                let some = selection.selected > 0;
                let toggle = selection.guard(move |app| app.set_all_checked(!all));
                let check = self
                    .checkbox(
                        ("check-all", selection.key),
                        "Select all tasks",
                        all,
                        true,
                        cx,
                        move |app, _| toggle(app),
                    )
                    .track_focus(&self.batch_heading_focus);
                let check = if some && !all {
                    check
                        .aria_toggled(Toggled::Mixed)
                        .child(div().absolute().size(unit(10.)).h(unit(2.)).bg(p.accent))
                } else {
                    check
                };
                header = header.child(hint(
                    check,
                    self.skin,
                    if all { "Select none" } else { "Select all" },
                ));
            } else {
                header = header.child(div().w(unit(32.)));
            }
        }
        header = header.child(div().w(unit(48.)));
        // The pointer tracks the middle of each 12-point divider.
        let edge = if self.skin.scheme.style == crate::settings::Style::Retro {
            2.
        } else {
            1.
        };
        let start = self.sidebar_width
            + self.margin()
            + edge / self.scale
            + 12.
            + if cols.check { 32. } else { 0. }
            + 48.
            + 6.;
        for (col, name, width) in [
            (Column::Name, "Name", cols.name),
            (
                Column::Version,
                if app.page == Page::Clean {
                    "Size"
                } else {
                    "Version"
                },
                cols.version,
            ),
            (
                Column::Summary,
                "Summary",
                cols.available - cols.name - cols.version - 24.,
            ),
        ] {
            if col == Column::Summary && !cols.summary {
                break;
            }
            let sorted = app.sort.filter(|(c, _)| *c == col);
            let text = match sorted {
                Some((_, true)) => format!("{name}  ▲"),
                Some((_, false)) => format!("{name}  ▼"),
                None => name.to_owned(),
            };
            header = header.child(
                row()
                    .id(col.key())
                    .role(Role::Button)
                    .aria_label(name)
                    .focusable()
                    .tab_stop(true)
                    .h_full()
                    .w(unit(width))
                    .cursor_pointer()
                    .text_size(unit(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if sorted.is_some() { p.accent } else { p.ink })
                    .hover(|d| d.bg(p.hover))
                    .focus_visible(|d| d.shadow(focus_ring(p.accent, 1.)))
                    .child(label(text).truncate())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let app = &mut view.app;
                        app.sort = Some((col, !matches!(app.sort,Some((old,true)) if old==col)));
                        app.invalidate();
                        view.changed(cx);
                    })),
            );
            if col == Column::Summary || (col == Column::Version && !cols.summary) {
                continue;
            }
            let (caption, origin, span, drag) = if cols.summary {
                if col == Column::Name {
                    ("Resize name", start, cols.available, Column::Name)
                } else {
                    (
                        "Resize version",
                        start + cols.name + 12.,
                        cols.available,
                        Column::Version,
                    )
                }
            } else {
                (
                    "Resize version",
                    start + cols.available - 12.,
                    -cols.available,
                    Column::Version,
                )
            };
            header = header.child(
                self.splitter(
                    caption,
                    Splitter::Column {
                        column: drag,
                        origin,
                        span,
                    },
                    cx,
                )
                .mx(unit(2.))
                .flex()
                .items_center()
                .justify_center()
                .child(div().w(gpui::px(1.)).h(unit(16.)).bg(p.line)),
            );
        }
        header
    }

    fn empty(&self, cx: &mut Context<Self>) -> Div {
        let app = &self.app;
        let palette = self.skin.palette;
        let body = column()
            .items_center()
            .justify_center()
            .size_full()
            .gap(unit(9.))
            .p(unit(14.))
            .text_center();
        if app.page == Page::Search && app.query.trim().is_empty() && !app.busy && !app.opening {
            return body
                .child(self.icon("search", 40., palette.muted))
                .child(title("Find apps and packages"))
                .child(self.muted(model::search_hint(
                    &app.catalog,
                    &app.enabled_sources(),
                    &app.settings.search_hint,
                )));
        }
        if (app.busy && !app.writing) || app.refreshing {
            let reduce = app.reduce_motion();
            let round = self.skin.round(8.);
            let line = palette.line;
            let status = self
                .loading_bar("loading")
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .role(Role::Status)
                .aria_label(busy_word(app));
            return column()
                .relative()
                .size_full()
                .overflow_hidden()
                .child(status)
                .children((0..(self.height / 50.).ceil() as usize).map(move |i| {
                    let placeholder = move |alpha: f32| {
                        row()
                            .flex_shrink_0()
                            .h(unit(60.))
                            .gap(unit(14.))
                            .px(unit(14.))
                            .child(
                                div()
                                    .size(unit(36.))
                                    .rounded(round)
                                    .bg(line.opacity(0.6 * alpha)),
                            )
                            .child(
                                column()
                                    .gap(unit(6.))
                                    .flex_1()
                                    .child(
                                        div()
                                            .h(unit(10.))
                                            .rounded_full()
                                            .w(gpui::relative(0.32 + 0.05 * (i % 3) as f32))
                                            .bg(line.opacity(alpha)),
                                    )
                                    .child(
                                        div()
                                            .h(unit(8.))
                                            .rounded_full()
                                            .w(gpui::relative(0.23))
                                            .bg(line.opacity(0.68 * alpha)),
                                    ),
                            )
                    };
                    if reduce {
                        placeholder(1.).into_any_element()
                    } else {
                        let offset = (i as f32 * 0.11).fract();
                        div()
                            .flex_shrink_0()
                            .h(unit(60.))
                            .with_animation(
                                ("loading-row", i),
                                repeating(1400),
                                move |container, phase| {
                                    let t = (phase - offset).rem_euclid(1.0);
                                    let wave = (t * std::f32::consts::TAU).sin();
                                    let alpha = 0.68 + 0.32 * wave;
                                    container.child(placeholder(alpha))
                                },
                            )
                            .into_any_element()
                    }
                }));
        }
        let failures = app.read_failures();
        let phase = app.report.phase.clone();
        let phase = phase.as_str();
        let filtered = app.page_sources.contains_key(&app.page);
        let installed_filters =
            app.page == Page::Installed && (!app.filter.is_empty() || app.duplicates_only);
        let good_news;
        let message: String = {
            let up_to_date = |names: &[String]| match names {
                [_] => format!("{} is up to date", sources_text(names, "")),
                _ => format!("{} are up to date", sources_text(names, "other sources")),
            };
            let answered: Vec<String> = app
                .report
                .successful_sources
                .iter()
                .map(|id| model::source_name(id).to_owned())
                .collect();
            if app.writing && app.page == Page::Search {
                good_news = false;
                "Search will resume shortly".into()
            } else if !failures.is_empty()
                && (answered.is_empty()
                    || phase == "failed"
                    || !matches!(app.page, Page::Updates | Page::Clean))
            {
                good_news = false;
                model::failure_title(&failures)
            } else if !failures.is_empty() {
                good_news = true;
                match app.page {
                    Page::Updates => up_to_date(&answered),
                    _ => format!(
                        "Nothing to clean in {}",
                        sources_text(&answered, "other sources")
                    ),
                }
            } else if phase == "cancelled" {
                good_news = false;
                if app.page == Page::Search {
                    "Search stopped"
                } else {
                    "Loading stopped"
                }
                .into()
            } else if phase == "unsupported" {
                good_news = false;
                "None of your sources work here".into()
            } else if installed_filters {
                good_news = false;
                "No packages match these filters".into()
            } else if filtered && !app.rows.is_empty() {
                good_news = false;
                "No results from selected sources".into()
            } else {
                good_news = matches!(app.page, Page::Updates | Page::Clean);
                match app.page {
                    Page::Updates => "You're up to date",
                    Page::Clean => "Nothing to clean",
                    Page::Installed => "No installed packages",
                    Page::Search | Page::Settings => "No matching packages",
                }
                .into()
            }
        };
        let (icon, color) = if !failures.is_empty() && !good_news {
            ("warning", palette.warning)
        } else if good_news {
            ("installed", palette.success)
        } else if app.page == Page::Search {
            ("search", palette.muted)
        } else {
            ("package", palette.muted)
        };
        let hint = if !failures.is_empty() {
            // The button says what to do; the line only names what failed.
            if good_news {
                model::failure_title(&failures)
            } else {
                String::new()
            }
        } else if app.page == Page::Clean {
            app.report
                .checked_at
                .map(|at| model::checked_ago(at, model::now()))
                .unwrap_or_default()
        } else {
            String::new()
        };

        let action = empty_action(
            app.page,
            failures.len(),
            phase == "cancelled",
            filtered || installed_filters,
        );
        body.child(
            row()
                .justify_center()
                .size(unit(56.))
                .rounded_full()
                .bg(color.opacity(0.12))
                .child(self.icon(icon, 30., color)),
        )
        .child(title(message))
        .when(!hint.is_empty(), |d| {
            d.child(
                self.muted(hint)
                    .when(good_news && !failures.is_empty(), |d| {
                        d.text_color(palette.warning)
                    }),
            )
        })
        .when_some(action, |d, action| {
            let (text, icon) = action.button();
            d.child(
                Button::new(text)
                    .icon(icon)
                    .show(self, cx, move |app| match action {
                        EmptyAction::Details => app.ui.checks_open = true,
                        EmptyAction::ClearFilters => {
                            app.filter.clear();
                            app.duplicates_only = false;
                            if app.page_sources.remove(&app.page).is_some() {
                                app.reload(false, false);
                            }
                            app.invalidate();
                        }
                    }),
            )
        })
    }

    pub(super) fn package_list(
        &mut self,
        batch: Option<BatchSelection>,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let cols = Columns::new(&self.app, self.list_width);
        let height = if cols.compact() {
            78.
        } else {
            (60. * self.app.settings.density.scale()).round()
        };
        let item_height = height * self.scale;
        let count = self.app.items.len();
        let changed_page = self.list_page != Some(self.app.page);
        if changed_page || self.list.item_count() != count || self.list_height != item_height {
            let top = self.list.logical_scroll_top();
            self.list.reset_with_uniform_height(count, px(item_height));
            if !changed_page && count != 0 {
                if top.item_ix < count {
                    self.list.scroll_to(top);
                } else {
                    self.list.scroll_to_end();
                }
            }
            self.list_height = item_height;
            self.list_page = Some(self.app.page);
        }
        let focused = self.list_focus.is_focused(window) && self.app.ui.keyboard_nav;
        let mut panel = self
            .skin
            .panel()
            // The Windows 98 bevel is a painted inset, not a layout border.
            .when(
                self.skin.scheme.style == crate::settings::Style::Retro,
                |d| d.p(px(2.)),
            )
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .overflow_hidden()
            .track_focus(&self.list_focus)
            .tab_stop(true)
            .id("list")
            .role(Role::List)
            .aria_label("Packages")
            .when(focused, |d| d.border_color(self.skin.palette.accent));
        let navigation_at = self.app.ui.navigation_at.take();
        if count == 0 {
            self.app.ui.last_selection = None;
            return panel.child(self.empty(cx));
        }
        if !cols.compact() {
            panel = panel.child(self.headings(cols, batch, cx));
        }
        if std::mem::take(&mut self.app.ui.reveal_selection) {
            if let Some(index) = self.app.selected_index() {
                self.list.scroll_to_reveal_item(index);
            }
        }
        let paint = cx.processor(move |view, (index, position), window, cx| {
            view.package_row(index, cols, height, position, window, cx)
        });
        let state = self.list.clone();
        let gutter = unit(self.scrollbar_width());
        let render = move |position| {
            list(state, move |index, window, cx| {
                paint((index, position), window, cx)
            })
            .size_full()
            .pr(gutter)
        };
        let selection = self
            .app
            .selected_index()
            .filter(|_| !self.app.reduce_motion());
        let previous = std::mem::replace(&mut self.app.ui.last_selection, selection);
        let rows = if let Some(index) = selection {
            // Glide one step. When input outruns the spring, follow the
            // current row immediately instead of trailing the keyboard.
            let playback = match previous.map(|old| old.abs_diff(index)) {
                Some(0) => SpringPlayback::Running,
                Some(1) => {
                    let now = navigation_at.unwrap_or_else(|| cx.background_executor().now());
                    let last = self.app.ui.last_selection_step.replace(now);
                    if last.is_some_and(|at| {
                        now.duration_since(at) < std::time::Duration::from_millis(100)
                    }) {
                        SpringPlayback::Completed
                    } else {
                        SpringPlayback::Running
                    }
                }
                _ => {
                    self.app.ui.last_selection_step = None;
                    SpringPlayback::Completed
                }
            };
            let target = index as f32;
            div()
                .size_full()
                .with_spring(
                    "list-selection",
                    SpringAnimation::new(CONTROL_SPRING)
                        .to(target)
                        .playback(playback),
                    move |body, position| {
                        // A new step can start before the spring settles.
                        // Limit the glide to the two adjacent rows.
                        let position = position.clamp(target - 1., target + 1.);
                        body.child(render((position != target).then_some(position)))
                    },
                )
                .into_any_element()
        } else {
            render(None).into_any_element()
        };
        let refreshing = (self.app.busy && !self.app.writing) || self.app.refreshing;
        let retaining = self.app.retained.is_some();
        let list_body = self
            .scrolling_list(self.list.clone(), rows, height, window, cx)
            .when(retaining, |d| d.opacity(0.72));
        let mut container = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(list_body);
        if refreshing {
            container = container.child(
                self.loading_bar("list-refresh-bar")
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0(),
            );
        }
        panel.child(container)
    }

    fn package_icon(&self, package: &Row, batch: Option<RowState>) -> Div {
        let p = self.skin.palette;
        let fallback = if package.kind == "failure" {
            "warning"
        } else {
            &package.source
        };
        let uri = package.icon.as_deref().unwrap_or_default();
        let mut icon = row()
            .relative()
            .size(unit(36.))
            .justify_center()
            .flex_shrink_0();
        if uri.is_empty() {
            icon = icon
                .rounded(self.skin.round(9.))
                // A translucent backing would disappear on a solid selection.
                .bg(super::skin::lerp(p.surface, p.accent, 0.1))
                .child(self.icon(
                    fallback,
                    22.,
                    if package.kind == "failure" {
                        p.warning
                    } else {
                        p.accent
                    },
                ));
        } else {
            icon = icon.child(
                self.picture(uri, fallback, package.title().to_owned())
                    .size_full(),
            );
        }
        let mark = match batch {
            Some(RowState::Queued) => Some(("clock", p.muted)),
            Some(RowState::Running) => Some(("spinner", p.accent)),
            Some(RowState::Passed) => Some(("installed", p.muted)),
            Some(RowState::Done) => Some(("installed", p.success)),
            None if !uri.is_empty() && source_badge_shown(package, 36., false) => {
                Some((package.source.as_str(), p.muted))
            }
            None => None,
        };
        icon.when_some(mark, |d, (name, color)| {
            d.child(
                row()
                    .absolute()
                    .right(unit(-3.))
                    .bottom(unit(-3.))
                    .justify_center()
                    .size(unit(18.))
                    .rounded(self.skin.round(5.))
                    .bg(p.surface)
                    .child(self.icon(name, 13., color)),
            )
        })
    }

    fn package_row(
        &self,
        index: usize,
        cols: Columns,
        height: f32,
        moving: Option<f32>,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let app = &self.app;
        let Some(item) = app.items.get(index) else {
            return div().into_any_element();
        };
        let Some(package) = app.shown_rows().get(item.raw) else {
            return div().into_any_element();
        };
        let raw = item.raw;
        let identity = package.identity();
        let retaining = app.retained.is_some();
        let failed = app.row_failure(package);
        let held = (app.page == Page::Updates && package.has_update())
            .then(|| app.held.iter().find(|held| held.matches(package)))
            .flatten();
        let waiting = package.waiting_until();
        let title = package.title();
        let line = model::source_line(package, item.variants.len() > 1);
        let selected =
            app.selected.as_ref() == Some(&identity) && app.selected_index() == Some(index);
        let running = row_running(app, &identity, &package.source);
        let batch = batch_mark(
            app.writing,
            &app.progress,
            &app.done_rows,
            &identity,
            &package.source,
        );
        let pull = can_pull(package, app.page);
        let action = model::row_action(package, app.page, &app.catalog)
            .filter(|_| !(selected && app.page_open) && batch.is_none());
        let operation = action.map_or("", model::Action::key);
        let p = self.skin.palette;
        let offset = moving.map(|position| position - index as f32);
        // At a tie give the destination the highlight, so there is never
        // a frame where both rows have lost it.
        let covers_text = offset.map_or(selected, |delta| {
            delta.abs() < 0.5 || (selected && delta.abs() == 0.5)
        });
        let selection_ink = self.skin.selected_ink();
        let solid = selection_ink.filter(|_| covers_text);
        let muted = solid.unwrap_or(p.muted);
        let ink = solid.unwrap_or(p.ink);
        let accent = solid.unwrap_or(p.accent);
        let warning = solid.unwrap_or(p.warning);
        let version_ink = if package.has_update() { accent } else { muted };
        let version = model::version_text(package);
        let accessible = accessible_name(package, &line, held, waiting, failed);
        let mut surface = if selected && moving.is_none() {
            // Keep the checkbox, label and action in place when a bevel appears.
            div().child(self.skin.selection().absolute().inset_0())
        } else {
            div()
                .rounded(self.skin.round(9.))
                .when_some(self.skin.row_stripe(index), |d, stripe| d.bg(stripe))
        };
        // A solid selection reverses the ink of the whole row at its
        // midpoint. Keep its moving edge in the padding so the fill and
        // ink switch together. Translucent styles can glide under text.
        if let Some(delta) = offset.filter(|d| d.abs() < 1.) {
            let shift = if selection_ink.is_some() {
                let edge = if covers_text { 0. } else { delta.signum() };
                edge + (delta - edge) * 0.14
            } else {
                delta
            };
            surface = surface.child(
                div().absolute().inset_0().overflow_hidden().child(
                    self.skin
                        .selection()
                        .absolute()
                        .size_full()
                        .top(gpui::relative(shift)),
                ),
            );
        }
        if let Some(at) = app.flashes.get(&identity) {
            let alpha = (1. - at.elapsed().as_secs_f32()).max(0.);
            if alpha > 0. && !app.reduce_motion() {
                surface = surface.bg(p.success.opacity(0.2 * alpha));
                window.request_animation_frame();
            }
        }
        let mut cell = surface
            // GPUI carries a press between frames by element ID. Invalidate
            // both the row and its buttons if the operation changes. Otherwise
            // releasing a stale button can activate the row underneath it.
            .id(format!(
                "package-{index}-{identity}-{operation}-{running}-{pull}"
            ))
            .group("package-row")
            .flex()
            .flex_row()
            .items_center()
            .relative()
            .px(unit(6.))
            .mx(unit(6.))
            // Keep the separator inside the height estimated for unseen rows.
            .h(unit(height - 4. - 1. / self.scale))
            .my(unit(2.))
            .flex_shrink_0()
            .role(Role::Button)
            .debug_selector(|| title.to_owned())
            .aria_label(accessible)
            .aria_selected(selected)
            .when(selected && self.list_focus.is_focused(window), |d| {
                d.aria_active_descendant()
            })
            .aria_position_in_set(index + 1)
            .aria_size_of_set(app.items.len())
            .text_color(ink)
            .when(!selected, |d| d.hover(|d| d.bg(p.hover)))
            .when(
                selected && app.ui.keyboard_nav && self.list_focus.is_focused(window),
                |d| {
                    d.px(px(6. * self.scale - 2.))
                        .border_2()
                        .border_color(solid.unwrap_or(p.accent))
                },
            )
            .when(!retaining, |d| {
                let id = identity.clone();
                let package = package.is_package();
                d.cursor_pointer()
                    .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                        if !current(&mut view.app, index, &id) {
                            return;
                        }
                        view.list_focus.focus(window, cx);
                        view.app.ui.keyboard_nav = false;
                        if selected && view.app.page_open && package && event.click_count() == 1 {
                            if !view.app.review_on_page {
                                view.app.page_open = false;
                            }
                        } else {
                            view.app.choose(index, true);
                        }
                        view.changed(cx);
                    }))
                    .on_hover(cx.listener(move |view, hovered: &bool, _, _| {
                        view.app.hovered_row(hovered.then_some(raw));
                        crate::wake();
                    }))
            });
        let mark = |name: &str, tip: String, color| {
            hint(
                row()
                    .id(("row-status", index))
                    .w(unit(32.))
                    .justify_center()
                    .flex_shrink_0()
                    .child(self.icon(name, 16., color)),
                self.skin,
                tip,
            )
        };
        if cols.check {
            if let Some(until) = waiting {
                cell = cell.child(mark("clock", model::waiting_text(until), muted));
            } else if package.kept_back() {
                cell = cell.child(div().w(unit(32.)).flex_shrink_0());
            } else {
                let enabled = app.page != Page::Clean || package.batch_cleanable();
                let id = identity.clone();
                cell = cell.child(self.checkbox(
                    ("select", index),
                    format!("Select {title}"),
                    enabled && app.row_checked(package),
                    enabled && !retaining,
                    cx,
                    move |app, checked| {
                        if current(app, index, &id) {
                            let package = app.rows[app.items[index].raw].clone();
                            app.set_row_checked(&package, checked);
                        }
                    },
                ));
            }
        }
        if cols.icon {
            cell = cell.child(self.package_icon(package, batch).mr(unit(12.)));
        }
        let mut name = column()
            .justify_center()
            .w(unit(cols.name))
            .when(!cols.compact(), |d| d.flex_shrink_0())
            .child(
                label(title.to_owned())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(unit(15.))
                    .truncate(),
            )
            .when(!line.is_empty(), |d| {
                d.child(self.muted(line.clone()).text_color(muted).truncate())
            });
        let summary = || {
            let text = failed.unwrap_or(&package.summary).to_owned();
            let content = row()
                .id(("summary", index))
                .flex_1()
                .gap(unit(4.))
                .when(failed.is_some(), |d| {
                    d.child(self.icon("warning", 14., warning))
                })
                .child(
                    self.muted(text.clone())
                        .text_color(if failed.is_some() { warning } else { muted })
                        .when(cols.compact(), |d| d.truncate())
                        .when(!cols.compact(), |d| d.line_clamp(2)),
                );
            hint(content, self.skin, text)
        };
        if cols.compact() {
            let version = if package.kept_back() {
                "Kept back".to_owned()
            } else if package.kind == "cleanup" && version == model::cleanup_type("") {
                String::new()
            } else {
                version
            };
            // Two separate ellipses leave neither the version nor the
            // description readable on a short line. Keep warnings separate
            // so a long version can never push them out of view.
            let details = if version.is_empty() {
                row().child(summary())
            } else if failed.is_none() && package.summary.is_empty() {
                self.muted(version).text_color(version_ink).truncate()
            } else if failed.is_none() && cols.name < 200. {
                let text: gpui::SharedString = format!("{version} · {}", package.summary).into();
                let detail = gpui::StyledText::new(text.clone()).with_highlights([(
                    0..version.len(),
                    gpui::HighlightStyle {
                        color: Some(version_ink),
                        ..Default::default()
                    },
                )]);
                let line = div()
                    .id(("summary", index))
                    .role(Role::Label)
                    .aria_label(text.clone())
                    .text_size(unit(13.))
                    .line_height(unit(18.))
                    .text_color(muted)
                    .truncate()
                    .child(detail);
                div().child(tooltip(line, self.skin, text))
            } else {
                row()
                    .gap(unit(8.))
                    .child(
                        self.muted(version)
                            .text_color(version_ink)
                            .max_w(unit(cols.name * 0.55))
                            .truncate(),
                    )
                    .child(summary())
            };
            name = name.child(details);
            cell = cell.child(name);
        } else {
            let update = package.has_update() || package.kept_back();
            let value = if update {
                model::new_version(package)
            } else {
                version
            };
            let replaces = if package.kept_back() {
                Some("Kept back".to_owned())
            } else if update {
                model::replaces_text(package)
            } else {
                None
            };
            cell = cell.child(name).child(
                column()
                    .ml(unit(12.))
                    .w(unit(cols.version))
                    // A status and two commands can exceed the action slot.
                    // Only the final text column can give up space without
                    // moving values out from under their headings.
                    .when(cols.summary, |d| d.flex_shrink_0())
                    .child(
                        label(value)
                            .truncate()
                            .text_color(version_ink)
                            .text_size(unit(13.))
                            .when(package.is_package(), |d| d.font_family("monospace")),
                    )
                    .when_some(replaces, |d, text| {
                        d.child(self.muted(text).text_color(muted).truncate())
                    }),
            );
            if cols.summary {
                cell = cell.child(summary().ml(unit(12.)));
            }
        }
        let mut actions = row()
            .justify_end()
            .ml_auto()
            .flex_shrink_0()
            .min_w(unit(cols.action - self.scrollbar_width()));
        if let Some(held) = held {
            actions = actions.child(mark(held.icon(), held.tip().into(), warning));
        } else if let Some(until) = waiting.filter(|_| !cols.check) {
            actions = actions.child(mark("clock", model::waiting_text(until), muted));
        }
        if pull && !running {
            let id = identity.clone();
            actions = actions.child(
                Button::new(format!("Pull {title} from {line}"))
                    .icon("updates")
                    .icon_only(true)
                    .compact(true)
                    .plain(true)
                    .enabled(app.can_act() && !retaining)
                    .show(self, cx, move |app| {
                        if !current(app, index, &id) || !app.can_act() {
                            return;
                        }
                        let row = &app.rows[app.items[index].raw];
                        if !can_pull(row, app.page) || row_running(app, &id, &row.source) {
                            return;
                        }
                        app.review_on = crate::app::ReviewOn::Dialog;
                        app.active_rows.insert(id.clone());
                        let raw = app.items[index].raw;
                        app.c().propose("upgrade".into(), raw as i32);
                        app.react();
                    }),
            );
        }
        if running && (batch.is_none() || !cols.icon) {
            actions = actions.child(self.icon("spinner", 14., p.accent));
        }
        if let Some(action) = action {
            let tip = if running {
                cancel_tip(&app.progress.label)
            } else {
                action_tip(action, title, &line)
            };
            let enabled = running || (app.can_act() && !retaining);
            // Keep a long list of removal actions quiet until the user
            // points to a row or selects it.
            let icon = if running {
                self.icon("cancel", 15., muted)
            } else if !enabled {
                self.symbol(action.icon(), 15., muted)
            } else {
                let active = solid.unwrap_or_else(|| tone(&p, action.tone()));
                let resting = if selected { active } else { muted };
                self.symbol(action.icon(), 15., resting)
                    .group_hover("package-row", |d| d.text_color(active))
            };
            actions = actions.child(
                (if running {
                    Button::new(tip).for_job(app, "cancel-row")
                } else {
                    Button::new(tip)
                })
                .icon_only(true)
                .compact(true)
                .plain(true)
                .enabled(enabled)
                .show(self, cx, move |app| {
                    if !current(app, index, &identity) {
                        return;
                    }
                    // The old listener can also run before the next repaint.
                    let row = &app.rows[app.items[index].raw];
                    if row_running(app, &identity, &row.source) != running {
                        return;
                    }
                    if running {
                        app.cancel();
                    } else if model::row_action(row, app.page, &app.catalog) == Some(action) {
                        app.run_row_action(index);
                    }
                })
                .child(icon),
            );
        }
        column()
            .w_full()
            .flex_shrink_0()
            .when_some(item.group.as_ref(), |d, group| {
                d.child(
                    row()
                        .id(("group", index))
                        .h(unit(36.))
                        .gap(unit(12.))
                        .px(unit(14.))
                        .bg(p.accent.opacity(0.08))
                        .border_l_2()
                        .border_color(p.accent)
                        .child(
                            label(group.title.clone())
                                .flex_1()
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate(),
                        )
                        .child(self.muted(group.sources.join(", ")).truncate()),
                )
            })
            .child(cell.child(actions))
            .child(
                div()
                    .mx(unit(12.))
                    .h(px(1.))
                    .flex_shrink_0()
                    .when(index + 1 < app.items.len(), |line| {
                        line.bg(p.line.opacity(0.55))
                    }),
            )
            .into_any_element()
    }
}

fn row_running(app: &App, identity: &str, source: &str) -> bool {
    app.writing
        && (app.active_rows.contains(identity) || app.progress.for_row(identity, source).is_some())
}

fn can_pull(row: &Row, page: Page) -> bool {
    matches!(row.source.as_str(), "docker" | "podman")
        && row.is_installed()
        && row.reference.is_some()
        && page != Page::Updates
}

/// An event for the old row can arrive after a refresh or sort. Never apply
/// its operation to the new occupant of that position.
fn current(app: &mut App, index: usize, identity: &str) -> bool {
    app.refresh_items();
    app.retained.is_none()
        && app
            .items
            .get(index)
            .and_then(|i| app.rows.get(i.raw))
            .is_some_and(|r| r.identity() == identity)
}

fn accessible_name(
    row: &Row,
    line: &str,
    held: Option<&model::Held>,
    waiting: Option<u64>,
    failed: Option<&str>,
) -> String {
    let title = row.title();
    format!(
        "{}{}{title}, {line}, {}",
        held.as_ref()
            .map(|held| format!("{} ", held.tip()))
            .or_else(|| waiting.map(|until| format!("{} ", model::waiting_text(until))))
            .unwrap_or_default(),
        if row.kept_back() {
            "Update kept back by APT. "
        } else if row.has_update() {
            "Update available. "
        } else if row.is_installed() {
            "Installed. "
        } else if row.is_package() {
            "Not installed. "
        } else {
            ""
        },
        // Screen readers hear why it failed, as the row shows it.
        failed.map_or_else(|| row.summary.clone(), |reason| format!("Failed: {reason}"))
    )
}

#[cfg(test)]
mod tests {
    use super::{
        batch_mark, cancel_tip, source_badge_shown, sources_text, status_line, waiting_hover,
        waiting_text,
    };
    use crate::model::{identity_of_row_value, Progress, RowState};
    use std::collections::HashSet;

    #[test]
    fn a_finished_row_keeps_its_mark_until_the_reload_confirms() {
        let target = serde_json::json!({
            "source": "dnf", "name": "fixture", "architecture": "x86_64"
        });
        let other = serde_json::json!({
            "source": "dnf", "name": "other", "architecture": "x86_64"
        });
        let identity = identity_of_row_value(&target);
        let progress: Progress = serde_json::from_value(serde_json::json!({
            "total": 2, "done": 1,
            "targets": [target, other],
            "finished": [target],
        }))
        .expect("valid test fixture");
        let done = HashSet::from([identity.clone()]);
        let mark = |writing, done: &HashSet<String>| {
            batch_mark(writing, &progress, done, &identity, "dnf")
        };
        assert_eq!(mark(true, &HashSet::new()), Some(RowState::Done));
        assert_eq!(mark(false, &done), Some(RowState::Done));
        assert_eq!(mark(false, &HashSet::new()), None);
        let other_id = identity_of_row_value(&serde_json::json!({
            "source": "dnf", "name": "other", "architecture": "x86_64"
        }));
        assert_eq!(
            batch_mark(false, &progress, &done, &other_id, "dnf"),
            None,
            "a row the batch didn't finish is not Done"
        );
    }

    #[test]
    fn a_batch_of_one_marks_no_row() {
        let target = serde_json::json!({"source": "dnf", "name": "fixture"});
        let identity = identity_of_row_value(&target);
        let progress = |total: u32| -> Progress {
            serde_json::from_value(serde_json::json!({
                "total": total, "done": 0, "targets": [target], "current": target,
            }))
            .expect("valid test fixture")
        };
        let none = HashSet::new();
        // Its card already says what runs.
        assert_eq!(
            batch_mark(true, &progress(1), &none, &identity, "dnf"),
            None
        );
        assert_eq!(
            batch_mark(true, &progress(2), &none, &identity, "dnf"),
            Some(RowState::Running)
        );
    }

    #[test]
    fn a_rows_button_says_what_it_does() {
        use crate::model::Action;
        assert_eq!(
            super::action_tip(Action::Adopt, "Zoom", "Mac apps"),
            "Manage Zoom with Homebrew"
        );
        assert_eq!(
            super::action_tip(Action::Clean, "Cache", "APT"),
            "Run cleanup Cache"
        );
        assert_eq!(
            super::action_tip(Action::Remove, "tool", "APT"),
            "Remove tool from APT"
        );
    }

    #[test]
    fn batch_mark_replaces_the_source_badge_on_its_row() {
        let row = |kind: &str| -> crate::model::Row {
            serde_json::from_value(serde_json::json!({
                "kind": kind, "name": "fixture", "source": "dnf"
            }))
            .expect("valid test fixture")
        };
        let package = row("package");
        assert!(source_badge_shown(&package, 50.0, false));
        assert!(!source_badge_shown(&package, 50.0, true));
        assert!(!source_badge_shown(&package, 31.0, false));
        assert!(!source_badge_shown(&row("failure"), 50.0, false));
    }

    #[test]
    fn refresh_empty_lists_leave_refresh_in_the_header() {
        use super::{empty_action, EmptyAction, Page};
        let button = |page, failures, cancelled, filtered| {
            empty_action(page, failures, cancelled, filtered).map(EmptyAction::button)
        };
        for page in Page::ALL {
            for cancelled in [false, true] {
                for filtered in [false, true] {
                    for failures in [1, 3] {
                        assert_eq!(
                            button(page, failures, cancelled, filtered),
                            Some(("Details", "info"))
                        );
                    }
                }
            }
            assert_eq!(button(page, 0, true, true), None);
            assert_eq!(button(page, 0, false, false), None);
        }
        assert_eq!(button(Page::Search, 0, false, true), None);
        assert_eq!(
            button(Page::Installed, 0, false, true),
            Some(("Clear filters", "cancel"))
        );
    }

    #[test]
    fn waiting_names_one_or_two_sources_and_counts_more() {
        let names = |list: &[&str]| list.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        assert_eq!(waiting_text(&names(&["APT"])), "Waiting for APT…");
        assert_eq!(
            waiting_text(&names(&["APT", "Snap"])),
            "Waiting for APT and Snap…"
        );
        assert_eq!(
            waiting_text(&names(&["APT", "Snap", "npm"])),
            "Waiting for 3 sources…"
        );
        // Finished lists join the same way.
        assert_eq!(
            sources_text(&names(&["APT", "Snap"]), "other sources"),
            "APT and Snap"
        );
        assert_eq!(
            sources_text(&names(&["APT", "Snap", "npm"]), "other sources"),
            "3 other sources"
        );
    }

    #[test]
    fn a_hover_names_the_sources_only_past_two() {
        let names = |list: &[&str]| list.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        assert_eq!(waiting_hover(&names(&[])), None);
        assert_eq!(waiting_hover(&names(&["APT", "Snap"])), None);
        assert_eq!(
            waiting_hover(&names(&["APT", "Snap", "npm"])).as_deref(),
            Some("APT\nSnap\nnpm")
        );
    }

    #[test]
    fn waiting_line_replaces_the_busy_word_but_not_a_named_job() {
        let apt = vec!["APT".to_owned()];
        assert_eq!(
            status_line("Refreshing…".into(), false, &apt),
            "Waiting for APT…"
        );
        assert_eq!(
            status_line("Loading…".into(), false, &apt),
            "Waiting for APT…"
        );
        // One ellipsis, at the end.
        assert_eq!(
            status_line("Searching…".into(), true, &apt),
            "Searching · Waiting for APT…"
        );
        assert_eq!(
            status_line("Checking for updates…".into(), true, &apt),
            "Checking for updates · Waiting for APT…"
        );
        assert_eq!(status_line("Refreshing…".into(), false, &[]), "Refreshing…");
    }

    #[test]
    fn cancelling_a_row_names_the_change_running() {
        assert_eq!(cancel_tip("Updating Beta App…"), "Cancel updating Beta App");
        assert_eq!(cancel_tip("Working"), "Cancel working");
        assert_eq!(cancel_tip(""), "Cancel the change");
    }
}

#[cfg(test)]
mod interactions;
