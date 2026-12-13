//! Draws the window from the [`App`]'s state: the sidebar, the page with
//! its list and details, and what floats above them (the Activity drawer,
//! dialogs, toasts). Each part is its own module.

mod activity;
mod adwaita;
mod aero;
mod breeze;
mod dialogs;
mod fluent;
mod frame;
mod gel;
pub mod icons;
mod liquid;
mod list;
mod luna;
mod page;
#[cfg(test)]
mod painted;
// The scenes differ by platform on purpose, so only Linux checks them.
#[cfg(test)]
#[cfg(target_os = "linux")]
mod scene;
#[cfg(test)]
#[cfg(target_os = "linux")]
#[path = "scene_tests.rs"]
mod scene_tests;
mod scrollbar;
mod settings_page;
mod shade;
mod skin;
pub mod theme;
pub mod widgets;
pub mod window;

use crate::{
    app::{App, WindowRequest},
    model::{self, Page, Tone},
    settings::Appearance,
    theme::Palette,
};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, Id, Key, Modifiers, Rect, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, Vec2,
};
pub use frame::{desktop, set_desktop, system_frame, Desktop};
pub use settings_page::Tab as SettingsTab;
use std::collections::{HashMap, HashSet};
use widgets::*;

/// What the window remembers that the app core doesn't need.
#[derive(Default)]
pub struct State {
    pub picker_open: bool,
    /// The sources the open picker shows ticked: the page's own, read
    /// again each frame, with the click of this frame.
    pub picker_draft: HashSet<String>,
    /// The search field asks for focus once, as the picker opens.
    pub picker_focus: bool,
    pub picker_search: String,
    pub picker_unavailable: bool,
    /// The picker's "Only duplicates", applied with the sources.
    pub picker_duplicates: bool,
    pub open_dialog: bool,
    pub open_link: String,
    /// The URL field asks for focus once, after the dialog becomes interactive.
    open_link_focused: bool,
    pub repos_open: bool,
    pub add_repo: Option<dialogs::AddRepo>,
    pub checks_open: bool,
    pub setup_open: bool,
    pub screenshot: Option<(String, String)>,
    /// The person flipped the details from how they start (open when short).
    pub confirm_details_flipped: bool,
    pub notice_output: bool,
    pub dependencies_open: bool,
    pub launch_draft: Option<page::LaunchDraft>,
    pub launch_save_error: String,
    pub source_draft: Option<(String, String)>,
    pub source_save_error: String,
    pub focus_search: bool,
    pub focus_filter: bool,
    pub focus_list: bool,
    pub list_focused: bool,
    pub keyboard_nav: bool,
    pub reveal_selection: bool,
    pub failed_images: HashSet<String>,
    pub hide_progress_for: Option<u64>,
    pub started: bool,
    pub settings_tab: SettingsTab,
    /// How tall each Activity card was when last shown, by entry, so the
    /// cards out of view keep their place without being laid out.
    pub activity_heights: HashMap<u64, f32>,
    /// Whether Activity was laid out once, out of sight if it never showed.
    pub activity_warm: bool,
}

/// Widths the layout switches at.
pub const RAIL_BELOW: f32 = 820.0;
/// The sidebar's width with icons only, by default, and as far as it drags.
const RAIL_WIDTH: f32 = 68.0;
/// macOS 27's rail is wider, so its traffic lights, which sit in it, fit.
const LIQUID_RAIL_WIDTH: f32 = 96.0;
const SIDEBAR_DEFAULT: f32 = 224.0;
const SIDEBAR_FLOOR: f32 = 168.0;
const SIDEBAR_MAX: f32 = 360.0;
/// The sidebar's width with icons only, in the style being drawn.
fn rail_width() -> f32 {
    if frame::seamless_title_bar(theme::skin().style) {
        LIQUID_RAIL_WIDTH
    } else {
        RAIL_WIDTH
    }
}
/// Dragged thinner than this, the sidebar drops to icons only.
const RAIL_SNAP: f32 = 120.0;
pub const MEDIUM_BELOW: f32 = 640.0;
pub const COMPACT_BELOW: f32 = 560.0;
pub const SPLIT_FROM: f32 = 600.0;

pub fn search_id() -> Id {
    Id::unique("pkgdeck-search")
}
pub fn filter_id() -> Id {
    Id::unique("pkgdeck-filter")
}

/// One frame of the window.
pub fn show(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    set_reduce_motion(&ctx, app.reduce_motion());
    ctx.set_theme(match app.settings.appearance {
        Appearance::System => egui::ThemePreference::System,
        Appearance::Light => egui::ThemePreference::Light,
        Appearance::Dark => egui::ThemePreference::Dark,
    });
    theme::set_scheme(&ctx, theme::Scheme::of(&app.settings));
    if !app.ui.started {
        app.ui.started = true;
        app.ui.focus_search = app.page == Page::Search;
    }
    app.refresh_items();
    keyboard(app, &ctx);
    dropped_files(app, &ctx);
    if ctx.input(|i| i.viewport().close_requested()) && !app.close_requested() {
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
    }

    let palette = Palette::current(&ctx);
    let window = ui.max_rect();
    // The older styles draw the window's own frame around the app.
    let full = frame::show(ui, window, "PkgDeck", &palette);
    skin::paint_canvas(ui.painter(), full, &palette);
    // A narrow window shows icons only; so does a sidebar dragged thin.
    let narrow = full.width() < RAIL_BELOW;
    let rail_width = rail_width();
    let stored = app.settings.sidebar_width.clamp(rail_width, SIDEBAR_MAX);
    let rail = narrow || stored < RAIL_SNAP;
    let splitter = Id::unique("sidebar-splitter");
    let dragging = ctx.dragged_id() == Some(splitter);
    let sidebar_width = glide(
        &ctx,
        Id::unique("sidebar-width"),
        if rail {
            rail_width
        } else {
            stored.max(SIDEBAR_FLOOR)
        },
        if dragging { 0.0 } else { LAYOUT },
    );
    // The frame's title bar paints the sidebar's colour this far, where the
    // sidebar runs up behind the window's buttons. The frame paints first,
    // so a new width shows on the next frame.
    let extent = Id::unique("sidebar-extent");
    let before = ctx.data(|data| data.get_temp::<f32>(extent));
    ctx.data_mut(|data| data.insert_temp(extent, sidebar_width));
    if before != Some(sidebar_width) {
        ctx.request_repaint();
    }
    let sidebar = Rect::from_min_size(full.min, vec2(sidebar_width, full.height()));
    let content = Rect::from_min_max(pos2(sidebar.right(), full.top()), full.max);
    sidebar_ui(app, ui, sidebar, rail);
    let resizing_sidebar = if !narrow {
        let mut resize_border = sidebar;
        if frame::seamless_title_bar(theme::skin().style) {
            // Nothing sets the title bar apart, so the border runs up
            // through it.
            resize_border.min.y = window.top();
        }
        sidebar_splitter(app, ui, resize_border, splitter)
    } else {
        false
    };
    content_ui(app, ui, content);
    activity::drawer(app, ui, full);
    dialogs::show(app, &ctx);
    toasts(app, ui, content);
    frame::edges(ui, window, resizing_sidebar);
}

/// The edge between the sidebar and the page, to drag.
fn sidebar_splitter(app: &mut App, ui: &mut Ui, sidebar: Rect, id: Id) -> bool {
    let ctx = ui.ctx().clone();
    let handle = Rect::from_center_size(
        pos2(sidebar.right(), sidebar.center().y),
        vec2(8.0, sidebar.height()),
    );
    let response = ui
        .interact(handle, id, Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::ResizeHorizontal);
    let active = response.hovered() || response.dragged();
    if response.dragged() {
        if let Some(pointer) = ctx.pointer_interact_pos() {
            app.settings.sidebar_width =
                (pointer.x - sidebar.left()).clamp(rail_width(), SIDEBAR_MAX);
        }
    }
    if response.double_clicked() {
        app.settings.sidebar_width = SIDEBAR_DEFAULT;
    }
    active
}

fn keyboard(app: &mut App, ctx: &egui::Context) {
    let dialog_open = app.confirm_open
        || app.ui.repos_open
        || app.ui.open_dialog
        || app.ui.checks_open
        || app.ui.setup_open
        || app.ui.screenshot.is_some()
        || app.ui.add_repo.is_some()
        || app.ui.picker_open;
    let command = |key: Key| ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, key));
    for (index, key) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5]
        .into_iter()
        .enumerate()
    {
        if !dialog_open && command(key) {
            app.open_page(Page::ALL[index]);
            focus_for_page(app);
        }
    }
    if dialog_open {
        return;
    }
    if command(Key::Comma) {
        app.open_page(Page::Settings);
    }
    if command(Key::J) {
        app.toggle_activity();
    }
    if command(Key::Q) {
        app.quit();
    }
    if command(Key::F) {
        match app.page {
            Page::Installed => app.ui.focus_filter = true,
            Page::Updates | Page::Clean => {
                if !app.ui.picker_open {
                    app.ui.picker_open = true;
                    dialogs::open_picker(app);
                }
            }
            _ => {
                if app.page != Page::Search {
                    app.open_page(Page::Search);
                }
                app.ui.focus_search = true;
            }
        }
    }
    if command(Key::L) && !app.items.is_empty() {
        app.ui.focus_list = true;
    }
    if command(Key::R) && app.page.lists() {
        app.refresh_page();
    }
    // Proposals and Update all also wait while updates are checked.
    let can_change = !app.busy || app.writing;
    if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::U))
        && app.page == Page::Updates
        && can_change
    {
        app.upgrade_updates();
    }
    if command(Key::I) && can_change {
        app.propose("install");
    }
    if command(Key::D)
        && can_change
        && app
            .selected_row()
            .is_some_and(|row| model::can_remove(row, &app.catalog))
    {
        app.propose("remove");
    }
    if command(Key::U) && can_change {
        app.propose("upgrade");
    }
    let back = ctx.input_mut(|i| {
        i.consume_key(Modifiers::ALT, Key::ArrowLeft)
            || (cfg!(target_os = "macos") && i.consume_key(Modifiers::COMMAND, Key::OpenBracket))
            || i.pointer.button_pressed(egui::PointerButton::Extra1)
    });
    if back && (app.opened.is_some() || app.page_open) && !app.review_on_page {
        app.close_page();
        app.ui.focus_list = true;
    }
    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        if app.drawer_open {
            app.drawer_open = false;
        } else if app.review_on_page {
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
    }
    if cfg!(target_os = "macos") && command(Key::W) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

fn focus_for_page(app: &mut App) {
    match app.page {
        Page::Search => app.ui.focus_search = true,
        Page::Settings => {}
        _ => app.ui.focus_list = true,
    }
}

fn dropped_files(app: &mut App, ctx: &egui::Context) {
    let dropped = ctx.input(|i| i.raw.dropped_files.clone());
    if dropped.len() == 1 {
        let path = dropped[0].path().to_owned();
        if !path.as_os_str().is_empty() {
            app.open_file(&path);
        }
    }
}

// ---------------------------------------------------------------------------
// Sidebar

