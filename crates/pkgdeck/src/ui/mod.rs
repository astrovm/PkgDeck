//! The GPUI root keeps the package controller independent of layout and input.

mod activity;
mod adwaita;
mod aero;
mod breeze;
mod dialogs;
mod fluent;
mod frame;
mod gel;
mod header;
pub mod icons;
mod input;
mod liquid;
mod list;
mod luna;
mod page;
#[cfg(test)]
mod paint_tests;
#[cfg(test)]
#[cfg(target_os = "linux")]
mod picker_tests;
#[cfg(test)]
mod scene;
#[cfg(test)]
#[cfg(target_os = "linux")]
mod scene_tests;
mod scrollbar;
mod settings_page;
mod shade;
mod skin;
mod text;
pub mod theme;
#[cfg(test)]
mod widget_tests;
pub mod widgets;
pub mod window;

use crate::{
    app::App,
    model::{self, Column, Page},
};
use dialogs::Dialog;
pub use frame::{desktop, set_desktop, system_frame, Desktop};
use gpui::{
    div, img, prelude::*, CursorStyle, Div, ExternalPaths, Focusable, FontWeight, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, NavigationDirection, ObjectFit,
    Role, Window as NativeWindow,
};
pub use settings_page::Tab as SettingsTab;
use std::collections::HashSet;
use widgets::*;
use window::Window;

/// View-only state. The application keeps settings and controller data even
/// while the native window is closed.
#[derive(Default)]
pub struct State {
    pub picker_open: bool,
    pub picker_draft: HashSet<String>,
    pub picker_focus: bool,
    pub picker_search: String,
    pub picker_unavailable: bool,
    pub picker_duplicates: bool,
    pub open_dialog: bool,
    pub open_link: String,
    pub repos_open: bool,
    pub add_repo: Option<dialogs::AddRepo>,
    pub checks_open: bool,
    pub checks_expanded: HashSet<String>,
    pub setup_open: bool,
    pub screenshot: Option<(String, String)>,
    pub confirm_details_flipped: bool,
    pub confirmation_id: usize,
    pub notice_id: usize,
    pub job_id: usize,
    pub notice_output: bool,
    pub dependencies_open: bool,
    pub launch_draft: Option<page::LaunchDraft>,
    pub launch_save_error: String,
    pub source_draft: Option<(String, String)>,
    pub source_save_error: String,
    pub focus_search: bool,
    pub focus_filter: bool,
    pub focus_list: bool,
    pub keyboard_nav: bool,
    pub reveal_selection: bool,
    pub(crate) last_selection: Option<usize>,
    last_selection_step: Option<std::time::Instant>,
    navigation_at: Option<std::time::Instant>,
    pub started: bool,
    pub settings_tab: SettingsTab,
    pub cleanup_choices_open: bool,
    settings: settings_page::State,
}

pub const RAIL_BELOW: f32 = 820.;
pub const MEDIUM_BELOW: f32 = 640.;
pub const COMPACT_BELOW: f32 = 560.;
pub const SPLIT_FROM: f32 = 600.;
const SIDEBAR_DEFAULT: f32 = 224.;
const SIDEBAR_MAX: f32 = 360.;
const SIDEBAR_FLOOR: f32 = 168.;
const RAIL_SNAP: f32 = 120.;

gpui::actions!(pkgdeck, [CloseWindow, MinimizeWindow, MaximizeWindow]);

pub(super) fn request_close(window: &mut NativeWindow, cx: &mut gpui::App) {
    window.dispatch_action(Box::new(CloseWindow), cx);
}

#[derive(Clone, Copy)]
enum Splitter {
    Sidebar,
    Details,
    Column {
        column: Column,
        origin: f32,
        span: f32,
    },
}

enum Drag {
    Resize(Splitter),
    Scroll(scrollbar::Thumb),
    Slider(settings_page::Slide),
}

fn navigate(app: &mut App, page: Page) {
    app.open_page(page);
    match page {
        Page::Search => app.ui.focus_search = true,
        Page::Settings => {}
        _ => app.ui.focus_list = true,
    }
}

impl Window {
    fn back(&mut self) {
        if (self.app.opened.is_some() || self.app.page_open) && !self.app.review_on_page {
            self.app.close_page();
            self.app.ui.focus_list = true;
        }
    }

