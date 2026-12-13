//! The package page, opened files and the smaller source, failure and cleanup panels.

mod editors;
#[cfg(test)]
#[path = "page_tests.rs"]
mod tests;

use super::text::selectable;
use super::{
    widgets::{column, hint, label, row as line, title, unit, Button},
    window::Window,
};
use crate::{
    app::App,
    model::{self, Action, Details, Page, Row, Source, UpdateSource, Variable},
};
use gpui::{
    div, prelude::*, relative, AnimationExt, Div, KeyDownEvent, Role, ScrollHandle, Stateful,
    Window as NativeWindow,
};
use std::time::{Duration, Instant};

/// The launch settings being edited, for one row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LaunchDraft {
    pub identity: String,
    pub arguments: String,
    pub environment: Vec<Variable>,
    pub from: (String, Vec<Variable>),
}

/// Opened files have their own controller actions. Never use the selection
/// behind an opened file to launch it, choose its scope, or edit it.
#[derive(Clone, Copy)]
enum Origin<'a> {
    Opened(&'a Details),
    Selected { raw: usize, merged: bool },
}

impl Origin<'_> {
    fn opened(self) -> bool {
        matches!(self, Self::Opened(_))
    }

    fn appimage(self, row: &Row) -> Option<usize> {
        match self {
            Self::Selected { raw, .. } if row.source == "appimage" && row.is_installed() => {
                Some(raw)
            }
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq)]
enum PageAction<'a> {
    Launch { temporary: bool, primary: bool },
    Update,
    Opened(&'a str),
    Main(Action),
    Cancel,
    Manage,
    Scope(bool),
}

fn actions<'a>(
    row: &Row,
    origin: Origin<'a>,
    page: Page,
    catalog: &[Source],
    launchable: bool,
    running: bool,
) -> Vec<PageAction<'a>> {
    let mut buttons = Vec::new();
    match origin {
        Origin::Opened(details) => {
            let installed = details.launchable || (row.source == "appimage" && row.is_installed());
            // A Flatpak file can replace an installed copy. Keep Update,
            // Reinstall or Downgrade available alongside Launch.
            let install = !details.action.is_empty() && (!installed || row.source == "flatpak");
            if installed || details.runnable {
                buttons.push(PageAction::Launch {
                    temporary: !installed,
                    primary: installed && !row.has_update() && !install,
                });
            }
            if install {
                buttons.push(PageAction::Opened(&details.action));
            }
            if !details.flatpak_scope.is_empty() {
                buttons.push(PageAction::Scope(details.flatpak_scope == "system"));
            }
        }
        Origin::Selected { merged, .. } => {
            let main = model::row_action(row, page, catalog);
            if launchable {
                buttons.push(PageAction::Launch {
                    temporary: false,
                    primary: !row.has_update(),
                });
            }
            if !running && row.has_update() && main != Some(Action::Upgrade) {
                buttons.push(PageAction::Update);
            }
            if let Some(action) = main {
                buttons.push(if running {
                    PageAction::Cancel
                } else {
                    PageAction::Main(action)
                });
            }
            if model::can_adopt(row, catalog) && main != Some(Action::Adopt) {
                buttons.push(PageAction::Manage);
            }
            if merged {
                buttons.push(PageAction::Scope(row.is_flatpak_system()));
            }
        }
    }
    buttons
}

fn variant_for_scope(rows: &[Row], variants: &[usize], system: bool) -> Option<usize> {
    variants.iter().position(|&raw| {
        rows.get(raw)
            .is_some_and(|r| r.is_flatpak_system() == system)
    })
}

// A refresh, a second launch or a keyboard selection can change a button's
// target while it is held. Check the target again on release, including
// releases delivered before the next frame has replaced the listener.
#[derive(Debug, PartialEq)]
enum PackageTarget {
    File {
        package: Option<String>,
        location: String,
        action: String,
        scope: String,
    },
    Selected {
        identity: String,
        raw: usize,
        action: Option<Action>,
        update: bool,
    },
}

impl PackageTarget {
    fn of(app: &App) -> Option<Self> {
        if let Some(data) = &app.opened {
            return Some(Self::File {
                // A native package can use its display name as its location.
                // The reference in its identity distinguishes the actual files.
                package: data.package.as_ref().map(Row::identity),
                location: data.location.clone(),
                action: data.action.clone(),
                scope: data.flatpak_scope.clone(),
            });
        }
        let raw = app.selected_item()?.raw;
        let row = &app.shown_rows()[raw];
        Some(Self::Selected {
            identity: row.identity(),
            raw,
            action: model::row_action(row, app.page, &app.catalog),
            update: row.has_update(),
        })
    }
}

