//! Dialogs and the source picker: confirming a change, repositories,
//! adding a Flatpak repository, opening a file or link, source checks,
//! first-run setup and a screenshot up close.

use super::widgets::*;
use crate::{
    app::App,
    model::{self, Page, Tone},
    theme::{self, Palette},
};
use eframe::egui::{
    self, pos2, vec2, Color32, Id, Key, Modifiers, Rect, Response, Sense, Stroke, Ui, Vec2,
};
use serde_json::json;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Default)]
pub struct AddRepo {
    pub name: String,
    pub url: String,
    pub user: bool,
}

/// A captioned **User** / **System** choice. `system` is what's chosen now,
/// and it answers whether the other one, when pressed, means System.
fn scope_buttons(ui: &mut egui::Ui, caption: &str, system: bool) -> Option<bool> {
    let mut chosen = None;
    ui.horizontal(|ui| {
        let palette = Palette::current(ui.ctx());
        ui.label(egui::RichText::new(caption).color(palette.muted));
        for (label, value) in SCOPE_CHOICES {
            let current = system == value;
            let look = if current {
                Look::Soft(Tone::Accent)
            } else {
                Look::Secondary
            };
            let response = Button::new(look, label).small().show(ui);
            // Color alone doesn't tell a screen reader which one is chosen.
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), current, label)
            });
            if response.clicked() && !current {
                chosen = Some(value);
            }
        }
    });
    chosen
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    confirm(app, ctx);
    open_link(app, ctx);
    repositories(app, ctx);
    add_repository(app, ctx);
    source_checks(app, ctx);
    setup(app, ctx);
    screenshot(app, ctx);
}

/// What a dialog shows: `current` while it's open, then the last of it, so it
/// fades out with what it said instead of going blank.
fn held<T>(ctx: &egui::Context, id: &str, current: Option<T>) -> T
where
    T: Clone + Default + Send + Sync + 'static,
{
    let key = Id::unique((id, "held"));
    match current {
        Some(value) => {
            ctx.data_mut(|data| data.insert_temp(key, value.clone()));
            value
        }
        None => ctx.data(|data| data.get_temp(key)).unwrap_or_default(),
    }
}

/// A modal card that fades and grows in. Returns false when it should
/// close (Esc or a click outside).
fn modal(
    ctx: &egui::Context,
    id: &str,
    open: bool,
    width: f32,
    content: impl FnOnce(&mut Ui),
) -> bool {
    let palette = Palette::current(ctx);
    let shown = ease(ctx, Id::unique((id, "shown")), open, REVEAL);
    if shown <= 0.0 {
        return open;
    }
    let screen = ctx.content_rect();
    let width = width.min(screen.width() - 32.0);
    let backdrop = dim(if palette.dark { 130 } else { 70 }, shown);
    let card = card(&palette)
        .inner_margin(egui::Margin::same(22))
        .shadow(egui::epaint::Shadow {
            offset: [0, 10],
            blur: 40,
            spread: 0,
            color: Color32::from_black_alpha(if palette.dark { 120 } else { 45 }),
        });
    // egui's own backdrop is square, so it would fill the see-through
    // corners of a rounded window. The page dims here instead, inside
    // them, under the card.
    let response = egui::Modal::new(Id::unique(id))
        .backdrop_color(Color32::TRANSPARENT)
        .frame(egui::Frame::NONE)
        .area(
            egui::Modal::default_area(Id::unique(id))
                .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, (1.0 - shown) * 12.0)),
        )
        .show(ctx, |ui| {
            ctx.layer_painter(ui.layer_id()).rect_filled(
                screen,
                super::frame::fit(ctx, screen),
                backdrop,
            );
            card.show(ui, |ui| {
                ui.multiply_opacity(shown);
                // Fading out, it still looks the same but it's already done:
                // a second click must not act on it again.
                if !open {
                    ui.disable();
                }
                ui.set_width(width - 44.0);
                ui.set_max_height(screen.height() - 80.0);
                content(ui);
            });
        });
    !(open && response.should_close())
}

fn title(ui: &mut Ui, text: &str) -> bool {
    let palette = Palette::current(ui.ctx());
    let mut close = false;
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(text)
                .font(theme::bold(19.0))
                .color(palette.ink),
        );
        right(ui, |ui| {
            close = icon_button(ui, "cancel", "Close (Esc)", palette.muted, true).clicked();
        });
    });
    ui.add_space(8.0);
    close
}

// ---------------------------------------------------------------------------

fn confirm(app: &mut App, ctx: &egui::Context) {
    let open = app.confirm_open && app.confirmation.is_some();
    let (data, text) = held(
        ctx,
        "confirm",
        app.confirmation
            .clone()
            .filter(|_| open)
            .map(|data| (data, app.confirmation_text())),
    );
    let mut answer: Option<bool> = None;
    let mut scope: Option<bool> = None;
    let mut flipped = app.ui.confirm_details_flipped;
    if open {
        let verb = data.verb();
        ctx.input_mut(|i| {
            if i.consume_key(Modifiers::COMMAND, Key::Enter) {
                answer = Some(true);
            }
            if i.consume_key(Modifiers::ALT, Key::C) {
                answer = Some(false);
            }
            if let Some(key) = verb
                .chars()
                .map(|c| c.to_ascii_uppercase())
                .find(|c| *c != 'C')
                .and_then(|c| Key::from_name(&c.to_string()))
            {
                if i.consume_key(Modifiers::ALT, key) {
                    answer = Some(true);
                }
            }
        });
    }
    let still = modal(ctx, "confirm", open, 600.0, |ui| {
        let palette = Palette::current(ui.ctx());
        if title(ui, "Confirm changes") {
            answer = Some(false);
        }
        if !data.flatpak_scope.is_empty() {
            let system = data.flatpak_scope == "system";
            if let Some(value) = scope_buttons(ui, "Install for", system) {
                scope = Some(value);
            }
            ui.add_space(6.0);
        }
        let summary = [data.summary.as_str(), data.body.as_str(), text.as_str()]
            .into_iter()
            .find(|t| !t.is_empty())
            .unwrap_or_default()
            .to_owned();
        let mut lines = summary.lines();
        egui::Frame::new()
            .fill(palette.selection)
            .corner_radius(theme::round(10))
            .inner_margin(egui::Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    if let Some(uri) = image_uri(data.icon.as_deref()) {
                        ui.add(
                            egui::Image::new(uri)
                                .fit_to_exact_size(Vec2::splat(44.0))
                                .corner_radius(theme::round(8)),
                        );
                    }
                    ui.vertical(|ui| {
                        if let Some(first) = lines.next() {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(first)
                                        .font(theme::bold(15.0))
                                        .color(palette.ink),
                                )
                                .wrap(),
                            );
                        }
                        let rest: Vec<&str> = lines.collect();
                        if !rest.is_empty() {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(rest.join("\n")).color(palette.muted),
                                )
                                .wrap(),
                            );
                        }
                    });
                });
            });
        if data.has_details() {
            ui.add_space(6.0);
            let details = data.short() != flipped;
            if Button::new(
                Look::Flat,
                if details {
                    "Hide details"
                } else {
                    "Show details"
                },
            )
            .small()
            .icon(if details { "up" } else { "down" })
            .show(ui)
            .clicked()
            {
                flipped = !flipped;
            }
            if details {
                egui::Frame::new()
                    .fill(palette.canvas)
                    .stroke(Stroke::new(1.0, palette.line))
                    .corner_radius(theme::round(8))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        super::scrollbar::vertical()
                            .max_height(260.0)
                            .show_viewport(ui, |ui, viewport| {
                                // Leave room for the scroll bar beside long versions.
                                ui.set_width(ui.available_width() - 14.0);
                                detail_list(ui, viewport, &data, &palette);
                            });
                    });
            }
        }
        ui.add_space(14.0);
        right(ui, |ui| {
            let verb = data.verb();
            let look = if data.removes() {
                Look::Solid(Tone::Danger)
            } else {
                Look::Primary
            };
            if Button::new(look, &verb)
                .min_width(96.0)
                .tooltip("Ctrl+Enter")
                .show(ui)
                .clicked()
            {
                answer = Some(true);
            }
            if Button::new(Look::Secondary, "Cancel")
                .min_width(96.0)
                .show(ui)
                .clicked()
            {
                answer = Some(false);
            }
        });
    });
    app.ui.confirm_details_flipped = flipped && open;
    if let Some(system) = scope {
        app.choose_opened_flatpak_scope(system);
    }
    if open && !still && answer.is_none() {
        answer = Some(false);
    }
    if let Some(approved) = answer {
        app.ui.confirm_details_flipped = false;
        app.confirm(approved);
    }
}

/// What a confirmation changes: rows grouped by source, each with its
/// version change and size, then any text that goes with them. An upgrade
/// can list hundreds, so only the lines in `viewport` are laid out.
fn detail_list(ui: &mut Ui, viewport: Rect, data: &model::Confirmation, palette: &Palette) {
    ui.spacing_mut().item_spacing.y = 3.0;
    let mut groups: Vec<(&str, Vec<&model::ConfirmItem>)> = Vec::new();
    for item in &data.items {
        match groups.iter_mut().find(|(name, _)| *name == item.group) {
            Some((_, rows)) => rows.push(item),
            None => groups.push((&item.group, vec![item])),
        }
    }
    // Each line with the room above it.
    let mut lines = Vec::new();
    for (index, (group, rows)) in groups.iter().enumerate() {
        let mut above = if index > 0 { 8.0 } else { 0.0 };
        if !group.is_empty() {
            lines.push((above, Line::Group(group, rows)));
            above = 2.0;
        }
        for item in rows {
            lines.push((above, Line::Item(item, !group.is_empty())));
            above = 0.0;
        }
    }
    let text = data.details.trim();
    if !text.is_empty() {
        let above = if data.items.is_empty() { 0.0 } else { 8.0 };
        lines.push((above, Line::Text(text)));
    }
    let key = ui.scope_id().with("detail-heights");
    let mut heights = ui
        .ctx()
        .data_mut(|d| d.get_temp::<HashMap<Id, f32>>(key))
        .unwrap_or_default();
    super::scrollbar::in_view(
        ui,
        viewport,
        lines.into_iter().enumerate(),
        &mut heights,
        |(index, (_, line))| match line {
            Line::Group(group, _) => Id::unique((index, "group", group)),
            Line::Item(item, _) => Id::unique((index, &item.title)),
            Line::Text(text) => Id::unique((index, text)),
        },
        |(_, (above, _))| above + 18.0,
        |ui, (_, (above, line))| {
            ui.add_space(above);
            match line {
                Line::Group(group, rows) => {
                    ui.horizontal(|ui| {
                        let (icon, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                        theme::paint_icon(ui.painter(), icon, &rows[0].icon_name, palette.muted);
                        ui.label(
                            egui::RichText::new(group)
                                .font(theme::bold(13.0))
                                .color(palette.ink),
                        );
                        ui.label(
                            egui::RichText::new(format!("· {}", rows.len()))
                                .font(theme::font(12.5))
                                .color(palette.muted),
                        );
                    });
                }
                Line::Item(item, grouped) => detail_row(ui, item, grouped, palette),
                Line::Text(text) => {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(text)
                                .font(theme::font(13.0))
                                .color(palette.muted),
                        )
                        .selectable(true),
                    );
                }
            }
        },
    );
    ui.ctx().data_mut(|d| d.insert_temp(key, heights));
}

