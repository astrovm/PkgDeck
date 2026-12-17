//! The active modal owns keyboard and pointer input. Long confirmation
//! lists are rendered lazily, with the approval buttons outside the list.
use super::{settings_page::keys, widgets::*, window::Window};
use crate::{
    app::App,
    model::{self, Page},
};
use gpui::{
    div, list, prelude::*, px, ClipboardItem, Div, FontWeight, Hsla, MouseButton, Role, Toggled,
    Window as NativeWindow,
};
use serde_json::json;
use std::collections::HashSet;

#[derive(Clone, Debug, Default)]
pub struct AddRepo {
    pub name: String,
    pub url: String,
    pub user: bool,
}

fn link_valid(text: &str) -> bool {
    let rest = text.strip_prefix("flatpak+").unwrap_or(text);
    rest.strip_prefix("https://")
        .is_some_and(|tail| !tail.is_empty() && !tail.chars().any(char::is_whitespace))
}

fn name_valid(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}
fn repo_url_valid(url: &str) -> bool {
    url.strip_prefix("https://").is_some_and(|rest| {
        rest.len() > ".flatpakrepo".len()
            && rest.ends_with(".flatpakrepo")
            && !rest.chars().any(char::is_whitespace)
    })
}

fn reason(app: &App, failure: &model::Failure) -> String {
    failure
        .detail
        .clone()
        .filter(|detail| !detail.is_empty())
        .unwrap_or_else(|| app.failure_reason(&failure.source))
}

pub fn open_picker(app: &mut App) {
    app.c().check_sources();
    app.react();
    app.ui.picker_search.clear();
    app.ui.picker_duplicates = app.duplicates_only;
    app.ui.picker_focus = true;
    app.ui.picker_open = true;
}

/// The sources `page` shows that the picker can tick.
fn picker_sources(app: &App, page: Page) -> HashSet<String> {
    app.effective_sources(page)
        .into_iter()
        .filter(|id| app.usable(id, page))
        .collect()
}

/// Puts the picker's choices to use as soon as one changes.
fn apply_picker(app: &mut App, page: Page) {
    if page == Page::Installed && app.duplicates_only != app.ui.picker_duplicates {
        app.duplicates_only = app.ui.picker_duplicates;
        app.invalidate();
    }
    // Duplicates are found among the loaded rows: only a change of
    // sources needs a reload.
    if app.ui.picker_draft != picker_sources(app, page) {
        app.set_page_sources(page, app.ui.picker_draft.clone());
    }
}