    fn shortcut(
        &mut self,
        event: &KeyDownEvent,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let command = mods.secondary(cx) && !mods.alt;
        // An accessibility request may target a page control from the frame
        // before the dialog opened. Never send it a key behind the overlay.
        if self.modal.is_some() && !self.modal_focus.contains_focused(window, cx) {
            self.modal_focus.focus(window, cx);
            if key != "escape" && key != "tab" {
                return true;
            }
        }
        if key == "tab" && !command && !mods.alt {
            if mods.shift {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            if self.modal.is_some() && !self.modal_focus.contains_focused(window, cx) {
                if mods.shift {
                    self.modal_end.focus(window, cx);
                    window.focus_prev(cx);
                } else {
                    self.modal_focus.focus(window, cx);
                    window.focus_next(cx);
                }
                if !self.modal_focus.contains_focused(window, cx) {
                    self.modal_focus.focus(window, cx);
                }
            }
            return true;
        }
        if !command && !mods.alt && scroll_output(key, window, cx) {
            return true;
        }
        if let Some(dialog) = self.modal {
            let link_focused = self
                .inputs
                .get(&Field::Link)
                .is_some_and(|input| input.focus_handle(cx).is_focused(window));
            return self.dialog_key(dialog, key, command, mods.alt, link_focused);
        }
        // Option-Left moves one word in a macOS editor.
        let editing_word = cfg!(target_os = "macos")
            && mods.alt
            && key == "left"
            && self
                .inputs
                .values()
                .any(|input| input.focus_handle(cx).is_focused(window));
        if (mods.alt && !mods.shift && key == "left" && !editing_word)
            || (cfg!(target_os = "macos") && command && key == "[")
        {
            self.back();
            return true;
        }
        let app = &mut self.app;
        if command {
            let can_change = app.can_propose() && (!app.busy || app.writing);
            match (key, mods.shift) {
                ("1" | "2" | "3" | "4" | "5", false) => {
                    navigate(app, Page::ALL[usize::from(key.as_bytes()[0] - b'1')])
                }
                (",", false) => navigate(app, Page::Settings),
                ("j", false) => app.toggle_activity(),
                ("q", false) => app.quit(),
                ("w", false) if cfg!(target_os = "macos") => {
                    app.close_requested();
                }
                ("f", false) => match app.page {
                    Page::Installed => app.ui.focus_filter = true,
                    Page::Updates | Page::Clean => dialogs::open_picker(app),
                    _ => {
                        if app.page != Page::Search {
                            app.open_page(Page::Search);
                        }
                        app.ui.focus_search = true;
                    }
                },
                ("l", false) if !app.items.is_empty() => app.ui.focus_list = true,
                ("r", false) if app.page.lists() => app.refresh_page(),
                ("i", false)
                    if can_change && app.selected_row().is_some_and(model::Row::is_package) =>
                {
                    app.propose("install")
                }
                ("d", false)
                    if can_change
                        && app
                            .selected_row()
                            .is_some_and(|row| model::can_remove(row, &app.catalog)) =>
                {
                    app.propose("remove")
                }
                ("u", true) if can_change && app.page == Page::Updates => app.upgrade_updates(),
                ("u", false)
                    if can_change && app.selected_row().is_some_and(model::Row::is_package) =>
                {
                    app.propose("upgrade")
                }
                _ => return false,
            }
            return true;
        }
        if mods.modified() {
            return false;
        }
        if key == "escape" {
            if app.review_on_page {
                app.confirm(false);
            } else if app.opened.is_some() || app.page_open {
                app.close_page();
                app.ui.focus_list = true;
            } else if app.selected.is_some() {
                app.deselect();
            } else if app.page == Page::Search && !app.query.is_empty() {
                app.query.clear();
                app.typed_query();
            }
            return true;
        }
        let active = |field| {
            self.inputs
                .get(&field)
                .is_some_and(|input| input.focus_handle(cx).is_focused(window))
        };
        let search = active(Field::Search);
        if key == "enter" && search {
            app.submit_search();
            return true;
        }
        if !app.items.is_empty()
            && ((search && key == "down")
                || (active(Field::Filter) && matches!(key, "down" | "enter")))
        {
            app.ui.focus_list = true;
            app.ui.keyboard_nav = true;
            app.ui.reveal_selection = true;
            app.choose(0, false);
            return true;
        }
        if !self.list_focus.is_focused(window) || app.items.is_empty() {
            return false;
        }
        let current = app.selected_index();
        let at = current.unwrap_or(0);
        let last = app.items.len() - 1;
        let target = match key {
            "down" => current.map_or(0, |i| i + 1),
            "up" => at.saturating_sub(1),
            "pageup" => at.saturating_sub(10),
            "pagedown" => (at + 10).min(last),
            "home" => 0,
            "end" => last,
            "space" | "enter" => {
                if let Some(index) = current {
                    if key == "space" {
                        app.choose(index, true);
                    } else {
                        app.run_row_action(index);
                    }
                }
                return true;
            }
            _ => return false,
        };
        app.ui.keyboard_nav = true;
        app.ui.reveal_selection = true;
        // Frame intervals can straddle the repeat threshold even while
        // key presses arrive at a steady rate.
        app.ui.navigation_at = Some(cx.background_executor().now());
        app.choose(target, false);
        true
    }

    // GPUI activates buttons on key release, which can arrive after Quit.
    // Bound editing actions are dispatched before the raw key handler.
    fn guard_input<E>(&mut self, _: &E, window: &mut NativeWindow, cx: &mut Context<Self>) {
        if self.app.shutting_down() {
            cx.stop_propagation();
            window.prevent_default();
        }
    }

    fn key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) {
        if self.app.shutting_down() || self.shortcut(event, window, cx) {
            cx.stop_propagation();
            window.prevent_default();
            self.changed(cx);
        }
    }