fn package_action(app: &App, action: impl Fn(&mut App) + 'static) -> impl Fn(&mut App) + 'static {
    let target = PackageTarget::of(app);
    move |app| {
        app.refresh_items();
        if PackageTarget::of(app) == target {
            action(app);
        }
    }
}

impl Button {
    fn for_package(
        self,
        view: &Window,
        cx: &mut Context<Window>,
        action: impl Fn(&mut App) + 'static,
    ) -> Stateful<Div> {
        self.show(view, cx, package_action(&view.app, action))
    }
}

fn may_change(app: &App) -> bool {
    app.can_act() && app.retained.is_none() && !app.review_on_page
}

// The classic themes use a full-width thumb and arrow buttons.
const SCROLLBAR_SPACE: f32 = 16.;

fn controls() -> Div {
    line().flex_wrap().gap(unit(6.))
}

/// Once the duration has elapsed, paint the final state without asking for another frame.
fn transition_progress(elapsed: Duration, duration: Duration) -> Option<f32> {
    (elapsed < duration).then(|| elapsed.div_duration_f32(duration))
}

impl Window {
    pub(super) fn detail(
        &mut self,
        narrow: bool,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) -> Div {
        let width = self.content_width() - if narrow { 0. } else { self.list_width + 14. };
        // Give the header room before widening the margins. Extra width
        // must never turn a pinned header back into a scrolling one.
        const HEADER_WIDTH: f32 = 300.;
        let available = width - SCROLLBAR_SPACE - 2.;
        let pad = ((available - HEADER_WIDTH) / 2.).clamp(10., 18.);
        let inner = (available - 2. * pad).max(1.);
        let mut card = self
            .skin
            .panel()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .p(unit(pad));
        let details = self
            .app
            .opened
            .as_ref()
            .or_else(|| self.app.details_for_selection())
            .cloned();
        let (row, origin) = match (&details, self.app.opened.is_some()) {
            (Some(opened), true) => (
                opened.package.clone().unwrap_or_default(),
                Origin::Opened(opened),
            ),
            _ => {
                let (Some(row), Some(item)) = (self.app.selected_row(), self.app.selected_item())
                else {
                    return card;
                };
                (
                    row.clone(),
                    Origin::Selected {
                        raw: item.raw,
                        merged: item.variants.len() > 1,
                    },
                )
            }
        };
        let identity = row.identity();
        let key = match origin {
            Origin::Opened(data) => format!("opened-{identity}-{}", data.location),
            Origin::Selected { .. } => format!("detail-{identity}-{}", row.cleanup_key),
        };
        if origin.opened() && !self.app.reduce_motion() {
            let entered = window.use_keyed_state(format!("enter-{key}"), cx, |_, _| Instant::now());
            if let Some(elapsed) =
                transition_progress(entered.read(cx).elapsed(), Duration::from_millis(180))
            {
                let remaining = (1. - elapsed).powi(3);
                card = card
                    .relative()
                    .left(unit(32. * remaining))
                    .opacity(1. - remaining);
                window.request_animation_frame();
            }
        }
        let mut sections = Vec::new();
        if self.app.review_on_page {
            if let Some(review) = self.inline_review(window, cx) {
                sections.extend(review);
            }
        }
        let header = if !origin.opened() && !row.is_package() {
            self.panel_body(&row, &mut sections, window, cx);
            self.panel_header(&row, narrow, inner, cx)
        } else {
            let raw = origin.appimage(&row);
            if let Some(raw) = raw {
                self.app.app_info(raw, &identity);
            }
            let header = self.package_header(&row, origin, narrow, inner, cx);
            self.package_messages(&row, origin, &mut sections, cx);
            let opened = origin.opened();
            if let Some(data) = details.as_ref().filter(|d| show_body(d, opened)) {
                let body = self.package_body(&row, data, origin, inner, window, cx);
                let fade = transition_progress(
                    self.app.details_loaded.elapsed(),
                    Duration::from_millis(140),
                );
                if let Some(elapsed) = fade.filter(|_| !self.app.reduce_motion()) {
                    window.request_animation_frame();
                    sections.extend(
                        body.into_iter()
                            .map(|part| part.opacity(0.55 + 0.45 * elapsed)),
                    );
                } else {
                    sections.extend(body);
                }
            }
            if details.as_ref().is_none_or(|d| d.more && !opened) {
                sections.push(self.page_skeleton());
            }
            header
        };
        let header = header
            .flex_shrink_0()
            .border_b_1()
            .border_color(self.skin.palette.line)
            .pb(unit(10.));
        // On short screens the header scrolls with the content so that a
        // wrapped action row can never crowd the confirmation off screen.
        if self.height < 640. || inner < HEADER_WIDTH || !row.is_package() {
            sections.insert(0, header);
        } else {
            card = card.child(header).gap(unit(10.));
        }
        let key = format!("{key}-review-{}", self.app.review_on_page);
        let body = self.page_scroll(&key, sections, window, cx);
        card.child(body)
    }

    fn page_scroll(
        &self,
        key: &str,
        sections: Vec<Div>,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) -> Div {
        let scroll = window
            .use_keyed_state(format!("scroll-{key}"), cx, |_, _| ScrollHandle::new())
            .read(cx)
            .clone();
        let mut body = column()
            .id(key.to_owned())
            .size_full()
            .pr(unit(SCROLLBAR_SPACE))
            .gap(unit(10.))
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .role(Role::ScrollView)
            .aria_label("Details")
            .focusable()
            .tab_stop(true)
            .focus_visible(|d| d.border_1().border_color(self.skin.palette.accent));
        for (i, part) in sections.into_iter().enumerate() {
            let focus = section_focus(format!("section-{key}-{i}"), &scroll, i, window, cx);
            body = body.child(
                part.id(("detail-section", i))
                    .flex_shrink_0()
                    .track_focus(&focus),
            );
        }
        let track = super::scrollbar::Track::Area(scroll.clone());
        body = body.on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers.modified() {
                return;
            }
            let mut offset = scroll.offset();
            let step = scroll.bounds().size.height * 0.85;
            match event.keystroke.key.as_str() {
                "pagedown" => offset.y -= step,
                "pageup" => offset.y += step,
                "down" => offset.y -= gpui::px(32. * view.scale),
                "up" => offset.y += gpui::px(32. * view.scale),
                "home" => offset.y = gpui::px(0.),
                "end" => offset.y = -scroll.max_offset().y,
                _ => return,
            }
            scroll.set_offset(offset);
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
        }));
        self.scrolling(track, body, window, cx)
    }

    fn detail_back(&self, back: bool, package: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let name = if back {
            "Back"
        } else if package {
            "Close"
        } else {
            "Close details"
        };
        Button::new(name)
            .icon(if back { "back" } else { "cancel" })
            .plain(true)
            .icon_only(true)
            .enabled(!self.app.review_on_page)
            .show(self, cx, move |app| {
                if package {
                    app.close_page();
                } else {
                    app.deselect();
                }
                app.ui.focus_list = true;
            })
    }

    fn panel_header(&self, row: &Row, narrow: bool, width: f32, cx: &mut Context<Self>) -> Div {
        let source = model::row_source_name(row);
        let p = self.skin.palette;
        let mut heading = line()
            .gap(unit(10.))
            .when(narrow, |d| d.child(self.detail_back(true, false, cx)))
            .child(
                line()
                    .size(unit(44.))
                    .flex_shrink_0()
                    .justify_center()
                    .rounded(self.skin.round(10.))
                    .bg(p.accent.opacity(0.1))
                    .child(self.icon(
                        if row.kind == "failure" {
                            "warning"
                        } else {
                            &row.source
                        },
                        22.,
                        p.accent,
                    )),
            )
            .child(
                column()
                    .flex_1()
                    .child(
                        title(row.title().to_owned())
                            .id("panel-title")
                            .role(Role::Heading)
                            .aria_label(row.title().to_owned())
                            .text_size(unit(18.)),
                    )
                    .when(source != row.title(), |d| {
                        d.child(
                            self.muted(source.to_owned())
                                .id("panel-source")
                                .role(Role::Label)
                                .aria_label(source),
                        )
                    }),
            );
        let header = column().gap(unit(8.));
        let clean = self
            .app
            .selected_index()
            .filter(|_| row.kind == "cleanup")
            .map(|_| {
                Button::new("Clean")
                    .icon("remove")
                    .danger(true)
                    .enabled(may_change(&self.app))
                    .for_package(self, cx, App::run_page_action)
            });
        let (beside, below) = if width >= 380. {
            (clean, None)
        } else {
            (None, clean)
        };
        heading = heading
            .children(beside)
            .when(!narrow, |d| d.child(self.detail_back(false, false, cx)));
        header
            .child(heading)
            .when_some(below, |d, clean| d.child(line().child(clean)))
    }

    fn panel_body(
        &self,
        row: &Row,
        sections: &mut Vec<Div>,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) {
        if row.kind != "cleanup" {
            let text = self.app.details.panel_text(&self.app.report);
            let text = if text.is_empty() {
                row.summary.clone()
            } else {
                text
            };
            sections.push(selectable("panel", text, self.skin, window, cx));
            return;
        }
        let (summary, preview) = self
            .app
            .details
            .cleanup
            .as_ref()
            .map_or((&row.summary, &row.preview), |cleanup| {
                (&cleanup.summary, &cleanup.preview)
            });
        if let Some(bytes) = row.bytes.filter(|&bytes| bytes > 0) {
            let amount = format!("Frees about {}", model::size(bytes));
            sections.push(title(amount));
        }
        if !summary.is_empty() {
            sections.push(label(summary.clone()));
        }
        let (note, items) = model::cleanup_preview(preview);
        if !note.is_empty() {
            sections.push(self.muted(note.to_owned()));
        }
        if !items.is_empty() {
            sections.push(
                selectable("cleanup", items.join("\n"), self.skin, window, cx)
                    .font_family("monospace")
                    .text_size(unit(12.5))
                    .line_height(unit(18.))
                    .p(unit(10.))
                    .rounded(self.skin.round(8.))
                    .border_1()
                    .border_color(self.skin.palette.line)
                    .bg(self.skin.palette.canvas),
            );
        }
    }

    fn package_header(
        &self,
        row: &Row,
        origin: Origin<'_>,
        narrow: bool,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let app = &self.app;
        let opened = origin.opened();
        let back = narrow || opened;
        let launchable = origin.appimage(row).is_some()
            && app.launch_settings.error.is_none()
            && !app.app_file.path.is_empty();
        let running = app.writing && app.active_rows.contains(&row.identity());
        let buttons = actions(row, origin, app.page, &app.catalog, launchable, running);
        let size = if width < 270. {
            38.
        } else if opened && width >= 560. {
            72.
        } else {
            52.
        };
        let beside = (!narrow || opened && width >= 560.)
            && width
                >= size
                    + 270.
                    + buttons
                        .iter()
                        .map(|button| {
                            if matches!(button, PageAction::Scope(_)) {
                                162.
                            } else {
                                120.
                            }
                        })
                        .sum::<f32>();
        let p = self.skin.palette;
        let mut info = column().flex_1().gap(unit(2.)).child(hint(
            title(row.title().to_owned())
                .id("package-title")
                .role(Role::Heading)
                .aria_label(row.title().to_owned())
                .text_size(unit(if opened { 24. } else { 20. }))
                .line_height(unit(if opened { 30. } else { 26. }))
                .truncate(),
            self.skin,
            row.title().to_owned(),
        ));
        let source =
            model::source_line(row, matches!(origin, Origin::Selected { merged: true, .. }));
        if !source.is_empty() {
            info = info.child(hint(
                self.muted(source.clone())
                    .id("package-source")
                    .role(Role::Label)
                    .aria_label(source.clone())
                    .truncate(),
                self.skin,
                source,
            ));
        }
        if let Some(version) = model::update_version(row) {
            info = info.child(
                controls()
                    .child(
                        label(version.to_owned())
                            .id("update-version")
                            .role(Role::Label)
                            .aria_label(version)
                            .font_family("monospace")
                            .text_color(p.accent)
                            .text_size(unit(12.5)),
                    )
                    .when_some(model::replaces_text(row), |d, text| {
                        d.child(
                            self.muted(text.clone())
                                .id("replaces")
                                .role(Role::Label)
                                .aria_label(text),
                        )
                    }),
            );
        } else if let Some(version) = row
            .installed
            .as_ref()
            .filter(|v| !v.is_empty())
            .or(row.candidate.as_ref())
            .filter(|v| !v.is_empty())
        {
            info = info.child(hint(
                self.muted(version.clone())
                    .id("package-version")
                    .role(Role::Label)
                    .aria_label(version.clone())
                    .font_family("monospace")
                    .truncate(),
                self.skin,
                version.clone(),
            ));
        }
        let mut heading = line()
            .gap(unit(10.))
            .when(back, |d| d.child(self.detail_back(true, true, cx)))
            .child(self.detail_icon(row, size));
        let stacked_info = if width < 200. {
            Some(info.flex_none())
        } else {
            heading = heading.child(info);
            None
        };
        let mut below = None;
        if !buttons.is_empty() {
            let mut group = controls().id(format!("package-actions-{:?}", PackageTarget::of(app)));
            for action in buttons {
                group = group.child(
                    self.page_button(action, origin, launchable, cx)
                        .max_w_full(),
                );
            }
            if beside {
                heading = heading.child(group);
            } else {
                below = Some(group);
            }
        }
        if !back {
            heading = heading.child(self.detail_back(false, true, cx));
        }
        column()
            .gap(unit(10.))
            .child(heading)
            .children(stacked_info)
            .children(below)
    }

    fn detail_icon(&self, row: &Row, size: f32) -> Div {
        let p = self.skin.palette;
        let base = line()
            .relative()
            .justify_center()
            .size(unit(size))
            .flex_shrink_0();
        let Some(uri) = row.icon.as_deref().filter(|s| !s.is_empty()) else {
            return base
                .rounded(self.skin.round(10.))
                .bg(p.accent.opacity(0.1))
                .child(self.icon(&row.source, size * 0.55, p.accent));
        };
        base.child(
            self.picture(uri, &row.source, row.title().to_owned())
                .size_full()
                .rounded(self.skin.round(8.)),
        )
        .child(
            line()
                .absolute()
                .bottom(unit(-4.))
                .right(unit(-4.))
                .size(unit(19.))
                .justify_center()
                .rounded_full()
                .bg(p.surface)
                .border_1()
                .border_color(p.line)
                .child(self.icon(&row.source, 11., p.muted)),
        )
    }

    fn page_button(
        &self,
        action: PageAction<'_>,
        origin: Origin<'_>,
        launchable: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let enabled = may_change(&self.app);
        match action {
            PageAction::Launch { temporary, primary } => {
                let mut button = Button::new("Launch").icon("launch").primary(primary);
                if temporary {
                    button = button.tooltip("Start it without installing");
                }
                let raw = match origin {
                    Origin::Selected { raw, .. } => Some(raw),
                    Origin::Opened(_) => None,
                };
                button.for_package(self, cx, move |app| {
                    app.launch_error = match raw {
                        Some(raw) => app.c().launch_app(raw as i32).to_string(),
                        None => app.c().launch_opened().to_string(),
                    };
                })
            }
            PageAction::Update => Button::new("Update")
                .primary(true)
                .icon("updates")
                .tooltip(super::settings_page::keys("Ctrl+U"))
                .enabled(enabled)
                .for_package(self, cx, |app| app.propose("upgrade")),
            PageAction::Cancel => Button::new("Cancel")
                .for_job(&self.app, "cancel-page")
                .icon("cancel")
                .for_package(self, cx, App::cancel),
            PageAction::Opened(action) => Button::new(action.to_owned())
                .id("opened-action")
                .icon(if action == "Update" {
                    "updates"
                } else {
                    "install"
                })
                .primary(true)
                .enabled(enabled)
                .for_package(self, cx, App::run_page_action),
            PageAction::Main(action) => {
                let remove = action == Action::Remove;
                Button::new(action.label())
                    .id("page-action")
                    .icon(action.icon())
                    .danger(remove)
                    .icon_only(remove && launchable)
                    .primary(!remove && (!launchable || action == Action::Upgrade))
                    .enabled(enabled)
                    .for_package(self, cx, App::run_page_action)
            }
            PageAction::Manage => Button::new("Manage")
                .icon("install")
                .enabled(enabled)
                .for_package(self, cx, App::run_adopt),
            PageAction::Scope(system) => {
                let opened = origin.opened();
                let mut choices = line()
                    .id("flatpak-scope")
                    .role(Role::RadioGroup)
                    .aria_label("Flatpak installation")
                    .rounded(self.skin.round(9.))
                    .bg(self.skin.palette.hover)
                    .p(unit(3.))
                    .max_w_full();
                for (name, wanted) in [("User", false), ("System", true)] {
                    let selected = system == wanted;
                    choices = choices.child(
                        Button::new(name)
                            .compact(true)
                            .plain(true)
                            .selected(selected)
                            .enabled(enabled)
                            .for_package(self, cx, move |app| {
                                if selected {
                                    return;
                                }
                                if opened {
                                    app.choose_opened_flatpak_scope(wanted);
                                } else if let Some(index) = app.selected_item().and_then(|item| {
                                    variant_for_scope(&app.rows, &item.variants, wanted)
                                }) {
                                    app.choose_scope(index);
                                }
                            })
                            .role(Role::RadioButton)
                            .aria_toggled(if selected {
                                gpui::Toggled::True
                            } else {
                                gpui::Toggled::False
                            })
                            .w(unit(72.))
                            .flex_shrink_1(),
                    );
                }
                choices
            }
        }
    }

    fn package_messages(
        &self,
        row: &Row,
        origin: Origin<'_>,
        sections: &mut Vec<Div>,
        cx: &mut Context<Self>,
    ) {
        let app = &self.app;
        if !origin.opened() && row.source == "appimage" && model::can_adopt(row, &app.catalog) {
            let text = "Manage moves it into PkgDeck, which keeps it updated.";
            sections.push(self.muted(text));
        }
        if !app.launch_error.is_empty() {
            sections.push(self.page_error(&app.launch_error));
        }
        if origin.appimage(row).is_some() && app.app_file.without_fuse {
            let text = "Starts unpacked: FUSE 2 (libfuse2) is missing.";
            sections.push(
                div().child(
                    label(text)
                        .id("fuse-warning")
                        .role(Role::Alert)
                        .aria_label(text)
                        .text_color(self.skin.palette.warning),
                ),
            );
        }
        let identity = row.identity();
        if app.writing
            && !app.progress.label.is_empty()
            && (origin.opened()
                || app.active_rows.contains(&identity)
                || app.progress.for_row(&identity, &row.source).is_some())
        {
            sections.push(self.progress_card(cx));
        }
    }

    fn page_error(&self, error: &str) -> Div {
        div().child(
            label(error.to_owned())
                .id("page-error")
                .text_color(self.skin.palette.danger)
                .role(Role::Alert)
                .aria_label(error.to_owned()),
        )
    }

    fn page_skeleton(&self) -> Div {
        let mut bars = column()
            .id("details-skeleton")
            .gap(unit(8.))
            .role(Role::ProgressIndicator)
            .aria_label("Loading package details");
        for width in [0.92, 1., 0.78, 0.46] {
            bars = bars.child(
                div()
                    .w(relative(width))
                    .h(unit(10.))
                    .rounded(self.skin.round(5.))
                    .bg(self.skin.palette.hover),
            );
        }
        if self.app.reduce_motion() {
            return div().child(bars);
        }
        div().child(
            bars.with_animation("pulse", super::widgets::repeating(1600), |bars, phase| {
                bars.opacity(0.78 + 0.22 * (phase * std::f32::consts::TAU).sin())
            }),
        )
    }

    fn inline_review(&self, window: &mut NativeWindow, cx: &mut Context<Self>) -> Option<[Div; 2]> {
        let data = self.app.confirmation.as_ref()?;
        let p = self.skin.palette;
        let removes = data.removes();
        let color = if removes { p.danger } else { p.accent };
        let heading = review_title(&data.action);
        let mut card = column()
            .id("review-changes")
            .gap(unit(7.))
            .role(Role::Alert)
            .aria_label(heading.clone())
            .p(unit(12.))
            .rounded(self.skin.round(12.))
            .border_1()
            .border_color(color.opacity(0.35))
            .bg(color.opacity(0.09))
            .child(title(heading));
        for (i, note) in data.notes.iter().enumerate() {
            card = card.child(
                self.muted(note.clone())
                    .id(("review-note", i))
                    .role(Role::Label)
                    .aria_label(note.clone()),
            );
        }
        let changes = review_changes(data);
        if !changes.is_empty() {
            card = card.child(
                selectable("changes", changes, self.skin, window, cx)
                    .text_color(p.muted)
                    .text_size(unit(13.)),
            );
        }
        // Keep the buttons in their own scroll target. A long change list
        // can fill the viewport before the keyboard reaches either button.
        let buttons = controls()
            .child(
                Button::new(data.verb())
                    .primary(true)
                    .danger(removes)
                    .icon(if removes { "remove" } else { "install" })
                    .answer(self, cx, true)
                    .max_w_full(),
            )
            .child(Button::new("Cancel").answer(self, cx, false));
        Some([div().child(card), buttons])
    }

    fn package_body(
        &mut self,
        row: &Row,
        data: &Details,
        origin: Origin<'_>,
        width: f32,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let mut sections = Vec::new();
        let raw = origin.appimage(row);
        if let Some(shots) = &data.screenshots {
            if let Some(strip) = self.screenshot_strip(shots, width, origin.opened(), window, cx) {
                sections.push(strip);
            }
        }
        let (summary, description) =
            description_parts(&row.summary, &data.description, origin.opened());
        if !summary.is_empty() {
            sections.push(title(summary.to_owned()));
        }
        if !description.is_empty() {
            sections.push(
                selectable("description", description.to_owned(), self.skin, window, cx)
                    .text_size(unit(14.5))
                    .line_height(unit(22.)),
            );
        }
        let file = raw.map(|_| (&self.app.app_file, &self.app.update_source));
        for (key, value) in facts(row, data, file) {
            let value = selectable(key, value, self.skin, window, cx);
            sections.push(self.fact(key, value, width));
        }
        if !data.homepage.is_empty() {
            sections.push(self.fact("Homepage", self.homepage(&data.homepage, cx), width));
        }
        if let Some(folder) = raw.and(self.app.app_file.folder.as_deref()) {
            sections.push(line().child(self.folder_button("Show in folder", folder, cx)));
        }
        if let Some(data) = &data.data {
            sections.push(
                controls()
                    .child(self.folder_button("Open data folder", &data.folder, cx))
                    .child(
                        Button::new("Move data to Trash")
                            .compact(true)
                            .icon("remove")
                            .danger(true)
                            .enabled(may_change(&self.app))
                            .for_package(self, cx, |app| app.propose("trash-data"))
                            .max_w_full(),
                    ),
            );
        }
        if !data.dependencies.is_empty() {
            let open = self.app.ui.dependencies_open;
            let text = format!("Dependencies ({})", data.dependencies.len());
            sections.push(
                line().child(
                    Button::new(text)
                        .id("dependencies")
                        .compact(true)
                        .plain(true)
                        .icon(if open { "down" } else { "right" })
                        .show(self, cx, |app| {
                            app.ui.dependencies_open = !app.ui.dependencies_open;
                        })
                        .aria_expanded(open)
                        .max_w_full(),
                ),
            );
            if open {
                let mut chips = controls();
                for (i, dep) in data.dependencies.iter().enumerate() {
                    chips = chips.child(
                        label(dep.clone())
                            .id(("dependency", i))
                            .role(Role::Label)
                            .aria_label(dep.clone())
                            .max_w_full()
                            .flex_shrink_0()
                            .text_size(unit(12.5))
                            .line_height(unit(18.))
                            .px(unit(9.))
                            .py(unit(4.))
                            .bg(self.skin.palette.hover)
                            .rounded(self.skin.round(8.)),
                    );
                }
                sections.push(chips);
            }
        }
        if let Some(raw) = raw {
            self.appimage_editors(raw, &row.identity(), width, &mut sections, window, cx);
        }
        sections
    }

    fn fact(&self, name: &'static str, value: Div, width: f32) -> Div {
        let key = self
            .muted(name)
            .id("fact-label")
            .role(Role::Label)
            .aria_label(name);
        if width < 340. {
            column().gap(unit(2.)).child(key).child(value)
        } else {
            line()
                .items_start()
                .gap(unit(12.))
                .child(key.w(unit(82.)).flex_shrink_0())
                .child(value.flex_1())
        }
    }

    fn homepage(&self, url: &str, cx: &mut Context<Self>) -> Div {
        let Some(shown) = homepage_label(url) else {
            return label(url.to_owned());
        };
        let url = url.to_owned();
        let color = self.skin.palette.accent;
        let link = label(shown.clone())
            .id("homepage")
            .role(Role::Link)
            .aria_label(shown)
            .focusable()
            .tab_stop(true)
            .cursor_pointer()
            .text_color(color)
            .hover(|d| d.underline())
            .focus_visible(|d| d.underline().border_1().border_color(color))
            .on_click(cx.listener(move |view, _, _, cx| {
                view.app.platform.open(&url);
                cx.stop_propagation();
            }));
        column().child(link)
    }

    fn folder_button(
        &self,
        name: &'static str,
        folder: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let url = folder_url(folder);
        Button::new(name)
            .compact(true)
            .icon("external")
            .show(self, cx, move |app| app.platform.open(&url))
            .max_w_full()
    }

    fn screenshot_strip(
        &self,
        shots: &[model::Screenshot],
        width: f32,
        opened: bool,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let p = self.skin.palette;
        let (w, h): (f32, f32) = if opened && width >= 560. {
            (360., 225.)
        } else if width < 300. {
            (200., 120.)
        } else {
            (260., 150.)
        };
        let scroll = window
            .use_keyed_state(format!("gallery-{}", shots.first()?.url), cx, |_, _| {
                ScrollHandle::new()
            })
            .read(cx)
            .clone();
        let mut strip = line()
            .id("screenshots")
            .overflow_x_scroll()
            .gap(unit(8.))
            .track_scroll(&scroll);
        let mut count = 0;
        for (index, shot) in shots.iter().enumerate() {
            if shot.url.is_empty() {
                continue;
            }
            if shot.url.starts_with("https://")
                && self
                    .media
                    .as_ref()
                    .is_some_and(|loader| loader.load(&shot.url).is_err())
            {
                continue;
            }
            let name = if shot.caption.is_empty() {
                format!("Screenshot {}", index + 1)
            } else {
                shot.caption.clone()
            };
            let image = self.picture(&shot.url, "package", name.clone()).size_full();
            let url = shot.url.clone();
            let caption = shot.caption.clone();
            let focus =
                section_focus(format!("shot-{index}"), &scroll, count, window, cx).tab_stop(true);
            let button = line()
                .id(("enlarge", index))
                .role(Role::Button)
                .aria_label(format!("Enlarge {name}"))
                .track_focus(&focus)
                .tab_stop(true)
                .cursor_pointer()
                .flex_shrink_0()
                .w(unit(w.min(width)))
                .h(unit(h))
                .bg(p.hover)
                .border_1()
                .border_color(p.line)
                .rounded(self.skin.round(10.))
                .overflow_hidden()
                .hover(|d| d.border_color(p.accent))
                .focus_visible(|d| d.border_2().border_color(p.accent))
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.app.ui.screenshot = Some((url.clone(), caption.clone()));
                    cx.stop_propagation();
                    view.changed(cx);
                }))
                .child(image);
            strip = strip.child(hint(button, self.skin, name));
            count += 1;
        }
        (count > 0).then(|| column().child(strip))
    }
}