/// Shows every source again, and every package on Installed.
pub fn clear_filter(app: &mut App) {
    let page = app.page;
    app.ui.picker_duplicates = false;
    if page == Page::Installed && app.duplicates_only {
        app.duplicates_only = false;
        app.invalidate();
    }
    // A choice can name every source, or sources since turned off. The
    // open picker ticks them all again on its next frame.
    if app.page_sources.remove(&page).is_some() {
        app.reload(false, false);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Dialog {
    Confirm,
    Link,
    Repositories,
    AddRepo,
    Checks,
    Setup,
    Screenshot,
    Picker,
    Activity,
}

impl Dialog {
    pub(super) fn current(app: &App) -> Option<Self> {
        let ui = &app.ui;
        if app.confirm_open && app.confirmation.is_some() {
            Some(Self::Confirm)
        } else if ui.screenshot.is_some() {
            Some(Self::Screenshot)
        } else if ui.setup_open {
            Some(Self::Setup)
        } else if ui.add_repo.is_some() {
            Some(Self::AddRepo)
        } else if ui.repos_open {
            Some(Self::Repositories)
        } else if ui.open_dialog {
            Some(Self::Link)
        } else if ui.checks_open {
            Some(Self::Checks)
        } else if ui.picker_open {
            Some(Self::Picker)
        } else if app.drawer_open {
            Some(Self::Activity)
        } else {
            None
        }
    }
    pub(super) fn initial_field(self) -> Option<Field> {
        match self {
            Self::Picker => Some(Field::Picker),
            Self::Link => Some(Field::Link),
            Self::AddRepo => Some(Field::RepoName),
            _ => None,
        }
    }
    fn dismiss(self, app: &mut App) {
        match self {
            Self::Confirm => app.confirm(false),
            Self::Link => app.ui.open_dialog = false,
            Self::Repositories => app.ui.repos_open = false,
            Self::AddRepo => app.ui.add_repo = None,
            Self::Checks => app.ui.checks_open = false,
            Self::Setup => app.ui.setup_open = false,
            Self::Screenshot => app.ui.screenshot = None,
            Self::Picker => app.ui.picker_open = false,
            Self::Activity => app.drawer_open = false,
        }
    }
}

fn preview(app: &mut App) {
    let link = app.ui.open_link.trim().to_owned();
    if link_valid(&link) {
        app.ui.open_dialog = false;
        app.open_input(&link);
    }
}

fn approval_key(verb: &str) -> Option<char> {
    verb.chars()
        .map(|c| c.to_ascii_lowercase())
        .find(|c| c.is_ascii_alphabetic() && *c != 'c')
}

impl Window {
    fn scroll_dialog(&self, dialog: Dialog, key: &str) -> bool {
        let body = &self.modal_scroll;
        let mut offset = body.offset();
        let bottom = -body.max_offset().y;
        let height = body.bounds().size.height;
        let list = match dialog {
            Dialog::Activity if !self.app.activity.is_empty() => Some((&self.activity_list, 66.)),
            Dialog::Confirm
                if self.app.confirmation.as_ref().is_some_and(|data| {
                    data.has_details() && data.short() != self.app.ui.confirm_details_flipped
                }) =>
            {
                Some((&self.confirmation_list, 38.))
            }
            _ => None,
        };
        let scroll_body = dialog != Dialog::Activity && bottom < px(0.);
        if !scroll_body && list.is_none() {
            return false;
        }

        // Home and End move both scroll areas in a single keystroke.
        if matches!(key, "home" | "end") {
            if scroll_body {
                offset.y = if key == "home" { px(0.) } else { bottom };
                body.set_offset(offset);
            }
            if let Some((list, _)) = list {
                if key == "home" {
                    list.scroll_to(gpui::ListOffset::default());
                } else {
                    list.scroll_to_end();
                }
            }
            return true;
        }

        // The review list ends the body. Reveal it before scrolling its rows,
        // then return to the summary once the first row is back at the top.
        let rows = list.filter(|(list, _)| {
            !scroll_body
                || (offset.y == bottom
                    && (matches!(key, "down" | "pagedown")
                        || list.scroll_px_offset_for_scrollbar().y.round() < px(0.)))
        });
        let (line, viewport) = if let Some((list, row_height)) = rows {
            let mut viewport = list.viewport_bounds().size.height;
            if scroll_body {
                viewport = viewport.min(height);
            }
            (row_height, viewport)
        } else {
            (32., height)
        };
        let distance = match key {
            "down" => px(line * self.scale),
            "up" => -px(line * self.scale),
            "pagedown" => viewport * 0.9,
            "pageup" => viewport * -0.9,
            _ => return false,
        };
        if let Some((list, _)) = rows {
            list.scroll_by(distance);
        } else {
            offset.y = (offset.y - distance).clamp(bottom, px(0.));
            body.set_offset(offset);
        }
        true
    }

    pub(super) fn dialog_key(
        &mut self,
        dialog: Dialog,
        key: &str,
        command: bool,
        alt: bool,
        link_focused: bool,
    ) -> bool {
        if key == "escape" || (dialog == Dialog::Activity && command && key == "j") {
            dialog.dismiss(&mut self.app);
            return true;
        }
        if !command && !alt && self.scroll_dialog(dialog, key) {
            return true;
        }
        let app = &mut self.app;
        match dialog {
            Dialog::Confirm => {
                if alt && key == "c" {
                    app.confirm(false);
                    return true;
                }
                let shortcut = app
                    .confirmation
                    .as_ref()
                    .and_then(|c| approval_key(&c.verb()));
                if (command && key == "enter")
                    || (alt && key.len() == 1 && shortcut.is_some_and(|c| key.starts_with(c)))
                {
                    app.confirm(true);
                    return true;
                }
            }
            Dialog::Link
                if link_focused && key == "enter" && link_valid(app.ui.open_link.trim()) =>
            {
                preview(app);
                return true;
            }
            _ => {}
        }
        false
    }

    pub(super) fn overlay(
        &mut self,
        dialog: Dialog,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.skin.palette;
        let mut remaining = 0.;
        if !self.app.reduce_motion() {
            if let Some(progress) = enter_remaining(self.modal_started.elapsed()) {
                remaining = progress;
                window.request_animation_frame();
            }
        }
        let veil = if dialog == Dialog::Picker {
            0.
        } else if p.dark {
            0.5
        } else {
            0.28
        };
        let radius = super::frame::content_radius(self.skin, window);
        let layer = div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .size_full()
            .items_center()
            .justify_center()
            .track_focus(&self.modal_focus)
            .tab_group()
            .occlude()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_bl(radius)
                    .rounded_br(radius)
                    .bg(Hsla::black().opacity(veil * (1. - remaining)))
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |view, _, window, cx| {
                            cx.stop_propagation();
                            window.prevent_default();
                            dialog.dismiss(&mut view.app);
                            view.changed(cx);
                        }),
                    ),
            );
        // A non-tabbable marker gives reverse Tab an anchor after the last
        // control. The group itself is before the first control.
        let end = div().absolute().track_focus(&self.modal_end);
        let (name, width, (body, footer)) = match dialog {
            Dialog::Activity => {
                return layer
                    .child(
                        self.activity_drawer(window, cx)
                            .rounded_br(radius)
                            .relative()
                            .left(unit(remaining * 28.))
                            .opacity(1. - remaining * 0.25)
                            .occlude(),
                    )
                    .child(end);
            }
            Dialog::Confirm => (
                "Confirm changes".to_owned(),
                600.,
                self.confirmation(window, cx),
            ),
            Dialog::Link => (
                "Install from a file or link".into(),
                480.,
                self.link(window, cx),
            ),
            Dialog::Repositories => ("Repositories".into(), 850., self.repositories(cx)),
            Dialog::AddRepo => (
                "Add Flatpak repository".into(),
                480.,
                self.add_repo(window, cx),
            ),
            Dialog::Checks => ("Source checks".into(), 620., self.checks(window, cx)),
            Dialog::Setup => ("Set up PkgDeck".into(), 560., self.setup_choices(cx)),
            Dialog::Screenshot => {
                let (uri, caption) = self.app.ui.screenshot.clone().unwrap_or_default();
                let name = if caption.is_empty() {
                    "Screenshot".into()
                } else {
                    caption.clone()
                };
                let image = self
                    .picture(&uri, "package", caption)
                    .w_full()
                    .h(unit((self.height - 180.).clamp(90., 680.)));
                (name, 1040., (image, None))
            }
            Dialog::Picker => ("Filter sources".into(), 340., self.picker(window, cx)),
        };
        let picker = dialog == Dialog::Picker;
        let width = f32::min(width, self.width - 32.);
        let pad = if picker || width < 430. { 12. } else { 20. };
        let mut card = self
            .skin
            .panel()
            .id(format!("dialog-{dialog:?}"))
            .occlude()
            .role(Role::Dialog)
            .a11y_synthetic_children(|tree| tree.parent_node().set_modal())
            .aria_label(name.clone())
            .relative()
            .top(unit(remaining * 6.))
            .opacity(1. - remaining * 0.25)
            .flex()
            .flex_col()
            .bg(p.surface)
            .p(unit(pad))
            .gap(unit(12.))
            .shadow_lg()
            .w(unit(width))
            .max_h(unit(
                (self.height - if picker { 140. } else { 90. }).max(195.),
            ))
            .overflow_hidden();
        if !picker {
            card = card.child(
                row()
                    .gap(unit(6.))
                    .flex_shrink_0()
                    .child(title(name).flex_1().line_clamp(2))
                    .child(
                        Button::new("Close")
                            .plain(true)
                            .icon_only(true)
                            .icon("cancel")
                            .compact(true)
                            .show(self, cx, move |app| dialog.dismiss(app)),
                    ),
            );
        }
        card = card
            .child(
                div()
                    .id("modal-scroll")
                    .min_h_0()
                    .overflow_y_scroll()
                    .follow_focus(&self.modal_scroll)
                    .child(body),
            )
            .when_some(footer, |d, buttons| d.child(buttons.flex_shrink_0()));
        layer
            .when(picker, |d| {
                d.items_end()
                    .justify_start()
                    .pt(unit(68.))
                    .pr(unit(self.margin()))
            })
            .child(card)
            .child(end)
    }

    fn scope(
        &self,
        caption: &'static str,
        system: bool,
        cx: &mut Context<Self>,
        change: fn(&mut App, bool),
    ) -> Div {
        let mut choices = row().gap(unit(6.)).child(self.muted(caption).flex_1());
        for (text, value) in [("User", false), ("System", true)] {
            let active = value == system;
            choices = choices.child(
                Button::new(text)
                    .selected(active)
                    .compact(true)
                    .show(self, cx, move |app| {
                        if !active {
                            change(app, value);
                        }
                    })
                    .role(Role::RadioButton)
                    .aria_toggled(if active {
                        Toggled::True
                    } else {
                        Toggled::False
                    }),
            );
        }
        choices
    }

    fn confirmation(&self, window: &NativeWindow, cx: &mut Context<Self>) -> (Div, Option<Div>) {
        let app = &self.app;
        let Some(data) = &app.confirmation else {
            return (div(), None);
        };
        let mut body = column().gap(unit(10.));
        if !data.flatpak_scope.is_empty() {
            body = body.child(self.scope(
                "Install for",
                data.flatpak_scope == "system",
                cx,
                App::choose_opened_flatpak_scope,
            ));
        }
        let text = app.confirmation_text();
        let summary = [data.summary.as_str(), data.body.as_str(), &text]
            .into_iter()
            .find(|t| !t.is_empty())
            .unwrap_or_default();
        let (first, rest) = summary.split_once('\n').unwrap_or((summary, ""));
        body = body.child(
            row()
                .gap(unit(12.))
                .rounded(self.skin.round(10.))
                .bg(self.skin.palette.canvas)
                .p(unit(12.))
                .when_some(data.icon.as_ref(), |d, uri| {
                    d.child(self.picture(uri, "package", "Package").size(unit(44.)))
                })
                .child(
                    column()
                        .flex_1()
                        .gap(unit(4.))
                        .child(label(first.to_owned()).font_weight(FontWeight::SEMIBOLD))
                        .when(!rest.is_empty(), |d| d.child(self.muted(rest.to_owned()))),
                ),
        );
        if data.has_details() {
            let details = data.short() != app.ui.confirm_details_flipped;
            body = body.child(
                row().child(
                    Button::new(if details {
                        "Hide details"
                    } else {
                        "Show details"
                    })
                    .id("confirmation-details-toggle")
                    .icon(if details { "up" } else { "down" })
                    .compact(true)
                    .plain(true)
                    .show(self, cx, |app| {
                        app.ui.confirm_details_flipped = !app.ui.confirm_details_flipped
                    })
                    .aria_expanded(details),
                ),
            );
            if details {
                let lines = confirmation_lines(data);
                let count = lines.len();
                let height = ((count as f32) * 38.
                    + if data.details.is_empty() { 0. } else { 86. })
                .clamp(72., (self.height * 0.4).clamp(72., 260.));
                let state = &self.confirmation_list;
                if state.item_count() != count {
                    state.reset_with_uniform_height(count, px(38. * self.scale));
                }
                let rows = list(
                    state.clone(),
                    cx.processor(move |view, index, window, cx| {
                        lines
                            .get(index)
                            .and_then(|line| view.confirmation_line(line, window, cx))
                            .map(|d| d.id(("line", index)))
                            .map_or_else(|| div().into_any_element(), IntoElement::into_any_element)
                    }),
                )
                .size_full()
                .pr(unit(self.scrollbar_width()));
                body = body.child(
                    self.skin
                        .panel()
                        .h(unit(height))
                        .flex()
                        .flex_col()
                        .flex_shrink_0()
                        .child(
                            self.scrolling_list(state.clone(), rows, 38., window, cx)
                                .follow_list_focus(state),
                        ),
                );
            }
        }
        let buttons = footer()
            .child(Button::new("Cancel").answer(self, cx, false))
            .child(
                Button::new(data.verb())
                    .primary(true)
                    .danger(data.removes())
                    .tooltip(keys("Ctrl+Enter"))
                    .answer(self, cx, true),
            );
        (body, Some(buttons))
    }

    fn confirmation_line(
        &self,
        line: &Line,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let data = self.app.confirmation.as_ref()?;
        let p = self.skin.palette;
        let mut outer = column().w_full().px(unit(10.)).py(unit(4.)).gap(unit(3.));
        match line {
            Line::Group(name, n, first) => {
                let icon = &data.items.get(*first)?.icon_name;
                outer = outer.child(
                    row()
                        .gap(unit(7.))
                        .child(self.icon(icon, 16., p.muted))
                        .child(label(name.clone()).font_weight(FontWeight::SEMIBOLD))
                        .child(self.muted(format!("· {n}"))),
                );
            }
            Line::Text => {
                outer = outer.child(
                    super::text::selectable(
                        "confirm-details",
                        data.details.trim().to_owned(),
                        self.skin,
                        window,
                        cx,
                    )
                    .focus_target()
                    .text_color(p.muted)
                    .text_size(unit(13.))
                    .font_family("monospace"),
                )
            }
            Line::Item(index) => {
                let item = data.items.get(*index)?;
                let mut main = row().gap(unit(6.));
                if let Some(uri) = &item.icon {
                    main = main.child(
                        self.picture(uri, "package", item.title.clone())
                            .size(unit(24.)),
                    );
                } else if item.group.is_empty() && !item.icon_name.is_empty() {
                    main = main.child(self.icon(&item.icon_name, 17., p.muted));
                } else if !item.group.is_empty() {
                    outer = outer.pl(unit(32.));
                }
                main = main.child(label(item.title.clone()).flex_1().truncate());
                let version = |value: &str| self.muted(value.to_owned()).font_family("monospace");
                match (item.from.as_deref(), item.to.as_deref()) {
                    (Some(from), Some(to)) if from != to => {
                        main = main
                            .child(version(from).id("from-version"))
                            .child(self.muted("→"))
                            .child(version(to).text_color(p.accent))
                    }
                    (Some(_), Some(to)) => {
                        main = main
                            .child(version(to).text_color(p.accent))
                            .child(self.muted("new build"))
                    }
                    (Some(v), None) | (None, Some(v)) => main = main.child(version(v)),
                    (None, None) => {}
                }
                outer = outer.child(main.when_some(item.size.as_ref(), |d, size| {
                    d.child(self.muted(size.clone()))
                }));
                if !item.note.is_empty() {
                    outer = outer.child(self.muted(item.note.clone()));
                }
                if !item.preview.trim().is_empty() {
                    outer = outer.child(
                        super::text::selectable(
                            format!("confirm-preview-{index}"),
                            item.preview.trim().to_owned(),
                            self.skin,
                            window,
                            cx,
                        )
                        .focus_target()
                        .text_color(p.muted)
                        .text_size(unit(13.))
                        .font_family("monospace"),
                    );
                }
            }
        }
        Some(outer)
    }

    fn link(&mut self, window: &mut NativeWindow, cx: &mut Context<Self>) -> (Div, Option<Div>) {
        let text = self.app.ui.open_link.clone();
        let valid = link_valid(text.trim());
        let form = row().h(unit(38.)).child(self.field(
            Field::Link,
            "Paste an HTTPS link",
            "Paste an HTTPS link",
            text,
            window,
            cx,
        ));
        let actions = footer()
            .child(
                Button::new("Choose file…")
                    .icon("package")
                    .show(self, cx, |app| {
                        app.ui.open_dialog = false;
                        let patterns = model::file_patterns(&app.catalog);
                        let dialog = rfd::FileDialog::new().set_title("Open installation file");
                        let dialog = if patterns.is_empty() {
                            dialog
                        } else {
                            dialog.add_filter("Packages and sources", &patterns)
                        };
                        if let Some(path) = dialog.pick_file() {
                            app.open_file(&path);
                        }
                    }),
            )
            .child(
                Button::new("Preview link")
                    .primary(true)
                    .enabled(valid)
                    .show(self, cx, preview),
            );
        (form, Some(actions))
    }

    fn repositories(&self, cx: &mut Context<Self>) -> (Div, Option<Div>) {
        let app = &self.app;
        let repos = &app.repositories;
        let features = &repos.features;
        let mut buttons = footer();
        if features.flatpak_system || features.flatpak_user {
            buttons = buttons.child(
                Button::new("Add Flatpak repository")
                    .icon("add")
                    .compact(true)
                    .enabled(!app.busy)
                    .show(self, cx, |app| {
                        app.ui.add_repo = Some(AddRepo {
                            user: !app.repositories.features.flatpak_system,
                            ..Default::default()
                        })
                    }),
            );
        }
        if features.apt_editor {
            buttons=buttons.child(Button::new("Edit APT sources").compact(true).enabled(!app.busy)
                .show(self,cx,|app|app.change_repository(json!({"backend":"apt","name":"sources","scope":"system","action":"open_editor"}))));
        }
        buttons = buttons.child(
            Button::new("Reload")
                .compact(true)
                .icon_only(true)
                .icon("refresh")
                .enabled(!app.busy)
                .show(self, cx, |app| {
                    app.c().load_repositories();
                    app.react();
                }),
        );
        let wide = self.width > 690.;
        let mut grid = column().gap(unit(8.));
        for (line, chunk) in repos
            .repositories
            .chunks(if wide { 2 } else { 1 })
            .enumerate()
        {
            let mut pair = row().items_stretch().gap(unit(8.));
            for (col, repo) in chunk.iter().enumerate() {
                let index = line * 2 + col;
                let flatpak = repo.backend == "flatpak"
                    && if repo.scope == "system" {
                        features.flatpak_system
                    } else {
                        features.flatpak_user
                    };
                let editable = repo.backend == "fwupd" || flatpak;
                let target = json!({"backend":repo.backend,"name":repo.name,"scope":repo.scope});
                let enabled_target = target.clone();
                let name = if repo.title.is_empty() {
                    &repo.name
                } else {
                    &repo.title
                };
                let scope = if repo.scope == "system" {
                    "System"
                } else {
                    "User"
                };
                let mut card = self
                    .skin
                    .panel()
                    .id(("repo", index))
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .flex_1()
                    .p(unit(8.))
                    .gap(unit(5.))
                    .child(
                        row()
                            .gap(unit(6.))
                            .child(self.checkbox(
                                ("enabled", index),
                                "Enabled",
                                repo.enabled,
                                editable && !app.busy,
                                cx,
                                move |app, value| {
                                    let mut change = enabled_target.clone();
                                    change["action"] = json!("set_enabled");
                                    change["enabled"] = json!(value);
                                    app.change_repository(change);
                                },
                            ))
                            .child(
                                column()
                                    .flex_1()
                                    .child(
                                        label(name.clone())
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .truncate(),
                                    )
                                    .child(self.muted(format!(
                                        "{}, {scope}",
                                        model::source_name(&repo.backend)
                                    ))),
                            ),
                    );
                if !repo.url.is_empty() && !name.contains(&repo.url) {
                    card = card.child(hint(
                        self.muted(repo.url.clone())
                            .id(("address", index))
                            .truncate(),
                        self.skin,
                        repo.url.clone(),
                    ));
                }
                let mut actions = row().gap(unit(4.));
                if let Some(priority) = repo.priority {
                    actions = actions.child(self.muted(format!("Priority {priority}")).flex_1());
                    for (icon, tip, delta, ok) in [
                        ("up", "Raise priority", 1, priority < 9999),
                        ("down", "Lower priority", -1, priority > 0),
                    ] {
                        let mut change = target.clone();
                        change["action"] = json!("set_priority");
                        change["priority"] = json!(priority + delta);
                        actions = actions.child(
                            Button::new(tip)
                                .icon(icon)
                                .icon_only(true)
                                .compact(true)
                                .enabled(ok && !app.busy && flatpak)
                                .show(self, cx, move |app| app.change_repository(change.clone())),
                        );
                    }
                }
                if flatpak {
                    let mut change = target;
                    change["action"] = json!("remove");
                    actions = actions.child(
                        Button::new("Remove repository")
                            .danger(true)
                            .icon("remove")
                            .icon_only(true)
                            .plain(true)
                            .compact(true)
                            .enabled(!app.busy)
                            .show(self, cx, move |app| app.change_repository(change.clone())),
                    );
                }
                pair =
                    pair.child(card.when(flatpak || repo.priority.is_some(), |d| d.child(actions)));
            }
            grid = grid.child(pair);
        }
        grid = grid.children(
            repos
                .errors
                .iter()
                .enumerate()
                .map(|(i, e)| self.muted(e.clone()).id(("repo-error", i))),
        );
        if app.busy {
            grid = grid.child(
                row()
                    .gap(unit(8.))
                    .child(self.icon("spinner", 14., self.skin.palette.accent))
                    .child(self.muted(app.ctl.status().to_string())),
            );
        }
        (grid, Some(buttons))
    }

    fn add_repo(
        &mut self,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) -> (Div, Option<Div>) {
        let draft = self.app.ui.add_repo.clone().unwrap_or_default();
        let name_ok = name_valid(&draft.name);
        let url_ok = repo_url_valid(&draft.url);
        let p = self.skin.palette;
        let mut form = column()
            .gap(unit(8.))
            .child(self.muted("Name"))
            .child(row().h(unit(38.)).child(self.field(
                Field::RepoName,
                "Name",
                "flathub",
                &draft.name,
                window,
                cx,
            )))
            .when(!draft.name.is_empty() && !name_ok, |d| {
                d.child(
                    self.muted(
                        "Letters, numbers, dots, underscores and dashes. Can't start with a dash.",
                    )
                    .text_color(p.danger),
                )
            })
            .child(self.muted("Address"))
            .child(row().h(unit(38.)).child(self.field(
                Field::RepoUrl,
                "Address",
                "https://…/repository.flatpakrepo",
                &draft.url,
                window,
                cx,
            )))
            .when(!draft.url.is_empty() && !url_ok, |d| {
                d.child(
                    self.muted("Enter an HTTPS .flatpakrepo URL.")
                        .text_color(p.danger),
                )
            });
        let features = &self.app.repositories.features;
        if features.flatpak_system && features.flatpak_user {
            form = form.child(self.scope("For", !draft.user, cx, |app, system| {
                if let Some(repo) = &mut app.ui.add_repo {
                    repo.user = !system;
                }
            }));
        }
        let buttons=footer().child(Button::new("Cancel").show(self,cx,|app|app.ui.add_repo=None))
            .child(Button::new("Add").primary(true).enabled(name_ok&&url_ok&&!self.app.busy)
                .show(self,cx,|app|{
                    let Some(repo)=app.ui.add_repo.as_ref() else{return};
                    if !name_valid(&repo.name)||!repo_url_valid(&repo.url){return;}
                    let change=json!({"backend":"flatpak","name":repo.name,"scope":if repo.user{"user"}else{"system"},"action":"add","url":repo.url});
                    app.ui.add_repo=None;
                    app.change_repository(change);
                }));
        (form, Some(buttons))
    }

    fn checks(&self, window: &mut NativeWindow, cx: &mut Context<Self>) -> (Div, Option<Div>) {
        let app = &self.app;
        let p = self.skin.palette;
        let mut body = column().gap(unit(12.));
        let mut text = format!("View: {}\nState: {}\n", app.page.name(), app.report.phase);
        for (index, failure) in app.read_failures().iter().enumerate() {
            let dirty = app.page == Page::Search && app.search_due.is_some();
            let source = failure.source.clone();
            let mut actions = row()
                .gap(unit(8.))
                .flex_wrap()
                .child(
                    label(model::source_name(&source).to_owned())
                        .flex_1()
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    Button::new("Retry")
                        .id(("retry", index))
                        .compact(true)
                        .enabled(!app.busy && failure.kind != "unsupported" && !dirty)
                        .show(self, cx, move |app| {
                            app.ui.checks_open = false;
                            app.retry_source(&source);
                        }),
                );
            if failure.kind != "partial" && app.can_turn_off(&failure.source) {
                let source = failure.source.clone();
                actions = actions.child(
                    Button::new("Turn off")
                        .id(("turn-off", index))
                        .plain(true)
                        .compact(true)
                        .show(self, cx, move |app| {
                            app.ui.checks_open = false;
                            app.set_source_enabled(&source, false);
                        }),
                );
            }
            let why = reason(app, failure);
            for line in why.lines() {
                text.push_str(&format!("{} ({}): {line}\n", failure.source, failure.kind));
            }
            let mut item = column()
                .id(("source-check", index))
                .gap(unit(6.))
                .child(actions)
                .child(self.muted(why));
            if let Some(hint) = failure.hint.as_deref().filter(|h| !h.is_empty()) {
                text.push_str(&format!("  Hint: {hint}\n"));
                let mut guide = column()
                    .gap(unit(6.))
                    .rounded(self.skin.round(8.))
                    .bg(p.canvas)
                    .px(unit(10.))
                    .py(unit(8.))
                    .child(
                        label(hint.to_owned())
                            .text_size(unit(13.))
                            .line_height(unit(18.)),
                    );
                if let Some(command) = failure.command.as_deref().filter(|c| !c.is_empty()) {
                    text.push_str(&format!("  Command: {command}\n"));
                    let copied = command.to_owned();
                    guide = guide.child(
                        row()
                            .gap(unit(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .rounded(self.skin.round(6.))
                                    .bg(p.surface)
                                    .px(unit(8.))
                                    .py(unit(4.))
                                    .child(
                                        label(command.to_owned())
                                            .font_family("monospace")
                                            .text_size(unit(12.)),
                                    ),
                            )
                            .child(
                                Button::new("Copy command")
                                    .id(("copy-command", index))
                                    .compact(true)
                                    .on(self, cx, move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copied.clone(),
                                        ));
                                    }),
                            ),
                    );
                }
                item = item.child(guide);
            }
            if let Some(output) = failure.output.as_deref().filter(|o| !o.trim().is_empty()) {
                text.push_str(&format!("  Output:\n{output}\n"));
                let expanded = app.ui.checks_expanded.contains(&failure.source);
                let toggle_key = failure.source.clone();
                item = item.child(
                    row().child(
                        Button::new(if expanded {
                            "Hide output"
                        } else {
                            "Show output"
                        })
                        .id(("check-output-toggle", index))
                        .icon(if expanded { "up" } else { "down" })
                        .compact(true)
                        .plain(true)
                        .show(self, cx, move |app| {
                            if !app.ui.checks_expanded.remove(&toggle_key) {
                                app.ui.checks_expanded.insert(toggle_key.clone());
                            }
                        })
                        .aria_expanded(expanded),
                    ),
                );
                if expanded {
                    item = item.child(
                        div()
                            .rounded(self.skin.round(8.))
                            .bg(p.canvas)
                            .p(unit(8.))
                            .child(
                                super::text::selectable(
                                    format!("check-output-{index}"),
                                    output.trim().to_owned(),
                                    self.skin,
                                    window,
                                    cx,
                                )
                                .focus_target()
                                .text_color(p.muted)
                                .text_size(unit(12.))
                                .font_family("monospace"),
                            ),
                    );
                }
            }
            body = body.child(item);
        }
        let buttons =
            footer().child(
                Button::new("Copy diagnostics").on(self, cx, move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                }),
            );
        (body, Some(buttons))
    }

    fn setup_choices(&mut self, cx: &mut Context<Self>) -> (Div, Option<Div>) {
        let mut choices = column().gap(unit(8.));
        if self.app.platform.tray_available() {
            choices = choices.child(self.login_row(cx));
        }
        let enabled =
            self.app.settings.auto_update || !self.app.settings.system_approval.is_empty();
        choices = choices
            .child(self.auto_update_row(cx))
            .child(self.password_row(enabled, cx))
            .child(self.auto_clean_row(cx));
        let done = footer().child(
            Button::new("Done")
                .primary(true)
                .show(self, cx, |app| app.ui.setup_open = false),
        );
        (choices, Some(done))
    }

    fn picker(&mut self, window: &mut NativeWindow, cx: &mut Context<Self>) -> (Div, Option<Div>) {
        let page = self.app.page;
        self.app.ui.picker_draft = picker_sources(&self.app, page);
        if self.app.catalog.is_empty() {
            return (
                row()
                    .gap(unit(8.))
                    .child(self.icon("spinner", 14., self.skin.palette.accent))
                    .child(self.muted("Checking sources…")),
                None,
            );
        }
        if std::mem::take(&mut self.app.ui.picker_focus) {
            self.focused_field = Some(Field::Picker);
        }
        let search = self.app.ui.picker_search.clone();
        let field = self.field(
            Field::Picker,
            "Find a source",
            "Find a source",
            &search,
            window,
            cx,
        );
        let mut body = column()
            .gap(unit(4.))
            .child(row().h(unit(38.)).child(field));
        let app = &self.app;
        if page == Page::Installed
            && (app.duplicates_only || app.rows.iter().any(|row| !row.same_app_from.is_empty()))
        {
            body = body.child(self.picker_row(
                "duplicates",
                "Only duplicates",
                app.ui.picker_duplicates,
                true,
                cx,
            ));
        }
        let search = search.trim().to_lowercase();
        let enabled = if page == Page::Clean {
            app.enabled_cleanup_sources()
        } else {
            app.enabled_sources()
        };
        let mut available = std::collections::HashMap::<_, Vec<String>>::new();
        let mut unavailable = vec![];
        for id in model::all_sources(&app.catalog) {
            if !search.is_empty()
                && !format!("{} {id}", model::source_name(&id))
                    .to_lowercase()
                    .contains(&search)
            {
                continue;
            }
            if !app.available(&id) {
                unavailable.push(id);
            } else {
                available.entry(model::category(&id)).or_default().push(id);
            }
        }
        let hidden = unavailable.len();
        let sections = model::CATEGORIES
            .into_iter()
            .map(|name| (name, available.remove(name).unwrap_or_default()))
            .chain(
                app.ui
                    .picker_unavailable
                    .then_some(("Unavailable", unavailable)),
            );
        let mut sources = column().gap(unit(2.));
        for (name, ids) in sections {
            if ids.is_empty() {
                continue;
            }
            sources = sources.child(
                self.muted(name.to_owned())
                    .id(format!("category-{name}"))
                    .font_weight(FontWeight::SEMIBOLD)
                    .mt(unit(6.))
                    .px(unit(6.)),
            );
            for id in ids {
                let usable = app.usable(&id, page) && enabled.contains(&id);
                let checked = app.ui.picker_draft.contains(&id);
                let last = checked && app.ui.picker_draft.len() == 1;
                let name = model::source_name(&id);
                let item = self.picker_row(&id, name, checked, usable && !last, cx);
                if usable {
                    sources = sources.child(item);
                } else {
                    let reason = if !app.available(&id) {
                        model::catalog_entry(&app.catalog, &id).summary
                    } else if !enabled.contains(&id) {
                        "Turned off in Settings".into()
                    } else {
                        "Not supported in this view".into()
                    };
                    sources = sources.child(hint(item, self.skin, reason.clone())).child(
                        self.muted(reason)
                            .id(format!("reason-{id}"))
                            .pl(unit(58.))
                            .text_size(unit(12.)),
                    );
                }
            }
        }
        let scroll = window.use_keyed_state("picker-scroll", cx, |_, _| gpui::ScrollHandle::new());
        body = body.child(
            div()
                .id("picker-choices")
                .follow_focus(scroll.read(cx))
                .overflow_y_scroll()
                .max_h(unit((self.height * 0.6).min(440.)))
                .child(sources),
        );
        let footer = (hidden > 0 || app.ui.picker_unavailable).then(|| {
            let text = if app.ui.picker_unavailable {
                "Hide unavailable".to_owned()
            } else {
                format!("Show unavailable ({hidden})")
            };
            row().child(
                Button::new(text)
                    .plain(true)
                    .compact(true)
                    .show(self, cx, |app| {
                        app.ui.picker_unavailable = !app.ui.picker_unavailable
                    }),
            )
        });
        (body, footer)
    }

    fn picker_row(
        &self,
        id: &str,
        name: &str,
        checked: bool,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let p = self.skin.palette;
        let id = id.to_owned();
        row()
            .id(format!("source-{id}"))
            .debug_selector(|| name.to_owned())
            .role(Role::CheckBox)
            .aria_label(name.to_owned())
            .aria_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            })
            .h(unit(34.))
            .gap(unit(9.))
            .px(unit(7.))
            .flex_shrink_0()
            .rounded(self.skin.round(7.))
            .when(!enabled, |d| {
                d.a11y_synthetic_children(|tree| tree.parent_node().set_disabled())
                    .when(!checked, |d| d.opacity(0.6))
            })
            .child(
                row()
                    .size(unit(17.))
                    .justify_center()
                    .rounded(self.skin.round(4.))
                    .border_1()
                    .border_color(p.strong_line)
                    .when(checked, |d| {
                        d.bg(p.accent).border_color(p.accent).child(self.icon(
                            "installed",
                            14.,
                            p.accent_ink,
                        ))
                    }),
            )
            .child(self.icon(&id, 17., p.muted))
            .child(label(name.to_owned()).truncate())
            .when(enabled, |d| {
                d.cursor_pointer()
                    .keyboard_control()
                    .hover(|d| d.bg(p.hover))
                    .focus_visible(|d| d.border_1().border_color(p.accent))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let app = &mut view.app;
                        let page = app.page;
                        app.ui.picker_draft = picker_sources(app, page);
                        if id == "duplicates" {
                            app.ui.picker_duplicates = !app.ui.picker_duplicates;
                        } else if app.ui.picker_draft.contains(&id) {
                            if app.ui.picker_draft.len() <= 1 {
                                return;
                            }
                            app.ui.picker_draft.remove(&id);
                        } else {
                            app.ui.picker_draft.insert(id.clone());
                        }
                        apply_picker(app, page);
                        view.changed(cx);
                    }))
            })
    }
}