/// One line of a confirmation's details.
enum Line<'a> {
    /// A source's heading, over its rows.
    Group(&'a str, &'a [&'a model::ConfirmItem]),
    /// A row, and whether it sits under a heading.
    Item(&'a model::ConfirmItem, bool),
    Text(&'a str),
}

fn detail_row(ui: &mut Ui, item: &model::ConfirmItem, grouped: bool, palette: &Palette) {
    egui::Sides::new().shrink_left().truncate().show(
        ui,
        |ui| {
            if grouped {
                ui.add_space(22.0);
            }
            if let Some(uri) = image_uri(item.icon.as_deref()) {
                ui.add(
                    egui::Image::new(uri)
                        .fit_to_exact_size(Vec2::splat(18.0))
                        .corner_radius(theme::round(4)),
                );
            } else if !grouped && !item.icon_name.is_empty() {
                let (icon, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                theme::paint_icon(ui.painter(), icon, &item.icon_name, palette.muted);
            }
            ui.add(
                egui::Label::new(egui::RichText::new(&item.title).color(palette.ink)).truncate(),
            );
        },
        |ui| {
            if let Some(size) = &item.size {
                ui.label(
                    egui::RichText::new(size)
                        .font(theme::font(12.5))
                        .color(palette.muted),
                );
            }
            match (item.from.as_deref(), item.to.as_deref()) {
                (Some(from), Some(to)) if from != to => {
                    ui.label(
                        egui::RichText::new(to)
                            .font(theme::mono(12.5))
                            .color(palette.accent),
                    );
                    ui.label(
                        egui::RichText::new("→")
                            .font(theme::mono(12.5))
                            .color(palette.muted),
                    );
                    ui.label(
                        egui::RichText::new(from)
                            .font(theme::mono(12.5))
                            .color(palette.muted),
                    );
                }
                // The source rebuilt the same version, as Flathub does.
                (Some(_), Some(to)) => {
                    ui.label(
                        egui::RichText::new("new build")
                            .font(theme::font(12.5))
                            .color(palette.muted),
                    );
                    ui.label(
                        egui::RichText::new(to)
                            .font(theme::mono(12.5))
                            .color(palette.accent),
                    );
                }
                (_, Some(version)) | (Some(version), None) => {
                    ui.label(
                        egui::RichText::new(version)
                            .font(theme::mono(12.5))
                            .color(palette.muted),
                    );
                }
                (None, None) => {}
            }
        },
    );
    let indent = if grouped { 22 } else { 0 };
    let beside = |ui: &mut Ui, label: egui::Label| {
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: indent,
                ..Default::default()
            })
            .show(ui, |ui| ui.add(label.wrap()));
    };
    if !item.note.is_empty() {
        let note = egui::RichText::new(&item.note)
            .font(theme::font(12.5))
            .color(palette.muted);
        beside(ui, egui::Label::new(note));
    }
    if !item.preview.trim().is_empty() {
        let preview = egui::RichText::new(item.preview.trim())
            .font(theme::mono(12.0))
            .color(palette.muted);
        beside(ui, egui::Label::new(preview).selectable(true));
        ui.add_space(4.0);
    }
}

// ---------------------------------------------------------------------------

fn link_valid(text: &str) -> bool {
    let rest = text.strip_prefix("flatpak+").unwrap_or(text);
    rest.strip_prefix("https://")
        .is_some_and(|tail| !tail.is_empty() && !tail.chars().any(char::is_whitespace))
}

struct InstallFileFilter<'a> {
    label: &'static str,
    patterns: &'a [&'static str],
}

fn open_link(app: &mut App, ctx: &egui::Context) {
    open_link_with(app, ctx, |title, filter| {
        let dialog = rfd::FileDialog::new().set_title(title);
        let dialog = match filter {
            Some(filter) => dialog.add_filter(filter.label, filter.patterns),
            None => dialog,
        };
        dialog.pick_file()
    });
}

fn open_link_with(
    app: &mut App,
    ctx: &egui::Context,
    pick_file: impl FnOnce(&'static str, Option<InstallFileFilter<'_>>) -> Option<std::path::PathBuf>,
) {
    let open = app.ui.open_dialog;
    let mut close = false;
    let mut choose_file = false;
    let mut preview = false;
    let still = modal(ctx, "open-link", open, 480.0, |ui| {
        if title(ui, "Install from a file or link") {
            close = true;
        }
        let field = Field::new(
            &mut app.ui.open_link,
            "Paste an HTTPS link",
            Id::unique("open-link-field"),
        )
        .icon("external")
        .show(ui);
        if open && field.response.enabled() && !app.ui.open_link_focused {
            field.response.request_focus();
            app.ui.open_link_focused = true;
        }
        let valid = link_valid(app.ui.open_link.trim());
        preview = field.submitted && valid;
        ui.add_space(14.0);
        right(ui, |ui| {
            if Button::new(Look::Primary, "Preview link")
                .enabled(valid)
                .show(ui)
                .clicked()
            {
                preview = true;
            }
            if Button::new(Look::Secondary, "Choose file…")
                .icon("package")
                .show(ui)
                .clicked()
            {
                choose_file = true;
            }
        });
    });
    if open && (!still || close) {
        app.ui.open_dialog = false;
    }
    if preview {
        app.ui.open_dialog = false;
        let link = app.ui.open_link.trim().to_owned();
        app.open_input(&link);
    }
    if choose_file {
        app.ui.open_dialog = false;
        let patterns = model::file_patterns(&app.catalog);
        let filter = (!patterns.is_empty()).then_some(InstallFileFilter {
            label: "Packages and sources",
            patterns: &patterns,
        });
        if let Some(path) = pick_file("Open installation file", filter) {
            app.open_file(&path);
        }
    }
    if !app.ui.open_dialog {
        app.ui.open_link_focused = false;
    }
}

// ---------------------------------------------------------------------------

fn repositories(app: &mut App, ctx: &egui::Context) {
    let open = app.ui.repos_open;
    let repos = app.repositories.clone();
    let mut close = false;
    let mut changes: Vec<serde_json::Value> = vec![];
    let mut add = false;
    let mut reload = false;
    let still = modal(ctx, "repositories", open, 850.0, |ui| {
        let palette = Palette::current(ui.ctx());
        if title(ui, "Repositories") {
            close = true;
        }
        ui.horizontal(|ui| {
            let features = &repos.features;
            if (features.flatpak_user || features.flatpak_system)
                && Button::new(Look::Soft(Tone::Accent), "Add Flatpak repository").icon("add").enabled(!app.busy).small().show(ui).clicked()
            {
                add = true;
            }
            if features.apt_editor && Button::new(Look::Secondary, "Edit APT sources").enabled(!app.busy).small().show(ui).clicked() {
                changes.push(json!({"backend": "apt", "name": "sources", "scope": "system", "action": "open_editor"}));
            }
            right(ui, |ui| {
                if icon_button(ui, "refresh", "Reload", palette.muted, !app.busy).clicked() {
                    reload = true;
                }
                if app.busy {
                    spinner(ui, 16.0, palette.accent);
                }
            });
        });
        ui.add_space(8.0);
        super::scrollbar::vertical().max_height(ui.ctx().content_rect().height() * 0.62).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let columns = if ui.available_width() >= 620.0 { 2 } else { 1 };
            let width = (ui.available_width() - 10.0 * (columns - 1) as f32) / columns as f32;
            for chunk in repos.repositories.chunks(columns) {
                ui.horizontal_top(|ui| {
                    for repo in chunk {
                        egui::Frame::new()
                            .fill(palette.canvas)
                            .corner_radius(theme::round(10))
                            .inner_margin(egui::Margin::same(12))
                            .show(ui, |ui| {
                                // The card stacks its lines: the row's
                                // left-to-right layout would set them side
                                // by side and widen the dialog.
                                ui.set_width(width - 24.0);
                                ui.vertical(|ui| {
                                    let flatpak_editable = repo.backend == "flatpak" && if repo.scope == "system" { repos.features.flatpak_system } else { repos.features.flatpak_user };
                                    let editable = repo.backend == "fwupd" || flatpak_editable;
                                    let target = json!({"backend": repo.backend, "name": repo.name, "scope": repo.scope});
                                    ui.horizontal(|ui| {
                                        let tick = tickbox(ui, repo.enabled, editable && !app.busy, "Enabled");
                                        if tick.clicked() {
                                            let mut change = target.clone();
                                            change["action"] = json!("set_enabled");
                                            change["enabled"] = json!(!repo.enabled);
                                            changes.push(change);
                                        }
                                        ui.vertical(|ui| {
                                            let name = if repo.title.is_empty() { &repo.name } else { &repo.title };
                                            ui.add(egui::Label::new(egui::RichText::new(name).font(theme::bold(14.0)).color(palette.ink)).truncate());
                                            let scope = if repo.scope == "system" { "System" } else { "User" };
                                            ui.label(egui::RichText::new(format!("{}, {scope}", model::source_name(&repo.backend))).font(theme::font(12.5)).color(palette.muted));
                                            if !repo.url.is_empty() && !name.contains(&repo.url) {
                                                ui.add(egui::Label::new(egui::RichText::new(&repo.url).font(theme::font(12.0)).color(palette.muted)).truncate());
                                            }
                                        });
                                    });
                                    if repo.priority.is_some() || flatpak_editable { ui.horizontal(|ui| {
                                        if let Some(priority) = repo.priority {
                                            ui.label(egui::RichText::new(format!("Priority {priority}")).font(theme::font(12.5)).color(palette.muted));
                                            if flatpak_editable {
                                                for (icon, tip, delta, ok) in [("up", "Raise priority", 1, priority < 9999), ("down", "Lower priority", -1, priority > 0)] {
                                                    if icon_button(ui, icon, tip, palette.muted, ok && !app.busy).clicked() {
                                                        let mut change = target.clone();
                                                        change["action"] = json!("set_priority");
                                                        change["priority"] = json!(priority + delta);
                                                        changes.push(change);
                                                    }
                                                }
                                            }
                                        }
                                        if flatpak_editable && icon_button(ui, "remove", "Remove repository", palette.danger, !app.busy).clicked() {
                                            let mut change = target.clone();
                                            change["action"] = json!("remove");
                                            changes.push(change);
                                        }
                                    }); }
                                });
                            });
                    }
                });
                ui.add_space(6.0);
            }
        });
        for error in &repos.errors {
            ui.label(egui::RichText::new(error).color(palette.muted));
        }
        let status = app.ctl.status().to_string();
        if app.busy && !status.is_empty() {
            ui.label(egui::RichText::new(status).color(palette.muted));
        }
    });
    if open && (!still || close) {
        app.ui.repos_open = false;
    }
    if reload {
        app.c().load_repositories();
        app.react();
    }
    if add {
        app.ui.add_repo = Some(AddRepo {
            user: !repos.features.flatpak_system,
            ..AddRepo::default()
        });
    }
    for change in changes {
        app.change_repository(change);
    }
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

fn add_repository(app: &mut App, ctx: &egui::Context) {
    let open = app.ui.add_repo.is_some();
    let features = app.repositories.features.clone();
    let mut draft = held(ctx, "add-repository", app.ui.add_repo.clone());
    let mut close = false;
    let mut submit = false;
    let still = modal(ctx, "add-repository", open, 480.0, |ui| {
        let palette = Palette::current(ui.ctx());
        if title(ui, "Add Flatpak repository") {
            close = true;
        }
        ui.label(egui::RichText::new("Name").color(palette.muted));
        Field::new(&mut draft.name, "flathub", Id::unique("repo-name")).show(ui);
        let name_ok = name_valid(&draft.name);
        if !draft.name.is_empty() && !name_ok {
            ui.label(
                egui::RichText::new(
                    "Letters, numbers, dots, dashes or underscores. Can't start with a dash.",
                )
                .color(palette.danger),
            );
        }
        ui.label(egui::RichText::new("Address").color(palette.muted));
        Field::new(
            &mut draft.url,
            "https://…/repository.flatpakrepo",
            Id::unique("repo-url"),
        )
        .show(ui);
        let url_ok = repo_url_valid(&draft.url);
        if !draft.url.is_empty() && !url_ok {
            ui.label(egui::RichText::new("Enter an HTTPS .flatpakrepo URL.").color(palette.danger));
        }
        if features.flatpak_user && features.flatpak_system {
            if let Some(system) = scope_buttons(ui, "For", !draft.user) {
                draft.user = !system;
            }
        }
        ui.add_space(12.0);
        right(ui, |ui| {
            if Button::new(Look::Primary, "Add")
                .enabled(name_ok && url_ok)
                .show(ui)
                .clicked()
            {
                submit = true;
            }
            if Button::new(Look::Secondary, "Cancel").show(ui).clicked() {
                close = true;
            }
        });
    });
    if open {
        app.ui.add_repo = Some(draft.clone());
    }
    if open && (!still || close) {
        app.ui.add_repo = None;
    }
    if submit {
        app.ui.add_repo = None;
        app.change_repository(json!({
            "backend": "flatpak",
            "name": draft.name,
            "scope": if draft.user { "user" } else { "system" },
            "action": "add",
            "url": draft.url,
        }));
    }
}