/// A scrollable Div clips its descendants but does not follow keyboard
/// focus. Reveal the section on entry, then let wheel and Page Down move it.
fn section_focus(
    key: String,
    scroll: &ScrollHandle,
    index: usize,
    window: &mut NativeWindow,
    cx: &mut Context<Window>,
) -> gpui::FocusHandle {
    let state = window.use_keyed_state(key, cx, |_, cx| {
        (cx.focus_handle(), std::cell::Cell::new(false))
    });
    let (focus, active) = state.read(cx);
    let inside = focus.contains_focused(window, cx);
    if !active.replace(inside) && inside && window.last_input_was_keyboard() {
        scroll.scroll_to_item(index);
    }
    focus.clone()
}

/// Some operations, including cleanup, supply the complete review and
/// undo warning in the body, with no separate list of changes.
fn review_changes(data: &model::Confirmation) -> String {
    if !data.changes.is_empty() {
        data.changes.join("\n")
    } else if data.notes.is_empty() {
        [&data.body, &data.summary, &data.details]
            .into_iter()
            .find(|text| !text.is_empty())
            .cloned()
            .unwrap_or_default()
    } else {
        data.details.clone()
    }
}

fn review_title(action: &str) -> String {
    let action = action.trim_end_matches('?');
    if action.is_empty() {
        "Apply?".into()
    } else {
        format!("{action}?")
    }
}