fn footer() -> Div {
    row().flex_wrap().justify_end().gap(unit(8.))
}

#[derive(Debug, PartialEq)]
enum Line {
    Group(String, usize, usize),
    Item(usize),
    Text,
}

fn confirmation_lines(data: &model::Confirmation) -> Vec<Line> {
    let mut groups: Vec<(&str, Vec<usize>)> = vec![];
    for (index, item) in data.items.iter().enumerate() {
        if let Some((_, rows)) = groups.iter_mut().find(|(name, _)| *name == item.group) {
            rows.push(index);
        } else {
            groups.push((&item.group, vec![index]));
        }
    }
    let mut lines = Vec::with_capacity(data.items.len() + groups.len() + 1);
    for (group, rows) in groups {
        if !group.is_empty() {
            lines.push(Line::Group(group.to_owned(), rows.len(), rows[0]));
        }
        lines.extend(rows.into_iter().map(Line::Item));
    }
    if !data.details.trim().is_empty() {
        lines.push(Line::Text);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_and_names_are_checked() {
        assert!(link_valid(
            "https://dl.flathub.org/repo/appstream/org.gimp.GIMP.flatpakref"
        ));
        assert!(link_valid("flatpak+https://example.org/app"));
        assert!(!link_valid("http://example.org"));
        assert!(!link_valid("https://"));
        assert!(!link_valid("https://exa mple.org"));
        assert!(!link_valid(""));
        assert!(name_valid("flathub"));
        assert!(name_valid("_my.repo-1"));
        assert!(!name_valid("-bad"));
        assert!(!name_valid(""));
        assert!(!name_valid("ñandú"));
        assert!(repo_url_valid(
            "https://dl.flathub.org/repo/flathub.flatpakrepo"
        ));
        assert!(!repo_url_valid("https://.flatpakrepo"));
        assert!(!repo_url_valid("http://x/y.flatpakrepo"));
        assert!(!repo_url_valid("https://x/y.flatpakref"));
    }

    #[test]
    fn approval_does_not_share_the_cancel_key() {
        assert_eq!(approval_key("Clean"), Some('l'));
        assert_eq!(approval_key("Install"), Some('i'));
        assert_eq!(approval_key("C"), None);
    }

    #[test]
    fn each_review_item_keeps_its_own_group_and_the_original_row_index() {
        let data = model::Confirmation {
            items: ["APT", "", "Flatpak", "APT"]
                .map(|name| model::ConfirmItem {
                    group: name.to_owned(),
                    ..Default::default()
                })
                .to_vec(),
            details: "   notes\n".into(),
            ..Default::default()
        };
        assert_eq!(
            confirmation_lines(&data),
            vec![
                Line::Group("APT".into(), 2, 0),
                Line::Item(0),
                Line::Item(3),
                Line::Item(1),
                Line::Group("Flatpak".into(), 1, 2),
                Line::Item(2),
                Line::Text
            ]
        );
    }
}

#[cfg(test)]
#[path = "dialogs/tests.rs"]
mod interactions;