// ---------------------------------------------------------------------------

/// Why a source failed: every reason it gave, one per line.
fn reason(app: &App, failure: &model::Failure) -> String {
    failure
        .detail
        .clone()
        .filter(|detail| !detail.is_empty())
        .unwrap_or_else(|| app.failure_reason(&failure.source))
}

fn source_checks(app: &mut App, ctx: &egui::Context) {
    let open = app.ui.checks_open;
    let failures = app.read_failures();
    let mut close = false;
    let mut retry: Option<String> = None;
    let mut turn_off: Option<String> = None;
    let still = modal(ctx, "source-checks", open, 620.0, |ui| {
        let palette = Palette::current(ui.ctx());
        if title(ui, "Source checks") {
            close = true;
        }
        super::scrollbar::vertical()
            .max_height(420.0)
            .show(ui, |ui| {
                for failure in &failures {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(model::source_name(&failure.source))
                                .font(theme::bold(14.5))
                                .color(palette.ink),
                        );
                        right(ui, |ui| {
                            let dirty = app.page == Page::Search && app.search_due.is_some();
                            if Button::new(Look::Soft(Tone::Accent), "Retry")
                                .small()
                                .enabled(!app.busy && failure.kind != "unsupported" && !dirty)
                                .show(ui)
                                .clicked()
                            {
                                retry = Some(failure.source.clone());
                            }
                            if failure.kind != "partial"
                                && app.can_turn_off(&failure.source)
                                && Button::new(Look::Flat, "Turn off")
                                    .small()
                                    .show(ui)
                                    .clicked()
                            {
                                turn_off = Some(failure.source.clone());
                            }
                        });
                    });
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(reason(app, failure)).color(palette.muted),
                        )
                        .wrap(),
                    );
                    ui.add_space(10.0);
                }
            });
        right(ui, |ui| {
            if Button::new(Look::Secondary, "Copy diagnostics")
                .show(ui)
                .clicked()
            {
                let mut text = format!("View: {}\nState: {}\n", app.page.name(), app.report.phase);
                for failure in &failures {
                    for line in reason(app, failure).lines() {
                        text.push_str(&format!("{} ({}): {line}\n", failure.source, failure.kind));
                    }
                }
                ui.ctx().copy_text(text);
            }
        });
    });
    if open && (!still || close) {
        app.ui.checks_open = false;
    }
    if let Some(source) = retry {
        app.ui.checks_open = false;
        app.retry_source(&source);
    }
    if let Some(source) = turn_off {
        app.ui.checks_open = false;
        app.set_source_enabled(&source, false);
    }
}

/// Shown once, the first time the window opens: what PkgDeck can do on its
/// own. Each switch applies right away, as in Settings.
fn setup(app: &mut App, ctx: &egui::Context) {
    use super::settings_page::{auto_clean_row, auto_update_row, login_row, password_row};
    let open = app.ui.setup_open;
    let mut close = false;
    let still = modal(ctx, "setup", open, 560.0, |ui| {
        if title(ui, "Set up PkgDeck") {
            close = true;
        }
        ui.spacing_mut().item_spacing.y = 10.0;
        if app.platform.tray_available() {
            login_row(app, ui);
        }
        auto_update_row(app, ui);
        // Only matters with automatic updates; still there to turn off.
        let approved = !app.settings.system_approval.is_empty();
        password_row(app, ui, app.settings.auto_update || approved);
        auto_clean_row(app, ui);
        ui.add_space(6.0);
        right(ui, |ui| {
            if Button::new(Look::Primary, "Done")
                .min_width(96.0)
                .show(ui)
                .clicked()
            {
                close = true;
            }
        });
    });
    if open && (!still || close) {
        app.ui.setup_open = false;
    }
}

fn screenshot(app: &mut App, ctx: &egui::Context) {
    let open = app.ui.screenshot.is_some();
    let (url, caption) = held(ctx, "screenshot", app.ui.screenshot.clone());
    let mut close = false;
    let screen = ctx.content_rect();
    let still = modal(ctx, "screenshot", open, 1040.0, |ui| {
        let palette = Palette::current(ui.ctx());
        if title(
            ui,
            if caption.is_empty() {
                "Screenshot"
            } else {
                &caption
            },
        ) {
            close = true;
        }
        let max = vec2(ui.available_width(), (screen.height() - 160.0).min(680.0));
        let image = egui::Image::new(url.clone())
            .max_size(max)
            .corner_radius(theme::round(8));
        match image.load_for_size(ui.ctx(), max) {
            Ok(egui::load::TexturePoll::Ready { .. }) => {
                ui.vertical_centered(|ui| {
                    ui.add(image);
                });
            }
            Ok(_) => {
                ui.vertical_centered(|ui| {
                    ui.add_space(max.y / 2.0 - 20.0);
                    spinner(ui, 28.0, palette.accent);
                    ui.add_space(max.y / 2.0 - 20.0);
                });
            }
            Err(_) => {
                ui.label(egui::RichText::new("Screenshot unavailable").color(palette.muted));
            }
        }
    });
    if open && (!still || close) {
        app.ui.screenshot = None;
    }
}

// ---------------------------------------------------------------------------
// The source picker

pub fn open_picker(app: &mut App) {
    app.c().check_sources();
    app.react();
    app.ui.picker_search.clear();
    app.ui.picker_duplicates = app.duplicates_only;
    app.ui.picker_focus = true;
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

/// Where a picker line's name starts: after the tick and the mark.
const PICKER_TEXT_INSET: f32 = 62.0;

/// A picker line: tick, mark and name, all one click target. True when
/// clicked.
fn picker_row(
    ui: &mut Ui,
    palette: &Palette,
    id: &str,
    name: &str,
    checked: bool,
    enabled: bool,
    mark: impl FnOnce(&mut Ui, Rect, Color32),
) -> bool {
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), 30.0),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, checked, name));
    if enabled && response.hovered() {
        ui.painter()
            .rect_filled(rect, theme::round(6), palette.hover);
    }
    let tick = Rect::from_center_size(pos2(rect.left() + 13.0, rect.center().y), Vec2::splat(22.0));
    paint_tick(
        ui,
        tick,
        Id::unique(("picker-tick", id)),
        checked,
        enabled,
        response.hovered(),
    );
    let ink = if enabled { palette.ink } else { palette.muted };
    let icon = Rect::from_center_size(pos2(rect.left() + 42.0, rect.center().y), Vec2::splat(18.0));
    mark(ui, icon, ink);
    ui.painter().text(
        pos2(rect.left() + PICKER_TEXT_INSET, rect.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        egui::TextStyle::Body.resolve(ui.style()),
        ink,
    );
    let clicked = enabled && response.clicked();
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    clicked
}