    fn rail_width(&self) -> f32 {
        if frame::seamless_title_bar(self.skin.scheme.style) {
            96.
        } else {
            68.
        }
    }
    fn margin(&self) -> f32 {
        if self.width - self.sidebar_width < 300. {
            10.
        } else if self.width - self.sidebar_width < 596. {
            14.
        } else {
            28.
        }
    }
    fn content_width(&self) -> f32 {
        (self.width - self.sidebar_width - 2. * self.margin()).max(1.)
    }

    fn splitter(
        &self,
        id: &'static str,
        splitter: Splitter,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        self.resize_handle(id, splitter, cx)
            .role(Role::Splitter)
            .aria_label(id)
    }

    // The title bar extends the same divider's hit area. Keep one
    // accessible splitter for the whole divider.
    fn resize_handle(
        &self,
        id: &'static str,
        splitter: Splitter,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let accent = self.skin.palette.accent;
        div()
            .h_full()
            .w(unit(8.))
            .flex_shrink_0()
            .cursor(CursorStyle::ResizeLeftRight)
            .hover(|d| d.bg(accent.opacity(0.26)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if event.click_count == 2 {
                        match splitter {
                            Splitter::Sidebar => view.app.settings.sidebar_width = SIDEBAR_DEFAULT,
                            Splitter::Details => view.app.settings.details_width = 0.,
                            Splitter::Column {
                                column: Column::Name,
                                ..
                            } => view.app.settings.name_column = 0.,
                            Splitter::Column { .. } => view.app.settings.version_column = 0.,
                        }
                        view.app.save_settings();
                    } else {
                        view.drag = Some(Drag::Resize(splitter));
                        view.app.dragging = true;
                    }
                    view.changed(cx);
                }),
            )
            .id(id)
            .debug_selector(|| id.to_owned())
    }

    fn mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = &self.drag else { return };
        let origin = frame::content_bounds(self.skin.scheme.style, window).left();
        let x = f32::from(event.position.x - origin) / self.scale;
        match drag {
            Drag::Resize(splitter) => match splitter {
                Splitter::Sidebar => {
                    self.app.settings.sidebar_width = x.clamp(self.rail_width(), SIDEBAR_MAX)
                }
                Splitter::Details => {
                    self.app.settings.details_width =
                        ((self.width - self.margin() - x) / self.content_width()).clamp(0.3, 0.65)
                }
                Splitter::Column {
                    column,
                    origin,
                    span,
                } => {
                    let share = (x - origin) / span;
                    if *column == Column::Name {
                        self.app.settings.name_column = share.clamp(0.15, 0.8);
                    } else {
                        self.app.settings.version_column = share.clamp(0.1, 0.6);
                    }
                }
            },
            Drag::Scroll(thumb) => thumb.update(event.position.y),
            Drag::Slider(slide) => slide(&mut self.app, event.position.x),
        }
        cx.notify();
    }

    fn mouse_up(&mut self, event: &MouseUpEvent, _: &mut NativeWindow, cx: &mut Context<Self>) {
        // An outside release is captured by the root before the page guard.
        if self.app.shutting_down() {
            return;
        }
        // A shortcut can remove a pressed slider from the tree. The window
        // still receives the release and wakes the controller to save it.
        if let Some(drag) = self.drag.take() {
            self.app.dragging = false;
            match drag {
                Drag::Scroll(thumb) => thumb.end(),
                Drag::Slider(slide) => slide(&mut self.app, event.position.x),
                Drag::Resize(_) => self.app.save_settings(),
            }
            self.changed(cx);
        }
    }

    fn page_inset(&self) -> f32 {
        if self.height < 540. {
            10.
        } else {
            20.
        }
    }

    fn sidebar(&self, rail: bool, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let skin = self.skin;
        let p = skin.palette;
        let hue = theme::logo_tint(skin.scheme.accent, skin.scheme.custom_accent);
        // Align the cube with the navigation icons, and the app name
        // with their labels. The whole row scales with the page heading.
        let brand = row()
            .h(unit(40.))
            .flex_shrink_0()
            .mb(unit(if self.height < 540. { 4. } else { 12. }))
            .gap(unit(6.))
            .when(rail, |d| d.justify_center())
            .when(!rail, |d| d.pl(unit(6.)))
            .child(theme::logo(hue, 32. * self.scale).debug_selector(|| "Sidebar icon".into()))
            .when(!rail, |d| {
                d.child(
                    title("PkgDeck")
                        .debug_selector(|| "Sidebar name".into())
                        .text_size(unit(19.))
                        .line_height(unit(26.)),
                )
            });
        let mut bar = skin
            .sidebar()
            .flex()
            .flex_col()
            .relative()
            .h_full()
            .w(unit(self.sidebar_width))
            .flex_shrink_0()
            .px(unit(if rail { 12. } else { 16. }))
            .gap(unit(4.))
            .pt(unit(self.page_inset()))
            .id("sidebar")
            .role(Role::Navigation)
            .aria_label("Pages")
            .child(brand);
        for (index, page) in Page::ALL.into_iter().enumerate() {
            let active = self.app.page == page;
            let item = if active {
                div()
                    .rounded(skin.round(9.))
                    .child(skin.selection().absolute().inset_0())
            } else {
                div().rounded(skin.round(9.))
            };
            let selected_ink = active.then(|| skin.selected_ink()).flatten();
            let ink = selected_ink.unwrap_or(p.ink);
            let count = self.app.background.available;
            let badge = page == Page::Updates && count > 0;
            let stacked = rail && badge;
            let size = if stacked { 16. } else { 20. };
            let icon = match selected_ink {
                Some(ink) => self.symbol(page.icon(), size, ink),
                None => self.icon(page.icon(), size, if active { p.accent } else { p.muted }),
            };
            let mut item = item
                .id(("nav", index))
                .relative()
                .flex()
                .flex_row()
                .items_center()
                .h(unit(40.))
                .gap(unit(12.))
                .cursor_pointer()
                .focusable()
                .tab_stop(true)
                .role(Role::Button)
                .debug_selector(|| page.name().to_owned())
                .aria_label(page.name())
                .aria_selected(active)
                .aria_keyshortcuts(settings_page::keys(&format!("Ctrl+{}", index + 1)))
                .when(!active, |d| d.hover(|d| d.bg(p.hover)))
                .focus_visible(|d| {
                    let d = d.border_2().border_color(selected_ink.unwrap_or(p.accent));
                    if rail {
                        d
                    } else {
                        d.px(gpui::px(12. * self.scale - 2.))
                    }
                })
                .when(rail, |d| d.justify_center())
                .when(stacked, |d| d.flex_col().gap(unit(2.)))
                .when(!rail, |d| d.px(unit(12.)))
                .child(icon)
                .when(!rail, |d| {
                    d.child(
                        label(page.name())
                            .text_color(ink)
                            .flex_1()
                            .truncate()
                            .when(active, |d| d.font_weight(FontWeight::SEMIBOLD)),
                    )
                })
                .on_click(cx.listener(move |view, _, _, cx| {
                    navigate(&mut view.app, page);
                    view.changed(cx);
                }));
            if stacked {
                item = widgets::hint(item, skin, format!("Updates ({count})"));
            } else if rail {
                item = widgets::hint(item, skin, page.name());
            }
            if badge {
                let text = if stacked && count > 999 {
                    "999+".to_owned()
                } else {
                    count.to_string()
                };
                item = item.child(
                    self.badge(text)
                        .when(rail, |d| d.h(unit(16.)).px(unit(4.)).line_height(unit(14.))),
                );
            }
            bar = bar.child(item);
        }
        if self.width >= RAIL_BELOW {
            bar = bar.child(
                self.splitter("Resize sidebar", Splitter::Sidebar, cx)
                    .absolute()
                    .top_0()
                    .right(unit(-4.)),
            );
        }
        bar
    }

    fn showing_details(&self) -> bool {
        self.app.selected_row().is_some_and(|row| {
            self.app.page_open || (!row.is_package() && self.content_width() >= SPLIT_FROM)
        })
    }

    fn list_visible(&self) -> bool {
        self.app.opened.is_none()
            && self.app.page.lists()
            && (!self.showing_details() || self.content_width() >= SPLIT_FROM)
    }

    fn content(&mut self, window: &mut NativeWindow, cx: &mut Context<Self>) -> Div {
        let margin = self.margin();
        let gap = if self.height < 540. { 7. } else { 12. };
        let mut content = column()
            .flex_1()
            .h_full()
            .px(unit(margin))
            .py(unit(self.page_inset()))
            .gap(unit(gap))
            .child(self.header(cx));
        if self.app.opened.is_some() {
            return content.child(self.detail(true, window, cx));
        }
        match self.app.page {
            Page::Settings => return content.child(self.settings(window, cx)),
            Page::Search | Page::Installed => {
                let (field, name, hint, value) = if self.app.page == Page::Search {
                    (
                        Field::Search,
                        "Search apps and packages",
                        "Search packages",
                        self.app.query.clone(),
                    )
                } else {
                    (
                        Field::Filter,
                        "Filter installed packages",
                        "Filter packages",
                        self.app.filter.clone(),
                    )
                };
                content = content.child(
                    row()
                        .h(unit(38.))
                        .flex_shrink_0()
                        .child(self.field(field, name, hint, value, window, cx)),
                );
            }
            _ => {}
        }
        if self.app.opening {
            content = content.child(
                row()
                    .gap(unit(8.))
                    .child(self.icon("spinner", 18., self.skin.palette.accent))
                    .child(label("Opening…").flex_1())
                    .child(
                        Button::new("Cancel")
                            .for_job(&self.app, "cancel-opening")
                            .tooltip("Cancel opening the file or link")
                            .compact(true)
                            .show(self, cx, App::cancel),
                    ),
            );
        }
        if self.app.writing
            && !self.app.progress.label.is_empty()
            && !self.app.checking_updates
            && !self.app.drawer_open
        {
            content = content.child(self.progress_card(cx));
        }
        if let Some(banner) = self.notice_banner(window, cx) {
            content = content.child(banner);
        }
        let details = self.showing_details();
        let width = self.content_width();
        let narrow = width < SPLIT_FROM;
        let share = self.app.settings.details_width;
        let detail_width = if details && !narrow {
            (width
                * if share > 0. {
                    share.clamp(0.3, 0.65)
                } else {
                    0.44
                })
            .clamp(280., width - 280.)
        } else {
            0.
        };
        self.list_width = if detail_width > 0. {
            width - detail_width - 14.
        } else {
            width
        };
        let mut body = row().flex_1().min_h_0().items_stretch().overflow_hidden();
        let batch = header::BatchSelection::of(&self.app);
        if self.list_visible() {
            body = body.child(self.package_list(batch, window, cx));
        }
        if details {
            if !narrow {
                body = body.child(
                    self.splitter("Resize details", Splitter::Details, cx)
                        .mx(unit(3.)),
                );
            }
            body = body.child(
                self.detail(narrow, window, cx)
                    .when(!narrow, |d| d.flex_none().w(unit(detail_width))),
            );
        }
        content = content.child(body);
        if let Some(selection) = batch {
            content = content.child(self.batch_actions(selection, cx));
        }
        content
    }

    fn focus_requests(&mut self, window: &mut NativeWindow, cx: &mut Context<Self>) {
        // A control can disappear without a key press, for example when
        // a job finishes or a selected row scrolls out of a virtual list.
        // Keep shortcuts in the active page or dialog in that case too.
        self.focus_watch.get_or_insert_with(|| {
            cx.on_focus_lost(window, |view, window, cx| {
                if view.modal.is_some() {
                    view.modal_focus.focus(window, cx);
                } else if let Some(parent) = window.focus_lost_restore_target(cx) {
                    parent.focus(window, cx);
                } else {
                    view.focus.focus(window, cx);
                }
            })
        });
        let dialog = Dialog::current(&self.app);
        if self.modal != dialog {
            if self.modal.is_none() {
                self.previous_focus = window.focused(cx);
            }
            self.modal = dialog;
            self.modal_started = std::time::Instant::now();
            self.modal_scroll = Default::default();
            self.confirmation_list.reset(0);
            self.app.ui.confirm_details_flipped = false;
            if let Some(open) = dialog {
                self.modal_focus.focus(window, cx);
                self.focused_field = open.initial_field();
            } else {
                self.previous_focus
                    .take()
                    .unwrap_or_else(|| self.focus.clone())
                    .focus(window, cx);
            }
        }
        if self.modal.is_some() {
            return;
        }
        let ui = &mut self.app.ui;
        if !ui.started {
            ui.started = true;
            ui.focus_search = self.app.page == Page::Search;
        }
        if std::mem::take(&mut ui.focus_search) {
            self.focused_field = Some(Field::Search);
            ui.focus_list = false;
        } else if std::mem::take(&mut ui.focus_filter) {
            self.focused_field = Some(Field::Filter);
            ui.focus_list = false;
        } else if std::mem::take(&mut ui.focus_list) && self.list_visible() {
            self.list_focus.focus(window, cx);
        }
        if window.focused(cx).is_none()
            || (self.list_focus.is_focused(window) && !self.list_visible())
        {
            self.focus.focus(window, cx);
        }
    }
}