fn sidebar_ui(app: &mut App, ui: &mut Ui, rect: Rect, rail: bool) {
    let ctx = ui.ctx().clone();
    let palette = Palette::current(&ctx);
    let painter = ui.painter_at(rect);
    let margin = if rail { 12.0 } else { 16.0 };
    let inner = rect.shrink2(vec2(margin, 0.0));
    let entry_height = 40.0;
    let top = rect.top() + 84.0;
    let entries = Rect::from_min_size(
        pos2(inner.left(), top),
        vec2(
            inner.width(),
            Page::ALL.len() as f32 * (entry_height + 4.0) - 4.0,
        ),
    );
    let logo_row = Rect::from_min_max(
        pos2(inner.left(), rect.top() + 24.0),
        pos2(inner.right(), rect.top() + 54.0),
    );
    let ink = skin::paint_sidebar(&painter, rect, logo_row, entries, &palette);
    // The logo and name, level with the page's heading.
    let logo = Rect::from_min_size(
        pos2(
            inner.left()
                + (if rail {
                    (inner.width() - 30.0) / 2.0
                } else {
                    4.0
                }),
            rect.top() + 24.0,
        ),
        Vec2::splat(30.0),
    );
    theme::paint_logo(&painter, logo, &palette);
    let name_shown = ease(&ctx, Id::unique("sidebar-names"), !rail, LAYOUT);
    // The names, the app's and each section's, show while more than 2% of
    // them does.
    let names = name_shown > 0.02;
    if names {
        painter.text(
            pos2(logo.right() + 10.0, logo.center().y),
            Align2::LEFT_CENTER,
            "PkgDeck",
            theme::bold(19.0),
            alpha(ink.name.unwrap_or(palette.ink), name_shown),
        );
    }
    // The sections.
    let current = Page::ALL.iter().position(|p| *p == app.page).unwrap_or(0);
    let pill_y = glide(
        &ctx,
        Id::unique("nav-pill"),
        top + current as f32 * (entry_height + 4.0),
        LAYOUT,
    );
    let pill = Rect::from_min_size(
        pos2(inner.left(), pill_y),
        vec2(inner.width(), entry_height),
    );
    // Styles that fill the pill solid draw what's on it in their own ink.
    let pill_ink = skin::paint_selection(&painter, pill, &palette);
    if !rail && skin::selection_bar() {
        painter.rect_filled(
            Rect::from_min_size(
                pos2(pill.left(), pill.top() + 10.0),
                vec2(3.0, entry_height - 20.0),
            ),
            theme::round(2),
            palette.accent,
        );
    }
    for (index, page) in Page::ALL.into_iter().enumerate() {
        let entry = Rect::from_min_size(
            pos2(inner.left(), top + index as f32 * (entry_height + 4.0)),
            vec2(inner.width(), entry_height),
        );
        let response = ui
            .interact(entry, Id::unique(("nav", page.name())), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, true, page == app.page, page.name())
        });
        let hover = ease(
            &ctx,
            response.id.with("hover"),
            response.hovered() && page != app.page,
            FEEDBACK,
        );
        painter.rect_filled(entry, theme::round(10), alpha(palette.ink, hover * 0.05));
        let is_current = page == app.page;
        let color = if is_current {
            pill_ink.unwrap_or(palette.accent)
        } else if let Some(link) = ink.entries {
            link
        } else if let Some(icons) = ink.icons {
            icons
        } else {
            mix(palette.muted, palette.ink, hover)
        };
        let icon_x = if rail {
            entry.center().x - 10.0
        } else {
            entry.left() + 14.0
        };
        theme::paint_icon(
            &painter,
            Rect::from_min_size(pos2(icon_x, entry.center().y - 10.0), Vec2::splat(20.0)),
            page.icon(),
            color,
        );
        if names {
            painter.text(
                pos2(entry.left() + 46.0, entry.center().y),
                Align2::LEFT_CENTER,
                page.name(),
                if is_current {
                    theme::bold(14.5)
                } else {
                    theme::font(14.5)
                },
                alpha(
                    if is_current {
                        pill_ink.unwrap_or(palette.ink)
                    } else if let Some(link) = ink.entries {
                        link
                    } else {
                        mix(palette.muted, palette.ink, 0.55 + hover * 0.45)
                    },
                    name_shown,
                ),
            );
        }
        // Updates waiting, from the last background check.
        if page == Page::Updates && app.background.available > 0 {
            let count = app.background.available.to_string();
            let pop = appear(
                &ctx,
                response.id.with("badge"),
                REVEAL,
                egui::emath::easing::back_out,
            );
            // In the rail, smaller and up in the corner, clear of the icon.
            let (center, size) = if rail {
                (pos2(entry.center().x + 15.0, entry.top() + 6.0), 0.8)
            } else {
                (pos2(entry.right() - 20.0, entry.center().y), 1.0)
            };
            paint_badge(
                ui,
                center,
                &count,
                palette.accent,
                palette.accent_ink,
                pop * size,
            );
        }
        if rail {
            response.clone().on_hover_text(page.name());
        }
        if response.clicked() {
            app.open_page(page);
            focus_for_page(app);
        }
    }
}

// ---------------------------------------------------------------------------
// The page

fn content_ui(app: &mut App, ui: &mut Ui, rect: Rect) {
    let ctx = ui.ctx().clone();
    let margin = if rect.width() + 224.0 < RAIL_BELOW {
        14.0
    } else {
        28.0
    };
    let inner = rect.shrink2(vec2(margin, 0.0));
    let inner = Rect::from_min_max(
        pos2(inner.left(), rect.top() + 20.0),
        pos2(inner.right(), rect.bottom() - margin.min(20.0)),
    );
    // Each page fades and rises into place.
    let entered = progress_since(&ctx, app.page_changed.elapsed().as_secs_f32(), 0.16);
    let lift = (1.0 - entered) * 10.0;
    let inner = inner.translate(vec2(0.0, lift));
    ui.scope_builder(UiBuilder::new().max_rect(inner).id_salt("content"), |ui| {
        ui.multiply_opacity(0.35 + 0.65 * entered);
        ui.spacing_mut().item_spacing = vec2(10.0, 12.0);
        header(app, ui);
        if app.opened.is_some() {
            let rest = ui.available_rect_before_wrap();
            page::opened_page(app, ui, rest);
            return;
        }
        match app.page {
            Page::Search => search_field(app, ui),
            Page::Installed => installed_filters(app, ui),
            Page::Settings => {
                settings_page::show(app, ui);
                return;
            }
            _ => {}
        }
        if app.opening {
            opening_row(app, ui);
        }
        progress_line(app, ui);
        notice_banner(app, ui);
        let actions = page_actions_height(app);
        let mut rest = ui.available_rect_before_wrap();
        rest.max.x = inner.right();
        let main = Rect::from_min_max(rest.min, pos2(rest.right(), rest.bottom() - actions));
        main_area(app, ui, main);
        if actions > 0.0 {
            let row = Rect::from_min_max(pos2(rest.left(), main.bottom() + 12.0), rest.max);
            ui.scope_builder(
                UiBuilder::new()
                    .max_rect(row)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
                |ui| {
                    page_actions(app, ui);
                },
            );
        }
    });
}

/// The width of the clear button at the filter's right end.
const CLEAR_WIDTH: f32 = 34.0;

/// The × at the right end of the filter button `chip`. True when clicked.
fn clear_filter_button(ui: &mut Ui, chip: Rect) -> bool {
    let palette = Palette::current(ui.ctx());
    let rect = Rect::from_min_max(pos2(chip.right() - CLEAR_WIDTH, chip.top()), chip.max);
    let response = ui
        .interact(rect, ui.scope_id().with("clear-filter"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Clear filter"));
    let hover = ease(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        FEEDBACK,
    );
    let painter = ui.painter();
    painter.rect_filled(
        rect.shrink(5.0),
        theme::round(theme::SMALL_RADIUS),
        alpha(palette.accent, hover * 0.16),
    );
    painter.vline(
        rect.left(),
        (rect.top() + 9.0)..=(rect.bottom() - 9.0),
        Stroke::new(1.0, alpha(palette.accent, 0.35 * (1.0 - hover))),
    );
    let icon = Rect::from_center_size(rect.center(), Vec2::splat(16.0));
    theme::paint_icon(painter, icon, "cancel", palette.accent);
    response.on_hover_text("Clear filter").clicked()
}

fn header(app: &mut App, ui: &mut Ui) {
    let palette = Palette::current(ui.ctx());
    let width = ui.available_width();
    ui.horizontal(|ui| {
        ui.set_min_height(38.0);
        let title = ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.label(
                egui::RichText::new(app.page.name())
                    .font(skin::heading())
                    .color(palette.ink),
            );
            if app.page != Page::Settings && app.opened.is_none() {
                let (line, hover) = list::subtitle(app);
                ui.horizontal(|ui| {
                    // The line's place is kept when it is empty, so the
                    // page doesn't jump when the list appears.
                    let response = ui.label(
                        egui::RichText::new(if line.is_empty() { " " } else { &line })
                            .font(theme::font(13.0))
                            .color(palette.muted),
                    );
                    if let Some(hover) = hover {
                        response.on_hover_text(hover);
                    }
                    let (slot, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                    if (app.busy && !app.writing || app.refreshing) && !app.items.is_empty() {
                        paint_spinner(ui, slot, palette.accent);
                    }
                });
            }
        });
        let room = width - title.response.rect.width();
        let mut fit = Fit::new(ui.ctx(), width < 600.0, room);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if app.page.filters_sources() && app.opened.is_none() {
                let sources = app.page_sources.contains_key(&app.page);
                let duplicates = app.page == Page::Installed && app.duplicates_only;
                let filtered = sources || duplicates;
                let label = match (sources, duplicates) {
                    (true, true) => format!("{}, duplicates", app.source_summary(app.page)),
                    (false, true) => "Duplicates".into(),
                    _ => app.source_summary(app.page),
                };
                // The clear button sits inside the filter's right end, so
                // turning a filter on doesn't move the button or its menu.
                let response = fit.show(
                    ui,
                    Button::new(
                        if filtered {
                            Look::Soft(Tone::Accent)
                        } else {
                            Look::Secondary
                        },
                        &label,
                    )
                    .icon("filter")
                    .trailing(if filtered { CLEAR_WIDTH } else { 0.0 }),
                );
                let cleared = filtered && clear_filter_button(ui, response.rect);
                if cleared {
                    dialogs::clear_filter(app);
                } else if response.clicked() {
                    app.ui.picker_open = !app.ui.picker_open;
                    if app.ui.picker_open {
                        dialogs::open_picker(app);
                    }
                }
                dialogs::source_picker(app, ui, &response);
            }
            let working = app.writing;
            let count = app.queued_count() + usize::from(working);
            let response = fit.show(
                ui,
                Button::new(
                    if working {
                        Look::Soft(Tone::Accent)
                    } else {
                        Look::Secondary
                    },
                    if working { "Working" } else { "Activity" },
                )
                .icon("activity")
                .tooltip("Activity (Ctrl+J)"),
            );
            let pop = ui.ctx().animate_bool_with_time_and_easing(
                Id::unique("activity-badge"),
                count > 0,
                secs(ui.ctx(), REVEAL),
                egui::emath::easing::back_out,
            );
            // Nothing shows at no size, so the badge shrinks away with its
            // last count.
            paint_badge(
                ui,
                response.rect.right_top() + vec2(-4.0, 4.0),
                &count.max(1).to_string(),
                palette.accent,
                palette.accent_ink,
                pop,
            );
            // A failure waits in Activity: a dot until it is opened.
            let dot = ui.ctx().animate_bool_with_time_and_easing(
                Id::unique("activity-failure"),
                app.failure_unseen && count == 0,
                secs(ui.ctx(), REVEAL),
                egui::emath::easing::back_out,
            );
            if dot > 0.0 {
                let center = response.rect.right_top() + vec2(-6.0, 6.0);
                ui.painter()
                    .circle_filled(center, 6.0 * dot, palette.surface);
                ui.painter()
                    .circle_filled(center, 4.5 * dot, palette.warning);
            }
            if response.clicked() {
                app.toggle_activity();
            }
            if app.page.lists() && app.opened.is_none() {
                let refreshing = app.busy && (!app.writing || app.checking_updates);
                if refreshing {
                    // One control: the spinner shows the work, a click stops it.
                    let response = fit.show(
                        ui,
                        Button::new(Look::Secondary, "Cancel")
                            .icon("cancel")
                            .loading(true)
                            .tooltip("Stop refreshing this page"),
                    );
                    if response.clicked() {
                        app.cancel();
                    }
                } else {
                    let response = fit.show(
                        ui,
                        Button::new(Look::Secondary, "Refresh")
                            .icon("refresh")
                            .tooltip("Refresh this page (Ctrl+R)")
                            .enabled(!app.busy && app.confirmation.is_none()),
                    );
                    if response.clicked() {
                        app.refresh_page();
                    }
                }
            }
            source_checks_button(app, ui, &mut fit);
            let adoptable = adoptable_appimages(app);
            if adoptable > 0 {
                let label = format!("Manage {adoptable} AppImages");
                if fit
                    .show(
                        ui,
                        Button::new(Look::Secondary, &label)
                            .icon("install")
                            .tooltip(format!("Manage {adoptable} AppImages with PkgDeck"))
                            .enabled(app.can_act() && app.retained.is_none()),
                    )
                    .clicked()
                {
                    app.propose("adopt-all");
                }
            }
            let can_open_files = !model::file_patterns(&app.catalog).is_empty();
            if app.page == Page::Search && can_open_files && app.opened.is_none() {
                let response = fit.show(
                    ui,
                    Button::new(Look::Secondary, "Install from file…")
                        .icon("package")
                        .tooltip("Install from a file or link")
                        .enabled(!app.writing),
                );
                if response.clicked() {
                    app.c().check_sources();
                    app.react();
                    app.ui.open_link.clear();
                    app.ui.open_dialog = true;
                }
            }
            fit.keep(ui.ctx());
        });
    });
}

/// Whether the header's buttons show their labels: only while they all fit
/// beside the title. Their labelled width is measured as they are drawn and
/// used from the next frame; a frame drawn the wrong way is discarded.
struct Fit {
    compact: bool,
    narrow: bool,
    room: f32,
    needed: f32,
}

impl Fit {
    fn id() -> Id {
        Id::unique("header-labelled-width")
    }

    fn new(ctx: &egui::Context, narrow: bool, room: f32) -> Self {
        let needed = ctx.data(|data| data.get_temp::<f32>(Self::id()));
        Self {
            compact: narrow || needed.is_some_and(|needed| needed > room),
            narrow,
            room,
            needed: 0.0,
        }
    }

    fn show(&mut self, ui: &mut Ui, button: Button<'_>) -> egui::Response {
        self.needed += button.full_width(ui) + ui.spacing().item_spacing.x;
        button.icon_only(self.compact).show(ui)
    }