fn show_body(details: &Details, opened: bool) -> bool {
    opened || !details.more || !details.description.is_empty()
}

fn description_parts<'a>(
    summary: &'a str,
    description: &'a str,
    opened: bool,
) -> (&'a str, &'a str) {
    if summary.trim() != description.trim() {
        (summary, description)
    } else if opened {
        ("", description)
    } else {
        ("", "")
    }
}

fn facts(
    row: &Row,
    data: &Details,
    appimage: Option<(&model::AppFile, &UpdateSource)>,
) -> Vec<(&'static str, String)> {
    let mut facts = Vec::new();
    if let Some((_, source)) = appimage {
        let state = update_state(source, row);
        if !state.is_empty() {
            facts.push(("Updates", state));
        }
    }
    for (key, value) in [("Publisher", &data.publisher), ("License", &data.license)] {
        if !value.is_empty() {
            facts.push((key, value.clone()));
        }
    }
    let file = appimage
        .map(|(file, _)| &file.path)
        .filter(|path| !path.is_empty())
        .unwrap_or(&data.location);
    if !file.is_empty() {
        facts.push((
            if file.starts_with("https://") {
                "Link"
            } else {
                "File"
            },
            file.clone(),
        ));
    }
    if let Some(data) = &data.data {
        facts.push(("Data", format!("{} ({})", data.shown, data.size)));
    }
    if let Some((file, _)) = appimage {
        if let Some(bytes) = file.bytes {
            facts.push(("Size", model::size(bytes)));
        }
        if let Some(modified) = file.modified {
            facts.push(("Updated", model::short_datetime(modified)));
        }
    }
    facts
}

fn homepage_label(url: &str) -> Option<String> {
    let site = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?
        .trim_end_matches('/');
    (!site.is_empty()).then(|| format!("{site} ↗"))
}

fn folder_url(folder: &str) -> String {
    format!(
        "file://{}",
        folder.split('/').map(percent).collect::<Vec<_>>().join("/")
    )
}

fn percent(segment: &str) -> String {
    segment
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn update_state(source: &UpdateSource, row: &Row) -> String {
    if row.kept_back() {
        return "Update kept back by APT".into();
    }
    if row.has_update() {
        let state = model::update_text(row);
        return match row.waiting_until() {
            Some(until) => format!("{state}. {}", model::waiting_text(until)),
            None => state,
        };
    }
    if let Some(github) = source.github.as_deref().filter(|g| !g.is_empty()) {
        return format!("From GitHub, {github}");
    }
    if source.builtin {
        return "Updates itself".into();
    }
    if source.editable {
        return "No update source yet. Add its GitHub project below.".into();
    }
    String::new()
}