// Mouse dispatch, including file drops and accessibility clicks, can use
// the previous frame after Quit. Register before the page so pointer grabs
// and overlays that hide the root hitbox cannot bypass this check.
fn closing_guard(view: gpui::Entity<Window>) -> impl IntoElement {
    fn capture<E: gpui::MouseEvent>(window: &mut NativeWindow, view: gpui::Entity<Window>) {
        window.on_mouse_event(move |_: &E, phase, window, cx| {
            if phase.capture() && view.read(cx).app.shutting_down() {
                cx.stop_propagation();
                window.prevent_default();
            }
        });
    }

    gpui::canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            capture::<MouseDownEvent>(window, view.clone());
            capture::<MouseMoveEvent>(window, view.clone());
            capture::<MouseUpEvent>(window, view);
        },
    )
    .absolute()
    .size_full()
}

impl Render for Window {
    fn render(&mut self, window: &mut NativeWindow, cx: &mut Context<Self>) -> impl IntoElement {
        self.prepare(window);
        let p = self.skin.palette;
        let native_linux = frame::native_linux(window);
        let root = div()
            .id("pkgdeck")
            .size_full()
            .overflow_hidden()
            .track_focus(&self.focus)
            .text_size(unit(14.))
            .line_height(unit(20.))
            .text_color(p.ink)
            .font_family(theme::font_family(self.skin.scheme))
            .when(self.app.window_visible, |root| {
                root.on_action(|_: &MinimizeWindow, window, _| window.minimize_window())
                    .on_action(|_: &MaximizeWindow, window, _| window.zoom_window())
            })
            .on_action(cx.listener(|view, _: &CloseWindow, _, cx| view.close(cx)));
        // Keep the native window and current status visible until the
        // worker's final reply, without offering actions that cannot run.
        if self.app.shutting_down() {
            self.focus.focus(window, cx);
            let message = "Closing PkgDeck…";
            let body = column()
                .size_full()
                .items_center()
                .justify_center()
                .bg(self.skin.palette.canvas)
                .p(unit(24.))
                .gap(unit(10.))
                .text_center()
                .child(self.icon("spinner", 24., self.skin.palette.accent))
                .child(
                    label(message)
                        .id("closing-status")
                        .role(Role::Status)
                        .aria_label(message),
                )
                .child(self.muted(self.app.ctl.status().to_string()));
            return root.child(frame::wrap(
                body.into_any_element(),
                self.skin,
                self.sidebar_width * self.scale,
                window,
                native_linux,
                None,
                None,
            ));
        }
        if let Some(Drag::Scroll(thumb)) = &mut self.drag {
            thumb.repeat(window);
        }
        self.app.refresh_items();
        self.fields_in_use.clear();
        let stored = self
            .app
            .settings
            .sidebar_width
            .clamp(self.rail_width(), SIDEBAR_MAX);
        let rail = self.width < RAIL_BELOW || stored < RAIL_SNAP;
        self.sidebar_width = if rail {
            self.rail_width()
        } else {
            stored.max(SIDEBAR_FLOOR)
        };
        self.focus_requests(window, cx);
        // Follow focus changes once, so deliberate wheel and Page Down
        // scrolling remain independent of the last keyboard selection.
        let focus = window.focused(cx).map(|handle| handle.downgrade());
        if focus != self.last_focus {
            self.last_focus = focus;
            window.dispatch_action(Box::<RevealFocus>::default(), cx);
        }
        let mut body = row()
            .relative()
            .size_full()
            .items_stretch()
            .overflow_hidden()
            .bg(p.canvas);
        let backdrop = if self.skin.scheme.style == crate::settings::Style::Glass {
            if crate::backdrop::can_blur() {
                body = body.bg(p.canvas.opacity(0.74));
            }
            self.wallpaper.as_ref().map(|wallpaper| {
                img(wallpaper.clone())
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .into_any_element()
            })
        } else {
            None
        };
        let mut content = self.content(window, cx);
        if !self.app.reduce_motion() {
            if let Some(remaining) = enter_remaining(self.app.page_changed.elapsed()) {
                content = content
                    .relative()
                    .top(unit(6. * remaining))
                    .opacity(1. - 0.25 * remaining);
                window.request_animation_frame();
            }
        }
        body = body.child(self.sidebar(rail, cx)).child(content);
        if let Some(toasts) = self.toasts(window, cx) {
            body = body.child(toasts);
        }
        // Keep the page's identity across dialog transitions. GPUI stores
        // the invoking button's focus handle under this element path.
        let page = body.id("page");
        let body = if let Some(dialog) = self.modal {
            // A hit-test veil alone still allows screen readers to focus or
            // activate a covered button. Hide the entire page subtree.
            let page = page
                .role(Role::Group)
                .a11y_synthetic_children(|tree| tree.parent_node().set_hidden());
            self.rendering_overlay = true;
            let overlay = self.overlay(dialog, window, cx);
            self.rendering_overlay = false;
            div()
                .relative()
                .size_full()
                .overflow_hidden()
                .child(page)
                .child(overlay)
                .into_any_element()
        } else {
            page.into_any_element()
        };
        let title_splitter = (self.width >= RAIL_BELOW
            && self.modal.is_none()
            && frame::seamless_title_bar(self.skin.scheme.style))
        .then(|| self.resize_handle("Resize sidebar in title bar", Splitter::Sidebar, cx));
        self.inputs
            .retain(|key, _| self.fields_in_use.contains(key));
        self.smoke_frame(window);
        root.child(closing_guard(cx.entity()))
            .capture_key_down(cx.listener(Self::key_down))
            .capture_key_up(cx.listener(Self::guard_input))
            .capture_action(cx.listener(Self::guard_input::<input::Edit>))
            // Leave Return to the enclosing form first. GPUI sends any
            // remaining key to the input handler as a line break.
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "enter"
                    && view
                        .inputs
                        .values()
                        .any(|input| input.focus_handle(cx).is_focused(window))
                {
                    cx.stop_propagation();
                    window.prevent_default();
                }
            }))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|view, _, _, cx| {
                    if view.modal.is_none() {
                        view.back();
                        view.changed(cx);
                    }
                }),
            )
            .on_drop(cx.listener(|view, paths: &ExternalPaths, _, cx| {
                if view.modal.is_none() {
                    if let [path] = paths.0.as_slice() {
                        if !path.as_os_str().is_empty() {
                            view.app.open_file(path);
                            view.changed(cx);
                        }
                    }
                }
            }))
            .child(frame::wrap(
                body,
                self.skin,
                self.sidebar_width * self.scale,
                window,
                native_linux,
                backdrop,
                title_splitter,
            ))
    }
}