    fn keep(self, ctx: &egui::Context) {
        ctx.data_mut(|data| data.insert_temp(Self::id(), self.needed));
        if self.compact != (self.narrow || self.needed > self.room) {
            ctx.request_discard("header labels");
        }
    }
}

fn search_field(app: &mut App, ui: &mut Ui) {
    let field = Field::new(&mut app.query, "Search apps and packages", search_id())
        .icon("search")
        .large()
        .show(ui);
    if app.ui.focus_search {
        app.ui.focus_search = false;
        app.ui.focus_list = false;
        field.response.request_focus();
    }
    if field.response.changed() || field.cleared {
        app.typed_query();
    }
    if field.submitted {
        app.submit_search();
        field.response.request_focus();
    }
    if field.response.has_focus()
        && ui.input(|i| i.key_pressed(Key::ArrowDown))
        && !app.items.is_empty()
    {
        app.ui.focus_list = true;
        app.ui.keyboard_nav = true;
        app.choose(0, false);
    }
}

fn installed_filters(app: &mut App, ui: &mut Ui) {
    let field = Field::new(&mut app.filter, "Filter installed packages", filter_id())
        .icon("filter")
        .width(ui.available_width())
        .show(ui);
    if app.ui.focus_filter {
        app.ui.focus_filter = false;
        app.ui.focus_list = false;
        field.response.request_focus();
    }
    if field.response.changed() || field.cleared {
        app.invalidate();
    }
    if field.response.has_focus()
        && ui.input(|i| i.key_pressed(Key::ArrowDown) || i.key_pressed(Key::Enter))
        && !app.items.is_empty()
    {
        app.ui.focus_list = true;
        app.ui.keyboard_nav = true;
        app.choose(0, false);
    }
}

/// The AppImages on Installed that PkgDeck could manage, when there's
/// more than one to manage at once.
fn adoptable_appimages(app: &App) -> usize {
    if app.page != Page::Installed || app.opened.is_some() {
        return 0;
    }
    let count = app
        .rows
        .iter()
        .filter(|row| row.source == "appimage" && model::can_adopt(row, &app.catalog))
        .count();
    if count >= 2 {
        count
    } else {
        0
    }
}

fn opening_row(app: &mut App, ui: &mut Ui) {
    let palette = Palette::current(ui.ctx());
    ui.horizontal(|ui| {
        spinner(ui, 18.0, palette.accent);
        ui.label(egui::RichText::new("Opening…").color(palette.muted));
        if Button::new(Look::Flat, "Cancel").small().show(ui).clicked() {
            app.cancel();
        }
    });
}

/// The running change: what it is, how far along, and Cancel.
pub fn progress_line(app: &mut App, ui: &mut Ui) {
    if !app.writing || app.progress.label.is_empty() || app.checking_updates {
        return;
    }
    if app.drawer_open {
        return;
    }
    progress_card(app, ui, "progress-line");
}

pub fn progress_card(app: &mut App, ui: &mut Ui, salt: &str) {
    let palette = Palette::current(ui.ctx());
    let progress = app.progress.clone();
    let frame = card(&palette).inner_margin(egui::Margin::symmetric(14, 10));
    show_card(ui, frame, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            spinner(ui, 16.0, palette.accent);
            let label_width = (ui.available_width() * 0.42).max(120.0);
            let galley = one_line(
                ui,
                &progress.label,
                theme::bold(14.0),
                palette.ink,
                label_width,
            );
            let (rect, response) =
                ui.allocate_exact_size(vec2(galley.size().x, 20.0), Sense::hover());
            // Painted, so screen readers get the words in full here.
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Label, true, &progress.label)
            });
            ui.painter().galley(
                pos2(rect.left(), rect.center().y - galley.size().y / 2.0),
                galley,
                palette.ink,
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if Button::new(Look::Flat, "Cancel")
                    .small()
                    .icon("cancel")
                    .show(ui)
                    .clicked()
                {
                    app.cancel();
                }
                let count = progress.count();
                if !count.is_empty() {
                    ui.label(
                        egui::RichText::new(count)
                            .font(theme::mono(12.5))
                            .color(palette.muted),
                    );
                }
                let (bar, _) = ui
                    .allocate_exact_size(vec2(ui.available_width().max(40.0), 6.0), Sense::hover());
                paint_bar(
                    ui,
                    bar,
                    progress.bar(),
                    palette.accent,
                    Id::unique(("bar", salt)),
                );
            });
        });
    });
}

fn notice_banner(app: &mut App, ui: &mut Ui) {
    let notice = app.notice.clone();
    // Only what needs the person now, and only where it happened. Activity
    // keeps it for everywhere else.
    if notice.is_empty() || notice.is_toast() || app.notice_page != app.page {
        return;
    }
    let palette = Palette::current(ui.ctx());
    let color = if notice.kind == "error" {
        palette.danger
    } else {
        palette.warning
    };
    egui::Frame::new()
        .fill(alpha(color, if palette.dark { 0.12 } else { 0.08 }))
        .stroke(Stroke::new(1.0, alpha(color, 0.35)))
        .corner_radius(theme::round(12))
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // The buttons claim their width first, so a long message wraps
            // beside them instead of running under them.
            egui::containers::Sides::new().shrink_left().wrap().show(
                ui,
                |ui| {
                    let (icon, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                    theme::paint_icon(ui.painter(), icon, "warning", color);
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new(&notice.title)
                                .font(theme::bold(14.5))
                                .color(palette.ink),
                        );
                        if !notice.detail.is_empty() {
                            ui.label(egui::RichText::new(&notice.detail).color(palette.muted));
                        }
                    });
                },
                |ui| {
                    if icon_button(ui, "cancel", "Dismiss", palette.muted, true).clicked() {
                        app.c().dismiss_notice();
                        app.react();
                        app.ui.notice_output = false;
                    }
                    if notice.retry
                        && Button::new(Look::Soft(Tone::Accent), "Retry")
                            .small()
                            .icon("refresh")
                            .enabled(!app.busy)
                            .show(ui)
                            .clicked()
                    {
                        app.c().retry_change();
                        app.react();
                    }
                    output_toggle(
                        ui,
                        &mut app.ui.notice_output,
                        &notice.output,
                        ["Show details", "Hide details"],
                    );
                },
            );
            output_box(ui, app.ui.notice_output, &notice.output, "notice-output");
        });
}

/// Sources this page couldn't check, as one small button beside Activity
/// instead of a banner. It opens the checks, with Retry and Turn off. An
/// empty list says so in its place instead.
fn source_checks_button(app: &mut App, ui: &mut Ui, fit: &mut Fit) {
    if !app.page.lists() || app.opened.is_some() || app.items.is_empty() {
        return;
    }
    let failures = app.read_failures();
    if failures.is_empty() {
        return;
    }
    let title = model::failure_title(&failures);
    let tooltip = if app.page == Page::Updates {
        format!("{title}. Update all will retry the check.")
    } else {
        title.clone()
    };
    if fit
        .show(
            ui,
            Button::new(Look::Soft(Tone::Warning), &title)
                .icon("warning")
                .tooltip(tooltip),
        )
        .clicked()
    {
        app.ui.checks_open = true;
    }
}

/// The list, with the selected row's page beside or over it.
fn main_area(app: &mut App, ui: &mut Ui, rect: Rect) {
    let ctx = ui.ctx().clone();
    let selected_panel = app.selected_row().map(|row| row.is_package());
    let showing_page = app.page_open && selected_panel == Some(true);
    let showing_panel = selected_panel == Some(false);
    let wants_side = showing_page || showing_panel;
    let split = rect.width() >= SPLIT_FROM;
    let open = ease(&ctx, Id::unique("details-open"), wants_side, LAYOUT);
    if !split {
        // Narrow windows show one at a time: the page slides over the list.
        if wants_side || open > 0.0 {
            let offset = (1.0 - open) * 40.0;
            if open < 1.0 {
                list::list_card(app, ui, rect);
            }
            let page_rect = rect.translate(vec2(offset, 0.0));
            ui.scope_builder(
                UiBuilder::new().max_rect(page_rect).id_salt("narrow-page"),
                |ui| {
                    // The page and its cover fade in together, once.
                    ui.multiply_opacity(open);
                    ui.painter().rect_filled(
                        page_rect,
                        theme::round(12),
                        Palette::current(&ctx).canvas,
                    );
                    if wants_side {
                        page::side(app, ui, page_rect, true);
                    }
                },
            );
        } else {
            list::list_card(app, ui, rect);
        }
        return;
    }
    let share = if app.settings.details_width > 0.0 {
        app.settings.details_width.clamp(0.3, 0.65)
    } else {
        0.44
    };
    let side_width = (rect.width() * share).clamp(280.0, rect.width() - 280.0) * open;
    let gap = 14.0 * open;
    let list_rect = Rect::from_min_max(
        rect.min,
        pos2(rect.right() - side_width - gap, rect.bottom()),
    );
    list::list_card(app, ui, list_rect);
    if open > 0.0 {
        let side_rect = Rect::from_min_max(pos2(list_rect.right() + gap, rect.top()), rect.max);
        // The splitter between them.
        let handle = Rect::from_center_size(
            pos2(list_rect.right() + gap / 2.0, rect.center().y),
            vec2(12.0, rect.height()),
        );
        let response = ui
            .interact(
                handle,
                Id::unique("details-splitter"),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(CursorIcon::ResizeHorizontal);
        let active = response.hovered() || response.dragged();
        let shown = ease(&ctx, response.id.with("hover"), active, FEEDBACK);
        if shown > 0.0 {
            ui.painter().rect_filled(
                Rect::from_center_size(handle.center(), vec2(3.0, 44.0)),
                theme::round(2),
                alpha(Palette::current(&ctx).accent, shown),
            );
        }
        if response.dragged() {
            let width = rect.right() - ctx.pointer_interact_pos().map_or(side_rect.left(), |p| p.x);
            app.settings.details_width = (width / rect.width()).clamp(0.3, 0.65);
        }
        if response.double_clicked() {
            app.settings.details_width = 0.0;
        }
        let slide = (1.0 - open) * 24.0;
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(side_rect.translate(vec2(slide, 0.0)))
                .id_salt("side-page"),
            |ui| {
                ui.multiply_opacity(open);
                if wants_side {
                    page::side(app, ui, side_rect.translate(vec2(slide, 0.0)), false);
                }
            },
        );
    }
}

/// How much the checked tasks free. Data is never in a batch.
fn clean_all_frees(app: &App) -> u64 {
    let rows = app.shown_rows();
    // Rows may be on their way while a list reloads.
    app.items
        .iter()
        .filter_map(|item| rows.get(item.raw))
        .filter(|row| row.batch_cleanable() && app.row_checked(row))
        .filter_map(|row| row.bytes)
        .sum()
}

fn page_actions_height(app: &App) -> f32 {
    // Rows may be on their way while a list reloads.
    let rows = app.shown_rows();
    let shown =
        |keep: fn(&model::Row) -> bool| app.items.iter().any(|i| rows.get(i.raw).is_some_and(keep));
    let any = match app.page {
        Page::Updates => shown(model::Row::selectable_update),
        Page::Clean => shown(model::Row::batch_cleanable),
        _ => false,
    };
    if any {
        CONTROL_HEIGHT + 12.0
    } else {
        0.0
    }
}