pub fn source_picker(app: &mut App, ui: &mut Ui, button: &Response) {
    let ctx = ui.ctx().clone();
    let shown = ease(&ctx, Id::unique("picker-shown"), app.ui.picker_open, REVEAL);
    if shown <= 0.0 {
        return;
    }
    let palette = Palette::current(&ctx);
    let page = app.page;
    // Sources come and go while it's open, and Ctrl+F opens it on any
    // page, so the ticks follow the page instead of being kept. Only
    // sources it can tick are in it.
    app.ui.picker_draft = picker_sources(app, page);
    let width = 340.0f32.min(ctx.content_rect().width() - 24.0);
    let pos = egui::pos2(
        button.rect.right() - width,
        button.rect.bottom() + 6.0 - (1.0 - shown) * 6.0,
    );
    let mut changed = false;
    let area = egui::Area::new(Id::unique("source-picker"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(&ctx, |ui| {
            ui.multiply_opacity(shown);
            card(&palette)
                .shadow(egui::epaint::Shadow {
                    offset: [0, 8],
                    blur: 28,
                    spread: 0,
                    color: Color32::from_black_alpha(if palette.dark { 110 } else { 40 }),
                })
                .inner_margin(egui::Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(width - 28.0);
                    if app.catalog.is_empty() {
                        ui.horizontal(|ui| {
                            spinner(ui, 16.0, palette.accent);
                            ui.label(egui::RichText::new("Checking sources…").color(palette.muted));
                        });
                        return;
                    }
                    let field = Field::new(
                        &mut app.ui.picker_search,
                        "Find a source",
                        Id::unique("picker-search"),
                    )
                    .icon("search")
                    .show(ui);
                    if std::mem::take(&mut app.ui.picker_focus) {
                        field.response.request_focus();
                    }
                    ui.add_space(6.0);
                    // Installed only, and only while something is installed
                    // twice. Stays while on, so it can be turned off.
                    if page == Page::Installed
                        && (app.duplicates_only
                            || app.rows.iter().any(|row| !row.same_app_from.is_empty()))
                    {
                        let on = app.ui.picker_duplicates;
                        if picker_row(
                            ui,
                            &palette,
                            "duplicates",
                            "Only duplicates",
                            on,
                            true,
                            |ui, rect, color| {
                                theme::paint_icon(ui.painter(), rect, "duplicates", color);
                            },
                        ) {
                            app.ui.picker_duplicates = !on;
                            changed = true;
                        }
                        ui.add_space(2.0);
                        ui.separator();
                    }
                    let search = app.ui.picker_search.trim().to_lowercase();
                    let enabled = if page == Page::Clean {
                        app.enabled_cleanup_sources()
                    } else {
                        app.enabled_sources()
                    };
                    let ids = model::all_sources(&app.catalog);
                    // The list gets room of its own: the card's area offers
                    // only last frame's size, which sources that load while
                    // it's open outgrow.
                    let room = (ctx.content_rect().height() * 0.6).min(440.0);
                    ui.allocate_ui(vec2(ui.available_width(), room), |ui| {
                        super::scrollbar::vertical()
                            // Full width, so the bar sits on the card's edge.
                            .auto_shrink([false, true])
                            .max_height(room)
                            .show(ui, |ui| {
                                let mut sections: Vec<(&str, Vec<String>)> =
                                    model::CATEGORIES.iter().map(|c| (*c, vec![])).collect();
                                let mut unavailable = vec![];
                                for id in ids {
                                    if !search.is_empty()
                                        && !format!("{} {id}", model::source_name(&id))
                                            .to_lowercase()
                                            .contains(&search)
                                    {
                                        continue;
                                    }
                                    if !app.available(&id) {
                                        unavailable.push(id);
                                        continue;
                                    }
                                    let category = model::category(&id);
                                    if let Some(section) =
                                        sections.iter_mut().find(|(c, _)| *c == category)
                                    {
                                        section.1.push(id);
                                    }
                                }
                                if app.ui.picker_unavailable {
                                    sections.push(("Unavailable", unavailable.clone()));
                                }
                                for (name, ids) in sections {
                                    if ids.is_empty() {
                                        continue;
                                    }
                                    ui.add_space(4.0);
                                    caption(ui, name);
                                    for id in ids {
                                        let usable = app.usable(&id, page) && enabled.contains(&id);
                                        let checked = app.ui.picker_draft.contains(&id);
                                        let last = checked && app.ui.picker_draft.len() == 1;
                                        let can = usable && !last;
                                        let name = model::source_name(&id);
                                        if picker_row(
                                            ui,
                                            &palette,
                                            &id,
                                            name,
                                            checked,
                                            can,
                                            |ui, rect, color| {
                                                theme::paint_source_icon(
                                                    ui.painter(),
                                                    rect,
                                                    &id,
                                                    color,
                                                );
                                            },
                                        ) {
                                            if checked {
                                                app.ui.picker_draft.remove(&id);
                                            } else {
                                                app.ui.picker_draft.insert(id.clone());
                                            }
                                            changed = true;
                                        }
                                        if !usable {
                                            let reason = if !app.available(&id) {
                                                model::catalog_entry(&app.catalog, &id).summary
                                            } else if !enabled.contains(&id) {
                                                "Turned off in Settings".into()
                                            } else {
                                                "Not supported in this view".into()
                                            };
                                            // Lined up with the name, just under it.
                                            ui.add_space(-6.0);
                                            ui.horizontal(|ui| {
                                                ui.add_space(PICKER_TEXT_INSET);
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(reason)
                                                            .font(theme::font(12.0))
                                                            .color(palette.muted),
                                                    )
                                                    .wrap(),
                                                );
                                            });
                                        }
                                    }
                                }
                                if !unavailable.is_empty() {
                                    ui.add_space(4.0);
                                    let label = if app.ui.picker_unavailable {
                                        "Hide unavailable".to_owned()
                                    } else {
                                        format!("Show unavailable ({})", unavailable.len())
                                    };
                                    if Button::new(Look::Flat, &label).small().show(ui).clicked() {
                                        app.ui.picker_unavailable = !app.ui.picker_unavailable;
                                    }
                                }
                            });
                    });
                });
        });
    if changed {
        apply_picker(app, page);
    }
    let clicked_outside = ctx.input(|i| i.pointer.any_click())
        && !area
            .response
            .rect
            .contains(ctx.pointer_interact_pos().unwrap_or_default())
        && !button
            .rect
            .contains(ctx.pointer_interact_pos().unwrap_or_default());
    let escape =
        app.ui.picker_open && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
    if app.ui.picker_open && (clicked_outside || escape) {
        app.ui.picker_open = false;
    }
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
    fn the_page_dims_inside_the_windows_rounded_corners() {
        use crate::settings::Style;
        use eframe::egui::epaint::Shape;
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(640.0, 400.0));
        let ctx = egui::Context::default();
        let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        crate::setup(&ctx, &fixtures, None);
        super::super::widgets::set_reduce_motion(&ctx, true);
        let input = || egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        for style in [Style::Adwaita, Style::Liquid, Style::Fluent, Style::Modern] {
            let skin = theme::Skin {
                style,
                ..theme::Skin::default()
            };
            let mut output = theme::with_skin(skin, || {
                let frame = |ui: &mut Ui| {
                    let palette = Palette::current(ui.ctx());
                    super::super::frame::show(ui, ui.max_rect(), "PkgDeck", &palette);
                    modal(ui.ctx(), "dim-test", true, 300.0, |ui| {
                        ui.label("Hello");
                    });
                };
                ctx.run_ui(input(), frame).textures_delta.clear();
                ctx.run_ui(input(), frame)
            });
            output.textures_delta.clear();
            fn flatten(shape: &Shape, out: &mut Vec<Shape>) {
                match shape {
                    Shape::Vec(shapes) => shapes.iter().for_each(|shape| flatten(shape, out)),
                    shape => out.push(shape.clone()),
                }
            }
            let mut shapes = Vec::new();
            for clipped in &output.shapes {
                flatten(&clipped.shape, &mut shapes);
            }
            let dim_color =
                Color32::from_black_alpha(if Palette::current(&ctx).dark { 130 } else { 70 });
            let dim = shapes
                .iter()
                .find_map(|shape| match shape {
                    Shape::Rect(rect) if rect.rect == screen && rect.fill == dim_color => {
                        Some(rect.corner_radius)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{style:?}: no dimmed page"));
            let corners = theme::with_skin(skin, || super::super::frame::window_corners(false));
            assert_eq!(dim, corners, "{style:?}");
        }
    }

    fn modal_frame(
        ctx: &egui::Context,
        screen: Rect,
        time: f64,
        open: bool,
        events: Vec<egui::Event>,
    ) -> (bool, Option<Response>) {
        let mut stays_open = false;
        let mut button = None;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(time),
                events,
                ..egui::RawInput::default()
            },
            |ui| {
                stays_open = modal(ui.ctx(), "sized modal fixture", open, 680.0, |ui| {
                    button =
                        Some(ui.add_sized(ui.available_size(), egui::Button::new("Apply fixture")));
                });
            },
        );
        output.textures_delta.clear();
        (stays_open, button)
    }

    #[test]
    fn a_wide_modal_fits_a_small_window_and_keeps_its_action_clickable() {
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(320.0, 250.0));
        let ctx = egui::Context::default();
        set_reduce_motion(&ctx, true);
        for time in [0.0, 0.02] {
            modal_frame(&ctx, screen, time, true, Vec::new());
        }
        let (open, button) = modal_frame(&ctx, screen, 0.04, true, Vec::new());
        let button = button.expect("the real modal lays out its contents");
        assert!(open);
        assert!(
            (230.0..260.0).contains(&button.rect.width()),
            "{:?}",
            button.rect
        );
        assert!(
            (150.0..200.0).contains(&button.rect.height()),
            "{:?}",
            button.rect
        );
        assert!(
            screen.shrink(15.0).contains_rect(button.rect),
            "{:?}",
            button.rect
        );
        assert!(
            button.rect.center().distance(screen.center()) < 2.0,
            "{:?}",
            button.rect
        );

        let near_edge = button.rect.right_center() - vec2(6.0, 0.0);
        let press = |pos, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        modal_frame(
            &ctx,
            screen,
            0.06,
            true,
            vec![egui::Event::PointerMoved(near_edge)],
        );
        modal_frame(&ctx, screen, 0.08, true, vec![press(near_edge, true)]);
        let (open, button) = modal_frame(&ctx, screen, 0.10, true, vec![press(near_edge, false)]);
        assert!(open && button.expect("still render the modal").clicked());

        let outside = pos2(5.0, 5.0);
        modal_frame(
            &ctx,
            screen,
            0.12,
            true,
            vec![egui::Event::PointerMoved(outside)],
        );
        modal_frame(&ctx, screen, 0.14, true, vec![press(outside, true)]);
        let (open, button) = modal_frame(&ctx, screen, 0.16, true, vec![press(outside, false)]);
        assert!(!open);
        assert!(!button.expect("release outside the modal").clicked());
    }

    #[test]
    fn the_modal_slides_into_place_and_disables_actions_while_it_fades() {
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(600.0, 460.0));
        let ctx = egui::Context::default();
        modal_frame(&ctx, screen, 0.0, false, Vec::new());
        modal_frame(&ctx, screen, 0.020, true, Vec::new());
        let (_, opening) = modal_frame(&ctx, screen, 0.035, true, Vec::new());
        let (_, still) = modal_frame(&ctx, screen, 0.4, true, Vec::new());
        let opening = opening.expect("the entrance is in progress");
        let still = still.expect("the modal is fully shown");
        assert!(
            opening.rect.center().y > still.rect.center().y + 3.0,
            "opening: {:?}, settled: {:?}",
            opening.rect,
            still.rect,
        );
        assert!(still.enabled());
        let (_, closing) = modal_frame(&ctx, screen, 0.415, false, Vec::new());
        assert!(!closing
            .expect("the modal is still drawn as it fades")
            .enabled());
        let (open, hidden) = modal_frame(&ctx, screen, 0.8, false, Vec::new());
        assert!(!open && hidden.is_none());
    }

    fn opened_link_fixture() -> App {
        use crate::{app::Launch, platform::Platform, settings::Store};
        use pkgdeck_app::controller::ffi::create_synthetic_controller;
        let (store, settings) = Store::open(None, None);
        let mut app = App::with_controller(
            create_synthetic_controller(|_, _, _, _| Ok(pkgdeck_core::engine::Engine::default())),
            settings,
            store,
            Platform::start(|| {}),
            Launch::default(),
        );
        app.ui.open_dialog = true;
        app
    }

    fn ready_for_link_modal(ui: &mut Ui, ready: &mut bool) -> bool {
        if !*ready {
            crate::setup(ui.ctx(), std::path::Path::new("/"), None);
            set_reduce_motion(ui.ctx(), true);
            *ready = true;
            return false;
        }
        true
    }

    #[test]
    fn opening_the_link_dialog_focuses_the_field_each_time() {
        use egui_kittest::{
            kittest::{NodeT, Queryable},
            Harness,
        };
        let mut harness = Harness::builder()
            .with_size(vec2(700.0, 600.0))
            .build_ui_state(
                |ui, (ready, app): &mut (bool, App)| {
                    if ready_for_link_modal(ui, ready) {
                        open_link(app, &ui.ctx().clone());
                    }
                },
                (false, opened_link_fixture()),
            );
        harness.run_steps(4);
        harness.event(egui::Event::Text("first".into()));
        harness.step();
        assert_eq!(harness.state().1.ui.open_link, "first");
        assert!(harness
            .get_by_label("Preview link")
            .accesskit_node()
            .is_disabled());
        harness.key_press(egui::Key::Tab);
        harness.step();
        harness.event(egui::Event::Text("not for the field".into()));
        harness.step();
        assert_eq!(harness.state().1.ui.open_link, "first");

        harness.get_by_label("Close (Esc)").click();
        harness.run_steps(3);
        assert!(!harness.state().1.ui.open_dialog);
        harness.state_mut().1.ui.open_link.clear();
        harness.state_mut().1.ui.open_dialog = true;
        harness.run_steps(3);
        harness.event(egui::Event::Text("second".into()));
        harness.step();
        assert_eq!(harness.state().1.ui.open_link, "second");
        harness.key_press(egui::Key::Enter);
        harness.step();
        assert!(
            harness.state().1.ui.open_dialog,
            "an invalid link cannot close the dialog"
        );
    }

    #[test]
    fn the_link_dialog_passes_only_available_formats_to_the_file_chooser() {
        use egui_kittest::{kittest::Queryable, Harness};
        type FileRequest = (&'static str, Option<(&'static str, Vec<&'static str>)>);

        for available in [false, true] {
            let mut app = opened_link_fixture();
            app.catalog = vec![model::Source {
                source: "flatpak".into(),
                available,
                ..model::Source::default()
            }];
            let mut harness = Harness::builder()
                .with_size(vec2(700.0, 600.0))
                .build_ui_state(
                    |ui, (ready, app, requests): &mut (bool, App, Vec<FileRequest>)| {
                        if ready_for_link_modal(ui, ready) {
                            open_link_with(app, &ui.ctx().clone(), |title, filter| {
                                requests
                                    .push((title, filter.map(|f| (f.label, f.patterns.to_vec()))));
                                None
                            });
                        }
                    },
                    (false, app, Vec::new()),
                );
            harness.run_steps(4);
            harness.get_by_label("Choose file…").click();
            harness.run_steps(3);
            let (_, app, requests) = harness.state();
            let expected = available.then(|| {
                (
                    "Packages and sources",
                    vec!["flatpak", "flatpakref", "flatpakrepo"],
                )
            });
            assert_eq!(requests, &[("Open installation file", expected)]);
            assert!(!app.ui.open_dialog);
        }
    }

    fn picker_harness(page: Page, duplicates: bool) -> egui_kittest::Harness<'static, (bool, App)> {
        picker_harness_at(page, duplicates, vec2(600.0, 700.0), true)
    }

    /// The picker under a button at the top right of a `size` window.
    fn picker_harness_at(
        page: Page,
        duplicates: bool,
        size: Vec2,
        reduce_motion: bool,
    ) -> egui_kittest::Harness<'static, (bool, App)> {
        use crate::{app::Launch, model::Source, platform::Platform, settings::Store};
        use egui_kittest::Harness;
        use pkgdeck_app::controller::ffi::create_synthetic_controller;

        let (store, settings) = Store::open(None, None);
        let mut app = App::with_controller(
            create_synthetic_controller(|_, _, _, _| Ok(pkgdeck_core::engine::Engine::default())),
            settings,
            store,
            Platform::start(|| {}),
            Launch::default(),
        );
        app.catalog = ["apt", "flatpak", "dnf"]
            .map(|source| Source {
                source: source.into(),
                available: true,
                capabilities: vec!["installed".into(), "upgrade".into(), "remove".into()],
                ..Source::default()
            })
            .to_vec();
        app.rows = ["apt", "flatpak"]
            .map(|source| {
                serde_json::from_value(json!({
                    "kind": "package", "name": "fixture", "display_name": "Fixture",
                    "source": source, "scope": "system", "installed": "1.0",
                    "same_app_from": if duplicates { vec![if source == "apt" { "flatpak" } else { "apt" }] } else { vec![] },
                }))
                .unwrap()
            })
            .to_vec();
        app.page = page;
        app.rows_page = Some(page);
        app.invalidate();
        app.refresh_items();
        open_picker(&mut app);
        app.ui.picker_open = true;
        let mut harness = Harness::builder()
            .with_size(size)
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(
                move |ui, (ready, app): &mut (bool, App)| {
                    if !*ready {
                        let root =
                            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
                        crate::setup(ui.ctx(), &root, None);
                        set_reduce_motion(ui.ctx(), reduce_motion);
                        *ready = true;
                        return;
                    }
                    let button = ui.allocate_rect(
                        Rect::from_min_size(pos2(size.x - 180.0, 10.0), vec2(160.0, 34.0)),
                        Sense::click(),
                    );
                    source_picker(app, ui, &button);
                },
                (false, app),
            );
        harness.run_steps(4);
        harness
    }

    fn setup_harness() -> egui_kittest::Harness<'static, (bool, App)> {
        use crate::{app::Launch, platform::Platform, settings::Store};
        use egui_kittest::Harness;
        use pkgdeck_app::controller::ffi::create_synthetic_controller;

        let (store, settings) = Store::open(None, None);
        let mut app = App::with_controller(
            create_synthetic_controller(|_, _, _, _| Ok(pkgdeck_core::engine::Engine::default())),
            settings,
            store,
            Platform::start(|| {}),
            Launch::default(),
        );
        app.ask_about_setup();
        let mut harness = Harness::builder()
            .with_size(vec2(700.0, 600.0))
            .build_ui_state(
                |ui, (ready, app): &mut (bool, App)| {
                    if !*ready {
                        let root =
                            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
                        crate::setup(ui.ctx(), &root, None);
                        set_reduce_motion(ui.ctx(), true);
                        *ready = true;
                        return;
                    }
                    setup(app, &ui.ctx().clone());
                },
                (false, app),
            );
        harness.run_steps(4);
        harness
    }

    #[test]
    fn setup_turns_on_what_runs_on_its_own_and_closes() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let mut harness = setup_harness();
        use egui::accesskit::Role;
        let disabled = |harness: &egui_kittest::Harness<'_, (bool, App)>, label: &str| {
            harness
                .get_by_role_and_label(Role::CheckBox, label)
                .accesskit_node()
                .is_disabled()
        };
        let password = "Skip the password";
        if cfg!(any(target_os = "linux", target_os = "macos")) {
            assert!(harness
                .query_by_role_and_label(Role::CheckBox, "Start at login")
                .is_some());
        }
        // Without automatic updates, no password setting to pick.
        assert!(disabled(&harness, password));
        assert!(!disabled(&harness, "Update automatically"));

        harness
            .get_by_role_and_label(Role::CheckBox, "Update automatically")
            .click();
        harness.run_steps(2);
        assert!(harness.state().1.settings.auto_update);
        assert!(harness.state_mut().1.c().auto_update());
        assert!(!disabled(&harness, password));

        harness
            .get_by_role_and_label(Role::CheckBox, "Clean automatically")
            .click();
        harness.run_steps(2);
        assert!(harness.state().1.settings.auto_clean);
        assert!(harness.state_mut().1.c().auto_clean());

        // Done closes it; the choices stay.
        harness.get_by_label("Done").click();
        harness.run_steps(2);
        let app = &harness.state().1;
        assert!(!app.ui.setup_open);
        assert!(app.settings.auto_update && app.settings.auto_clean);
    }

    #[test]
    fn setup_closes_with_its_cross_and_changes_nothing() {
        use egui_kittest::kittest::Queryable;
        let mut harness = setup_harness();
        harness.get_by_label("Close (Esc)").click();
        harness.run_steps(2);
        let app = &harness.state().1;
        assert!(!app.ui.setup_open);
        assert!(!app.settings.auto_update && !app.settings.auto_clean);
        assert!(app.settings.setup_asked);
    }

    /// The review of `confirmation`, open.
    fn confirm_harness(
        confirmation: model::Confirmation,
    ) -> egui_kittest::Harness<'static, (bool, App)> {
        use crate::{app::Launch, platform::Platform, settings::Store};
        use pkgdeck_app::controller::ffi::create_synthetic_controller;
        let (store, settings) = Store::open(None, None);
        let mut app = App::with_controller(
            create_synthetic_controller(|_, _, _, _| Ok(pkgdeck_core::engine::Engine::default())),
            settings,
            store,
            Platform::start(|| {}),
            Launch::default(),
        );
        app.confirmation = Some(confirmation);
        app.confirm_open = true;
        let mut harness = egui_kittest::Harness::builder()
            .with_size(vec2(700.0, 600.0))
            .build_ui_state(
                |ui, (ready, app): &mut (bool, App)| {
                    if !*ready {
                        crate::setup(ui.ctx(), std::path::Path::new("/"), None);
                        set_reduce_motion(ui.ctx(), true);
                        *ready = true;
                        return;
                    }
                    confirm(app, &ui.ctx().clone());
                },
                (false, app),
            );
        harness.run_steps(4);
        harness
    }

    #[test]
    fn alt_and_a_letter_of_the_verb_answers_the_review() {
        // Alt+C is Cancel, so a verb that starts with C takes its next
        // letter.
        for (action, key, approved) in [
            ("Install", Key::I, true),
            ("Clean up", Key::L, true),
            ("Install", Key::C, false),
            ("Clean up", Key::C, false),
        ] {
            let mut harness = confirm_harness(model::Confirmation {
                action: action.into(),
                ..model::Confirmation::default()
            });
            harness.state_mut().1.active_rows.insert("row".into());
            harness.key_press_modifiers(Modifiers::ALT, key);
            harness.run_steps(2);
            let app = &harness.state().1;
            assert!(!app.confirm_open, "{action} {key:?}");
            assert_eq!(app.active_rows.is_empty(), !approved, "{action} {key:?}");
        }
    }

    #[test]
    fn the_review_of_an_opened_flatpak_chooses_where_it_installs() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let review = |scope: &str| {
            confirm_harness(model::Confirmation {
                action: "Install".into(),
                flatpak_scope: scope.into(),
                ..model::Confirmation::default()
            })
        };
        // Nothing to choose for anything else.
        let harness = review("");
        assert!(harness.query_by_label("Install for").is_none());
        assert!(harness.query_by_label("System").is_none());
        // Pressing what's chosen changes nothing; the other one is saved.
        for (scope, same, other, system) in [
            ("user", "User", "System", true),
            ("system", "System", "User", false),
        ] {
            let mut harness = review(scope);
            assert!(harness.query_by_label("Install for").is_some());
            let first = harness.get_by_label("User").rect();
            let second = harness.get_by_label("System").rect();
            assert!(first.right() <= second.left(), "{first:?} {second:?}");
            // A screen reader hears which one is chosen.
            let state = |label: &str| harness.get_by_label(label).accesskit_node().toggled();
            assert_eq!(state(same), Some(egui::accesskit::Toggled::True), "{scope}");
            assert_eq!(
                state(other),
                Some(egui::accesskit::Toggled::False),
                "{scope}"
            );
            let saved = |harness: &egui_kittest::Harness<'static, (bool, App)>| {
                harness.state().1.settings.opened_flatpaks_for_system
            };
            let before = saved(&harness);
            harness.get_by_label(same).click();
            harness.run_steps(4);
            assert_eq!(saved(&harness), before, "{scope}");
            harness.get_by_label(other).click();
            harness.run_steps(4);
            assert_eq!(saved(&harness), system, "{scope}");
        }
    }

    fn flat_shapes(harness: &egui_kittest::Harness<'_, (bool, App)>) -> Vec<egui::Shape> {
        fn flatten(shape: &egui::Shape, out: &mut Vec<egui::Shape>) {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| flatten(shape, out)),
                shape => out.push(shape.clone()),
            }
        }
        let mut shapes = Vec::new();
        for clipped in &harness.output().shapes {
            flatten(&clipped.shape, &mut shapes);
        }
        shapes
    }

    #[test]
    fn picker_offers_duplicates_only_when_something_is_installed_twice() {
        use egui_kittest::kittest::Queryable;
        let harness = picker_harness(Page::Installed, false);
        assert!(harness.query_by_label("Only duplicates").is_none());
        assert!(harness.query_by_label(model::source_name("apt")).is_some());

        let mut harness = picker_harness(Page::Installed, true);
        harness.get_by_label("Only duplicates").click();
        harness.run_steps(2);
        let app = &harness.state().1;
        // On at once, and the picker stays open for more changes.
        assert!(app.duplicates_only);
        assert!(app.ui.picker_open);
        assert!(harness.query_by_label("Apply").is_none());
        assert!(harness.query_by_label("Reset").is_none());
        // Only the duplicates changed: the sources stay unfiltered, and the
        // loaded rows are filtered without a reload.
        assert!(app.page_sources.is_empty());
        assert!(app.retained.is_none());
        harness.get_by_label("Only duplicates").click();
        harness.run_steps(2);
        assert!(!harness.state().1.duplicates_only);

        // Other pages don't offer it, duplicates or not.
        let harness = picker_harness(Page::Updates, true);
        assert!(harness.query_by_label("Only duplicates").is_none());
        harness.get_by_label(model::source_name("apt"));
    }

    #[test]
    fn picker_applies_each_change_of_sources_at_once() {
        use egui_kittest::kittest::Queryable;
        let mut harness = picker_harness(Page::Installed, true);
        harness.get_by_label(model::source_name("flatpak")).click();
        harness.run_steps(2);
        let app = &harness.state().1;
        assert_eq!(
            app.page_sources.get(&Page::Installed),
            Some(&HashSet::from(["apt".to_owned(), "dnf".to_owned()]))
        );
        assert!(app.ui.picker_open);
        // Flatpak's rows leave now, not when the reload ends.
        assert!(app.shown_rows().iter().all(|row| row.source != "flatpak"));
        assert!(!app.shown_rows().is_empty());

        harness.get_by_label(model::source_name("flatpak")).click();
        harness.run_steps(2);
        // Every source again: no filter left.
        assert!(harness.state().1.page_sources.is_empty());
        assert!(!harness.state().1.duplicates_only);
    }

    #[test]
    fn clearing_the_filter_shows_every_source_and_package() {
        let mut harness = picker_harness(Page::Installed, true);
        let app = &mut harness.state_mut().1;
        app.duplicates_only = true;
        app.set_page_sources(Page::Installed, HashSet::from(["apt".to_owned()]));
        open_picker(app);
        assert!(app.ui.picker_duplicates);
        clear_filter(app);
        assert!(app.page_sources.is_empty());
        assert!(!app.duplicates_only);
        assert!(!app.ui.picker_duplicates);
        harness.step();
        assert_eq!(
            harness.state().1.ui.picker_draft,
            HashSet::from(["apt", "flatpak", "dnf"].map(str::to_owned))
        );

        // Elsewhere it leaves Installed's duplicates alone.
        let mut harness = picker_harness(Page::Updates, true);
        let app = &mut harness.state_mut().1;
        app.duplicates_only = true;
        app.set_page_sources(Page::Updates, HashSet::from(["apt".to_owned()]));
        clear_filter(app);
        assert!(app.page_sources.is_empty());
        assert!(app.duplicates_only);
    }

    #[test]
    fn the_search_field_takes_focus_as_the_picker_opens() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let mut harness = picker_harness(Page::Updates, false);
        let field = harness.get_by_role(egui::accesskit::Role::TextInput);
        assert!(field.accesskit_node().is_focused());
        assert!(!harness.state().1.ui.picker_focus);
        // Once: a click elsewhere in the picker keeps the focus there.
        harness.ctx.memory_mut(|memory| memory.stop_text_input());
        harness.run_steps(2);
        assert_eq!(harness.ctx.memory(|memory| memory.focused()), None);
    }

    #[test]
    fn the_ticks_follow_the_page_sources() {
        let mut harness = picker_harness(Page::Updates, false);
        let all = HashSet::from(["apt", "flatpak", "dnf"].map(str::to_owned));
        assert_eq!(harness.state().1.ui.picker_draft, all);
        // What another page's picker left behind gives way.
        harness.state_mut().1.ui.picker_draft = HashSet::from(["apt".to_owned()]);
        harness.step();
        assert_eq!(harness.state().1.ui.picker_draft, all);
        // So does a choice made elsewhere while it's open.
        let dnf = HashSet::from(["dnf".to_owned()]);
        harness
            .state_mut()
            .1
            .page_sources
            .insert(Page::Updates, dnf.clone());
        harness.step();
        assert_eq!(harness.state().1.ui.picker_draft, dnf);
    }

    #[test]
    fn a_change_of_sources_elsewhere_keeps_installed_duplicates() {
        use egui_kittest::kittest::Queryable;
        let mut harness = picker_harness(Page::Updates, true);
        let app = &mut harness.state_mut().1;
        app.duplicates_only = true;
        open_picker(app);
        clear_filter(app);
        assert!(app.duplicates_only && !app.ui.picker_duplicates);
        harness.run_steps(2);
        harness.get_by_label(model::source_name("flatpak")).click();
        harness.run_steps(2);
        let app = &harness.state().1;
        assert!(app.duplicates_only);
        assert_eq!(
            app.page_sources.get(&Page::Updates),
            Some(&HashSet::from(["apt".to_owned(), "dnf".to_owned()]))
        );
    }

    #[test]
    fn the_picker_fits_a_narrow_window_and_drops_into_place() {
        let card = |harness: &egui_kittest::Harness<'_, (bool, App)>| {
            harness
                .ctx
                .memory(|memory| memory.area_rect(Id::unique("source-picker")))
                .expect("the picker was laid out")
        };
        // 340 points wide, right-aligned with its button, 6 under it.
        let wide = picker_harness_at(Page::Updates, false, vec2(600.0, 700.0), true);
        let rect = card(&wide);
        assert!((rect.width() - 340.0).abs() <= 2.0, "{rect:?}");
        assert_eq!(rect.top(), 50.0);
        // A narrow window keeps 12 points each side.
        let narrow = picker_harness_at(Page::Updates, false, vec2(300.0, 700.0), true);
        let rect = card(&narrow);
        assert!((rect.width() - 276.0).abs() <= 2.0, "{rect:?}");
        assert_eq!(rect.top(), 50.0);
        // Opening, it comes down the last 6 points into place.
        let mut moving = picker_harness_at(Page::Updates, false, vec2(600.0, 700.0), false);
        moving.state_mut().1.ui.picker_open = false;
        moving.run_steps(30);
        moving.state_mut().1.ui.picker_open = true;
        moving.step();
        let top = card(&moving).top();
        assert!(top > 44.0 && top < 49.0, "{top}");
        moving.run_steps(30);
        assert_eq!(card(&moving).top(), 50.0);
    }

    #[test]
    fn the_picker_finds_sources_by_name_and_ticks_only_the_chosen() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let mut harness = picker_harness(Page::Updates, false);
        harness.state_mut().1.ui.picker_search = " FLAT ".into();
        harness.step();
        assert!(harness.query_by_label(model::source_name("apt")).is_none());
        assert!(harness.query_by_label(model::source_name("dnf")).is_none());
        harness.get_by_label(model::source_name("flatpak")).click();
        harness.run_steps(2);
        harness.state_mut().1.ui.picker_search.clear();
        harness.step();
        let ticked = |harness: &egui_kittest::Harness<'_, (bool, App)>, id: &str| {
            harness
                .get_by_label(model::source_name(id))
                .accesskit_node()
                .toggled()
        };
        assert_eq!(
            ticked(&harness, "flatpak"),
            Some(egui::accesskit::Toggled::False)
        );
        assert_eq!(
            ticked(&harness, "apt"),
            Some(egui::accesskit::Toggled::True)
        );
    }

    #[test]
    fn clean_offers_sources_turned_off_in_settings() {
        use egui_kittest::kittest::{NodeT, Queryable};
        for (page, offered) in [(Page::Clean, true), (Page::Updates, false)] {
            let mut harness = picker_harness(page, false);
            let app = &mut harness.state_mut().1;
            for source in &mut app.catalog {
                source.capabilities.push("clean".into());
            }
            app.enabled = HashSet::from(["apt".to_owned(), "dnf".to_owned()]);
            harness.run_steps(2);
            let flatpak = harness.get_by_label(model::source_name("flatpak"));
            assert_eq!(!flatpak.accesskit_node().is_disabled(), offered, "{page:?}");
            assert_eq!(
                harness.query_by_label("Turned off in Settings").is_none(),
                offered,
                "{page:?}"
            );
        }
    }

    #[test]
    fn unavailable_sources_show_on_request() {
        use egui_kittest::kittest::Queryable;
        let mut harness = picker_harness(Page::Updates, false);
        harness.state_mut().1.catalog.push(model::Source {
            source: "snap".into(),
            available: false,
            summary: "Unavailable: not installed".into(),
            capabilities: vec!["upgrade".into()],
            ..model::Source::default()
        });
        harness.run_steps(2);
        assert!(harness.query_by_label(model::source_name("snap")).is_none());
        let app = &harness.state().1;
        let hidden = model::all_sources(&app.catalog)
            .iter()
            .filter(|id| !app.available(id))
            .count();
        assert!(hidden > 1);
        harness
            .get_by_label(&format!("Show unavailable ({hidden})"))
            .click();
        harness.run_steps(2);
        assert!(harness.query_by_label(model::source_name("snap")).is_some());
        assert!(harness
            .query_by_label("Unavailable: not installed")
            .is_some());
        harness.get_by_label("Hide unavailable").click();
        harness.run_steps(2);
        assert!(harness.query_by_label(model::source_name("snap")).is_none());
    }

    #[test]
    fn the_list_grows_when_sources_load_and_stops_at_most_of_the_window() {
        let card = |harness: &egui_kittest::Harness<'_, (bool, App)>| {
            harness
                .ctx
                .memory(|memory| memory.area_rect(Id::unique("source-picker")))
                .expect("the picker was laid out")
        };
        let more = [
            "pacman", "zypper", "apk", "xbps", "snap", "homebrew", "docker",
        ];
        // Opened while the sources are checked: a spinner, then the list.
        let picker = |size: Vec2| {
            let mut harness = picker_harness_at(Page::Updates, false, size, true);
            let mut catalog = std::mem::take(&mut harness.state_mut().1.catalog);
            harness.run_steps(4);
            catalog.extend(more.map(|source| model::Source {
                source: source.into(),
                available: true,
                capabilities: vec!["upgrade".into()],
                ..model::Source::default()
            }));
            harness.state_mut().1.catalog = catalog;
            harness.run_steps(4);
            harness
        };
        let checked = picker_harness(Page::Updates, false);
        let late = picker(vec2(600.0, 700.0));
        assert!(
            card(&late).height() > card(&checked).height() + 100.0,
            "{:?} {:?}",
            card(&late),
            card(&checked)
        );
        // The list takes at most 60% of the window, and 440 points at
        // most; the field and the margins about 90 more.
        let tall = card(&picker(vec2(600.0, 1000.0))).height();
        let short = card(&picker(vec2(600.0, 600.0))).height();
        assert!(tall > 440.0 && tall < 540.0, "{tall}");
        assert!(short > 360.0 && short < 450.0, "{short}");
    }

    #[test]
    fn escape_or_a_click_outside_closes_the_picker() {
        let mut harness = picker_harness(Page::Updates, false);
        harness.key_press(Key::Escape);
        harness.run_steps(2);
        assert!(!harness.state().1.ui.picker_open);
        harness.state_mut().1.ui.picker_open = true;
        harness.run_steps(2);
        let outside = pos2(20.0, 650.0);
        harness.hover_at(outside);
        for pressed in [true, false] {
            harness.event(egui::Event::PointerButton {
                pos: outside,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
        }
        harness.run_steps(2);
        assert!(!harness.state().1.ui.picker_open);
    }

    #[test]
    fn picker_keeps_duplicates_on_while_turned_on() {
        use egui_kittest::kittest::Queryable;
        let mut harness = picker_harness(Page::Installed, false);
        harness.state_mut().1.duplicates_only = true;
        open_picker(&mut harness.state_mut().1);
        harness.state_mut().1.ui.picker_open = true;
        harness.run_steps(2);
        // No duplicates left, but it's on: still there to turn off.
        harness.get_by_label("Only duplicates").click();
        harness.run_steps(2);
        assert!(!harness.state().1.duplicates_only);
    }

    #[test]
    fn picker_rows_span_the_card_and_the_last_source_stays_ticked() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let mut harness = picker_harness(Page::Installed, true);
        let card_right = 420.0 + 160.0;
        for name in ["Only duplicates", model::source_name("apt")] {
            let rect = harness.get_by_label(name).rect();
            // Out to the card's inner margin, where the scroll bar sits.
            assert!(rect.right() > card_right - 30.0, "{name} {rect:?}");
            assert!(rect.right() <= card_right - 12.0, "{name} {rect:?}");
            assert!(rect.left() < card_right - 300.0, "{name} {rect:?}");
        }
        for source in ["flatpak", "dnf"] {
            harness.get_by_label(model::source_name(source)).click();
            harness.run_steps(2);
        }
        assert_eq!(
            harness.state().1.ui.picker_draft,
            HashSet::from(["apt".to_owned()])
        );
        let apt = harness.get_by_label(model::source_name("apt"));
        assert!(apt.accesskit_node().is_disabled());
        apt.click();
        harness.run_steps(2);
        assert_eq!(harness.state().1.ui.picker_draft.len(), 1);

        // Tick, mark, then name, left to right.
        let row = harness.get_by_label(model::source_name("apt")).rect();
        let shapes = flat_shapes(&harness);
        let name = shapes
            .iter()
            .find_map(|shape| match shape {
                egui::Shape::Text(text) if text.galley.text() == model::source_name("apt") => {
                    Some(text.pos)
                }
                _ => None,
            })
            .expect("the name");
        assert!(
            (name.x - (row.left() + PICKER_TEXT_INSET)).abs() < 0.5,
            "{name:?} {row:?}"
        );
        let within = |rect: Rect| row.contains_rect(rect);
        assert!(shapes.iter().any(|shape| matches!(shape,
            egui::Shape::Rect(tick) if tick.rect.size() == Vec2::splat(18.0)
                && (tick.rect.center().x - (row.left() + 13.0)).abs() < 0.5 && within(tick.rect))));
        assert!(shapes.iter().any(|shape| matches!(shape,
        egui::Shape::Path(path) if {
            let mark = path.visual_bounding_rect();
            within(mark) && mark.left() >= row.left() + 31.0 && mark.right() <= row.left() + 53.0
        })));

        // Only rows that can change light up under the pointer.
        let lit = |harness: &egui_kittest::Harness<'_, (bool, App)>, row: Rect| {
            flat_shapes(harness)
                .iter()
                .any(|shape| matches!(shape, egui::Shape::Rect(fill) if fill.rect == row))
        };
        harness.get_by_label(model::source_name("apt")).hover();
        harness.run_steps(2);
        assert!(!lit(&harness, row));
        let dnf = harness.get_by_label(model::source_name("dnf")).rect();
        harness.get_by_label(model::source_name("dnf")).hover();
        harness.run_steps(2);
        assert!(lit(&harness, dnf));

        // A reason sits just under its row, lined up with the name.
        harness.state_mut().1.ui.picker_unavailable = true;
        harness.run_steps(2);
        let firmware = harness.get_by_label(model::source_name("fwupd")).rect();
        let reason = harness
            .query_all_by_label("Unsupported on this platform")
            .next()
            .expect("a reason")
            .rect();
        // The text's own top: the row's spacing above it, less 6 points.
        let gap = reason.top() - firmware.bottom();
        assert!((0.0..14.0).contains(&gap), "{reason:?} {firmware:?}");
        assert!((reason.left() - (firmware.left() + PICKER_TEXT_INSET)).abs() < 1.0);
        if std::env::var_os("PKGDECK_PICKER_PNG").is_some() {
            let image = harness.render().unwrap();
            image
                .save(std::env::var("PKGDECK_PICKER_PNG").unwrap())
                .unwrap();
        }
    }

    #[test]
    fn the_review_dialog_needs_a_change_and_to_be_the_one_reviewing_it() {
        use crate::{app::Launch, platform::Platform, settings::Store};
        use egui_kittest::{kittest::Queryable, Harness};
        use pkgdeck_app::controller::ffi::create_synthetic_controller;

        // A review on the app's page has a change but keeps this dialog shut.
        for (asked, change, shown) in [
            (true, true, true),
            (false, true, false),
            (true, false, false),
            (false, false, false),
        ] {
            let (store, settings) = Store::open(None, None);
            let mut app = App::with_controller(
                create_synthetic_controller(|_, _, _, _| {
                    Ok(pkgdeck_core::engine::Engine::default())
                }),
                settings,
                store,
                Platform::start(|| {}),
                Launch::default(),
            );
            app.confirm_open = asked;
            app.confirmation = change.then(|| model::Confirmation {
                action: "Install".into(),
                summary: "Install fixture".into(),
                ..model::Confirmation::default()
            });
            let mut harness = Harness::builder()
                .with_size(vec2(700.0, 600.0))
                .build_ui_state(
                    |ui, (ready, app): &mut (bool, App)| {
                        let ctx = &ui.ctx().clone();
                        if !*ready {
                            crate::setup(ctx, std::path::Path::new("/"), None);
                            set_reduce_motion(ctx, true);
                            *ready = true;
                            return;
                        }
                        confirm(app, ctx);
                    },
                    (false, app),
                );
            harness.run_steps(4);
            assert_eq!(
                harness.query_by_label("Confirm changes").is_some(),
                shown,
                "asked {asked}, change {change}"
            );
        }
    }

    #[test]
    fn a_closing_dialog_keeps_what_it_showed_and_ignores_clicks() {
        use crate::{app::Launch, platform::Platform, settings::Store};
        use egui_kittest::{
            kittest::{By, NodeT, Queryable},
            Harness,
        };
        use pkgdeck_app::controller::ffi::create_synthetic_controller;

        type Setup = fn(&mut App);
        let cases: [(Setup, &str, &str); 3] = [
            (
                |app| {
                    app.confirmation = Some(model::Confirmation {
                        action: "Install".into(),
                        summary: "Install fixture".into(),
                        ..model::Confirmation::default()
                    });
                    app.confirm_open = true;
                },
                "Cancel",
                "Install fixture",
            ),
            (
                |app| {
                    app.ui.add_repo = Some(AddRepo {
                        name: "fixture".into(),
                        url: "https://example.invalid/fixture.flatpakrepo".into(),
                        user: true,
                    })
                },
                "Cancel",
                "https://example.invalid/fixture.flatpakrepo",
            ),
            (
                |app| {
                    app.ui.screenshot =
                        Some(("file:///nonexistent.png".into(), "Fixture caption".into()))
                },
                "Close (Esc)",
                "Fixture caption",
            ),
        ];
        for (setup, close, shown) in cases {
            let (store, settings) = Store::open(None, None);
            let mut app = App::with_controller(
                create_synthetic_controller(|_, _, _, _| {
                    Ok(pkgdeck_core::engine::Engine::default())
                }),
                settings,
                store,
                Platform::start(|| {}),
                Launch::default(),
            );
            setup(&mut app);
            let mut harness = Harness::builder()
                .with_size(vec2(1100.0, 800.0))
                // The fade takes 0.12 s, so frames must be shorter than that.
                .with_step_dt(1.0 / 120.0)
                .build_ui_state(
                    |ui, (ready, app): &mut (bool, App)| {
                        let ctx = &ui.ctx().clone();
                        if !*ready {
                            crate::setup(ctx, std::path::Path::new("/"), None);
                            *ready = true;
                            return;
                        }
                        show(app, ctx);
                    },
                    (false, app),
                );
            // Let it finish opening, so closing is what's on screen next.
            harness.run_steps(60);
            let showing = |harness: &Harness<'static, (bool, App)>| {
                harness.query_by_label_contains(shown).is_some()
                    || harness.query_all(By::new().value(shown)).next().is_some()
            };
            assert!(showing(&harness), "{shown}");
            harness.get_by_label(close).click();
            harness.step();
            // The answer reaches the controller, which forgets the change.
            harness.state_mut().1.confirmation = None;
            harness.run_steps(2);
            assert!(showing(&harness), "{shown}");
            assert!(harness.query_by_label("Apply").is_none(), "{shown}");
            assert!(
                harness.get_by_label(close).accesskit_node().is_disabled(),
                "{shown}"
            );
            // Past the fade, nothing is left.
            harness.run_steps(60);
            assert!(!showing(&harness), "{shown}");
        }
    }

    #[test]
    fn a_new_repository_chooses_user_or_system_and_submits_that_choice() {
        use crate::{app::Launch, platform::Platform, settings::Store};
        use egui_kittest::{kittest::Queryable, Harness};
        use pkgdeck_app::controller::ffi::create_synthetic_controller;

        let (store, settings) = Store::open(None, None);
        let mut app = App::with_controller(
            create_synthetic_controller(|_, _, _, _| Ok(pkgdeck_core::engine::Engine::default())),
            settings,
            store,
            Platform::start(|| {}),
            Launch::default(),
        );
        app.repositories = serde_json::from_value(json!({
            "repositories": [],
            "features": {"flatpak_user": true, "flatpak_system": true}
        }))
        .unwrap();
        app.ui.add_repo = Some(AddRepo {
            user: true,
            ..AddRepo::default()
        });
        let mut harness = Harness::builder()
            .with_size(vec2(700.0, 600.0))
            .build_ui_state(
                |ui, (ready, app): &mut (bool, App)| {
                    let ctx = &ui.ctx().clone();
                    if !*ready {
                        crate::setup(ctx, std::path::Path::new("/"), None);
                        set_reduce_motion(ctx, true);
                        *ready = true;
                        return;
                    }
                    add_repository(app, ctx);
                },
                (false, app),
            );
        harness.run_steps(6);
        let (user, system) = (
            harness.get_by_label("User").rect(),
            harness.get_by_label("System").rect(),
        );
        assert!(user.right() <= system.left(), "{user:?} {system:?}");
        let chosen = |harness: &Harness<'static, (bool, App)>| {
            harness
                .state()
                .1
                .ui
                .add_repo
                .as_ref()
                .map(|draft| draft.user)
        };
        harness.get_by_label("System").click();
        harness.run_steps(4);
        assert_eq!(chosen(&harness), Some(false));
        harness.get_by_label("User").click();
        harness.run_steps(4);
        assert_eq!(chosen(&harness), Some(true));
        // With only one place to put it, there's nothing to choose.
        for (user, system) in [(true, false), (false, true), (false, false)] {
            let features = &mut harness.state_mut().1.repositories.features;
            features.flatpak_user = user;
            features.flatpak_system = system;
            harness.run_steps(2);
            assert!(harness.query_by_label("For").is_none(), "{user} {system}");
            assert!(
                harness.query_by_label("System").is_none(),
                "{user} {system}"
            );
        }
    }

    /// The Repositories dialog over `repositories`, in a 1300 × 900 window.
    /// Every dialog at 1300×900 on an app `setup` prepares.
    fn dialog_harness(setup: impl FnOnce(&mut App)) -> egui_kittest::Harness<'static, (bool, App)> {
        dialog_harness_at(vec2(1300.0, 900.0), setup)
    }

    fn dialog_harness_at(
        size: Vec2,
        setup: impl FnOnce(&mut App),
    ) -> egui_kittest::Harness<'static, (bool, App)> {
        use crate::{app::Launch, platform::Platform, settings::Store};
        use pkgdeck_app::controller::ffi::create_synthetic_controller;

        let (store, settings) = Store::open(None, None);
        let mut app = App::with_controller(
            create_synthetic_controller(|_, _, _, _| Ok(pkgdeck_core::engine::Engine::default())),
            settings,
            store,
            Platform::start(|| {}),
            Launch::default(),
        );
        setup(&mut app);
        let mut harness = egui_kittest::Harness::builder()
            .with_size(size)
            .build_ui_state(
                |ui, (ready, app): &mut (bool, App)| {
                    let ctx = &ui.ctx().clone();
                    if !*ready {
                        let root =
                            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
                        crate::setup(ctx, &root, None);
                        set_reduce_motion(ctx, true);
                        *ready = true;
                        return;
                    }
                    show(app, ctx);
                },
                (false, app),
            );
        harness.run_steps(6);
        harness
    }

    fn repos_harness(
        repositories: serde_json::Value,
    ) -> egui_kittest::Harness<'static, (bool, App)> {
        dialog_harness(|app| {
            app.repositories = serde_json::from_value(repositories).unwrap();
            app.ui.repos_open = true;
        })
    }

    /// Source checks on `page` for APT failed, Flatpak unsupported and DNF
    /// partly read.
    fn checks_harness(
        page: Page,
        setup: impl FnOnce(&mut App),
    ) -> egui_kittest::Harness<'static, (bool, App)> {
        dialog_harness(|app| {
            app.catalog = ["apt", "flatpak", "dnf"]
                .map(|source| crate::model::Source {
                    source: source.into(),
                    available: true,
                    capabilities: vec!["installed".into(), "upgrade".into()],
                    ..crate::model::Source::default()
                })
                .to_vec();
            app.page = page;
            app.report.failures = serde_json::from_value(json!([
                {"source": "apt", "kind": "failed", "detail": "APT broke"},
                {"source": "flatpak", "kind": "unsupported", "detail": "No search here"},
                {"source": "dnf", "kind": "partial", "detail": "Some of DNF read"}
            ]))
            .unwrap();
            app.ui.checks_open = true;
            setup(app);
        })
    }

    fn retry_enabled(harness: &egui_kittest::Harness<'_, (bool, App)>) -> Vec<bool> {
        use egui_kittest::kittest::{NodeT, Queryable};
        harness
            .query_all_by_role_and_label(egui::accesskit::Role::Button, "Retry")
            .map(|button| !button.accesskit_node().is_disabled())
            .collect()
    }

    #[test]
    fn a_source_retries_unless_it_cannot_or_work_is_under_way() {
        let harness = checks_harness(Page::Installed, |_| {});
        assert_eq!(retry_enabled(&harness), [true, false, true]);
        let harness = checks_harness(Page::Installed, |app| app.busy = true);
        assert_eq!(retry_enabled(&harness), [false; 3]);
        // A search still to run would make the retry read a stale query.
        let harness = checks_harness(Page::Search, |app| {
            app.search_due = Some(std::time::Instant::now());
        });
        assert_eq!(retry_enabled(&harness), [false, false, false]);
        let harness = checks_harness(Page::Search, |_| {});
        assert_eq!(retry_enabled(&harness), [true, false, true]);
        let harness = checks_harness(Page::Installed, |app| {
            app.search_due = Some(std::time::Instant::now());
        });
        assert_eq!(retry_enabled(&harness), [true, false, true]);
    }

    #[test]
    fn a_retry_or_a_turn_off_closes_the_checks() {
        use egui_kittest::kittest::Queryable;
        let mut harness = checks_harness(Page::Installed, |_| {});
        // A source only partly read has something to show: it stays on.
        assert_eq!(harness.query_all_by_label("Turn off").count(), 2);
        harness.query_all_by_label("Retry").next().unwrap().click();
        harness.run_steps(2);
        assert!(!harness.state().1.ui.checks_open);
        let mut harness = checks_harness(Page::Installed, |_| {});
        harness
            .query_all_by_label("Turn off")
            .nth(1)
            .unwrap()
            .click();
        harness.run_steps(2);
        let app = &harness.state().1;
        assert!(!app.ui.checks_open);
        assert!(!app.enabled_sources().contains("flatpak"));
        assert!(app.enabled_sources().contains("apt"));
    }

    /// Screenshots that never finish loading, or load as a tall picture.
    struct Shots;

    impl egui::load::ImageLoader for Shots {
        fn id(&self) -> &str {
            concat!(module_path!(), "::Shots")
        }
        fn load(
            &self,
            _: &egui::Context,
            uri: &str,
            _: egui::load::SizeHint,
        ) -> egui::load::ImageLoadResult {
            match uri {
                "test://pending" => Ok(egui::load::ImagePoll::Pending { size: None }),
                "test://tall" => Ok(egui::load::ImagePoll::Ready {
                    image: std::sync::Arc::new(egui::ColorImage::filled([200, 2000], Color32::RED)),
                }),
                _ => Err(egui::load::LoadError::NotSupported),
            }
        }
        fn forget(&self, _: &str) {}
        fn forget_all(&self) {}
        fn byte_size(&self) -> usize {
            0
        }
    }

    /// The screenshot dialog's card in a window `height` tall.
    fn screenshot_card(uri: &str, height: f32) -> Rect {
        let mut harness = dialog_harness_at(vec2(1300.0, height), |_| {});
        harness.ctx.add_image_loader(std::sync::Arc::new(Shots));
        harness.state_mut().1.ui.screenshot = Some((uri.into(), "Shot".into()));
        harness.run_steps(4);
        harness
            .ctx
            .memory(|memory| memory.area_rect(Id::unique("screenshot")))
            .unwrap()
    }

    #[test]
    fn a_screenshot_takes_the_window_less_its_margins_up_to_a_limit() {
        let short = screenshot_card("test://tall", 600.0);
        let tall = screenshot_card("test://tall", 1000.0);
        let taller = screenshot_card("test://tall", 1200.0);
        // 440 points of picture in 600, 680 at most.
        assert_eq!(tall.height() - short.height(), 240.0);
        assert_eq!(taller.height(), tall.height());
        assert!(short.bottom() <= 600.0 && tall.bottom() <= 1000.0);
        // While it loads, a spinner holds the picture's place, in its middle.
        for (height, picture) in [(600.0, short), (1000.0, tall)] {
            let loading = screenshot_card("test://pending", height);
            assert_eq!(loading.height(), picture.height() - 4.0, "{height}");
        }
    }

    #[test]
    fn the_checks_close_from_their_button_or_escape() {
        use egui_kittest::kittest::Queryable;
        let mut harness = checks_harness(Page::Installed, |_| {});
        harness.get_by_label("Close (Esc)").click();
        harness.run_steps(2);
        assert!(!harness.state().1.ui.checks_open);
        let mut harness = checks_harness(Page::Installed, |_| {});
        harness.key_press(Key::Escape);
        harness.run_steps(2);
        assert!(!harness.state().1.ui.checks_open);
    }

    #[test]
    fn repository_cards_stack_their_lines_inside_the_dialog() {
        use egui_kittest::kittest::Queryable;
        let width = 1300.0;
        let long = "io.github.example.a_very_long_bundle_name_that_goes_on.flatpak";
        let harness = repos_harness(json!({
            "repositories": [
                {"backend": "flatpak", "name": "flathub", "title": "Flathub", "scope": "user",
                 "url": "https://dl.flathub.org/repo/", "enabled": true, "priority": 8},
                {"backend": "flatpak", "name": "bundle", "title": long, "scope": "system",
                 "url": "", "enabled": false, "priority": 0},
                {"backend": "apt", "name": "example", "scope": "system",
                 "title": "deb https://deb.example.invalid stable main",
                 "url": "https://deb.example.invalid", "enabled": true}
            ],
            "features": {"flatpak_user": true, "flatpak_system": true}
        }));
        // The dialog keeps its 850 point width, centred.
        let right = (width + 850.0) / 2.0;
        let flathub = harness.get_by_label("Flathub").rect();
        let title = harness.get_by_label_contains("a_very_long").rect();
        for priority in ["Priority 8", "Priority 0"] {
            let priority = harness.get_by_label(priority).rect();
            assert!(priority.right() <= right, "{priority:?}");
            assert!(
                priority.top() >= flathub.bottom(),
                "{priority:?} {flathub:?}"
            );
        }
        assert!(title.right() <= right, "{title:?}");
        assert!(harness.query_by_label("Flatpak, User").is_some());
        // A link shows under the name unless the name already holds it.
        assert!(harness
            .query_by_label("https://dl.flathub.org/repo/")
            .is_some());
        assert!(harness
            .query_by_label("https://deb.example.invalid")
            .is_none());
    }

    #[test]
    fn repository_controls_follow_what_each_place_allows() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let mut harness = repos_harness(json!({
            "repositories": [
                {"backend": "flatpak", "name": "flathub", "title": "Flathub", "scope": "user",
                 "enabled": true, "priority": 8},
                {"backend": "flatpak", "name": "fedora", "title": "Fedora", "scope": "system",
                 "enabled": true, "priority": 3},
                {"backend": "apt", "name": "main", "title": "Debian main", "scope": "system",
                 "enabled": true, "priority": 500}
            ],
            "features": {"flatpak_user": true, "flatpak_system": false}
        }));
        // Only the user's Flatpak repositories can change here.
        let ticks: Vec<bool> = harness
            .query_all_by_label("Enabled")
            .map(|tick| !tick.accesskit_node().is_disabled())
            .collect();
        assert_eq!(ticks, [true, false, false]);
        assert_eq!(harness.query_all_by_label("Remove repository").count(), 1);
        assert_eq!(harness.query_all_by_label("Raise priority").count(), 1);
        assert!(harness.query_by_label("Add Flatpak repository").is_some());
        // A change goes to the controller, which asks first.
        harness.get_by_label("Lower priority").click();
        harness.run_steps(2);
        let body = harness
            .state()
            .1
            .confirmation
            .as_ref()
            .map(|review| review.body.clone())
            .unwrap_or_default();
        assert!(
            body.starts_with("Set repository priority to 7\nflathub"),
            "{body}"
        );
    }

    #[test]
    fn priority_stays_between_0_and_9999_and_waits_while_busy() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let flathub = |priority: u32| {
            repos_harness(json!({
                "repositories": [{"backend": "flatpak", "name": "flathub", "scope": "user",
                                  "enabled": true, "priority": priority}],
                "features": {"flatpak_user": true}
            }))
        };
        let enabled = |harness: &egui_kittest::Harness<'_, (bool, App)>, label: &str| {
            !harness.get_by_label(label).accesskit_node().is_disabled()
        };
        for (priority, raise, lower) in [(0, true, false), (8, true, true), (9999, false, true)] {
            let harness = flathub(priority);
            assert_eq!(enabled(&harness, "Raise priority"), raise, "{priority}");
            assert_eq!(enabled(&harness, "Lower priority"), lower, "{priority}");
        }
        let mut harness = flathub(8);
        harness.state_mut().1.busy = true;
        harness.run_steps(2);
        for label in [
            "Raise priority",
            "Lower priority",
            "Remove repository",
            "Enabled",
        ] {
            assert!(!enabled(&harness, label), "{label}");
        }
    }

    #[test]
    fn a_busy_repositories_dialog_says_what_it_is_doing() {
        use egui_kittest::kittest::Queryable;
        let mut harness = repos_harness(json!({"repositories": []}));
        // An invalid change leaves a status line.
        harness
            .state_mut()
            .1
            .change_repository(json!({"backend": "flatpak"}));
        let status = harness.state().1.ctl.status().to_string();
        assert!(!status.is_empty());
        harness.run_steps(2);
        assert!(harness.query_by_label(&status).is_none());
        harness.state_mut().1.busy = true;
        harness.run_steps(2);
        assert!(harness.query_by_label(&status).is_some());
    }

    #[test]
    fn the_repositories_dialog_closes_from_its_button_or_escape() {
        use egui_kittest::kittest::Queryable;
        let mut harness = repos_harness(json!({"repositories": []}));
        harness.get_by_label("Close (Esc)").click();
        harness.run_steps(2);
        assert!(!harness.state().1.ui.repos_open);
        let mut harness = repos_harness(json!({"repositories": []}));
        harness.key_press(Key::Escape);
        harness.run_steps(2);
        assert!(!harness.state().1.ui.repos_open);
    }

    #[test]
    fn a_new_repository_starts_where_it_can_go_and_flags_only_wrong_text() {
        use egui_kittest::kittest::Queryable;
        for (user, system, starts_user) in [
            (true, false, true),
            (false, true, false),
            (true, true, false),
        ] {
            let mut harness = repos_harness(json!({
                "repositories": [],
                "features": {"flatpak_user": user, "flatpak_system": system}
            }));
            harness.get_by_label("Add Flatpak repository").click();
            harness.run_steps(2);
            let draft = harness.state().1.ui.add_repo.clone();
            assert_eq!(
                draft.map(|draft| draft.user),
                Some(starts_user),
                "{user} {system}"
            );
        }
        let mut harness = repos_harness(json!({"repositories": []}));
        harness.state_mut().1.ui.repos_open = false;
        let name_error = "Letters, numbers, dots, dashes or underscores. Can't start with a dash.";
        let url_error = "Enter an HTTPS .flatpakrepo URL.";
        for (name, url, wrong) in [
            ("", "", false),
            ("-beta", "http://example.invalid/beta.flatpakrepo", true),
            ("beta", "https://example.invalid/beta.flatpakrepo", false),
        ] {
            harness.state_mut().1.ui.add_repo = Some(AddRepo {
                name: name.into(),
                url: url.into(),
                user: true,
            });
            harness.run_steps(2);
            assert_eq!(
                harness.query_by_label(name_error).is_some(),
                wrong,
                "{name}"
            );
            assert_eq!(harness.query_by_label(url_error).is_some(), wrong, "{url}");
        }
    }

    #[test]
    fn a_long_review_scrolls_to_its_last_line() {
        use egui_kittest::kittest::Queryable;
        let items = (1..=300)
            .map(|n| model::ConfirmItem {
                title: format!("fixture-{n}"),
                ..model::ConfirmItem::default()
            })
            .collect();
        let mut harness = confirm_harness(model::Confirmation {
            action: "Install".into(),
            items,
            ..model::Confirmation::default()
        });
        harness.get_by_label("Show details").click();
        harness.run_steps(4);
        assert!(harness.query_by_label("fixture-1").is_some());
        assert!(harness.query_by_label("fixture-300").is_none());
        // Lines not laid out yet still hold room, so one scroll reaches
        // the end.
        harness.hover_at(harness.get_by_label("fixture-1").rect().center());
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Wheel,
            delta: vec2(0.0, -100_000.0),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
        });
        harness.run_steps(10);
        assert!(harness.query_by_label("fixture-300").is_some());
        assert!(harness.query_by_label("fixture-1").is_none());
    }

    #[test]
    fn a_line_shows_its_source_icon_unless_its_group_does() {
        use egui_kittest::kittest::Queryable;
        let item = |group: &str, icon_name: &str, title: &str| model::ConfirmItem {
            group: group.into(),
            icon_name: icon_name.into(),
            title: title.into(),
            ..model::ConfirmItem::default()
        };
        let harness = confirm_harness(model::Confirmation {
            action: "Install".into(),
            items: vec![
                item("", "package", "alone-marked"),
                item("", "", "alone-plain"),
                item("APT", "apt", "grouped-marked"),
                item("APT", "", "grouped-plain"),
            ],
            ..model::Confirmation::default()
        });
        let left = |title: &str| harness.get_by_label(title).rect().left();
        assert!(
            left("alone-marked") >= left("alone-plain") + 16.0,
            "{} {}",
            left("alone-marked"),
            left("alone-plain")
        );
        assert_eq!(left("grouped-marked"), left("grouped-plain"));
    }
}