fn page_actions(app: &mut App, ui: &mut Ui) {
    let width = ui.available_width();
    match app.page {
        Page::Updates => {
            let rows = app.shown_rows();
            let unchecked = app
                .items
                .iter()
                .filter(|i| {
                    rows[i.raw].selectable_update()
                        && app.unchecked.contains(&rows[i.raw].identity())
                })
                .count();
            // Every update that can be selected and isn't unchecked.
            let to_run = app.updates_to_run();
            let label = if unchecked == 0 {
                "Update all".to_owned()
            } else if width < 560.0 {
                "Update".to_owned()
            } else {
                format!("Update selected ({to_run})")
            };
            if to_run > 0
                && Button::new(Look::Primary, &label)
                    .icon("updates")
                    .tooltip("Ctrl+Shift+U")
                    .enabled(!app.checking_updates && !(app.busy && !app.writing))
                    .show(ui)
                    .clicked()
            {
                app.upgrade_updates();
            }
            let narrow = width < 420.0;
            // One button: Select all until everything is, then Select none.
            if unchecked > 0
                && Button::new(Look::Secondary, "Select all")
                    .icon("installed")
                    .icon_only(narrow)
                    .show(ui)
                    .clicked()
            {
                app.unchecked.clear();
            }
            if unchecked == 0
                && to_run > 0
                && Button::new(Look::Secondary, "Select none")
                    .icon("cancel")
                    .icon_only(narrow)
                    .show(ui)
                    .clicked()
            {
                let rows = app.shown_rows();
                let all: HashSet<String> = app
                    .items
                    .iter()
                    .map(|i| &rows[i.raw])
                    .filter(|row| row.selectable_update())
                    .map(model::Row::identity)
                    .collect();
                app.unchecked = all;
            }
        }
        Page::Clean => {
            let rows = app.shown_rows();
            let selectable: Vec<_> = app
                .items
                .iter()
                .filter_map(|item| rows.get(item.raw))
                .filter(|row| row.batch_cleanable())
                .map(|row| app.row_checked(row))
                .collect();
            let total = selectable.len();
            let selected = selectable.iter().filter(|checked| **checked).count();
            // Tasks Select all would check that aren't yet.
            let missing = app
                .items
                .iter()
                .filter_map(|item| rows.get(item.raw))
                .filter(|row| app.select_all_checks(row) && !app.row_checked(row))
                .count();
            let bytes = clean_all_frees(app);
            let action = if selected == total {
                "Clean all"
            } else {
                "Clean selected"
            };
            let label = if bytes == 0 {
                action.to_owned()
            } else {
                format!("{action} ({})", model::size(bytes))
            };
            if selected > 0
                && Button::new(Look::Solid(Tone::Danger), &label)
                    .icon("remove")
                    .enabled(app.can_act() && app.retained.is_none())
                    .show(ui)
                    .clicked()
            {
                app.clean_selected();
            }
            let narrow = width < 420.0;
            if missing > 0
                && Button::new(Look::Secondary, "Select all")
                    .icon("installed")
                    .icon_only(narrow)
                    .tooltip(if selected + missing < total {
                        "Tasks that start unchecked stay that way until you check them"
                    } else {
                        "Select all"
                    })
                    .show(ui)
                    .clicked()
            {
                app.set_all_checked(true);
            }
            if missing == 0
                && selected > 0
                && Button::new(Look::Secondary, "Select none")
                    .icon("cancel")
                    .icon_only(narrow)
                    .show(ui)
                    .clicked()
            {
                app.set_all_checked(false);
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Toasts

fn toasts(app: &mut App, ui: &mut Ui, content: Rect) {
    let ctx = ui.ctx().clone();
    let palette = Palette::current(&ctx);
    let mut bottom = content.bottom() - 24.0 - page_actions_height(app);
    for restart in [true, false] {
        let toast = if restart {
            app.restart_toast.clone()
        } else {
            app.toast.clone()
        };
        let id = Id::unique(("toast", restart));
        let shown = ease(&ctx, id, toast.is_some(), REVEAL);
        let Some(toast) = toast else { continue };
        let width = 460.0f32.min(content.width() - 32.0);
        let text_width = ToastParts::text_width(width, toast.action.is_some());
        let text = wrapped(
            ui,
            &toast.text,
            theme::font(14.0),
            palette.ink,
            text_width,
            3,
        );
        let height = (text.size().y + 28.0).max(52.0);
        let rect = Rect::from_min_size(
            pos2(
                content.center().x - width / 2.0,
                bottom - height + (1.0 - shown) * 14.0,
            ),
            vec2(width, height),
        );
        bottom = rect.top() - 10.0;
        let area = egui::Area::new(id.with("area"))
            .order(egui::Order::Foreground)
            .fixed_pos(rect.min)
            .show(&ctx, |ui| {
                ui.multiply_opacity(shown);
                let (frame_rect, response) = ui.allocate_exact_size(rect.size(), Sense::hover());
                let parts = ToastParts::new(frame_rect, toast.action.is_some());
                ui.painter().add(
                    egui::epaint::Shadow {
                        offset: [0, 4],
                        blur: 18,
                        spread: 0,
                        color: Color32::from_black_alpha(if palette.dark { 90 } else { 30 }),
                    }
                    .as_shape(frame_rect, theme::round(12)),
                );
                ui.painter().rect(
                    frame_rect,
                    theme::round(12),
                    palette.surface,
                    Stroke::new(1.0, palette.strong_line),
                    StrokeKind::Inside,
                );
                let color = tone(&palette, toast.tone);
                let icon = match toast.tone {
                    Tone::Success => "installed",
                    Tone::Danger | Tone::Warning => "warning",
                    _ => "info",
                };
                theme::paint_icon(
                    ui.painter(),
                    Rect::from_center_size(
                        pos2(frame_rect.left() + 24.0, frame_rect.center().y),
                        Vec2::splat(20.0),
                    ),
                    icon,
                    color,
                );
                ui.painter().galley(
                    pos2(parts.text_left, frame_rect.center().y - text.size().y / 2.0),
                    text.clone(),
                    palette.ink,
                );
                let mut ui_close = ui.new_child(UiBuilder::new().max_rect(parts.close));
                if icon_button(&mut ui_close, "cancel", "Close", palette.muted, true).clicked() {
                    if restart {
                        app.restart_toast = None;
                    } else {
                        app.hide_toast();
                    }
                }
                if let (Some(action), Some(action_rect)) = (toast.action, parts.action) {
                    let label = match action {
                        crate::app::ToastAction::Undo => "Undo",
                        crate::app::ToastAction::Restart => "Restart",
                        crate::app::ToastAction::Details => "Details",
                    };
                    let mut ui_action = ui.new_child(
                        UiBuilder::new()
                            .max_rect(action_rect)
                            .layout(egui::Layout::right_to_left(egui::Align::Center)),
                    );
                    if Button::new(Look::Soft(Tone::Accent), label)
                        .small()
                        .show(&mut ui_action)
                        .clicked()
                    {
                        app.toast_action(action);
                    }
                }
                response.hovered()
            });
        // Hovering keeps it up.
        if area.inner {
            if restart {
                if let Some(t) = &mut app.restart_toast {
                    t.shown = std::time::Instant::now();
                }
            } else if let Some(t) = &mut app.toast {
                t.shown = std::time::Instant::now();
            }
        }
    }
}

/// Where a toast's text, button and close cross go. The text stops
/// before the button, so a long line wraps instead of running under it.
struct ToastParts {
    text_left: f32,
    text_right: f32,
    close: Rect,
    action: Option<Rect>,
}

impl ToastParts {
    fn new(frame: Rect, has_action: bool) -> Self {
        let close = Rect::from_center_size(
            pos2(frame.right() - 24.0, frame.center().y),
            Vec2::splat(30.0),
        );
        let action = has_action.then(|| {
            Rect::from_min_size(
                pos2(close.left() - 86.0, frame.center().y - 15.0),
                vec2(80.0, 30.0),
            )
        });
        Self {
            text_left: frame.left() + 46.0,
            text_right: action.unwrap_or(close).left() - 12.0,
            close,
            action,
        }
    }
    /// How wide the text may wrap in a toast this wide.
    fn text_width(width: f32, has_action: bool) -> f32 {
        let parts = Self::new(
            Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 52.0)),
            has_action,
        );
        parts.text_right - parts.text_left
    }
}

/// The window's state for the shell around it after a frame.
pub fn window_request(app: &mut App) -> WindowRequest {
    std::mem::take(&mut app.window_request)
}

#[cfg(test)]
mod toast_tests {
    use super::*;

    #[test]
    fn toast_text_stops_before_its_button_and_close() {
        let frame = Rect::from_min_size(pos2(10.0, 20.0), vec2(460.0, 52.0));
        let with_button = ToastParts::new(frame, true);
        let button = with_button.action.unwrap();
        assert!(with_button.text_right <= button.left());
        assert!(button.right() <= with_button.close.left());
        assert!(with_button.close.right() <= frame.right());

        let plain = ToastParts::new(frame, false);
        assert_eq!(plain.action, None);
        assert!(plain.text_right <= plain.close.left());
        // Without a button, the text gets that room back.
        assert!(plain.text_right > with_button.text_right + button.width());
        assert!(plain.text_left > frame.left() + 30.0);

        assert_eq!(
            ToastParts::text_width(460.0, true),
            with_button.text_right - with_button.text_left
        );
        assert_eq!(
            ToastParts::text_width(460.0, false),
            plain.text_right - plain.text_left
        );
    }
}

#[cfg(test)]
mod header_tests {
    use super::*;
    use crate::{app::Launch, model::Source, platform::Platform, settings::Store};
    use egui_kittest::{
        kittest::{NodeT, Queryable},
        Harness,
    };
    use pkgdeck_app::controller::ffi::create_synthetic_controller;

    fn app(page: Page, rows: usize) -> App {
        let (store, settings) = Store::open(None, None);
        let mut app = App::with_controller(
            create_synthetic_controller(|_, _, _, _| Ok(pkgdeck_core::engine::Engine::default())),
            settings,
            store,
            Platform::start(|| {}),
            Launch::default(),
        );
        app.catalog = vec![Source {
            source: "apt".into(),
            available: true,
            capabilities: vec!["installed".into(), "upgrade".into()],
            ..Source::default()
        }];
        app.rows = (0..rows)
            .map(|i| {
                serde_json::from_value(serde_json::json!({
                    "kind": "package", "name": format!("fixture-{i}"), "source": "apt",
                    "scope": "system", "installed": "1.0",
                }))
                .unwrap()
            })
            .collect();
        app.page = page;
        app.invalidate();
        app.refresh_items();
        app
    }

    fn draw(app: App, paint: fn(&mut App, &mut Ui)) -> Harness<'static, (bool, App)> {
        let mut harness = Harness::builder()
            .with_size(vec2(1000.0, 600.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(
                move |ui, (ready, app): &mut (bool, App)| {
                    if !*ready {
                        let root =
                            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
                        crate::setup(ui.ctx(), &root, None);
                        set_reduce_motion(ui.ctx(), true);
                        *ready = true;
                        return;
                    }
                    paint(app, ui);
                },
                (false, app),
            );
        harness.run_steps(3);
        harness
    }

    fn draw_window(app: &mut App, ui: &mut Ui) {
        show(app, ui);
    }

    fn drag_sidebar(harness: &mut Harness<'_, (bool, App)>, from: egui::Pos2, to: egui::Pos2) {
        harness.hover_at(from);
        harness.run_steps(2);
        assert_eq!(
            harness.output().platform_output.cursor_icon,
            CursorIcon::ResizeHorizontal
        );
        harness.drag_at(from);
        harness.step();
        assert_no_window_drag(harness);
        harness.hover_at(to);
        harness.run_steps(2);
        assert_no_window_drag(harness);
        harness.drop_at(to);
        harness.run_steps(2);
    }

    fn assert_no_window_drag(harness: &Harness<'_, (bool, App)>) {
        assert!(harness.output().viewport_output.values().all(|viewport| {
            !viewport.commands.iter().any(|command| {
                matches!(
                    command,
                    egui::ViewportCommand::StartDrag | egui::ViewportCommand::BeginResize(_)
                )
            })
        }));
    }

    #[test]
    fn a_seamless_title_bar_resizes_the_sidebar_along_the_whole_border() {
        use crate::settings::Style;
        for style in [Style::Liquid, Style::Fluent, Style::Adwaita] {
            for y in [9.0, 16.0, 40.0, 60.0, 300.0, 590.0] {
                let mut app = app(Page::Search, 0);
                app.settings.style = style;
                app.settings.reduce_motion = true;
                let mut harness = draw(app, draw_window);
                // The test root has an eight-point margin around the window,
                // and the sidebar starts inside the frame's edge.
                let left = 8.0 + frame::metrics(style).map_or(0.0, |bar| bar.side);
                drag_sidebar(
                    &mut harness,
                    pos2(left + SIDEBAR_DEFAULT, y),
                    pos2(left + 300.0, y),
                );
                assert_eq!(
                    harness.state().1.settings.sidebar_width,
                    300.0,
                    "{style:?} y={y}"
                );
            }
        }
    }

    #[test]
    fn a_title_bar_of_its_own_moves_the_window_above_the_sidebar_border() {
        use crate::settings::Style;
        for style in Style::ALL {
            if frame::seamless_title_bar(style) || frame::metrics(style).is_none() {
                continue;
            }
            let mut app = app(Page::Search, 0);
            app.settings.style = style;
            app.settings.reduce_motion = true;
            let mut harness = draw(app, draw_window);
            // Halfway down the title bar, on the line of the border.
            let bar = frame::metrics(style).unwrap();
            let from = pos2(
                8.0 + bar.side + SIDEBAR_DEFAULT,
                8.0 + bar.top + bar.title / 2.0,
            );
            harness.hover_at(from);
            harness.run_steps(2);
            harness.drag_at(from);
            harness.step();
            harness.hover_at(from + vec2(50.0, 0.0));
            harness.step();
            assert!(
                harness.output().viewport_output.values().any(|viewport| {
                    viewport
                        .commands
                        .contains(&egui::ViewportCommand::StartDrag)
                }),
                "{style:?}"
            );
            harness.drop_at(from + vec2(50.0, 0.0));
            harness.run_steps(2);
            assert_eq!(
                harness.state().1.settings.sidebar_width,
                SIDEBAR_DEFAULT,
                "{style:?}"
            );
        }
    }

    #[test]
    fn liquid_sidebar_top_drag_keeps_width_limits_and_the_icon_rail() {
        let mut app = app(Page::Search, 0);
        app.settings.style = crate::settings::Style::Liquid;
        app.settings.reduce_motion = true;
        let mut harness = draw(app, draw_window);
        drag_sidebar(&mut harness, pos2(232.0, 30.0), pos2(500.0, 30.0));
        assert_eq!(harness.state().1.settings.sidebar_width, SIDEBAR_MAX);
        drag_sidebar(&mut harness, pos2(368.0, 30.0), pos2(20.0, 30.0));
        assert_eq!(harness.state().1.settings.sidebar_width, LIQUID_RAIL_WIDTH);
        drag_sidebar(&mut harness, pos2(104.0, 30.0), pos2(308.0, 30.0));
        assert_eq!(harness.state().1.settings.sidebar_width, 300.0);
    }

    #[test]
    fn title_bar_still_moves_the_window_away_from_the_sidebar_border() {
        for style in [
            crate::settings::Style::Liquid,
            crate::settings::Style::Fluent,
            crate::settings::Style::Adwaita,
        ] {
            let mut app = app(Page::Search, 0);
            app.settings.style = style;
            app.settings.reduce_motion = true;
            let mut harness = draw(app, draw_window);
            let from = pos2(232.0 + 20.0, 25.0);
            harness.hover_at(from);
            harness.run_steps(2);
            harness.drag_at(from);
            harness.step();
            harness.hover_at(from + vec2(50.0, 0.0));
            harness.step();
            assert!(
                harness.output().viewport_output.values().any(|viewport| {
                    viewport
                        .commands
                        .contains(&egui::ViewportCommand::StartDrag)
                }),
                "{style:?}"
            );
            assert_eq!(harness.state().1.settings.sidebar_width, SIDEBAR_DEFAULT);
        }
    }

    #[test]
    fn a_source_that_failed_is_one_named_button_that_opens_its_checks() {
        let mut app = app(Page::Installed, 1);
        app.rows.push(
            serde_json::from_value(serde_json::json!({"kind": "failure", "name": "apt",
                "source": "apt", "failure_kind": "unavailable", "summary": "apt is broken"}))
            .unwrap(),
        );
        app.invalidate();
        app.refresh_items();
        let mut harness = draw(app, header);
        harness.get_by_label("Couldn't check APT").click();
        harness.run_steps(2);
        assert!(harness.state().1.ui.checks_open);
        // Nothing failed: no button.
        let harness = draw(self::app(Page::Installed, 1), header);
        assert!(harness.query_by_label("Couldn't check APT").is_none());
    }

    #[test]
    fn header_buttons_drop_their_labels_before_covering_the_title() {
        for (width, labelled) in [(650.0, false), (1000.0, true)] {
            let mut app = app(Page::Installed, 1);
            app.rows.push(
                serde_json::from_value(serde_json::json!({"kind": "failure", "name": "apt",
                    "source": "apt", "failure_kind": "unavailable", "summary": "apt is broken"}))
                .unwrap(),
            );
            app.invalidate();
            app.refresh_items();
            let mut harness = draw(app, header);
            harness.set_size(vec2(width, 600.0));
            harness.run_steps(3);
            let title = harness.get_by_label("Installed").rect();
            for label in ["Couldn't check APT", "Refresh", "Activity"] {
                let button = harness.get_by_label(label).rect();
                assert!(
                    button.min.x >= title.max.x,
                    "{label} covers the title at {width}"
                );
                assert_eq!(
                    button.width() > CONTROL_HEIGHT,
                    labelled,
                    "{label} at {width}"
                );
            }
        }
    }

    #[test]
    fn a_failed_row_reads_why_it_failed() {
        let mut app = app(Page::Installed, 1);
        let target = serde_json::json!({"source": "apt", "name": "fixture-0",
            "architecture": "", "remote": null, "scope": "system", "reference": null});
        app.c().set_failed_rows(
            serde_json::json!([{"target": target, "reason": "Disk full"}])
                .to_string()
                .into(),
        );
        app.react();
        assert_eq!(app.row_failure(&app.rows[0]), Some("Disk full"));
        let harness = draw(app, |app, ui| {
            let rect = ui.available_rect_before_wrap();
            list::list_card(app, ui, rect);
        });
        assert!(harness
            .query_by_label_contains("Failed: Disk full")
            .is_some());
    }

    #[test]
    fn the_source_filter_button_says_when_duplicates_are_on() {
        let label = |page: Page, sources: bool| {
            let mut app = app(page, 1);
            app.duplicates_only = true;
            if sources {
                app.page_sources
                    .insert(page, HashSet::from(["apt".to_owned()]));
            }
            let harness = draw(app, header);
            [
                "All sources",
                "Duplicates",
                &format!("{}, duplicates", model::source_name("apt")),
                model::source_name("apt"),
            ]
            .into_iter()
            .find(|label| harness.query_by_label(label).is_some())
            .map(str::to_owned)
        };
        assert_eq!(label(Page::Installed, false).as_deref(), Some("Duplicates"));
        assert_eq!(
            label(Page::Installed, true),
            Some(format!("{}, duplicates", model::source_name("apt")))
        );
        // Duplicates belong to Installed.
        assert_eq!(label(Page::Updates, false).as_deref(), Some("All sources"));
        assert_eq!(
            label(Page::Updates, true).as_deref(),
            Some(model::source_name("apt"))
        );
    }

    #[test]
    fn clean_selected_says_what_it_frees_without_unchecked_data() {
        let clean = |tasks: &[(&str, Option<u64>)]| {
            let mut app = app(Page::Clean, 0);
            app.rows = tasks
                .iter()
                .enumerate()
                .map(|(i, (kind, bytes))| {
                    serde_json::from_value(serde_json::json!({
                        "kind": "cleanup", "name": format!("task-{i}"), "source": "apt",
                        "cleanup_kind": kind, "bytes": bytes, "cleanup_opt_in": *kind == "data",
                    }))
                    .unwrap()
                })
                .collect();
            app.invalidate();
            app.refresh_items();
            let harness = draw(app, page_actions);
            ["Clean selected", "Clean selected (2.5 GB)"]
                .into_iter()
                .find(|label| harness.query_by_label(label).is_some())
                .map(str::to_owned)
        };
        assert_eq!(
            clean(&[
                ("package_cache", Some(2_000_000_000)),
                ("build_files", Some(500_000_000)),
                ("data", Some(9_000_000_000)),
                ("package_cache", None),
            ])
            .as_deref(),
            Some("Clean selected (2.5 GB)")
        );
        assert_eq!(
            clean(&[("package_cache", None), ("data", Some(9))]).as_deref(),
            Some("Clean selected")
        );
    }

    #[test]
    fn a_button_keeps_room_for_the_clear_button_beside_its_label() {
        fn plain(_: &mut App, ui: &mut Ui) {
            Button::new(Look::Secondary, "Same").show(ui);
        }
        fn roomy(_: &mut App, ui: &mut Ui) {
            Button::new(Look::Secondary, "Same")
                .trailing(CLEAR_WIDTH)
                .show(ui);
        }
        let width = |paint| {
            draw(app(Page::Installed, 1), paint)
                .get_by_label("Same")
                .rect()
                .width()
        };
        assert!((width(roomy) - width(plain) - CLEAR_WIDTH).abs() < 0.5);
    }

    #[test]
    fn a_header_discards_its_first_pass_only_when_it_runs_out_of_room() {
        for (missing, expected) in [(0.0, vec![false]), (1.0, vec![false, true])] {
            let ctx = egui::Context::default();
            let mut passes = Vec::new();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let button = Button::new(Look::Secondary, "All sources").icon("filter");
                let room = button.full_width(ui) + ui.spacing().item_spacing.x - missing;
                let mut fit = Fit::new(ui.ctx(), false, room);
                passes.push(fit.compact);
                fit.show(ui, button);
                fit.keep(ui.ctx());
            });
            output.textures_delta.clear();
            assert_eq!(output.platform_output.num_completed_passes, expected.len());
            assert_eq!(passes, expected);
        }
    }

    #[test]
    fn typing_in_search_schedules_it_and_the_clear_button_resets_the_results() {
        let mut start = app(Page::Search, 0);
        start.ui.focus_search = true;
        let mut harness = draw(start, search_field);
        let input = egui::accesskit::Role::TextInput;
        harness.get_by_role(input).type_text("fixture");
        harness.step();
        assert!(harness.state().1.search_due.is_some());
        assert!(harness.state().1.result_query.is_empty());

        harness.key_press(Key::Enter);
        harness.run_steps(2);
        assert_eq!(harness.state().1.result_query, "fixture");
        assert!(harness.state().1.search_due.is_none());
        let text = harness.get_by_role(input).rect();
        // The field leaves room for the clear button at the right of the text.
        let clear = pos2(text.right() + 14.0, text.center().y);
        harness.hover_at(clear);
        for pressed in [true, false] {
            harness.event(egui::Event::PointerButton {
                pos: clear,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            harness.step();
        }
        assert!(harness.state().1.query.is_empty());
        assert!(harness.state().1.result_query.is_empty());
    }

    #[test]
    fn the_search_field_hands_down_to_the_first_result_only_when_one_exists() {
        for rows in [0, 2] {
            let mut start = app(Page::Search, rows);
            assert_eq!(start.items.len(), rows);
            start.ui.focus_search = true;
            let mut harness = draw(start, search_field);
            let input = egui::accesskit::Role::TextInput;
            assert!(harness.get_by_role(input).is_focused());
            harness.key_press(Key::ArrowDown);
            harness.step();
            let app = &harness.state().1;
            assert_eq!(app.ui.focus_list, rows != 0);
            assert_eq!(app.ui.keyboard_nav, rows != 0);
            assert_eq!(app.selected_index(), (rows != 0).then_some(0));
        }
    }

    #[test]
    fn a_filtered_page_clears_from_the_filter_s_right_end() {
        let harness = draw(app(Page::Installed, 1), header);
        assert!(harness.query_by_label("Clear filter").is_none());
        let unfiltered = harness.get_by_label("All sources").rect();

        let mut filtered = app(Page::Installed, 1);
        filtered.duplicates_only = true;
        filtered
            .page_sources
            .insert(Page::Installed, HashSet::from(["apt".to_owned()]));
        let mut harness = draw(filtered, header);
        let filter = harness
            .get_by_label(&format!("{}, duplicates", model::source_name("apt")))
            .rect();
        let clear = harness.get_by_label("Clear filter").rect();
        // Inside the filter's right end, which stays where it was: its
        // menu opens in the same place, filtered or not.
        assert!(
            (clear.right() - filter.right()).abs() < 1.0,
            "{filter:?} {clear:?}"
        );
        assert!(clear.left() > filter.left() && clear.height() == filter.height());
        assert!((filter.right() - unfiltered.right()).abs() < 1.0);
        harness.get_by_label("Clear filter").click();
        harness.run_steps(2);
        let app = &harness.state().1;
        assert!(app.page_sources.is_empty());
        assert!(!app.duplicates_only);
        // Clearing doesn't open the menu.
        assert!(!app.ui.picker_open);
        assert!(harness.query_by_label("Clear filter").is_none());
        harness.get_by_label("All sources");
    }

    #[test]
    fn the_source_filter_button_opens_the_picker_and_hides_behind_an_opened_file() {
        let mut harness = draw(app(Page::Installed, 1), header);
        harness.get_by_label("All sources").click();
        harness.run_steps(2);
        assert!(harness.state().1.ui.picker_open);

        let mut opened = app(Page::Installed, 1);
        opened.opened = Some(Default::default());
        let harness = draw(opened, header);
        assert!(harness.query_by_label("All sources").is_none());
    }

    #[test]
    fn the_installed_filter_takes_focus_filters_and_hands_down_to_the_list() {
        let mut start = app(Page::Installed, 2);
        start.ui.focus_filter = true;
        start.ui.focus_list = true;
        let mut harness = draw(start, installed_filters);
        assert!(!harness.state().1.ui.focus_filter);
        assert!(!harness.state().1.ui.focus_list);
        assert!(harness
            .get_by_role(egui::accesskit::Role::TextInput)
            .is_focused());
        // No Duplicates button beside it any more: it's in the sources filter.
        assert!(harness.query_by_label("Duplicates").is_none());

        harness
            .get_by_role(egui::accesskit::Role::TextInput)
            .type_text("-1");
        harness.run_steps(2);
        assert_eq!(harness.state().1.filter, "-1");
        // The list follows the filter.
        harness.state_mut().1.refresh_items();
        assert_eq!(harness.state().1.items.len(), 1);

        harness.key_press(Key::ArrowDown);
        harness.run_steps(2);
        let app = &harness.state().1;
        assert!(app.ui.focus_list && app.ui.keyboard_nav);
        assert!(app.selected.is_some());
    }

    #[test]
    fn the_installed_filter_keeps_focus_when_the_list_is_empty_or_it_is_not_focused() {
        let mut harness = draw(app(Page::Installed, 0), installed_filters);
        harness.key_press(Key::ArrowDown);
        harness.run_steps(2);
        // Not focused: the arrow isn't the field's.
        assert!(!harness.state().1.ui.focus_list);
        harness
            .get_by_role(egui::accesskit::Role::TextInput)
            .focus();
        harness.run_steps(2);
        harness.key_press(Key::Enter);
        harness.run_steps(2);
        assert!(!harness.state().1.ui.focus_list);
        assert!(harness.state().1.selected.is_none());
    }

    /// An app on `page` whose APT check failed, with one row besides.
    fn failed_check(page: Page) -> App {
        let mut app = app(page, 1);
        app.rows.push(
            serde_json::from_value(serde_json::json!({"kind": "failure", "name": "apt",
                "source": "apt", "failure_kind": "unavailable", "summary": "apt is broken"}))
            .unwrap(),
        );
        app.invalidate();
        app.refresh_items();
        app
    }

    #[test]
    fn the_failed_checks_button_shows_only_beside_a_list_with_rows() {
        let shown = |app: App| {
            let harness = draw(app, header);
            harness.query_by_label("Couldn't check APT").is_some()
        };
        assert!(shown(failed_check(Page::Installed)));
        // Settings lists nothing, even with rows from before.
        let mut settings = failed_check(Page::Installed);
        settings.page = Page::Settings;
        assert!(!shown(settings));
        // A page opened over the list hides it.
        let mut opened = failed_check(Page::Installed);
        opened.opened = Some(model::Details::default());
        assert!(!shown(opened));
        // An empty list says so in its own place.
        let mut empty = failed_check(Page::Installed);
        empty.rows.retain(|row| row.kind == "failure");
        empty.invalidate();
        empty.refresh_items();
        assert!(!shown(empty));
    }

    #[test]
    fn on_updates_the_failed_checks_button_says_update_all_retries() {
        for (page, retries) in [(Page::Updates, true), (Page::Installed, false)] {
            let mut harness = draw(failed_check(page), header);
            harness.hover_at(harness.get_by_label("Couldn't check APT").rect().center());
            harness.run_steps(60);
            let tip = harness
                .query_by_label_contains("Update all will retry the check")
                .is_some();
            assert_eq!(tip, retries, "{page:?}");
        }
    }

    /// The page's cover in the main area: its left edge and how solid it is.
    fn cover(harness: &Harness<'_, (bool, App)>, size: Vec2) -> Vec<(f32, f32)> {
        fn walk(shape: &egui::Shape, canvas: Color32, size: Vec2, out: &mut Vec<(f32, f32)>) {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, canvas, size, out)),
                egui::Shape::Rect(rect) if rect.rect.size() == size && rect.fill.a() > 0 => {
                    let share = rect.fill.a() as f32 / canvas.a() as f32;
                    let like = canvas.gamma_multiply(share);
                    if rect.fill.r().abs_diff(like.r()) <= 1
                        && rect.fill.b().abs_diff(like.b()) <= 1
                    {
                        out.push((rect.rect.left(), share));
                    }
                }
                _ => {}
            }
        }
        let canvas = Palette::current(&harness.ctx).canvas;
        let mut out = Vec::new();
        for clipped in &harness.output().shapes {
            walk(&clipped.shape, canvas, size, &mut out);
        }
        out
    }

    fn list_drawn(harness: &Harness<'_, (bool, App)>) -> bool {
        harness
            .query_by_label_contains("Installed. fixture-0")
            .is_some()
    }

    fn open_first(harness: &mut Harness<'_, (bool, App)>, open: bool) {
        let app = &mut harness.state_mut().1;
        app.selected = Some(app.rows[0].identity());
        app.page_open = open;
    }

    #[test]
    fn a_narrow_window_slides_the_page_over_the_list_and_back() {
        let mut harness = draw(app(Page::Installed, 3), |app, ui| {
            set_reduce_motion(ui.ctx(), false);
            main_area(
                app,
                ui,
                Rect::from_min_size(egui::Pos2::ZERO, vec2(500.0, 500.0)),
            );
        });
        let size = vec2(500.0, 500.0);
        harness.run_steps(10);
        assert!(cover(&harness, size).is_empty());
        assert!(list_drawn(&harness));
        // Opening, the page comes in from 40 points right, over the list.
        open_first(&mut harness, true);
        harness.step();
        let [(left, open), ..] = cover(&harness, size)[..] else {
            panic!("a cover: {:?}", cover(&harness, size));
        };
        assert!(open > 0.0 && open < 0.9, "{open}");
        assert!((left - (1.0 - open) * 40.0).abs() < 0.5, "{left} {open}");
        assert!(list_drawn(&harness));
        harness.run_steps(30);
        assert_eq!(cover(&harness, size), vec![(0.0, 1.0)]);
        assert!(!list_drawn(&harness));
        // Closing, it fades out over the list before it goes.
        open_first(&mut harness, false);
        harness.step();
        let [(_, open), ..] = cover(&harness, size)[..] else {
            panic!("a cover: {:?}", cover(&harness, size));
        };
        assert!(open > 0.0 && open < 1.0, "{open}");
        assert!(list_drawn(&harness));
        harness.run_steps(30);
        assert!(cover(&harness, size).is_empty());
    }

    #[test]
    fn a_wide_windows_divider_sits_in_the_gap_between_list_and_page() {
        let mut harness = draw(app(Page::Installed, 3), |app, ui| {
            main_area(
                app,
                ui,
                Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 500.0)),
            );
        });
        open_first(&mut harness, true);
        harness.run_steps(10);
        // The page takes 44%, and 14 points keep them apart.
        let gap = 1000.0 - 440.0 - 7.0;
        for (x, resize) in [(gap, true), (gap - 14.0, false)] {
            harness.hover_at(pos2(x, 250.0));
            harness.run_steps(2);
            let icon = harness.output().platform_output.cursor_icon;
            assert_eq!(icon == CursorIcon::ResizeHorizontal, resize, "{x}");
        }
    }

    /// `page_actions` in a row `width` points wide.
    fn actions_within(app: &mut App, ui: &mut Ui, width: f32) {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, CONTROL_HEIGHT));
        ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| page_actions(app, ui));
    }

    /// Whether a button with `label` shows, and with its label written out.
    fn button(harness: &Harness<'_, (bool, App)>, label: &str) -> Option<bool> {
        harness
            .query_by_label(label)
            .map(|node| node.rect().width() > CONTROL_HEIGHT)
    }

    #[test]
    fn updates_actions_follow_what_is_checked() {
        let draw_with = |unchecked: usize, rows: usize| {
            let mut app = app(Page::Updates, rows);
            for row in app.rows.clone().iter().take(unchecked) {
                app.set_row_checked(row, false);
            }
            draw(app, |app, ui| actions_within(app, ui, 1000.0))
        };
        let shown = |harness: &Harness<'_, (bool, App)>| {
            [
                "Update all",
                "Update selected (1)",
                "Select all",
                "Select none",
            ]
            .into_iter()
            .filter(|label| harness.query_by_label(label).is_some())
            .collect::<Vec<_>>()
        };
        assert_eq!(shown(&draw_with(0, 2)), ["Update all", "Select none"]);
        assert_eq!(
            shown(&draw_with(1, 2)),
            ["Update selected (1)", "Select all"]
        );
        assert_eq!(shown(&draw_with(2, 2)), ["Select all"]);
        assert!(shown(&draw_with(0, 0)).is_empty());
    }

    #[test]
    fn updates_actions_shorten_in_a_narrow_row() {
        fn draw_at(paint: fn(&mut App, &mut Ui)) -> Harness<'static, (bool, App)> {
            let mut app = app(Page::Updates, 2);
            let first = app.rows[0].clone();
            app.set_row_checked(&first, false);
            draw(app, paint)
        }
        let wide = draw_at(|app, ui| actions_within(app, ui, 560.0));
        assert!(wide.query_by_label("Update selected (1)").is_some());
        assert_eq!(button(&wide, "Select all"), Some(true));
        let narrower = draw_at(|app, ui| actions_within(app, ui, 559.0));
        assert!(narrower.query_by_label("Update").is_some());
        let edge = draw_at(|app, ui| actions_within(app, ui, 420.0));
        assert_eq!(button(&edge, "Select all"), Some(true));
        let narrow = draw_at(|app, ui| actions_within(app, ui, 419.0));
        assert_eq!(button(&narrow, "Select all"), Some(false));
    }

    /// An app on Clean with these tasks, the first `unchecked` of them
    /// unchecked. A "data" task starts unchecked by itself.
    fn cleaning(tasks: &[&str], unchecked: usize) -> App {
        let mut app = app(Page::Clean, 0);
        app.rows = tasks
            .iter()
            .enumerate()
            .map(|(i, kind)| {
                serde_json::from_value(serde_json::json!({
                    "kind": "cleanup", "name": format!("task-{i}"), "source": "apt",
                    "cleanup_kind": kind, "cleanup_opt_in": *kind == "data",
                }))
                .unwrap()
            })
            .collect();
        app.invalidate();
        app.refresh_items();
        for row in app.rows.clone().iter().take(unchecked) {
            app.set_row_checked(row, false);
        }
        app
    }

    #[test]
    fn select_all_on_clean_warns_when_it_leaves_tasks_unchecked() {
        let tip = |app: App| {
            let mut harness = draw(app, |app, ui| actions_within(app, ui, 1000.0));
            harness.hover_at(harness.get_by_label("Select all").rect().center());
            harness.run_steps(60);
            harness
                .query_by_label_contains("Tasks that start unchecked")
                .is_some()
        };
        // Select all checks both.
        assert!(!tip(cleaning(&["package_cache", "build_files"], 1)));
        // It leaves the data task as it is.
        assert!(tip(cleaning(&["package_cache", "data"], 1)));
    }

    #[test]
    fn clean_offers_select_none_only_with_something_checked() {
        let harness = draw(cleaning(&["data"], 0), |app, ui| {
            actions_within(app, ui, 1000.0)
        });
        for label in ["Select all", "Select none"] {
            assert!(harness.query_by_label(label).is_none(), "{label}");
        }
        let harness = draw(cleaning(&["package_cache"], 0), |app, ui| {
            actions_within(app, ui, 1000.0)
        });
        assert!(harness.query_by_label("Select none").is_some());
        let edge = draw(cleaning(&["package_cache"], 1), |app, ui| {
            actions_within(app, ui, 420.0)
        });
        assert_eq!(button(&edge, "Select all"), Some(true));
        let narrow = draw(cleaning(&["package_cache"], 1), |app, ui| {
            actions_within(app, ui, 419.0)
        });
        assert_eq!(button(&narrow, "Select all"), Some(false));
    }

    /// The right edge of the side page's card: the one 500 points tall
    /// right of the list's middle.
    fn rightmost(harness: &Harness<'_, (bool, App)>) -> f32 {
        fn walk(shape: &egui::Shape, out: &mut f32) {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
                egui::Shape::Rect(rect)
                    if rect.rect.top() == 0.0
                        && rect.rect.bottom() == 500.0
                        && rect.rect.left() > 500.0 =>
                {
                    *out = out.max(rect.rect.right())
                }
                _ => {}
            }
        }
        let mut out = f32::MIN;
        for clipped in &harness.output().shapes {
            walk(&clipped.shape, &mut out);
        }
        out
    }

    #[test]
    fn a_wide_windows_page_slides_in_from_24_points_right() {
        let mut harness = draw(app(Page::Installed, 3), |app, ui| {
            set_reduce_motion(ui.ctx(), false);
            main_area(
                app,
                ui,
                Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 500.0)),
            );
        });
        harness.run_steps(10);
        open_first(&mut harness, true);
        harness.step();
        let reach = rightmost(&harness);
        assert!(reach > 1001.0 && reach < 1024.0, "{reach}");
        harness.run_steps(30);
        assert_eq!(rightmost(&harness), 1000.0);
    }

    /// The divider's lit bar: its colour, when drawn.
    fn divider_bar(harness: &Harness<'_, (bool, App)>) -> Vec<Color32> {
        fn walk(shape: &egui::Shape, out: &mut Vec<Color32>) {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
                egui::Shape::Rect(rect) if rect.rect.size() == vec2(3.0, 44.0) => {
                    out.push(rect.fill)
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        for clipped in &harness.output().shapes {
            walk(&clipped.shape, &mut out);
        }
        out
    }

    #[test]
    fn dragging_the_divider_shares_the_window_between_list_and_page() {
        let mut harness = draw(app(Page::Installed, 3), |app, ui| {
            main_area(
                app,
                ui,
                Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 500.0)),
            );
        });
        open_first(&mut harness, true);
        harness.run_steps(10);
        assert!(divider_bar(&harness).is_empty());
        let gap = pos2(1000.0 - 440.0 - 7.0, 250.0);
        harness.hover_at(gap);
        harness.run_steps(2);
        let accent = Palette::current(&harness.ctx).accent;
        assert_eq!(divider_bar(&harness), [accent]);
        // The page takes what's right of the pointer.
        for (to, share) in [(500.0, 0.5), (0.0, 0.65)] {
            let from = harness.state().1.settings.details_width;
            let at = if from > 0.0 {
                1000.0 * (1.0 - from) - 7.0
            } else {
                gap.x
            };
            harness.drag_at(pos2(at, 250.0));
            harness.step();
            harness.hover_at(pos2(to, 250.0));
            harness.run_steps(2);
            harness.drop_at(pos2(to, 250.0));
            harness.run_steps(2);
            assert_eq!(harness.state().1.settings.details_width, share, "{to}");
        }
    }

    #[test]
    fn a_toast_sits_above_the_pages_action_bar() {
        let bottom = |page: Page| {
            let mut app = app(page, 2);
            app.toast = Some(crate::app::Toast {
                text: "Done".into(),
                tone: model::Tone::Success,
                action: None,
                shown: std::time::Instant::now(),
                lasts: std::time::Duration::from_secs(60),
                from_notice: false,
            });
            let harness = draw(app, |app, ui| {
                toasts(
                    app,
                    ui,
                    Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 600.0)),
                );
            });
            let surface = Palette::current(&harness.ctx).surface;
            let mut found = Vec::new();
            fn walk(shape: &egui::Shape, surface: Color32, out: &mut Vec<f32>) {
                match shape {
                    egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, surface, out)),
                    egui::Shape::Rect(rect)
                        if rect.fill == surface && rect.rect.width() == 460.0 =>
                    {
                        out.push(rect.rect.bottom())
                    }
                    _ => {}
                }
            }
            for clipped in &harness.output().shapes {
                walk(&clipped.shape, surface, &mut found);
            }
            found
        };
        // 24 points over the window's foot, and over Updates' bar too.
        assert_eq!(bottom(Page::Installed), [576.0]);
        assert_eq!(bottom(Page::Updates), [576.0 - CONTROL_HEIGHT - 12.0]);
    }

    /// Where the page's title starts: right of the sidebar.
    fn title_x(harness: &Harness<'_, (bool, App)>) -> f32 {
        fn walk(shape: &egui::Shape, out: &mut f32) {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
                egui::Shape::Text(text) if text.galley.text() == "Installed" => {
                    *out = out.max(text.pos.x)
                }
                _ => {}
            }
        }
        let mut out = f32::MIN;
        for clipped in &harness.output().shapes {
            walk(&clipped.shape, &mut out);
        }
        out
    }

    #[test]
    fn the_sidebar_names_its_pages_from_its_snap_width_in_a_wide_enough_window() {
        let x = |window: f32, sidebar: f32| {
            let mut app = app(Page::Installed, 1);
            app.settings.sidebar_width = sidebar;
            let mut harness = draw(app, draw_window);
            harness.set_size(vec2(window, 600.0));
            harness.run_steps(3);
            title_x(&harness)
        };
        // The test root keeps 8 points round the window.
        let named = x(RAIL_BELOW + 16.0, RAIL_SNAP);
        assert_eq!(x(RAIL_BELOW + 16.0, SIDEBAR_FLOOR), named);
        let rail = x(RAIL_BELOW + 16.0, RAIL_SNAP - 1.0);
        assert_eq!(rail, named - (SIDEBAR_FLOOR - RAIL_WIDTH));
        // A narrow window shows the rail whatever the width kept.
        let wide = x(RAIL_BELOW + 16.0, SIDEBAR_DEFAULT);
        assert!(x(RAIL_BELOW + 15.0, SIDEBAR_DEFAULT) < wide - 50.0);
    }

    #[test]
    fn the_sidebar_glides_to_a_new_width_unless_dragged() {
        let mut harness = draw(app(Page::Installed, 1), |app, ui| {
            set_reduce_motion(ui.ctx(), false);
            show(app, ui);
        });
        harness.run_steps(30);
        let named = title_x(&harness);
        harness.state_mut().1.settings.sidebar_width = RAIL_WIDTH;
        harness.step();
        let moving = title_x(&harness);
        assert!(
            moving < named && moving > named - (SIDEBAR_DEFAULT - RAIL_WIDTH) + 1.0,
            "{moving}"
        );
        harness.run_steps(30);
        assert_eq!(title_x(&harness), named - (SIDEBAR_DEFAULT - RAIL_WIDTH));
    }

    #[test]
    fn a_new_sidebar_width_paints_again_for_the_title_bar() {
        // A pass reports what the one before it asked for.
        let asked = |harness: &Harness<'_, (bool, App)>| {
            harness
                .ctx
                .repaint_causes()
                .iter()
                .any(|cause| cause.file.ends_with("ui/mod.rs"))
        };
        let mut harness = draw(app(Page::Installed, 1), draw_window);
        let mut steady = false;
        for _ in 0..5 {
            harness.step();
            steady |= asked(&harness);
        }
        assert!(!steady);
        harness.state_mut().1.settings.sidebar_width = 300.0;
        let mut changed = false;
        for _ in 0..3 {
            harness.step();
            changed |= asked(&harness);
        }
        assert!(changed);
    }

    #[test]
    fn page_keys_wait_while_a_dialog_is_open() {
        let opens: [fn(&mut App); 8] = [
            |app| app.confirm_open = true,
            |app| app.ui.repos_open = true,
            |app| app.ui.open_dialog = true,
            |app| app.ui.checks_open = true,
            |app| app.ui.setup_open = true,
            |app| app.ui.screenshot = Some(Default::default()),
            |app| app.ui.add_repo = Some(Default::default()),
            |app| app.ui.picker_open = true,
        ];
        for (index, open) in opens.into_iter().enumerate() {
            let mut app = app(Page::Installed, 1);
            open(&mut app);
            let mut harness = draw(app, |app, ui| keyboard(app, ui.ctx()));
            harness.key_press_modifiers(egui::Modifiers::COMMAND, Key::Num3);
            harness.run_steps(2);
            assert_eq!(harness.state().1.page, Page::Installed, "{index}");
        }
        let mut harness = draw(app(Page::Installed, 1), |app, ui| keyboard(app, ui.ctx()));
        harness.key_press_modifiers(egui::Modifiers::COMMAND, Key::Num3);
        harness.run_steps(2);
        assert_eq!(harness.state().1.page, Page::ALL[2]);
    }

    fn press(app: App, modifiers: egui::Modifiers, key: Key) -> App {
        let mut harness = draw(app, |app, ui| keyboard(app, ui.ctx()));
        harness.key_press_modifiers(modifiers, key);
        harness.run_steps(2);
        harness.into_state().1
    }

    fn with(page: Page, rows: usize, change: fn(&mut App)) -> App {
        let mut app = app(page, rows);
        change(&mut app);
        app
    }

    #[test]
    fn the_find_key_goes_where_each_page_searches() {
        let command = egui::Modifiers::COMMAND;
        let installed = press(app(Page::Installed, 1), command, Key::F);
        assert_eq!(installed.page, Page::Installed);
        assert!(installed.ui.focus_filter && !installed.ui.focus_search);
        let settings = press(app(Page::Settings, 1), command, Key::F);
        assert_eq!(settings.page, Page::Search);
        assert!(settings.ui.focus_search);
        let updates = press(app(Page::Updates, 1), command, Key::F);
        assert_eq!(updates.page, Page::Updates);
        assert!(updates.ui.picker_open);
    }

    #[test]
    fn the_list_key_focuses_only_a_list_with_rows() {
        let command = egui::Modifiers::COMMAND;
        let mut harness = draw(app(Page::Installed, 1), |app, ui| keyboard(app, ui.ctx()));
        harness.run_steps(2);
        assert!(!harness.state().1.ui.focus_list);
        assert!(
            press(app(Page::Installed, 1), command, Key::L)
                .ui
                .focus_list
        );
        assert!(
            !press(app(Page::Installed, 0), command, Key::L)
                .ui
                .focus_list
        );
    }

    #[test]
    fn the_update_all_key_runs_only_when_pressed() {
        let mut harness = draw(app(Page::Updates, 2), |app, ui| keyboard(app, ui.ctx()));
        harness.run_steps(2);
        assert!(harness.state().1.active_rows.is_empty());
        let shift = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
        assert_eq!(
            press(app(Page::Updates, 2), shift, Key::U)
                .active_rows
                .len(),
            2
        );
    }

    #[test]
    fn the_remove_key_proposes_only_when_pressed() {
        let selected = |app: &mut App| app.selected = Some(app.rows[0].identity());
        let mut harness = draw(with(Page::Installed, 1, selected), |app, ui| {
            keyboard(app, ui.ctx());
        });
        harness.run_steps(2);
        assert!(harness.state().1.active_rows.is_empty());
        let command = egui::Modifiers::COMMAND;
        let removing = press(with(Page::Installed, 1, selected), command, Key::D);
        assert_eq!(removing.active_rows.len(), 1);
    }

    #[test]
    fn change_keys_wait_while_updates_are_checked() {
        let checking = |app: &mut App| {
            app.selected = Some(app.rows[0].identity());
            app.checking_updates = true;
        };
        let shift = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
        let command = egui::Modifiers::COMMAND;
        for (page, modifiers, key) in [
            (Page::Updates, shift, Key::U),
            (Page::Installed, command, Key::I),
            (Page::Installed, command, Key::D),
            (Page::Updates, command, Key::U),
        ] {
            let app = press(with(page, 1, checking), modifiers, key);
            assert!(app.active_rows.is_empty(), "{key:?}");
        }
    }

    #[test]
    fn back_closes_an_open_page() {
        let open = |app: &mut App| app.page_open = true;
        let alt = press(
            with(Page::Installed, 1, open),
            egui::Modifiers::ALT,
            Key::ArrowLeft,
        );
        assert!(!alt.page_open && alt.ui.focus_list);
        // Command and [ goes back on macOS only.
        let bracket = press(
            with(Page::Installed, 1, open),
            egui::Modifiers::COMMAND,
            Key::OpenBracket,
        );
        assert_eq!(bracket.page_open, !cfg!(target_os = "macos"));
        let mut harness = draw(with(Page::Installed, 1, open), |app, ui| {
            keyboard(app, ui.ctx());
        });
        harness.event(egui::Event::PointerButton {
            pos: egui::pos2(10.0, 10.0),
            button: egui::PointerButton::Extra1,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        harness.run_steps(2);
        assert!(!harness.state().1.page_open);
    }

    #[test]
    fn escape_steps_back_one_layer() {
        let none = egui::Modifiers::NONE;
        let open = press(
            with(Page::Installed, 1, |app| app.page_open = true),
            none,
            Key::Escape,
        );
        assert!(!open.page_open);
        let search = press(
            with(Page::Search, 0, |app| app.query = "vim".into()),
            none,
            Key::Escape,
        );
        assert_eq!(search.query, "");
        let installed = press(
            with(Page::Installed, 0, |app| app.query = "vim".into()),
            none,
            Key::Escape,
        );
        assert_eq!(installed.query, "vim");
    }

    #[test]
    fn the_close_window_key_is_for_macos_only() {
        // Each step runs one frame per queued event, so look in every frame.
        let mut harness = Harness::builder().build_ui_state(
            |ui, (app, closed): &mut (App, bool)| {
                keyboard(app, ui.ctx());
                *closed |= ui
                    .ctx()
                    .viewport(|viewport| viewport.commands.contains(&egui::ViewportCommand::Close));
            },
            (app(Page::Installed, 1), false),
        );
        harness.key_press_modifiers(egui::Modifiers::COMMAND, Key::W);
        harness.run_steps(2);
        assert_eq!(harness.state().1, cfg!(target_os = "macos"));
    }

    #[test]
    fn a_page_key_focuses_the_list_but_not_on_settings() {
        let command = egui::Modifiers::COMMAND;
        let updates = press(app(Page::Installed, 1), command, Key::Num3);
        assert_eq!(updates.page, Page::Updates);
        assert!(updates.ui.focus_list);
        let settings = press(app(Page::Installed, 1), command, Key::Num5);
        assert_eq!(settings.page, Page::Settings);
        assert!(!settings.ui.focus_list && !settings.ui.focus_search);
    }

    #[derive(Debug)]
    struct Dropped(&'static str);

    impl egui::DroppedFile for Dropped {
        fn path(&self) -> &std::path::Path {
            std::path::Path::new(self.0)
        }

        fn bytes(&self) -> Result<Vec<u8>, String> {
            Err("not read".into())
        }
    }

    #[test]
    fn one_dropped_file_opens() {
        let drop = |files: Vec<&'static str>| {
            let mut harness = draw(app(Page::Installed, 0), |app, ui| {
                dropped_files(app, ui.ctx());
            });
            harness.input_mut().dropped_files = files
                .into_iter()
                .map(|path| -> egui::DroppedFileHandle { std::sync::Arc::new(Dropped(path)) })
                .collect();
            harness.step();
            harness.state().1.opening
        };
        assert!(drop(vec!["/nonexistent/pkgdeck/x.deb"]));
        assert!(!drop(vec![""]));
        assert!(!drop(vec!["/nonexistent/a.deb", "/nonexistent/b.deb"]));
    }

    fn texts(harness: &Harness<'_, (bool, App)>) -> Vec<(String, egui::Pos2, egui::Color32)> {
        fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::Pos2, egui::Color32)>) {
            match shape {
                egui::Shape::Text(text) => {
                    out.push((text.galley.text().to_owned(), text.pos, text.fallback_color));
                }
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for clipped in &harness.output().shapes {
            walk(&clipped.shape, &mut out);
        }
        out
    }

    #[test]
    fn a_hovered_section_lights_unless_it_is_the_current_one() {
        let mut harness = draw(app(Page::Installed, 0), |app, ui| {
            sidebar_ui(
                app,
                ui,
                Rect::from_min_size(egui::Pos2::ZERO, vec2(224.0, 600.0)),
                false,
            );
        });
        let palette = Palette::current(&harness.ctx);
        let lit = alpha(palette.ink, 0.05);
        let lit_entries = |harness: &Harness<'_, (bool, App)>| {
            let mut found = Vec::new();
            for clipped in &harness.output().shapes {
                if let egui::Shape::Rect(rect) = &clipped.shape {
                    if rect.fill == lit {
                        found.push(rect.rect);
                    }
                }
            }
            found
        };
        // Each section is 40 points tall with 4 between, from 84 down.
        let entry = |index: f32| {
            Rect::from_min_size(egui::pos2(16.0, 84.0 + index * 44.0), vec2(192.0, 40.0))
        };
        harness.hover_at(entry(0.0).center());
        harness.run_steps(20);
        assert_eq!(lit_entries(&harness), [entry(0.0)]);
        let search = texts(&harness)
            .into_iter()
            .find(|(text, ..)| text == "Search")
            .map(|(_, at, colour)| (at.x, colour));
        assert_eq!(search, Some((16.0 + 46.0, palette.ink)));
        let away = texts(&harness)
            .into_iter()
            .find(|(text, ..)| text == "Clean")
            .map(|(_, _, colour)| colour);
        assert_eq!(away, Some(mix(palette.muted, palette.ink, 0.55)));
        harness.hover_at(entry(1.0).center());
        harness.run_steps(20);
        assert!(lit_entries(&harness).is_empty());
    }

    #[test]
    fn a_page_under_596_points_wide_keeps_a_14_point_margin() {
        let left = |paint: fn(&mut App, &mut Ui)| {
            let harness = draw(app(Page::Installed, 0), paint);
            texts(&harness)
                .into_iter()
                .map(|(_, at, _)| at.x)
                .fold(f32::MAX, f32::min)
        };
        fn page(width: f32) -> Rect {
            Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 600.0))
        }
        let wide = left(|app, ui| content_ui(app, ui, page(596.0)));
        let narrow = left(|app, ui| content_ui(app, ui, page(595.0)));
        assert_eq!((narrow, wide), (14.0, 28.0));
    }

    fn moving(app: &mut App, ui: &mut Ui) {
        set_reduce_motion(ui.ctx(), false);
        header(app, ui);
    }

    #[test]
    fn a_new_page_rises_10_points_from_a_third_opacity() {
        fn title(harness: &Harness<'_, (bool, App)>) -> (f32, egui::Color32) {
            harness
                .output()
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) if text.galley.text() == "Installed" => {
                        Some((text.pos.y, text.fallback_color))
                    }
                    _ => None,
                })
                .unwrap_or_default()
        }
        let mut harness = draw(app(Page::Installed, 0), |app, ui| {
            set_reduce_motion(ui.ctx(), false);
            content_ui(
                app,
                ui,
                Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0)),
            );
        });
        let now = std::time::Instant::now();
        harness.state_mut().1.page_changed = now - std::time::Duration::from_secs(1);
        harness.step();
        let settled = title(&harness);
        // A change that hasn't begun yet: the page is where it starts.
        harness.state_mut().1.page_changed = now + std::time::Duration::from_secs(60);
        harness.step();
        let entering = title(&harness);
        assert_eq!(
            (entering.0 - settled.0, entering.1),
            (10.0, settled.1.gamma_multiply(0.35))
        );
    }

    #[test]
    fn the_clear_button_lights_when_hovered_and_its_divider_fades() {
        let mut harness = draw(app(Page::Installed, 0), |_, ui| {
            set_reduce_motion(ui.ctx(), false);
            clear_filter_button(
                ui,
                Rect::from_min_size(egui::pos2(100.0, 100.0), vec2(200.0, 34.0)),
            );
        });
        let accent = Palette::current(&harness.ctx).accent;
        // The button is the chip's last 34 points; its divider is its left edge.
        let marks = |harness: &Harness<'_, (bool, App)>| {
            let (mut lit, mut divider) = (Vec::new(), Vec::new());
            for clipped in &harness.output().shapes {
                match &clipped.shape {
                    egui::Shape::Rect(rect) if rect.fill == alpha(accent, 0.16) => {
                        lit.push(rect.rect);
                    }
                    egui::Shape::LineSegment { points, stroke } if points[0].x == 266.0 => {
                        divider.push((points[0].y, points[1].y, stroke.color));
                    }
                    _ => {}
                }
            }
            (lit, divider)
        };
        harness.run_steps(30);
        assert_eq!(
            marks(&harness),
            (vec![], vec![(109.0, 125.0, alpha(accent, 0.35))])
        );
        harness.hover_at(egui::pos2(283.0, 117.0));
        harness.run_steps(30);
        let lit = Rect::from_min_max(egui::pos2(271.0, 105.0), egui::pos2(295.0, 129.0));
        assert_eq!(
            marks(&harness),
            (vec![lit], vec![(109.0, 125.0, egui::Color32::TRANSPARENT)])
        );
    }

    #[test]
    fn the_header_spins_while_a_list_with_rows_loads() {
        let spins = |rows: usize, busy: bool, writing: bool, refreshing: bool| {
            let mut app = app(Page::Installed, rows);
            (app.busy, app.writing, app.refreshing) = (busy, writing, refreshing);
            let harness = draw(app, moving);
            // The one beside the title's line, not the one that may turn on
            // a button at the right.
            harness.output().shapes.iter().any(|clipped| {
                matches!(&clipped.shape, egui::Shape::Path(path)
                    if path.points.len() == 25 && path.points[0].x < 300.0)
            })
        };
        assert!(spins(1, true, false, false));
        assert!(spins(1, false, false, true));
        assert!(!spins(1, true, true, false));
        assert!(!spins(1, false, false, false));
        assert!(!spins(0, true, false, true));
    }

    #[test]
    fn duplicates_alone_are_a_filter_to_clear() {
        let mut app = app(Page::Installed, 1);
        app.duplicates_only = true;
        let harness = draw(app, header);
        assert!(harness.query_by_label("Duplicates").is_some());
        assert!(harness.query_by_label("Clear filter").is_some());
    }

    #[test]
    fn activity_shows_a_badge_while_work_waits_and_a_dot_for_an_unseen_failure() {
        fn badge(harness: &Harness<'_, (bool, App)>) -> Option<egui::Pos2> {
            harness
                .output()
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) if text.galley.text() == "1" => {
                        Some(text.pos + text.galley.size() / 2.0)
                    }
                    _ => None,
                })
        }
        let mut harness = draw(app(Page::Installed, 1), moving);
        let palette = Palette::current(&harness.ctx);
        let dots = |harness: &Harness<'_, (bool, App)>| {
            let mut found = Vec::new();
            for clipped in &harness.output().shapes {
                if let egui::Shape::Circle(circle) = &clipped.shape {
                    if [palette.surface, palette.warning].contains(&circle.fill) {
                        found.push((circle.center, circle.radius, circle.fill));
                    }
                }
            }
            found
        };
        harness.run_steps(2);
        assert_eq!(badge(&harness), None);
        harness.state_mut().1.writing = true;
        harness.run_steps(60);
        let corner = harness.get_by_label("Working").rect().right_top();
        let at = badge(&harness).unwrap_or(egui::Pos2::ZERO);
        assert!((at - (corner + vec2(-4.0, 4.0))).length() < 0.5, "{at:?}");
        harness.state_mut().1.writing = false;
        harness.step();
        assert!(badge(&harness).is_some(), "it shrinks away");
        harness.run_steps(60);
        assert_eq!(badge(&harness), None);
        assert!(dots(&harness).is_empty());
        harness.state_mut().1.failure_unseen = true;
        harness.step();
        // It grows in, then overshoots a little: a 6-point ring round a
        // 4.5-point dot, at their share.
        let growing = dots(&harness);
        assert_eq!(growing.len(), 2);
        let (ring, dot) = (growing[0].1, growing[1].1);
        assert!(ring > 0.0 && ring < 6.0, "{ring}");
        assert!((dot - ring * 0.75).abs() < 1e-4, "{dot}");
        harness.run_steps(60);
        let center = harness.get_by_label("Activity").rect().right_top() + vec2(-6.0, 6.0);
        assert_eq!(
            dots(&harness),
            [
                (center, 6.0, palette.surface),
                (center, 4.5, palette.warning)
            ]
        );
        // While work waits, its badge stands in for the dot.
        harness.state_mut().1.writing = true;
        harness.run_steps(60);
        assert!(dots(&harness).is_empty());
    }

    #[test]
    fn installed_offers_to_manage_two_or_more_appimages_at_once() {
        fn manage(page: Page, adopt: [bool; 2], retained: bool) -> Option<bool> {
            let mut app = app(page, 2);
            for (row, adopt) in app.rows.iter_mut().zip(adopt) {
                row.source = "appimage".into();
                row.adopt_with = adopt.then(|| "appimage".into());
            }
            if retained {
                app.retained = Some(Vec::new());
            }
            app.invalidate();
            app.refresh_items();
            let harness = draw(app, header);
            harness
                .query_by_label("Manage 2 AppImages")
                .map(|button| !button.accesskit_node().is_disabled())
        }
        assert_eq!(manage(Page::Installed, [true, true], false), Some(true));
        assert_eq!(manage(Page::Installed, [true, false], false), None);
        assert_eq!(manage(Page::Updates, [true, true], false), None);
        // While a finished change's list is kept, the button waits.
        assert_eq!(manage(Page::Installed, [true, true], true), Some(false));
    }

    #[test]
    fn an_opening_file_shows_a_row_to_cancel_it() {
        let mut app = app(Page::Search, 0);
        app.opening = true;
        let harness = draw(app, |app, ui| {
            content_ui(
                app,
                ui,
                Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0)),
            );
        });
        assert!(harness.query_by_label("Opening…").is_some());
    }

    #[test]
    fn a_long_change_label_takes_at_most_42_percent_of_its_row() {
        let label = "Installing ".repeat(40);
        let mut app = app(Page::Installed, 0);
        app.progress.label = label.clone();
        let harness = draw(app, |app, ui| progress_card(app, ui, "test"));
        let width = harness.get_by_label(&label).rect().width();
        // The row is about 930 points wide inside its card.
        assert!(width > 300.0 && width < 0.42 * 1000.0, "{width}");
    }

    #[test]
    fn a_toast_rises_14_points_as_it_comes_in() {
        let mut harness = draw(app(Page::Installed, 0), |app, ui| {
            set_reduce_motion(ui.ctx(), false);
            toasts(
                app,
                ui,
                Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 600.0)),
            );
        });
        harness.run_steps(5);
        harness.state_mut().1.toast = Some(crate::app::Toast {
            text: "Done".into(),
            tone: model::Tone::Success,
            action: None,
            shown: std::time::Instant::now(),
            lasts: std::time::Duration::from_secs(60),
            from_notice: false,
        });
        let bottom = |harness: &Harness<'_, (bool, App)>| {
            fn walk(shape: &egui::Shape, out: &mut Vec<f32>) {
                match shape {
                    egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
                    // Not its shadow, which blurs.
                    egui::Shape::Rect(rect)
                        if rect.rect.width() == 460.0 && rect.blur_width == 0.0 =>
                    {
                        out.push(rect.rect.bottom())
                    }
                    _ => {}
                }
            }
            let mut out = Vec::new();
            for clipped in &harness.output().shapes {
                walk(&clipped.shape, &mut out);
            }
            out
        };
        harness.run_steps(2);
        let [rising] = bottom(&harness)[..] else {
            panic!("one toast: {:?}", bottom(&harness));
        };
        // From 14 points low, minus the first frame's share.
        assert!(rising > 577.0 && rising < 590.0, "{rising}");
        harness.run_steps(30);
        assert_eq!(bottom(&harness), [576.0]);
    }

    #[test]
    fn the_shell_takes_the_window_request_once() {
        let mut app = app(Page::Installed, 0);
        app.window_request = WindowRequest::Show;
        assert_eq!(window_request(&mut app), WindowRequest::Show);
        assert_eq!(app.window_request, WindowRequest::None);
    }
}
