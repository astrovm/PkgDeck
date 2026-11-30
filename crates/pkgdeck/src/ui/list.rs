//! The results card: its heading, column titles, rows, and what it shows
//! while loading or when there's nothing to list.

use super::{skin, widgets::*, COMPACT_BELOW, MEDIUM_BELOW};
use crate::{
    app::App,
    model::{self, Column, Page, Row},
    theme::{self, Palette},
};
use eframe::egui::{
    self, emath::GuiRounding as _, pos2, vec2, Align2, CursorIcon, Id, Key, Rect, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, Vec2,
};
use std::collections::HashSet;

const ROW: f32 = 60.0;
/// A wide row's height at the chosen density.
fn wide_row() -> f32 {
    (ROW * theme::skin().density.scale()).round()
}
const ROW_COMPACT: f32 = 78.0;
const GROUP_HEADING: f32 = 36.0;

#[derive(Clone, Copy, PartialEq)]
enum Width {
    Wide,
    Medium,
    Compact,
}

pub fn list_card(app: &mut App, ui: &mut Ui, rect: Rect) {
    let ctx = ui.ctx().clone();
    let palette = Palette::current(&ctx);
    if app.page == Page::Search
        && app.query.trim().is_empty()
        && app.items.is_empty()
        && !app.busy
        && !app.opening
    {
        search_prompt(app, ui, rect);
        return;
    }
    let focused = app.ui.list_focused;
    let ring = ease(
        &ctx,
        Id::unique("list-ring"),
        focused && app.ui.keyboard_nav,
        REVEAL,
    );
    // A list box sits into the window in the styles with bevels.
    let line = skin::panel_stroke(&palette).color;
    skin::paint_panel(
        ui.painter(),
        rect,
        &palette,
        true,
        Stroke::new(1.0, mix(line, palette.accent, ring)),
    );
    let width = if rect.width() < COMPACT_BELOW {
        Width::Compact
    } else if rect.width() < MEDIUM_BELOW {
        Width::Medium
    } else {
        Width::Wide
    };
    let mut top = rect.top();
    if width != Width::Compact && !app.items.is_empty() {
        let header = Rect::from_min_size(pos2(rect.left(), top), vec2(rect.width(), 32.0));
        column_titles(app, ui, header, width);
        top = header.bottom();
    }
    let body = Rect::from_min_max(
        pos2(rect.left(), top),
        pos2(rect.right(), rect.bottom() - 4.0),
    );
    if app.items.is_empty() {
        // An empty snapshot still reloading hasn't said there's nothing yet.
        if app.busy && !app.writing || app.refreshing {
            skeleton_rows(ui, body, &palette);
        } else {
            empty_state(app, ui, body);
        }
        return;
    }
    rows(app, ui, body, width);
}

fn search_prompt(app: &mut App, ui: &mut Ui, rect: Rect) {
    let palette = Palette::current(ui.ctx());
    let center = pos2(rect.center().x, rect.top() + rect.height() * 0.38);
    theme::paint_icon(
        ui.painter(),
        Rect::from_center_size(center - vec2(0.0, 40.0), Vec2::splat(40.0)),
        "search",
        alpha(palette.muted, 0.7),
    );
    ui.painter().text(
        center,
        Align2::CENTER_CENTER,
        "Find apps and packages",
        theme::bold(17.0),
        palette.ink,
    );
    let hint = model::search_hint(
        &app.catalog,
        &app.enabled_sources(),
        &app.settings.search_hint,
    );
    ui.painter().text(
        center + vec2(0.0, 28.0),
        Align2::CENTER_CENTER,
        hint,
        theme::font(14.0),
        palette.muted,
    );
}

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
        let rows = app.shown_rows();
        let waiting = app
            .items
            .iter()
            .filter(|item| rows[item.raw].waiting_until().is_some())
            .count();
        let kept_back = app
            .items
            .iter()
            .filter(|item| rows[item.raw].kept_back())
            .count();
        return model::updates_heading(count, waiting, kept_back);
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

struct Columns {
    /// Where the name starts and how wide the name, version and summary
    /// may be together, for the dividers in the headings.
    start: f32,
    available: f32,
    tick: Option<Rect>,
    icon: Option<Rect>,
    name: Rect,
    version: Option<Rect>,
    summary: Option<Rect>,
    actions: Rect,
}

/// Room kept for a row's buttons. Every row and the headings share it, so
/// the columns line up whatever buttons a row has.
const ACTIONS_ROOM: f32 = 76.0;

/// Shares of the row the name and version take, 0 for the default.
#[derive(Clone, Copy, Default)]
struct Shares {
    name: f32,
    version: f32,
}

impl Shares {
    fn of(app: &App) -> Self {
        Self {
            name: app.settings.name_column,
            version: app.settings.version_column,
        }
    }
}

/// Whether `room` points across hold a line of text worth reading.
fn room_for_text(room: f32) -> bool {
    room > 40.0
}

fn columns(row: Rect, width: Width, page: Page, shares: Shares) -> Columns {
    let mut x = row.left() + 14.0;
    let tick = matches!(page, Page::Updates | Page::Clean).then(|| {
        let r = Rect::from_min_size(pos2(x, row.top()), vec2(26.0, row.height()));
        x += 32.0;
        r
    });
    let icon = (row.width() >= 420.0).then(|| {
        let size = if width == Width::Compact { 40.0 } else { 36.0 };
        let r = Rect::from_min_size(pos2(x, row.top()), vec2(size, row.height()));
        x += size + 12.0;
        r
    });
    let actions = Rect::from_min_max(
        pos2(row.right() - ACTIONS_ROOM - 10.0, row.top()),
        pos2(row.right() - 10.0, row.bottom()),
    );
    let right = row.right() - ACTIONS_ROOM - 20.0;
    let available = (right - x).max(60.0);
    let start = x;
    let share = |dragged: f32, default: f32| if dragged > 0.0 { dragged } else { default };
    // Sizes are short, and task names long.
    let (name_share, version_share, medium_version, least) = if page == Page::Clean {
        // Room for the size and the task's type.
        (0.42, 0.18, 0.26, 104.0)
    } else {
        (0.36, 0.2, 0.32, 80.0)
    };
    let (name_w, version_w, summary) = match width {
        Width::Wide => {
            let name = (available * share(shares.name, name_share))
                .clamp(120.0, (available - 200.0).max(120.0));
            let version = (available * share(shares.version, version_share))
                .clamp(least, (available - name - 64.0).max(least));
            (name, version, true)
        }
        Width::Medium => {
            let version = (available * share(shares.version, medium_version))
                .clamp(least, (available * 0.6).max(least));
            (available - version - 12.0, version, false)
        }
        Width::Compact => (available, 0.0, false),
    };
    let name = Rect::from_min_size(pos2(x, row.top()), vec2(name_w, row.height()));
    x += name_w + 12.0;
    let version = (width != Width::Compact).then(|| {
        let r = Rect::from_min_size(pos2(x, row.top()), vec2(version_w, row.height()));
        x += version_w + 12.0;
        r
    });
    let summary = (summary && room_for_text(right - x))
        .then(|| Rect::from_min_max(pos2(x, row.top()), pos2(right, row.bottom())));
    Columns {
        start,
        available,
        tick,
        icon,
        name,
        version,
        summary,
        actions,
    }
}

fn column_titles(app: &mut App, ui: &mut Ui, rect: Rect, width: Width) {
    let palette = Palette::current(ui.ctx());
    let cols = columns(rect, width, app.page, Shares::of(app));
    let version_title = match app.page {
        Page::Clean => "SIZE",
        _ => "VERSION",
    };
    let mut titles = vec![(Column::Name, "NAME", cols.name)];
    if let Some(v) = cols.version {
        titles.push((Column::Version, version_title, v));
    }
    if let Some(s) = cols.summary {
        titles.push((Column::Summary, "SUMMARY", s));
    }
    let rows = app.shown_rows();
    let selectable: Vec<_> = app
        .items
        .iter()
        .filter_map(|i| rows.get(i.raw))
        .filter(|row| app.select_all_checks(row))
        .collect();
    // With nothing to select, such as when everything's still waiting,
    // there's no checkbox to select it with.
    if let Some(tick) = cols.tick.filter(|_| !selectable.is_empty()) {
        let all_checked =
            !selectable.is_empty() && selectable.iter().all(|row| app.row_checked(row));
        let none_checked = selectable.iter().all(|row| !app.row_checked(row));
        let id = Id::unique("tick-all");
        let response = ui
            .interact(
                Rect::from_center_size(tick.center(), Vec2::splat(22.0)),
                id,
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(if all_checked {
                "Select none"
            } else {
                "Select all"
            });
        response.widget_info(|| {
            let mut info = egui::WidgetInfo::selected(
                egui::Role::CheckBox,
                true,
                all_checked,
                "Select all tasks",
            );
            info.selected = if !all_checked && !none_checked {
                None
            } else {
                Some(all_checked)
            };
            info
        });
        paint_tick(
            ui,
            Rect::from_center_size(tick.center(), Vec2::splat(22.0)),
            id,
            all_checked || !none_checked,
            true,
            response.hovered(),
        );
        if response.clicked() {
            app.set_all_checked(!all_checked);
        }
    }
    // The older styles draw each heading as a cell of a header bar.
    let band = skin::paint_column_band(ui.painter(), rect.shrink2(vec2(2.0, 0.0)), &palette);
    let starts: Vec<f32> = titles.iter().map(|(_, _, area)| area.left()).collect();
    for (index, (column, title, area)) in titles.into_iter().enumerate() {
        let response = ui
            .interact(
                Rect::from_min_max(
                    pos2(area.left() - 4.0, rect.top()),
                    pos2(area.right(), rect.bottom()),
                )
                .round_ui(),
                Id::unique(("column", title)),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand);
        let sorted = app.sort.filter(|(c, _)| *c == column);
        let mut color = if sorted.is_some() || response.hovered() || band {
            palette.ink
        } else {
            palette.muted
        };
        if band {
            let left = if index == 0 {
                rect.left() + 2.0
            } else {
                area.left() - 8.0
            };
            let right = starts
                .get(index + 1)
                .map_or(rect.right() - 2.0, |next| next - 8.0);
            let cell = Rect::from_min_max(pos2(left, rect.top()), pos2(right, rect.bottom()));
            if let Some(ink) = skin::paint_column_cell(
                ui.painter(),
                cell,
                &palette,
                sorted.is_some(),
                response.hovered(),
            ) {
                color = ink;
            }
        }
        let title = skin::column_title(title);
        let text = match sorted {
            Some((_, true)) => format!("{title}  ▲"),
            Some((_, false)) => format!("{title}  ▼"),
            None => title,
        };
        ui.painter().text(
            pos2(area.left(), rect.center().y),
            Align2::LEFT_CENTER,
            text,
            if band {
                theme::font(13.0)
            } else {
                theme::bold(11.0)
            },
            color,
        );
        if response.clicked() {
            app.sort = match app.sort {
                Some((c, ascending)) if c == column => Some((c, !ascending)),
                _ => Some((column, true)),
            };
            app.invalidate();
        }
    }
    column_dividers(app, ui, rect, &cols);
    if !band {
        ui.painter().line_segment(
            [
                pos2(rect.left() + 12.0, rect.bottom()),
                pos2(rect.right() - 12.0, rect.bottom()),
            ],
            Stroke::new(1.0, alpha(palette.line, 0.7)),
        );
    }
}

/// Drag the line after a column heading to resize it; double-click it for
/// the default width.
fn column_dividers(app: &mut App, ui: &mut Ui, rect: Rect, cols: &Columns) {
    let palette = Palette::current(ui.ctx());
    let mut dividers = Vec::new();
    if let Some(version) = cols.version {
        dividers.push(("name", version.left() - 6.0));
        if cols.summary.is_some() {
            dividers.push(("version", version.right() + 6.0));
        }
    }
    for (column, x) in dividers {
        // Snap to the UI grid: egui's debug overlay flags off-grid edges as "Unaligned".
        let handle =
            Rect::from_center_size(pos2(x, rect.center().y), vec2(10.0, rect.height())).round_ui();
        let response = ui
            .interact(
                handle,
                Id::unique(("column-divider", column)),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(CursorIcon::ResizeHorizontal);
        response.widget_info(|| {
            let label = if column == "name" {
                "Resize Name column"
            } else {
                "Resize Version column"
            };
            egui::WidgetInfo::labeled(egui::Role::Unknown, true, label)
        });
        let active = response.hovered() || response.dragged();
        ui.painter().line_segment(
            [pos2(x, rect.top() + 9.0), pos2(x, rect.bottom() - 9.0)],
            Stroke::new(
                if active { 2.0 } else { 1.0 },
                if active {
                    palette.accent
                } else {
                    alpha(palette.line, 0.9)
                },
            ),
        );
        if response.dragged() {
            if let Some(pointer) = ui.ctx().pointer_interact_pos() {
                let share = dragged_share(column, pointer.x, cols);
                match column {
                    "name" => app.settings.name_column = share,
                    _ => app.settings.version_column = share,
                }
            }
        }
        if response.drag_stopped() {
            app.save_settings();
        }
        if response.double_clicked() {
            match column {
                "name" => app.settings.name_column = 0.0,
                _ => app.settings.version_column = 0.0,
            }
            app.save_settings();
        }
    }
}

/// The share of the row a column takes when its divider is at `x`: the
/// divider sits 6 past the column's right edge.
fn dragged_share(column: &str, x: f32, cols: &Columns) -> f32 {
    let left = match column {
        "name" => cols.start,
        _ => cols.version.map_or(cols.start, |v| v.left()),
    };
    ((x - 6.0 - left) / cols.available).clamp(0.05, 0.9)
}

fn row_height(app: &App, index: usize, width: Width) -> f32 {
    // Compact rows add a version and summary line.
    let base = if width == Width::Compact {
        ROW_COMPACT
    } else {
        wide_row()
    };
    base + if app.items[index].group.is_some() {
        GROUP_HEADING
    } else {
        0.0
    }
}

fn rows(app: &mut App, ui: &mut Ui, body: Rect, width: Width) {
    let ctx = ui.ctx().clone();
    // Where each row starts, so only the rows in view are drawn.
    let mut offsets = Vec::with_capacity(app.items.len() + 1);
    let mut y = 4.0;
    for index in 0..app.items.len() {
        offsets.push(y);
        y += row_height(app, index, width);
    }
    offsets.push(y);
    let total = y + 4.0;
    let list_id = Id::unique(("list", app.page.name()));
    // Keyboard.
    let list_focus = ui.interact(
        body,
        list_id.with("focus"),
        Sense::focusable_noninteractive(),
    );
    if app.ui.focus_list {
        app.ui.focus_list = false;
        // Focus alone selects nothing: on Clean and Sources a selected row
        // opens its panel, so a new page would open its first row.
        list_focus.request_focus();
    }
    let focused = list_focus.has_focus();
    app.ui.list_focused = focused;
    if focused && !app.items.is_empty() {
        // Up and Down select rows. Let Tab and Escape leave the list.
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                list_focus.id,
                egui::EventFilter {
                    vertical_arrows: true,
                    ..Default::default()
                },
            );
        });
        let current = app.selected_index();
        let mut target: Option<usize> = None;
        let count = app.items.len();
        ctx.input(|i| {
            let at = current.unwrap_or(0);
            // Down from the last row asks for none: choose ignores it.
            if i.key_pressed(Key::ArrowDown) {
                target = Some(current.map_or(0, |c| c + 1));
            }
            if i.key_pressed(Key::ArrowUp) {
                target = Some(at.saturating_sub(1));
            }
            if i.key_pressed(Key::PageDown) {
                target = Some((at + 10).min(count - 1));
            }
            if i.key_pressed(Key::PageUp) {
                target = Some(at.saturating_sub(10));
            }
            if i.key_pressed(Key::Home) {
                target = Some(0);
            }
            if i.key_pressed(Key::End) {
                target = Some(count - 1);
            }
        });
        if let Some(target) = target {
            app.ui.keyboard_nav = true;
            app.ui.reveal_selection = true;
            app.choose(target, false);
        }
        if ctx.input(|i| i.key_pressed(Key::Space)) {
            if let Some(index) = app.selected_index() {
                app.choose(index, true);
            }
        }
        if ctx.input(|i| i.key_pressed(Key::Enter) && i.modifiers.is_none()) {
            if let Some(index) = app.selected_index() {
                app.run_row_action(index);
            }
        }
    }
    let reveal = std::mem::take(&mut app.ui.reveal_selection)
        .then(|| app.selected_index())
        .flatten();
    let mut scroll = super::scrollbar::vertical()
        .id_salt(list_id)
        .auto_shrink([false, false]);
    // Where the list was scrolled last frame, kept here because the area's
    // own state sits under ids this function doesn't build.
    let offset_key = list_id.with("scroll-offset");
    if let Some(index) = reveal {
        let current = ctx.data(|d| d.get_temp::<f32>(offset_key)).unwrap_or(0.0);
        let (row_top, row_bottom) = (offsets[index], offsets[index + 1]);
        let view = body.height();
        if row_top < current {
            scroll = scroll.scroll_offset(row_top - 4.0);
        } else if row_bottom > current + view {
            scroll = scroll.scroll_offset(row_bottom - view + 4.0);
        }
    }
    let mut hovered_raw = None;
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(body)
            .id_salt(list_id.with("body")),
        |ui| {
            let out = scroll.show_viewport(ui, |ui, viewport| {
                ui.set_height(total);
                let origin = ui.min_rect().top();
                // Only rows that reach into the view: not one that ends
                // where the view starts, nor one that starts where it ends.
                let first = offsets
                    .partition_point(|&o| o <= viewport.top())
                    .saturating_sub(1);
                let last = offsets
                    .partition_point(|&o| o < viewport.bottom())
                    .min(app.items.len());
                selection_highlight(app, ui, list_id, &offsets, origin);
                let since = shown_since(app, &ctx, list_id);
                for index in first..last {
                    let rect = Rect::from_min_max(
                        pos2(ui.min_rect().left(), origin + offsets[index]),
                        pos2(ui.max_rect().right(), origin + offsets[index + 1]),
                    );
                    // Rows arrive one after another, rising into place.
                    let delay = (index - first).min(10) as f32 * 0.014;
                    let appear = progress_since(&ctx, since - delay, 0.2);
                    let hovered = if appear < 1.0 {
                        let mut child = ui.new_child(
                            UiBuilder::new()
                                .max_rect(rect.translate(vec2(0.0, (1.0 - appear) * 10.0))),
                        );
                        child.multiply_opacity(appear);
                        let shifted = child.max_rect();
                        row(app, &mut child, index, shifted, width)
                    } else {
                        row(app, ui, index, rect, width)
                    };
                    if let Some(raw) = hovered {
                        hovered_raw = Some(raw);
                    }
                }
            });
            ctx.data_mut(|d| d.insert_temp(offset_key, out.state.unclamped_offset().y));
        },
    );
    app.hovered_row(hovered_raw);
}

/// Seconds since rows first showed after the page was opened. Reloads,
/// searches and filters that empty the list for a moment don't count, so
/// rows only rise into place when the person arrives.
fn shown_since(app: &App, ctx: &egui::Context, list_id: Id) -> f32 {
    let key = list_id.with("shown-at");
    let now = ctx.input(|i| i.time);
    let opened = app.page_changed;
    let (seen, at) = ctx
        .data(|d| d.get_temp::<(std::time::Instant, Option<f64>)>(key))
        .filter(|(seen, _)| *seen == opened)
        .unwrap_or((opened, None));
    let at = at.or((!app.items.is_empty()).then_some(now));
    ctx.data_mut(|d| d.insert_temp(key, (seen, at)));
    at.map_or(0.0, |at| (now - at) as f32)
}

/// The selected row's background, sliding from row to row as the selection
/// moves. A new selection starts in place instead of sliding in from the
/// last one.
fn selection_highlight(app: &App, ui: &Ui, list_id: Id, offsets: &[f32], origin: f32) {
    let ctx = ui.ctx();
    let palette = Palette::current(ctx);
    let session_key = list_id.with("selection-session");
    // The selection is always one of the rows these offsets measure.
    let selected = app.selected_index();
    let mut session = ctx
        .data(|d| d.get_temp::<(u64, bool)>(session_key))
        .unwrap_or((0, false));
    if selected.is_some() && !session.1 {
        session.0 += 1;
    }
    session.1 = selected.is_some();
    ctx.data_mut(|d| d.insert_temp(session_key, session));
    let shown = ease(
        ctx,
        list_id.with("selection-shown"),
        selected.is_some(),
        REVEAL,
    );
    let Some(index) = selected.or_else(|| {
        ctx.data(|d| d.get_temp::<usize>(list_id.with("selection-last")))
            .filter(|&i| i + 1 < offsets.len())
    }) else {
        return;
    };
    ctx.data_mut(|d| d.insert_temp(list_id.with("selection-last"), index));
    if shown <= 0.0 {
        return;
    }
    let heading = if app
        .items
        .get(index)
        .is_some_and(|item| item.group.is_some())
    {
        GROUP_HEADING
    } else {
        0.0
    };
    let id = list_id.with(("selection", session.0));
    let top = glide(ctx, id.with("top"), offsets[index] + heading, LAYOUT);
    let bottom = glide(ctx, id.with("bottom"), offsets[index + 1], LAYOUT);
    let rect = Rect::from_min_max(
        pos2(ui.min_rect().left(), origin + top),
        pos2(ui.max_rect().right(), origin + bottom),
    )
    .shrink2(vec2(6.0, 2.0));
    skin::paint_row_selection(ui.painter(), rect, &palette, shown);
    // The keyboard's outline moves with it.
    if selected.is_some() && app.ui.keyboard_nav && app.ui.list_focused {
        ui.painter().rect_stroke(
            rect,
            theme::round(10),
            Stroke::new(1.5, alpha(palette.accent, shown)),
            StrokeKind::Inside,
        );
    }
}

/// The warning or lock beside an update that failed last time or needs
/// the password, which says why when hovered.
fn held_mark(ui: &mut Ui, held: &model::Held, rect: Rect, row: Id) {
    let palette = Palette::current(ui.ctx());
    theme::paint_icon(ui.painter(), rect, held.icon(), palette.warning);
    ui.interact(rect, row.with("held"), Sense::hover())
        .on_hover_text(held.tip());
}

/// Where a row's status icon goes: centered in the row, left of its buttons,
/// where `x` is the free space's right edge.
fn status_mark(x: f32, y: f32) -> Rect {
    Rect::from_center_size(pos2(x - 17.0, y), Vec2::splat(16.0))
}

/// The clock on an update too new to install yet.
fn waiting_mark(ui: &mut Ui, until: u64, rect: Rect, row: Id) {
    let palette = Palette::current(ui.ctx());
    theme::paint_icon(ui.painter(), rect, "clock", palette.muted);
    ui.interact(rect, row.with("waiting"), Sense::hover())
        .on_hover_text(model::waiting_text(until));
}

/// Draws one row; returns its raw index when the pointer rests on it.
fn row(app: &mut App, ui: &mut Ui, index: usize, rect: Rect, width: Width) -> Option<usize> {
    let ctx = ui.ctx().clone();
    let palette = Palette::current(&ctx);
    // Rows can be replaced earlier in this frame (a key that reloads the
    // page); the items catch up on the next one.
    let item = app.items.get(index)?.clone();
    let Some(row) = app.shown_rows().get(item.raw).cloned() else {
        ui.ctx().request_repaint();
        return None;
    };
    let identity = row.identity();
    let retaining = app.retained.is_some();
    // Why the last change failed here: it shows in place of the summary.
    let failed = app.row_failure(&row).map(str::to_owned);
    // An update that failed last time or needs the password.
    let held = (app.page == Page::Updates && row.has_update())
        .then(|| app.held.iter().find(|held| held.matches(&row)).cloned())
        .flatten();
    // A release too new to install yet.
    let waiting = row.waiting_until();
    let mut rect = rect;
    if let Some(group) = &item.group {
        let heading = Rect::from_min_size(
            rect.min + vec2(8.0, 4.0),
            vec2(rect.width() - 16.0, GROUP_HEADING - 6.0),
        );
        ui.painter()
            .rect_filled(heading, theme::round(8), alpha(palette.accent, 0.08));
        ui.painter().rect_filled(
            Rect::from_min_size(
                heading.min + vec2(0.0, 6.0),
                vec2(3.0, heading.height() - 12.0),
            ),
            theme::round(2),
            palette.accent,
        );
        ui.painter().text(
            heading.left_center() + vec2(14.0, 0.0),
            Align2::LEFT_CENTER,
            &group.title,
            theme::bold(13.5),
            palette.ink,
        );
        ui.painter().text(
            heading.right_center() - vec2(12.0, 0.0),
            Align2::RIGHT_CENTER,
            group.sources.join(", "),
            theme::font(12.0),
            palette.accent,
        );
        rect.min.y += GROUP_HEADING;
    }
    let id = Id::unique(("row", &identity));
    let response = ui.interact(rect.shrink2(vec2(6.0, 2.0)), id, Sense::click());
    let selected = app.selected.as_deref() == Some(identity.as_str());
    let hover = ease(
        &ctx,
        id.with("hover"),
        response.hovered() && !retaining,
        FEEDBACK,
    );
    let chosen = ease(&ctx, id.with("selected"), selected, REVEAL);
    // On a solid selection, everything in the row takes its ink.
    let palette = match skin::row_selection_ink(&palette) {
        Some(ink) if selected => skin::on_fill(&palette, ink),
        _ => palette,
    };
    let surface = rect.shrink2(vec2(6.0, 2.0));
    let flash = app.flashes.get(&identity).map(|at| {
        1.0 - at
            .elapsed()
            .div_duration_f32(crate::app::FLASH)
            .clamp(0.0, 1.0)
    });
    if let Some(stripe) = skin::row_stripe(&palette, index).filter(|_| !selected) {
        ui.painter()
            .rect_filled(rect.shrink2(vec2(1.0, 0.0)), 0.0, stripe);
    }
    // The selected row's own background slides in `selection_highlight`.
    skin::paint_row_hover(ui.painter(), surface, &palette, hover * (1.0 - chosen));
    if let Some(flash) = flash {
        ui.painter().rect_filled(
            surface,
            theme::round(10),
            alpha(palette.success, 0.2 * flash),
        );
        ctx.request_repaint();
    }
    let action = model::row_action(&row, app.page, &app.catalog);
    let running = app.writing
        && (app.active_rows.contains(&identity)
            || app.progress.for_row(&identity, &row.source).is_some());
    let batch_state = batch_mark(
        app.writing,
        &app.progress,
        &app.done_rows,
        &identity,
        &row.source,
    );
    let pull = matches!(row.source.as_str(), "docker" | "podman")
        && row.is_installed()
        && row.reference.is_some()
        && app.page != Page::Updates;
    let page_open_here = selected && app.page_open;
    let cols = columns(rect, width, app.page, Shares::of(app));
    // Text laid out with its colour ignores a colour given when painting,
    // so old results dim through the painter.
    let mut painter = ui.painter().clone();
    if retaining {
        painter.multiply_opacity(0.55);
    }
    let compact = width == Width::Compact;

    // Checkboxes on Updates and Clean. What's still waiting isn't updated
    // with the others, so it has a clock there instead.
    if let (Some(tick), Some(until)) = (cols.tick, waiting) {
        let mark = Rect::from_center_size(tick.center(), Vec2::splat(18.0));
        waiting_mark(ui, until, mark, id);
    } else if let Some(tick) = cols.tick.filter(|_| !row.kept_back()) {
        let enabled = app.page != Page::Clean || row.batch_cleanable();
        let checked = enabled && app.row_checked(&row);
        let tick_rect = Rect::from_center_size(tick.center(), Vec2::splat(22.0));
        let response = ui
            .interact(tick_rect, id.with("tick"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::Role::CheckBox,
                enabled,
                checked,
                format!("Select {}", row.title()),
            )
        });
        paint_tick(ui, tick_rect, id, checked, enabled, response.hovered());
        if enabled && response.clicked() {
            app.set_row_checked(&row, !checked);
        }
    }
    // Icon.
    if let Some(icon) = cols.icon {
        let size = icon.width();
        let icon_rect =
            Rect::from_center_size(pos2(icon.center().x, rect.center().y), Vec2::splat(size));
        package_icon(app, ui, icon_rect, &row, batch_state.is_some());
        if let Some(state) = batch_state {
            paint_batch_state(ui, icon_rect, state, &palette);
        }
    }
    // Name and source.
    let title = row.title().to_owned();
    let line = model::source_line(&row, item.variants.len() > 1);
    let top_y = if line.is_empty() {
        rect.center().y
    } else if compact {
        rect.top() + 14.0
    } else {
        rect.center().y - 10.0
    };
    let name = one_line(
        ui,
        &title,
        theme::bold(14.5),
        palette.ink,
        cols.name.width(),
    );
    painter.galley(
        pos2(cols.name.left(), top_y - name.size().y / 2.0),
        name,
        palette.ink,
    );
    let sub = one_line(
        ui,
        &line,
        theme::font(12.5),
        palette.muted,
        cols.name.width(),
    );
    painter.galley(pos2(cols.name.left(), top_y + 10.0), sub, palette.muted);
    let version = model::version_text(&row);
    let version_color = if row.has_update() {
        palette.accent
    } else {
        palette.muted
    };
    if compact {
        // Version in its own colour, then the summary in what's left. Every
        // task here is a cache unless it says otherwise.
        let version = if row.kept_back() {
            "Kept back".to_owned()
        } else if row.kind == "cleanup" && version == model::cleanup_type("") {
            String::new()
        } else {
            version.clone()
        };
        let width = cols.name.width();
        let version = one_line(ui, &version, theme::font(12.5), version_color, width * 0.5);
        let at = pos2(cols.name.left(), top_y + 30.0);
        // No version, no gap before the summary.
        let used = version.size().x;
        let gap = if used > 0.0 { 12.0 } else { 0.0 };
        painter.galley(at, version, version_color);
        let room = width - used;
        if let Some(reason) = failed.as_deref().filter(|_| room_for_text(room)) {
            let place =
                Rect::from_min_size(at + vec2(used + gap, 0.0), vec2(width - used - gap, 16.0));
            failed_summary(ui, &painter, place, reason, id, 1);
        } else if !row.summary.is_empty() && room_for_text(room) {
            let summary = one_line(
                ui,
                &row.summary,
                theme::font(12.5),
                palette.muted,
                width - used - gap,
            );
            painter.galley(at + vec2(used + gap, 0.0), summary, palette.muted);
        }
    }
    if let Some(v) = cols.version {
        // An update reads the same on every page: the new version, and
        // what it replaces under it.
        if row.has_update() || row.kept_back() {
            let new = model::new_version(&row);
            let left = v.left();
            let galley = one_line(ui, &new, theme::mono(13.0), version_color, v.width());
            painter.galley(
                pos2(left, rect.center().y - 10.0 - galley.size().y / 2.0),
                galley,
                version_color,
            );
            let replaces = if row.kept_back() {
                Some("Kept back".to_owned())
            } else {
                model::replaces_text(&row)
            };
            if let Some(replaces) = replaces {
                let galley = one_line(ui, &replaces, theme::font(12.0), palette.muted, v.width());
                painter.galley(pos2(left, rect.center().y + 2.0), galley, palette.muted);
            }
        } else {
            let font = if row.kind == "package" {
                theme::mono(13.0)
            } else {
                theme::font(13.0)
            };
            let galley = one_line(ui, &version, font, version_color, v.width());
            painter.galley(
                pos2(v.left(), rect.center().y - galley.size().y / 2.0),
                galley,
                version_color,
            );
        }
    }
    if let Some(s) = cols.summary {
        if let Some(reason) = &failed {
            // Two lines: the shortest row, at compact density, holds them.
            let place =
                Rect::from_center_size(pos2(s.center().x, rect.center().y), vec2(s.width(), 36.0));
            failed_summary(ui, &painter, place, reason, id, 2);
        } else {
            let galley = one_line(
                ui,
                &row.summary,
                theme::font(13.0),
                palette.muted,
                s.width(),
            );
            painter.galley(
                pos2(s.left(), rect.center().y - galley.size().y / 2.0),
                galley,
                palette.muted,
            );
        }
    }
    // Buttons.
    let mut x = cols.actions.right();
    if let Some(action) = action.filter(|_| !page_open_here) {
        let button = Rect::from_center_size(pos2(x - 17.0, rect.center().y), Vec2::splat(32.0));
        x -= 38.0;
        let enabled = running || (app.can_act() && !retaining);
        // Coloured only on the row in hand, so a long list isn't a wall of
        // red bins. The pointer may be on the button itself.
        let near = ease(
            &ctx,
            id.with("near"),
            ui.rect_contains_pointer(surface) && !retaining,
            FEEDBACK,
        )
        .max(chosen);
        let color = if !enabled || running {
            palette.muted
        } else {
            // Faint until then too, so the names and versions lead.
            mix(
                alpha(palette.muted, 0.45),
                tone(&palette, action.tone()),
                near,
            )
        };
        let icon = if running { "cancel" } else { action.icon() };
        let tip = if running {
            cancel_tip(&app.progress.label)
        } else {
            action_tip(action, &title, &line)
        };
        // A batch is cancelled from its one card, not from every row.
        if batch_state.is_none() {
            let mut child = ui.new_child(UiBuilder::new().max_rect(button));
            if icon_button(&mut child, icon, &tip, color, enabled).clicked() {
                if running {
                    app.cancel();
                } else {
                    app.run_row_action(index);
                }
            }
        }
    }
    if pull && !running {
        let button = Rect::from_center_size(pos2(x - 17.0, rect.center().y), Vec2::splat(32.0));
        x -= 38.0;
        let mut child = ui.new_child(UiBuilder::new().max_rect(button));
        let tip = format!("Pull {title} from {line}");
        if icon_button(
            &mut child,
            "updates",
            &tip,
            palette.accent,
            app.can_act() && !retaining,
        )
        .clicked()
        {
            app.review_on = crate::app::ReviewOn::Dialog;
            app.active_rows.insert(identity.clone());
            app.c().propose("upgrade".into(), item.raw as i32);
            app.react();
        }
    }
    // What holds an update back goes beside its button, in the room every
    // row keeps there, so the versions stay lined up. Without a checkbox to
    // replace, so does the clock.
    let mark = status_mark(x, rect.center().y);
    if let Some(held) = &held {
        held_mark(ui, held, mark, id);
    } else if let Some(until) = waiting.filter(|_| cols.tick.is_none()) {
        waiting_mark(ui, until, mark, id);
    }
    // Divider.
    painter.line_segment(
        [
            pos2(rect.left() + 18.0, rect.bottom()),
            pos2(rect.right() - 18.0, rect.bottom()),
        ],
        Stroke::new(1.0, alpha(palette.line, 0.55)),
    );
    let accessible = format!(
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
        failed
            .as_deref()
            .map_or_else(|| row.summary.clone(), |reason| format!("Failed: {reason}"))
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, !retaining, selected, &accessible)
    });
    if response.clicked() && !retaining {
        app.ui.keyboard_nav = false;
        app.ui.focus_list = true;
        if selected && app.page_open && row.is_package() {
            app.page_open = false;
        } else {
            app.choose(index, true);
        }
    }
    if response.double_clicked() && !retaining && row.is_package() {
        app.choose(index, true);
    }
    response.hovered().then_some(item.raw)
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

/// Where a row stands in a batch: waiting, working, or done, over its icon.
/// One quiet mark per row, so the card's single bar is all that moves.
fn paint_batch_state(ui: &Ui, icon: Rect, state: model::RowState, palette: &Palette) {
    ui.painter().rect_filled(
        icon,
        theme::round((icon.width() * 0.27) as u8),
        palette.surface,
    );
    let mark = Rect::from_center_size(icon.center(), Vec2::splat(icon.width() * 0.6));
    match state {
        model::RowState::Queued => {
            theme::paint_icon(ui.painter(), mark, "clock", alpha(palette.muted, 0.8))
        }
        model::RowState::Running => paint_spinner(ui, mark, palette.accent),
        model::RowState::Passed => {
            theme::paint_icon(ui.painter(), mark, "installed", alpha(palette.muted, 0.8))
        }
        model::RowState::Done => {
            theme::paint_icon(ui.painter(), mark, "installed", palette.success)
        }
    }
}

/// Whether the corner badge with the source shows. A batch mark takes that
/// corner while the row runs, so the two never stack.
fn source_badge_shown(row: &Row, size: f32, in_batch: bool) -> bool {
    row.kind == "package" && size >= 32.0 && !in_batch
}

/// An app's icon, or its source's mark.
pub fn package_icon(app: &App, ui: &mut Ui, rect: Rect, row: &Row, in_batch: bool) {
    let palette = Palette::current(ui.ctx());
    let fallback = |ui: &mut Ui| {
        let mark = if skin::bare_icons() {
            rect.shrink(rect.width() * 0.12)
        } else {
            ui.painter()
                .rect_filled(rect, theme::round(10), alpha(palette.accent, 0.1));
            rect.shrink(rect.width() * 0.24)
        };
        if row.kind == "failure" {
            theme::paint_colour_icon(ui.painter(), mark, "warning", palette.accent);
        } else {
            theme::paint_colour_source_icon(ui.painter(), mark, &row.source, palette.accent);
        }
    };
    match image_uri(row.icon.as_deref()).filter(|uri| !app.ui.failed_images.contains(uri)) {
        Some(uri) => {
            let image = egui::Image::new(uri.clone())
                .fit_to_exact_size(rect.size())
                .corner_radius(theme::round(8));
            match image.load_for_size(ui.ctx(), rect.size()) {
                Ok(egui::load::TexturePoll::Ready { .. }) => {
                    image.paint_at(ui, rect);
                    // The source, small, on the corner.
                    if source_badge_shown(row, rect.width(), in_batch) {
                        let badge = Rect::from_center_size(
                            rect.right_bottom() - vec2(3.0, 3.0),
                            Vec2::splat(18.0),
                        );
                        ui.painter().circle(
                            badge.center(),
                            9.5,
                            palette.surface,
                            Stroke::new(1.0, palette.line),
                        );
                        theme::paint_source_icon(
                            ui.painter(),
                            badge.shrink(3.5),
                            &row.source,
                            palette.muted,
                        );
                    }
                }
                Ok(egui::load::TexturePoll::Pending { .. }) => {
                    paint_skeleton(ui, rect, palette.hover_solid());
                }
                Err(_) => fallback(ui),
            }
        }
        None => fallback(ui),
    }
}

fn skeleton_rows(ui: &mut Ui, body: Rect, palette: &Palette) {
    let color = palette.hover_solid();
    for i in 0..8 {
        let row = wide_row();
        let top = body.top() + 8.0 + i as f32 * row;
        if top + row > body.bottom() {
            break;
        }
        let row = Rect::from_min_size(
            pos2(body.left() + 20.0, top),
            vec2(body.width() - 40.0, row),
        );
        paint_skeleton(
            ui,
            Rect::from_min_size(pos2(row.left(), row.center().y - 18.0), Vec2::splat(36.0)),
            color,
        );
        let width = row.width() - 60.0;
        let widths = [0.28, 0.18, 0.4];
        paint_skeleton(
            ui,
            Rect::from_min_size(
                pos2(row.left() + 50.0, row.center().y - 11.0),
                vec2(width * widths[i % 3] + 60.0, 10.0),
            ),
            color,
        );
        paint_skeleton(
            ui,
            Rect::from_min_size(
                pos2(row.left() + 50.0, row.center().y + 5.0),
                vec2(width * 0.16 + 30.0, 8.0),
            ),
            color,
        );
    }
}

/// A warning mark and why the last change failed on the row, in `place`,
/// on up to `rows` lines. The whole reason shows on hover.
fn failed_summary(
    ui: &Ui,
    painter: &egui::Painter,
    place: Rect,
    reason: &str,
    id: Id,
    rows: usize,
) {
    let palette = Palette::current(ui.ctx());
    let mark = Rect::from_min_size(
        pos2(place.left(), place.center().y - 7.0),
        Vec2::splat(14.0),
    );
    theme::paint_icon(painter, mark, "warning", palette.warning);
    let width = (place.width() - 20.0).max(0.0);
    let text = if rows > 1 {
        wrapped(ui, reason, theme::font(12.5), palette.warning, width, rows)
    } else {
        one_line(ui, reason, theme::font(12.5), palette.warning, width)
    };
    painter.galley(
        pos2(place.left() + 20.0, place.center().y - text.size().y / 2.0),
        text,
        palette.warning,
    );
    ui.interact(place, id.with("failed"), Sense::hover())
        .on_hover_text(reason);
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

fn empty_state(app: &mut App, ui: &mut Ui, body: Rect) {
    let palette = Palette::current(ui.ctx());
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
                Page::Search => "No matching packages",
                Page::Settings => "No results to show",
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
    let center = pos2(
        body.center().x,
        body.top() + (body.height() * 0.42).max(80.0),
    );
    // A soft disc behind the icon.
    let pop = appear(
        ui.ctx(),
        Id::unique(("empty", &message)),
        0.3,
        egui::emath::easing::back_out,
    );
    ui.painter()
        .circle_filled(center - vec2(0.0, 46.0), 30.0 * pop, alpha(color, 0.12));
    theme::paint_icon(
        ui.painter(),
        Rect::from_center_size(center - vec2(0.0, 46.0), Vec2::splat(30.0 * pop)),
        icon,
        color,
    );
    ui.painter().text(
        center,
        Align2::CENTER_CENTER,
        &message,
        theme::bold(16.5),
        palette.ink,
    );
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
    if !hint.is_empty() {
        ui.painter().text(
            center + vec2(0.0, 26.0),
            Align2::CENTER_CENTER,
            hint,
            theme::font(13.5),
            if good_news && !failures.is_empty() {
                palette.warning
            } else {
                palette.muted
            },
        );
    }
    let buttons = Rect::from_center_size(
        center + vec2(0.0, 70.0),
        vec2(body.width() - 40.0, CONTROL_HEIGHT),
    );
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(buttons)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            let action = empty_action(
                app.page,
                failures.len(),
                phase == "cancelled",
                filtered || installed_filters,
            );
            let total = if action.is_some() { 130.0 } else { 0.0 };
            ui.add_space(((ui.available_width() - total) / 2.0).max(0.0));
            if let Some(action) = action {
                let (label, icon) = action.button();
                if Button::new(Look::Secondary, label)
                    .icon(icon)
                    .enabled(!app.busy || action == EmptyAction::Details)
                    .show(ui)
                    .clicked()
                {
                    match action {
                        EmptyAction::Details => app.ui.checks_open = true,
                        EmptyAction::ClearFilters => {
                            app.filter.clear();
                            app.duplicates_only = false;
                            if app.page_sources.remove(&app.page).is_some() {
                                app.reload(false, false);
                            }
                            app.invalidate();
                        }
                    }
                }
            }
        },
    );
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
        .unwrap();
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
            .unwrap()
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
            .unwrap()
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
mod column_tests {
    use super::*;

    fn row(width: f32) -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 60.0))
    }

    #[test]
    fn a_rows_status_mark_stays_clear_of_its_columns_and_button() {
        for (width, kind) in [
            (1000.0, Width::Wide),
            (700.0, Width::Medium),
            (420.0, Width::Compact),
        ] {
            let cols = columns(row(width), kind, Page::Updates, Shares::default());
            let button = cols.actions.right() - 38.0;
            let mark = status_mark(button, cols.actions.center().y);
            assert_eq!(mark.center().y, cols.actions.center().y);
            assert!(mark.right() <= button, "{width}");
            for column in [Some(cols.name), cols.version, cols.summary]
                .into_iter()
                .flatten()
            {
                assert!(column.right() < mark.left(), "{width}");
            }
        }
    }

    #[test]
    fn compact_rows_make_room_for_a_second_line() {
        use crate::{app::Launch, platform::Platform, settings::Store};
        let (store, settings) = Store::open(None, None);
        let mut app = App::with_controller(
            pkgdeck_app::controller::ffi::create_synthetic_controller(|_, _, _, _| {
                Ok(pkgdeck_core::engine::Engine::default())
            }),
            settings,
            store,
            Platform::start(|| {}),
            Launch::default(),
        );
        app.rows = vec![serde_json::from_value(serde_json::json!({
            "kind": "package", "name": "apt", "source": "apt", "installed": "1.0"
        }))
        .unwrap()];
        app.page = Page::Installed;
        app.invalidate();
        app.refresh_items();
        assert!(!app.items.is_empty());
        assert_eq!(row_height(&app, 0, Width::Compact), ROW_COMPACT);
        assert_eq!(row_height(&app, 0, Width::Wide), ROW);
    }

    #[test]
    fn list_columns_reserve_the_checkbox_icon_and_action_areas() {
        let compact_updates =
            |width| columns(row(width), Width::Compact, Page::Updates, Shares::default());
        let narrow = compact_updates(419.0);
        let edge = compact_updates(420.0);
        assert!(
            narrow.icon.is_none(),
            "leave room for the name below the width limit"
        );
        let tick = edge.tick.expect("updatable rows have a checkbox");
        let icon = edge.icon.expect("an icon fits at the width limit");
        assert_eq!(tick.x_range().span(), 26.0);
        assert_eq!(tick.left(), 14.0);
        assert_eq!(icon.left(), 46.0);
        assert_eq!(icon.width(), 40.0);
        assert_eq!(edge.name.left(), 98.0);
        assert_eq!(edge.actions.left(), 334.0);
        assert_eq!(edge.actions.right(), 410.0);
        assert!(edge.name.right() < edge.actions.left());
        assert!(edge.version.is_none() && edge.summary.is_none());

        let cleanup = columns(row(580.0), Width::Medium, Page::Clean, Shares::default());
        let size = cleanup.version.expect("medium rows keep the size column");
        assert_eq!(cleanup.name.left(), 94.0);
        assert_eq!(size.left(), 380.0);
        assert_eq!(size.width(), 104.0);
        assert!(cleanup.summary.is_none());
        assert!(cleanup.name.right() < size.left() && size.right() < cleanup.actions.left());

        let wide = columns(row(1000.0), Width::Wide, Page::Installed, Shares::default());
        assert!(wide.tick.is_none());
        assert_eq!(wide.name.left(), 62.0);
        let version = wide.version.expect("wide rows keep the version");
        assert!((version.left() - 377.12).abs() < 0.1);
        let summary = wide.summary.expect("wide rows show a summary");
        assert!((summary.left() - 557.52).abs() < 0.1);
        assert_eq!(summary.right(), 904.0);

        let resized = columns(
            row(650.0),
            Width::Wide,
            Page::Installed,
            Shares {
                name: 0.9,
                version: 0.9,
            },
        );
        assert!(
            resized.summary.is_none(),
            "a summary with just 40 points would not read well"
        );
    }

    #[test]
    fn the_summary_fits_beside_the_list_of_a_4_by_3_window() {
        // The list in a 1040×780 window is about 700 wide.
        let cols = columns(row(700.0), Width::Wide, Page::Installed, Shares::default());
        assert!(cols.summary.is_some_and(|s| s.width() > 150.0));
        const { assert!(700.0 >= MEDIUM_BELOW) };
    }

    #[test]
    fn a_divider_dropped_where_a_column_ends_keeps_that_width() {
        let cols = columns(row(1000.0), Width::Wide, Page::Installed, Shares::default());
        let version = cols.version.unwrap();
        let name = dragged_share("name", version.left() - 6.0, &cols);
        assert!((name * cols.available - cols.name.width()).abs() < 0.5);
        let share = dragged_share("version", version.right() + 6.0, &cols);
        assert!((share * cols.available - version.width()).abs() < 0.5);
        assert_eq!(dragged_share("name", -500.0, &cols), 0.05);
        assert_eq!(dragged_share("version", 5000.0, &cols), 0.9);
    }

    #[test]
    fn dragged_shares_resize_the_columns_within_limits() {
        let default = columns(row(1000.0), Width::Wide, Page::Installed, Shares::default());
        let wide_name = Shares {
            name: 0.6,
            version: 0.0,
        };
        let cols = columns(row(1000.0), Width::Wide, Page::Installed, wide_name);
        assert!(cols.name.width() > default.name.width());
        assert!((cols.name.width() - cols.available * 0.6).abs() < 0.5);
        // The summary keeps some room, and nothing overlaps.
        let greedy = Shares {
            name: 0.9,
            version: 0.9,
        };
        let cols = columns(row(1000.0), Width::Wide, Page::Installed, greedy);
        let version = cols.version.unwrap();
        // The name leaves 200 points for the version and summary.
        assert!((cols.name.width() - (cols.available - 200.0)).abs() < 0.5);
        assert!(cols.name.right() < version.left());
        assert!(cols.summary.is_none_or(|s| version.right() < s.left()));
        assert!(version.right() < cols.actions.left());
        // Tiny shares still leave readable columns.
        let tiny = Shares {
            name: 0.01,
            version: 0.01,
        };
        let cols = columns(row(1000.0), Width::Wide, Page::Installed, tiny);
        assert!(cols.name.width() >= 120.0);
        assert!(cols.version.unwrap().width() >= 80.0);
        // A medium row's version takes at most 60% and the name the rest.
        let cols = columns(row(700.0), Width::Medium, Page::Installed, greedy);
        let version = cols.version.unwrap();
        assert!((version.width() - cols.available * 0.6).abs() < 0.5);
        assert!((cols.name.width() + 12.0 + version.width() - cols.available).abs() < 0.5);
    }
}

#[cfg(test)]
mod icon_tests {
    use super::*;

    #[test]
    fn rows_without_an_icon_show_their_source_mark_or_a_warning() {
        use crate::{app::Launch, platform::Platform, settings::Store};
        let (store, settings) = Store::open(None, None);
        let app = App::with_controller(
            pkgdeck_app::controller::ffi::create_synthetic_controller(|_, _, _, _| {
                Ok(pkgdeck_core::engine::Engine::default())
            }),
            settings,
            store,
            Platform::start(|| {}),
            Launch::default(),
        );
        let texts = |kind: &str| {
            let row: Row = serde_json::from_value(serde_json::json!({
                "kind": kind, "name": "fixture", "source": "dnf"
            }))
            .unwrap();
            theme::painted(|ui| {
                let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(50.0, 50.0));
                package_icon(&app, ui, rect, &row, false);
            })
            .into_iter()
            .filter_map(|shape| match shape {
                egui::Shape::Text(text) => Some((
                    text.galley.text().to_owned(),
                    text.galley.job.sections[0].format.font_id.size,
                )),
                _ => None,
            })
            .collect::<Vec<_>>()
        };
        // The mark takes the middle half: 50 less 24% each side.
        assert_eq!(texts("package"), [("Dn".to_owned(), 26.0 * 0.4)]);
        assert!(texts("failure").is_empty());
    }
}

#[cfg(test)]
mod grid_tests {
    use crate::{
        app::{App, Launch},
        platform::Platform,
        settings::Store,
    };
    use crate::{model::Page, settings::Style};
    use eframe::egui::{self, pos2, vec2, Rect};
    use egui_kittest::{
        kittest::{NodeT, Queryable},
        Harness,
    };
    use pkgdeck_app::controller::ffi::create_synthetic_controller;
    use serde_json::json;

    /// Every text run drawn in `shape`, recursing into grouped shapes.
    fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, out)),
            _ => {}
        }
    }

    #[test]
    fn each_batch_mark_looks_different() {
        let painted = |state: crate::model::RowState| {
            let mut harness = Harness::new_ui(move |ui| {
                let palette = super::Palette::current(ui.ctx());
                let icon = Rect::from_min_size(pos2(10.0, 10.0), vec2(32.0, 32.0));
                super::paint_batch_state(ui, icon, state, &palette);
            });
            harness.run();
            format!("{:?}", harness.output().shapes)
        };
        let (queued, passed, done) = (
            painted(crate::model::RowState::Queued),
            painted(crate::model::RowState::Passed),
            painted(crate::model::RowState::Done),
        );
        // A row not known to have worked never looks like one that did.
        assert_ne!(passed, done);
        assert_ne!(passed, queued);
        assert_ne!(done, queued);
    }

    #[test]
    fn the_batch_indicator_stays_inside_the_space_reserved_for_the_package_icon() {
        let icon = Rect::from_min_size(pos2(20.0, 20.0), vec2(32.0, 32.0));
        let shapes = super::theme::with_skin(super::theme::Skin::default(), || {
            super::theme::painted(|ui| {
                super::paint_batch_state(
                    ui,
                    icon,
                    crate::model::RowState::Running,
                    &super::Palette::current(ui.ctx()),
                );
            })
        });
        let backing = shapes
            .iter()
            .find_map(|shape| match shape {
                egui::Shape::Rect(rect) if rect.rect == icon => Some(rect),
                _ => None,
            })
            .expect("spinner has a backing that covers the icon");
        assert_eq!(backing.corner_radius, egui::CornerRadius::same(8));
        let spinner = shapes
            .iter()
            .find_map(|shape| match shape {
                egui::Shape::Path(path) if path.points.len() > 16 => {
                    Some(Rect::from_points(&path.points))
                }
                _ => None,
            })
            .expect("a running batch shows a spinner");
        assert!(icon.shrink(7.0).contains_rect(spinner));
        assert!((12.0..=15.0).contains(&spinner.width()));
    }

    #[test]
    fn loading_placeholders_fit_to_the_edge_of_the_list_without_spilling() {
        for (height, row_count) in [(67.0, 0), (68.0, 1), (187.0, 2), (188.0, 3)] {
            let body = Rect::from_min_size(pos2(13.0, 23.0), vec2(200.0, height));
            let shapes = super::theme::with_skin(super::theme::Skin::default(), || {
                super::theme::painted(|ui| {
                    super::set_reduce_motion(ui.ctx(), true);
                    let palette = super::Palette::current(ui.ctx());
                    super::skeleton_rows(ui, body, &palette);
                })
            });
            let rects: Vec<_> = shapes
                .into_iter()
                .filter_map(|shape| match shape {
                    egui::Shape::Rect(rect) if rect.fill != egui::Color32::TRANSPARENT => {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(rects.len(), row_count * 3, "{height}: {rects:?}");
            for (index, row) in rects.as_chunks::<3>().0.iter().enumerate() {
                let top = [43.0, 103.0, 163.0][index];
                let label_width = [88.0, 78.0, 100.0][index];
                assert_eq!(row[0].min, pos2(33.0, top));
                assert_eq!(row[0].size(), vec2(36.0, 36.0));
                assert_eq!(row[1].min, pos2(83.0, top + 7.0));
                assert_eq!(row[1].size(), vec2(label_width, 10.0));
                assert_eq!(row[2].min, pos2(83.0, top + 23.0));
                assert!((row[2].width() - 46.0).abs() < 0.01);
                assert_eq!(row[2].height(), 8.0);
                assert!(row.iter().all(|&area| body.contains_rect(area)));
            }
        }
    }
    #[test]
    fn card_body_stays_on_the_ui_grid_when_the_card_is_off_grid() {
        // egui flags any Ui edge off the 1/32 grid with an orange "Unaligned" label.
        // A card can land off the grid while the details panel animates open, and
        // a long list keeps its scrollbar, whose strip must also stay on the grid.
        let rows: Vec<_> = (0..200)
            .map(|i| {
                json!({ "kind": "package", "name": format!("pkg{i}"), "display_name": format!("Package {i}"),
                    "source": "apt", "architecture": "x86_64", "scope": "system", "scope_label": "System",
                    "installed": "1.0", "candidate": null, "update": "current", "summary": "Summary" })
            })
            .collect();
        for style in Style::ALL {
            for (pixels_per_point, top) in [1.0, 1.25, 1.5, 1.75]
                .into_iter()
                .flat_map(|ppp| [20.0, 20.3, 20.7, 20.9].map(|top| (ppp, top)))
            {
                let (store, settings) = Store::open(None, None);
                let mut platform = Platform::start(|| {});
                platform.record_notifications();
                platform.record_links();
                let mut app = App::with_controller(
                    create_synthetic_controller(|_, _, _, _| {
                        Ok(pkgdeck_core::engine::Engine::default())
                    }),
                    settings,
                    store,
                    platform,
                    Launch::default(),
                );
                app.settings.style = style;
                app.page = Page::Installed;
                app.c()
                    .set_rows(serde_json::Value::Array(rows.clone()).to_string().into());
                app.react();
                let mut harness = Harness::builder()
                    .with_size(vec2(900.0, 700.0))
                    .build_ui_state(
                        |ui, (ready, app): &mut (bool, App)| {
                            if !*ready {
                                crate::setup(ui.ctx(), std::path::Path::new("/"), None);
                                *ready = true;
                                return;
                            }
                            // The custom scrollbar only draws once the app has set the theme.
                            crate::ui::theme::set_scheme(
                                ui.ctx(),
                                crate::ui::theme::Scheme::of(&app.settings),
                            );
                            let card = Rect::from_min_size(pos2(20.0, top), vec2(600.0, 500.0));
                            super::list_card(app, ui, card);
                        },
                        (false, app),
                    );
                harness.set_pixels_per_point(pixels_per_point);
                harness.run_steps(3);
                let mut drawn = Vec::new();
                for clipped in &harness.output().shapes {
                    texts(&clipped.shape, &mut drawn);
                }
                // Without rows the card shows a skeleton, and the test would pass vacuously.
                assert!(
                    drawn.iter().any(|t| t == "Package 0"),
                    "rows were not drawn"
                );
                let labels = drawn.iter().filter(|t| *t == "Unaligned").count();
                assert_eq!(
                    labels, 0,
                    "{labels} off-grid edges in the Installed card body, {style:?} at {pixels_per_point} ppp"
                );
            }
        }
    }

    /// Where the text starting with each of `starts` was drawn.
    fn text_x(shape: &egui::Shape, starts: &str, out: &mut Vec<f32>) {
        match shape {
            egui::Shape::Text(text) if text.galley.text().starts_with(starts) => {
                out.push(text.pos.x);
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| text_x(s, starts, out)),
            _ => {}
        }
    }

    /// The list of `rows` on the Installed page, in a card this wide.
    fn installed_list(
        rows: Vec<serde_json::Value>,
        card: f32,
    ) -> egui_kittest::Harness<'static, (bool, App)> {
        list_on(Page::Installed, rows, card)
    }

    fn list_on(
        page: Page,
        rows: Vec<serde_json::Value>,
        card: f32,
    ) -> egui_kittest::Harness<'static, (bool, App)> {
        let (store, settings) = Store::open(None, None);
        let mut app = App::with_controller(
            create_synthetic_controller(|_, _, _, _| Ok(pkgdeck_core::engine::Engine::default())),
            settings,
            store,
            Platform::start(|| {}),
            Launch::default(),
        );
        app.page = page;
        app.rows = rows
            .into_iter()
            .map(|row| serde_json::from_value(row).unwrap())
            .collect();
        app.invalidate();
        app.refresh_items();
        let mut harness = Harness::builder()
            .with_size(vec2(card + 40.0, 500.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(
                move |ui, (ready, app): &mut (bool, App)| {
                    if !*ready {
                        crate::setup(ui.ctx(), std::path::Path::new("/"), None);
                        *ready = true;
                        return;
                    }
                    let rect = Rect::from_min_size(pos2(20.0, 20.0), vec2(card, 400.0));
                    super::list_card(app, ui, rect);
                },
                (false, app),
            );
        harness.run_steps(3);
        harness
    }

    fn press_list(harness: &mut Harness<'_, (bool, App)>, position: egui::Pos2) {
        harness.hover_at(position);
        harness.step();
        for pressed in [true, false] {
            harness.event(egui::Event::PointerButton {
                pos: position,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            harness.step();
        }
    }

    fn installed_row(name: &str, source: &str, version: &str) -> serde_json::Value {
        json!({
            "kind": "package", "name": name, "display_name": name, "source": source,
            "scope": "system", "installed": version, "candidate": version,
            "update": "current", "available": true, "summary": "Fixture summary",
            "reference": "example.org/box:latest", "capabilities": ["search", "remove"],
        })
    }

    #[test]
    fn keyboard_navigation_selects_visible_rows_only_after_the_list_has_focus() {
        let rows = (0..30)
            .map(|index| installed_row(&format!("fixture-{index:02}"), "apt", "1.0"))
            .collect();
        let mut harness = installed_list(rows, 900.0);
        let selected = |harness: &Harness<'_, (bool, App)>| {
            harness.state().1.selected_row().map(|row| row.name.clone())
        };
        assert!(harness
            .query_by_label_contains("Installed. fixture-00")
            .is_some());
        assert!(harness
            .query_by_label_contains("Installed. fixture-29")
            .is_none());
        harness.key_press(egui::Key::ArrowDown);
        harness.step();
        assert!(selected(&harness).is_none(), "keys need focus");

        harness.state_mut().1.ui.focus_list = true;
        harness.run_steps(2);
        assert!(harness.state().1.ui.list_focused);
        assert!(selected(&harness).is_none(), "focus alone selects nothing");
        for (key, index) in [
            (egui::Key::ArrowDown, 0),
            (egui::Key::ArrowDown, 1),
            (egui::Key::ArrowDown, 2),
            (egui::Key::PageDown, 12),
            (egui::Key::PageDown, 22),
            (egui::Key::End, 29),
            (egui::Key::ArrowDown, 29),
            (egui::Key::ArrowUp, 28),
            (egui::Key::PageUp, 18),
            (egui::Key::Home, 0),
            (egui::Key::ArrowUp, 0),
            (egui::Key::PageUp, 0),
        ] {
            harness.key_press(key);
            harness.run_steps(2);
            let name = format!("fixture-{index:02}");
            assert_eq!(
                selected(&harness).as_deref(),
                Some(name.as_str()),
                "{key:?}"
            );
            let rect = harness
                .get_by_label_contains(&format!("Installed. {name}"))
                .rect();
            assert!(
                rect.top() >= 49.0 && rect.bottom() <= 417.0,
                "{key:?}: {rect:?}"
            );
            assert!(
                !harness.state().1.page_open,
                "movement must not open details"
            );
        }
        harness.key_press(egui::Key::Tab);
        harness.run_steps(2);
        assert!(!harness.state().1.ui.list_focused, "Tab leaves the list");
    }

    #[test]
    fn only_unmodified_enter_reviews_the_selected_row() {
        use crate::app::ReviewOn;
        let mut harness = installed_list(vec![installed_row("tool", "apt", "1.0")], 900.0);
        harness.state_mut().1.ui.focus_list = true;
        harness.run_steps(2);
        harness.key_press(egui::Key::ArrowDown);
        harness.step();
        harness.key_press(egui::Key::Space);
        harness.step();
        assert!(harness.state().1.page_open);
        let page = harness.state().1.page_key().expect("open the selected row");

        let modifiers = egui::Modifiers::CTRL;
        let enter = |pressed| egui::Event::Key {
            key: egui::Key::Enter,
            pressed,
            modifiers,
            repeat: false,
            physical_key: None,
        };
        harness.event(egui::Event::ModifiersChanged(modifiers));
        harness.event(enter(true));
        harness.step();
        assert_eq!(harness.state().1.review_on, ReviewOn::Dialog);
        harness.event(enter(false));
        harness.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        harness.step();

        harness.key_press(egui::Key::Enter);
        harness.step();
        assert_eq!(harness.state().1.review_on, ReviewOn::Page(page));
    }

    #[test]
    fn only_containers_can_pull_and_it_sits_beside_the_rows_other_button() {
        let harness = installed_list(
            vec![
                installed_row("box", "docker", "1.0"),
                installed_row("tool", "apt", "1.0"),
            ],
            900.0,
        );
        let pulls: Vec<_> = harness.query_all_by_label_contains("Pull ").collect();
        assert_eq!(pulls.len(), 1);
        assert!(harness.query_by_label_contains("Pull box").is_some());
        let pull = pulls[0].rect();
        assert!(pull.center().x > 800.0, "{pull:?}");
        // It leaves the row's last button its place.
        assert!(pull.right() < 20.0 + 900.0 - 38.0, "{pull:?}");
    }

    #[test]
    fn row_clicks_open_and_close_details_but_do_nothing_on_retained_rows() {
        let mut harness = installed_list(vec![installed_row("tool", "apt", "1.0")], 900.0);
        let at = harness
            .get_by_label_contains("Installed. tool")
            .rect()
            .center();
        assert!(harness.state().1.selected.is_none());
        assert!(harness.query_by_label_contains("Remove tool").is_some());
        press_list(&mut harness, at);
        harness.step();
        assert!(harness.state().1.page_open);
        assert!(harness.query_by_label_contains("Remove tool").is_none());
        assert_eq!(
            harness
                .state()
                .1
                .selected_row()
                .map(|row| row.name.as_str()),
            Some("tool")
        );
        // Let the single-click window close so this is another single click.
        harness.run_steps(30);
        press_list(&mut harness, at);
        harness.step();
        assert!(!harness.state().1.page_open);
        assert!(harness.query_by_label_contains("Remove tool").is_some());

        harness.run_steps(30);
        press_list(&mut harness, at);
        press_list(&mut harness, at);
        assert!(
            harness.state().1.page_open,
            "a double-click keeps the detail page open"
        );

        let app = &mut harness.state_mut().1;
        app.deselect();
        app.ui.focus_list = false;
        app.retained = Some(app.rows.clone());
        harness.run_steps(30);
        assert!(harness
            .get_by_label_contains("Installed. tool")
            .accesskit_node()
            .is_disabled());
        press_list(&mut harness, at);
        assert!(harness.state().1.selected.is_none());
        assert!(!harness.state().1.page_open);
        assert!(!harness.state().1.ui.focus_list);
    }

    #[test]
    fn a_row_checkbox_toggles_the_update_only_when_clicked() {
        let mut package = installed_row("tool", "apt", "1.0");
        package["candidate"] = json!("2.0");
        package["update"] = json!("available");
        let mut harness = list_on(Page::Updates, vec![package], 900.0);
        let check = harness.get_by_label("Select tool");
        let position = check.rect().center();
        assert_eq!(
            check.accesskit_node().toggled(),
            Some(egui::accesskit::Toggled::True)
        );
        assert!(harness.state().1.unchecked.is_empty());
        harness.hover_at(position);
        harness.run_steps(3);
        assert!(harness.state().1.unchecked.is_empty());

        press_list(&mut harness, position);
        harness.step();
        let app = &harness.state().1;
        assert!(app.unchecked.contains(&app.rows[0].identity()));
        assert!(app.selected.is_none());
        assert_eq!(
            harness
                .get_by_label("Select tool")
                .accesskit_node()
                .toggled(),
            Some(egui::accesskit::Toggled::False)
        );

        harness.run_steps(30);
        press_list(&mut harness, position);
        assert!(harness.state().1.unchecked.is_empty());
        assert!(harness.state().1.selected.is_none());
    }

    #[test]
    fn an_empty_filtered_list_keeps_a_clickable_clear_button_near_its_message() {
        for width in [460.0, 900.0] {
            let mut harness = installed_list(vec![], width);
            let app = &mut harness.state_mut().1;
            app.filter = "no matches".into();
            app.duplicates_only = true;
            harness.run_steps(3);
            let mut drawn = Vec::new();
            for shape in &harness.output().shapes {
                texts(&shape.shape, &mut drawn);
            }
            assert!(drawn
                .iter()
                .any(|text| text == "No packages match these filters"));
            let button = harness.get_by_label("Clear filters").rect();
            assert!(
                (button.center().x - (20.0 + width / 2.0)).abs() <= 20.0,
                "{button:?}"
            );
            assert!((200.0..310.0).contains(&button.center().y), "{button:?}");
            let app = &mut harness.state_mut().1;
            app.busy = true;
            app.writing = true;
            harness.run_steps(3);
            assert!(harness
                .get_by_label("Clear filters")
                .accesskit_node()
                .is_disabled());
            press_list(&mut harness, button.center());
            assert_eq!(harness.state().1.filter, "no matches");
            let app = &mut harness.state_mut().1;
            app.busy = false;
            app.writing = false;
            harness.run_steps(30);
            press_list(&mut harness, button.center());
            harness.run_steps(3);
            assert!(harness.state().1.filter.is_empty());
            assert!(!harness.state().1.duplicates_only);
            assert!(harness.query_by_label("Clear filters").is_none());
        }
    }

    #[test]
    fn a_partial_empty_update_list_names_the_good_source_and_offers_failure_details() {
        let mut harness = list_on(Page::Updates, vec![], 900.0);
        let app = &mut harness.state_mut().1;
        app.catalog = ["apt", "flatpak"]
            .map(|source| crate::model::Source {
                source: source.into(),
                available: true,
                capabilities: vec!["installed".into(), "upgrade".into()],
                ..crate::model::Source::default()
            })
            .to_vec();
        app.report = crate::model::ReportState {
            phase: "partial".into(),
            successful_sources: vec!["apt".into()],
            failures: vec![crate::model::Failure {
                source: "flatpak".into(),
                kind: "offline".into(),
                detail: Some("The source could not be reached".into()),
            }],
            ..crate::model::ReportState::default()
        };
        app.busy = true;
        app.writing = true;
        harness.run_steps(3);
        let mut drawn = Vec::new();
        for shape in &harness.output().shapes {
            texts(&shape.shape, &mut drawn);
        }
        assert!(
            drawn.iter().any(|text| text == "APT is up to date"),
            "{drawn:?}"
        );
        assert!(!harness.state().1.ui.checks_open);
        let details = harness.get_by_label("Details");
        assert!(!details.accesskit_node().is_disabled());
        let position = details.rect().center();
        press_list(&mut harness, position);
        assert!(harness.state().1.ui.checks_open);
    }

    #[test]
    fn a_compact_rows_version_goes_under_its_name_and_takes_half_the_width() {
        const LONG: &str = "1.2.3.4.5.6.7.8.9.10.11.12.13.14.15.16.17.18.19.20.21.22.23.24.25.\
                            26.27.28.29.30.31.32.33.34.35.36.37.38.39.40";
        let card = 460.0;
        let harness = installed_list(vec![installed_row("tool", "apt", LONG)], card);
        fn find<'a>(shape: &'a egui::Shape, starts: &str) -> Option<&'a egui::epaint::TextShape> {
            match shape {
                egui::Shape::Text(text) if text.galley.text().starts_with(starts) => Some(text),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, starts)),
                _ => None,
            }
        }
        let text = |starts: &str| {
            harness
                .output()
                .shapes
                .iter()
                .find_map(|clipped| find(&clipped.shape, starts))
                .expect("it was drawn")
        };
        let (name, version) = (text("tool"), text("1.2.3"));
        assert!(version.pos.y > name.pos.y + 10.0, "{:?}", version.pos);
        assert!(version.pos.y < name.pos.y + 60.0, "{:?}", version.pos);
        assert!(
            version.galley.size().x <= card / 2.0,
            "{:?}",
            version.galley.size()
        );
    }

    /// Where texts starting with `starts` were drawn.
    fn drawn_at(harness: &Harness<'_, (bool, App)>, starts: &str) -> Vec<f32> {
        let mut found = Vec::new();
        for clipped in &harness.output().shapes {
            text_x(&clipped.shape, starts, &mut found);
        }
        found
    }

    #[test]
    fn a_search_heading_says_when_it_shows_only_the_best_matches() {
        let mut harness = list_on(
            Page::Search,
            vec![installed_row("tool", "apt", "1.0")],
            900.0,
        );
        let mut heading = |page, matches| {
            let app = &mut harness.state_mut().1;
            app.page = page;
            app.report.matches = matches;
            super::heading_text(app)
        };
        assert_eq!(
            heading(Page::Search, Some(40)),
            "Best 1 of 40 packages. Type more to narrow."
        );
        for matches in [None, Some(0), Some(1)] {
            assert_eq!(heading(Page::Search, matches), "1 package", "{matches:?}");
        }
        assert_eq!(heading(Page::Installed, Some(40)), "1 package");
    }

    #[test]
    fn a_busy_list_says_what_it_waits_for() {
        for (rows, other) in [
            (vec![], "Loading…"),
            (vec![installed_row("tool", "apt", "1.0")], "Refreshing…"),
        ] {
            let mut harness = installed_list(rows, 900.0);
            let app = &mut harness.state_mut().1;
            app.busy = true;
            for (page, heading) in [
                (Page::Search, "Searching…"),
                (Page::Updates, "Checking for updates…"),
                (Page::Installed, other),
                (Page::Clean, other),
            ] {
                app.page = page;
                assert_eq!(super::heading_text(app), heading, "{page:?}");
            }
        }
    }

    #[test]
    fn a_list_heading_shows_with_rows_or_work_under_way() {
        let mut harness = installed_list(vec![installed_row("tool", "apt", "1.0")], 900.0);
        let app = &mut harness.state_mut().1;
        assert!(super::list_shown(app));
        app.page = Page::Settings;
        assert!(!super::list_shown(app));
        app.page = Page::Installed;
        app.opened = Some(crate::model::Details::default());
        assert!(!super::list_shown(app));
        let mut harness = installed_list(vec![], 900.0);
        let app = &mut harness.state_mut().1;
        assert!(!super::list_shown(app));
        app.busy = true;
        assert!(super::list_shown(app));
        app.busy = false;
        app.writing = true;
        assert!(super::list_shown(app));
    }

    /// Every text drawn.
    fn drawn(harness: &Harness<'_, (bool, App)>) -> Vec<String> {
        let mut out = Vec::new();
        for clipped in &harness.output().shapes {
            texts(&clipped.shape, &mut out);
        }
        out
    }

    /// The fill and radius of each circle drawn.
    fn circles(harness: &Harness<'_, (bool, App)>) -> Vec<(egui::Color32, f32, egui::Pos2)> {
        fn walk(shape: &egui::Shape, out: &mut Vec<(egui::Color32, f32, egui::Pos2)>) {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
                egui::Shape::Circle(circle) => {
                    out.push((circle.fill, circle.radius, circle.center))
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

    /// An empty `page` after a read that ended in `phase`: `answered` gave
    /// their rows and Flatpak failed.
    fn failed_empty(page: Page, answered: &[&str], phase: &str) -> Harness<'static, (bool, App)> {
        let mut harness = list_on(page, vec![], 900.0);
        let app = &mut harness.state_mut().1;
        app.catalog = ["apt", "flatpak"]
            .map(|source| crate::model::Source {
                source: source.into(),
                available: true,
                capabilities: vec!["installed".into(), "upgrade".into()],
                ..crate::model::Source::default()
            })
            .to_vec();
        app.report = crate::model::ReportState {
            phase: phase.into(),
            successful_sources: answered.iter().map(|id| id.to_string()).collect(),
            failures: vec![crate::model::Failure {
                source: "flatpak".into(),
                kind: "offline".into(),
                detail: None,
            }],
            ..crate::model::ReportState::default()
        };
        harness.run_steps(30);
        harness
    }

    #[test]
    fn an_empty_list_with_a_failure_leads_with_it_unless_the_rest_has_good_news() {
        let disc = |harness: &Harness<'_, (bool, App)>, color| {
            let fill = super::alpha(color, 0.12);
            circles(harness)
                .iter()
                .any(|(drawn, radius, _)| *drawn == fill && (radius - 30.0).abs() < 0.01)
        };
        // Nothing answered, the read failed, or the page has no good news to
        // give: the failure is the message.
        for (page, answered, phase) in [
            (Page::Updates, &[][..], "partial"),
            (Page::Updates, &["apt"][..], "failed"),
            (Page::Installed, &["apt"][..], "partial"),
        ] {
            let harness = failed_empty(page, answered, phase);
            let palette = super::Palette::current(&harness.ctx);
            let drawn = drawn(&harness);
            let case = format!("{page:?} {answered:?} {phase}: {drawn:?}");
            assert!(
                drawn.iter().any(|text| text == "Couldn't check Flatpak"),
                "{case}"
            );
            assert!(disc(&harness, palette.warning), "{case}");
            assert!(!disc(&harness, palette.success), "{case}");
            // The button says what to do; no line repeats the failure.
            assert_eq!(
                line_under(&harness, "Couldn't check Flatpak"),
                None,
                "{case}"
            );
        }
        let harness = failed_empty(Page::Updates, &["apt"], "partial");
        let palette = super::Palette::current(&harness.ctx);
        let drawn = drawn(&harness);
        assert!(
            drawn.iter().any(|text| text == "APT is up to date"),
            "{drawn:?}"
        );
        assert_eq!(
            line_under(&harness, "APT is up to date"),
            Some(("Couldn't check Flatpak".into(), palette.warning))
        );
        assert!(disc(&harness, palette.success));
        assert!(!disc(&harness, palette.warning));
    }

    /// The text drawn 26 points under `message`, and its colour.
    fn line_under(
        harness: &Harness<'_, (bool, App)>,
        message: &str,
    ) -> Option<(String, egui::Color32)> {
        fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::Pos2, egui::Color32)>) {
            match shape {
                egui::Shape::Text(text) => out.push((
                    text.galley.text().to_owned(),
                    text.visual_bounding_rect().center(),
                    text.fallback_color,
                )),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        for clipped in &harness.output().shapes {
            walk(&clipped.shape, &mut found);
        }
        let above = found.iter().find(|(text, ..)| text == message)?.1;
        found
            .into_iter()
            .find(|(_, at, _)| (at.x - above.x).abs() < 1.0 && (at.y - above.y - 26.0).abs() < 1.0)
            .map(|(text, _, color)| (text, color))
    }

    #[test]
    fn an_empty_clean_page_says_when_it_last_looked() {
        let mut harness = list_on(Page::Clean, vec![], 900.0);
        let now = crate::model::now();
        harness.state_mut().1.report.checked_at = Some(now - 3 * 3600);
        harness.run_steps(3);
        let palette = super::Palette::current(&harness.ctx);
        assert_eq!(
            line_under(&harness, "Nothing to clean"),
            Some((
                crate::model::checked_ago(now - 3 * 3600, now),
                palette.muted
            ))
        );
    }

    #[test]
    fn an_empty_lists_button_keeps_clear_of_a_narrow_cards_edges() {
        let mut harness = installed_list(vec![], 150.0);
        harness.state_mut().1.filter = "no matches".into();
        harness.run_steps(3);
        // The card spans 20 to 170; its button row keeps 20 points each side.
        let button = harness.get_by_label("Clear filters").rect();
        assert!(button.left() > 39.5, "{button:?}");
    }

    #[test]
    fn an_empty_list_says_when_the_chosen_sources_hide_every_row() {
        let mut harness = installed_list(vec![installed_row("tool", "apt", "1.0")], 900.0);
        let app = &mut harness.state_mut().1;
        app.catalog = ["apt", "flatpak"]
            .map(|source| crate::model::Source {
                source: source.into(),
                available: true,
                capabilities: vec!["installed".into()],
                ..crate::model::Source::default()
            })
            .to_vec();
        app.page_sources
            .insert(Page::Installed, ["flatpak".to_owned()].into());
        app.invalidate();
        app.refresh_items();
        assert!(app.items.is_empty());
        harness.run_steps(3);
        let shown = drawn(&harness);
        assert!(
            shown
                .iter()
                .any(|text| text == "No results from selected sources"),
            "{shown:?}"
        );
        // No rows at all: chosen sources or not, there are none.
        let app = &mut harness.state_mut().1;
        app.rows.clear();
        app.invalidate();
        app.refresh_items();
        harness.run_steps(3);
        let shown = drawn(&harness);
        assert!(
            shown.iter().any(|text| text == "No installed packages"),
            "{shown:?}"
        );
    }

    #[test]
    fn an_empty_lists_icon_pops_in_on_its_disc() {
        let mut harness = installed_list(vec![installed_row("tool", "apt", "1.0")], 900.0);
        let palette = super::Palette::current(&harness.ctx);
        let fill = super::alpha(palette.muted, 0.12);
        let disc = |harness: &Harness<'_, (bool, App)>| {
            let found: Vec<_> = circles(harness)
                .into_iter()
                .filter(|(drawn, ..)| *drawn == fill)
                .collect();
            let [(_, radius, center)] = found.as_slice() else {
                panic!("one disc: {found:?}");
            };
            (*radius, *center)
        };
        // Shapes that stay within 40 points of the disc's middle: the disc
        // and the icon on it.
        let near = |harness: &Harness<'_, (bool, App)>, center: egui::Pos2| {
            let around = Rect::from_center_size(center, vec2(80.0, 80.0));
            fn walk(shape: &egui::Shape, around: Rect, count: &mut usize) {
                match shape {
                    egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, around, count)),
                    egui::Shape::Text(_) => {}
                    shape if around.contains_rect(shape.visual_bounding_rect()) => *count += 1,
                    _ => {}
                }
            }
            let mut count = 0;
            for clipped in &harness.output().shapes {
                walk(&clipped.shape, around, &mut count);
            }
            count
        };
        // The list empties: the disc starts from nothing.
        let app = &mut harness.state_mut().1;
        app.rows.clear();
        app.invalidate();
        app.refresh_items();
        harness.step();
        assert!(disc(&harness).0.abs() < 1e-3);
        harness.step();
        let (radius, center) = disc(&harness);
        assert!(radius > 0.0 && radius < 15.0, "{radius}");
        let popping = near(&harness, center);
        harness.run_steps(30);
        let (radius, settled) = disc(&harness);
        assert!((radius - 30.0).abs() < 0.01, "{radius}");
        assert_eq!(settled, center);
        // The icon grows with the disc, inside it the whole way.
        assert!(popping > 1);
        assert_eq!(popping, near(&harness, center));
    }

    /// An update list of `names`, every one checked.
    fn updates(names: &[&str]) -> Harness<'static, (bool, App)> {
        let rows = names
            .iter()
            .map(|name| {
                json!({
                    "kind": "package", "name": name, "display_name": name, "source": "apt",
                    "scope": "system", "installed": "1.0", "candidate": "2.0",
                    "update": "available", "available": true, "summary": "Fixture summary",
                    "capabilities": ["search", "upgrade"],
                })
            })
            .collect();
        let mut harness = list_on(Page::Updates, rows, 900.0);
        let app = &mut harness.state_mut().1;
        app.catalog = vec![crate::model::Source {
            source: "apt".into(),
            available: true,
            capabilities: vec!["search".into(), "upgrade".into()],
            ..crate::model::Source::default()
        }];
        app.invalidate();
        app.refresh_items();
        harness.run_steps(3);
        harness
    }

    #[test]
    fn the_select_all_box_says_all_some_or_none() {
        use egui::accesskit::Toggled;
        let mut harness = updates(&["one", "two"]);
        let toggled = |harness: &Harness<'_, (bool, App)>| {
            harness
                .get_by_label("Select all tasks")
                .accesskit_node()
                .toggled()
        };
        assert_eq!(toggled(&harness), Some(Toggled::True));
        let rows = harness.state().1.shown_rows().to_vec();
        harness.state_mut().1.set_row_checked(&rows[0], false);
        harness.run_steps(3);
        assert_eq!(toggled(&harness), Some(Toggled::Mixed));
        harness.state_mut().1.set_row_checked(&rows[1], false);
        harness.run_steps(3);
        assert_eq!(toggled(&harness), Some(Toggled::False));
    }

    /// The colour of the list panel's edge.
    fn panel_edge(harness: &Harness<'_, (bool, App)>) -> egui::Color32 {
        let card = Rect::from_min_size(pos2(20.0, 20.0), vec2(900.0, 400.0));
        let mut found = Vec::new();
        for clipped in &harness.output().shapes {
            if let egui::Shape::Rect(rect) = &clipped.shape {
                if rect.rect == card {
                    found.push(rect.stroke.color);
                }
            }
        }
        let [edge] = found.as_slice() else {
            panic!("one panel: {found:?}");
        };
        *edge
    }

    #[test]
    fn the_list_lights_its_edge_only_while_keys_move_through_it() {
        let mut harness = installed_list(vec![installed_row("tool", "apt", "1.0")], 900.0);
        let palette = super::Palette::current(&harness.ctx);
        let line = super::skin::panel_stroke(&palette).color;
        assert_eq!(panel_edge(&harness), line);
        // A click puts the focus in the list; the edge stays.
        harness.state_mut().1.ui.focus_list = true;
        harness.run_steps(30);
        assert!(harness.state().1.ui.list_focused);
        assert_eq!(panel_edge(&harness), line);
        // A key moves the selection: the edge lights.
        harness.key_press(egui::Key::ArrowDown);
        harness.run_steps(30);
        assert!(harness.state().1.ui.keyboard_nav);
        assert_eq!(panel_edge(&harness), palette.accent);
    }

    /// Where a column title starting with `title` was drawn and its colour.
    fn title_at(
        harness: &Harness<'_, (bool, App)>,
        title: &str,
    ) -> Vec<(String, egui::Pos2, egui::Color32)> {
        fn walk(
            shape: &egui::Shape,
            title: &str,
            out: &mut Vec<(String, egui::Pos2, egui::Color32)>,
        ) {
            match shape {
                egui::Shape::Text(text) if text.galley.text().starts_with(title) => out.push((
                    text.galley.text().to_owned(),
                    text.visual_bounding_rect().left_center(),
                    text.fallback_color,
                )),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, title, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for clipped in &harness.output().shapes {
            walk(&clipped.shape, title, &mut out);
        }
        out
    }

    #[test]
    fn a_column_title_sorts_by_its_column_and_then_the_other_way() {
        use crate::model::Column;
        let mut harness = installed_list(vec![installed_row("tool", "apt", "1.0")], 900.0);
        let palette = super::Palette::current(&harness.ctx);
        let [(_, name, color)] = title_at(&harness, "Name").try_into().expect("one Name");
        assert_eq!(color, palette.muted);
        // Just left of the title still counts.
        press_list(&mut harness, name - vec2(2.0, 0.0));
        harness.hover_at(pos2(500.0, 300.0));
        harness.run_steps(3);
        assert_eq!(harness.state().1.sort, Some((Column::Name, true)));
        let titles: Vec<_> = ["Name", "Version", "Summary"]
            .iter()
            .flat_map(|title| title_at(&harness, title))
            .map(|(text, _, color)| (text, color))
            .collect();
        assert_eq!(
            titles,
            [
                ("Name  ▲".to_owned(), palette.ink),
                ("Version".to_owned(), palette.muted),
                ("Summary".to_owned(), palette.muted),
            ]
        );
        press_list(&mut harness, name);
        assert_eq!(harness.state().1.sort, Some((Column::Name, false)));
        let [(_, version, _)] = title_at(&harness, "Version")
            .try_into()
            .expect("one Version");
        harness.hover_at(version);
        harness.run_steps(2);
        let [(_, _, color)] = title_at(&harness, "Version")
            .try_into()
            .expect("one Version");
        assert_eq!(color, palette.ink, "a title lights under the pointer");
        press_list(&mut harness, version);
        assert_eq!(harness.state().1.sort, Some((Column::Version, true)));
    }

    #[test]
    fn a_list_drops_columns_below_its_breakpoints() {
        use crate::ui::{COMPACT_BELOW, MEDIUM_BELOW};
        let titles = |card: f32| {
            let harness = installed_list(vec![installed_row("tool", "apt", "1.0")], card);
            ["Name", "Version", "Summary"].map(|title| !title_at(&harness, title).is_empty())
        };
        assert_eq!(titles(COMPACT_BELOW - 0.5), [false, false, false]);
        assert_eq!(titles(COMPACT_BELOW), [true, true, false]);
        assert_eq!(titles(MEDIUM_BELOW - 0.5), [true, true, false]);
        assert_eq!(titles(MEDIUM_BELOW), [true, true, true]);
    }

    #[test]
    fn a_column_divider_lights_under_the_pointer() {
        let mut harness = installed_list(vec![installed_row("tool", "apt", "1.0")], 900.0);
        let palette = super::Palette::current(&harness.ctx);
        let handle = harness.get_by_label("Resize Name column").rect();
        assert!(!colours_in(&harness, handle).contains(&palette.accent));
        harness.hover_at(handle.center());
        harness.run_steps(2);
        assert!(colours_in(&harness, handle).contains(&palette.accent));
    }

    #[test]
    fn keys_scroll_just_enough_to_show_the_chosen_row_with_room_around_it() {
        let rows = (0..30)
            .map(|index| installed_row(&format!("fixture-{index:02}"), "apt", "1.0"))
            .collect();
        let mut harness = installed_list(rows, 900.0);
        harness.state_mut().1.ui.focus_list = true;
        harness.run_steps(2);
        let at = |harness: &Harness<'_, (bool, App)>, index: usize| {
            harness
                .get_by_label_contains(&format!("Installed. fixture-{index:02}"))
                .rect()
        };
        let press = |harness: &mut Harness<'_, (bool, App)>, key: egui::Key, times: usize| {
            for _ in 0..times {
                harness.key_press(key);
                harness.run_steps(4);
            }
            harness.state().1.selected_index()
        };
        // 364 points show 4 points and six 60-point rows.
        // The rows slide in, then a row sits 2 points inside its slot.
        harness.run_steps(10);
        let first = at(&harness, 0);
        let (top, bottom) = (first.top(), first.top() + 356.0);
        // Row 5 ends right at the bottom: no scroll.
        assert_eq!(press(&mut harness, egui::Key::ArrowDown, 6), Some(5));
        assert_eq!(at(&harness, 0), first);
        assert_eq!(at(&harness, 5).bottom(), bottom);
        // Past the bottom, the row comes in with 4 points under it.
        assert_eq!(press(&mut harness, egui::Key::PageDown, 1), Some(15));
        assert_eq!(at(&harness, 15).bottom(), bottom - 4.0);
        assert_eq!(press(&mut harness, egui::Key::PageDown, 2), Some(29));
        assert_eq!(at(&harness, 29).bottom(), bottom - 4.0);
        // Row 24 starts right at the top: no scroll.
        let last = at(&harness, 29);
        assert_eq!(press(&mut harness, egui::Key::ArrowUp, 5), Some(24));
        assert_eq!(at(&harness, 29), last);
        assert_eq!(at(&harness, 24).top(), top - 4.0);
        // Past the top, the row comes in with 4 points over it.
        assert_eq!(press(&mut harness, egui::Key::ArrowUp, 1), Some(23));
        assert_eq!(at(&harness, 23).top(), top);
    }

    #[test]
    fn rows_rise_into_place_one_after_another() {
        let rows = (0..30)
            .map(|index| installed_row(&format!("fixture-{index:02}"), "apt", "1.0"))
            .collect();
        let mut harness = installed_list(rows, 900.0);
        let tops = |harness: &Harness<'_, (bool, App)>, rows: std::ops::Range<usize>| {
            rows.map(|index| {
                harness
                    .get_by_label_contains(&format!("Installed. fixture-{index:02}"))
                    .rect()
                    .top()
            })
            .collect::<Vec<_>>()
        };
        let rising = tops(&harness, 0..6);
        harness.run_steps(30);
        let settled = tops(&harness, 0..6);
        let below: Vec<f32> = rising.iter().zip(&settled).map(|(a, b)| a - b).collect();
        // Each row starts up to 10 points low; later rows start later.
        assert!(below[0] > 0.5, "{below:?}");
        assert!(below.windows(2).all(|pair| pair[0] < pair[1]), "{below:?}");
        assert!(below[5] <= 10.0, "{below:?}");
        // Coming back to the page, the rows in view rise again, the top
        // one first, wherever the list was scrolled.
        harness.state_mut().1.ui.focus_list = true;
        harness.run_steps(2);
        harness.key_press(egui::Key::End);
        harness.run_steps(10);
        let settled = tops(&harness, 24..30);
        harness.state_mut().1.page_changed = std::time::Instant::now();
        harness.run_steps(2);
        let rising = tops(&harness, 24..30);
        let below: Vec<f32> = rising.iter().zip(&settled).map(|(a, b)| a - b).collect();
        assert!(below[0] > 0.5 && below[0] < below[5], "{below:?}");
        assert!(below.windows(2).all(|pair| pair[0] <= pair[1]), "{below:?}");
    }

    #[test]
    fn only_rows_that_reach_into_the_view_are_drawn() {
        let rows = (0..30)
            .map(|index| installed_row(&format!("fixture-{index:02}"), "apt", "1.0"))
            .collect();
        let mut harness = installed_list(rows, 900.0);
        harness.run_steps(30);
        let drawn = |harness: &Harness<'_, (bool, App)>| {
            (0..30)
                .filter(|index| {
                    harness
                        .query_by_label_contains(&format!("Installed. fixture-{index:02}"))
                        .is_some()
                })
                .collect::<Vec<_>>()
        };
        // Six rows fill the view; the seventh starts where it ends.
        assert_eq!(drawn(&harness), (0..6).collect::<Vec<_>>());
        // At the end, row 23 ends where the view starts.
        harness.state_mut().1.ui.focus_list = true;
        harness.run_steps(2);
        harness.key_press(egui::Key::End);
        harness.run_steps(10);
        assert_eq!(drawn(&harness), (24..30).collect::<Vec<_>>());
    }

    /// The rects filled with some share of `colour`, the share from 0 to 1,
    /// and whether a 1.5-point line goes round each.
    fn fills(harness: &Harness<'_, (bool, App)>, colour: egui::Color32) -> Vec<(Rect, f32, bool)> {
        fn walk(shape: &egui::Shape, colour: egui::Color32, out: &mut Vec<(Rect, f32, bool)>) {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, colour, out)),
                egui::Shape::Rect(rect) if rect.fill.a() > 0 => {
                    let share = rect.fill.a() as f32 / colour.a() as f32;
                    let like = colour.gamma_multiply(share);
                    let near = |a: u8, b: u8| a.abs_diff(b) <= 1;
                    if near(rect.fill.r(), like.r())
                        && near(rect.fill.g(), like.g())
                        && near(rect.fill.b(), like.b())
                    {
                        out.push((rect.rect, share, false));
                    }
                }
                egui::Shape::Rect(rect) if rect.stroke.width == 1.5 => {
                    if let Some(found) = out.iter_mut().find(|(r, ..)| *r == rect.rect) {
                        found.2 = true;
                    }
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        for clipped in &harness.output().shapes {
            walk(&clipped.shape, colour, &mut out);
        }
        out
    }

    /// The selected row's background as drawn: its rect, how solid it is,
    /// and whether the keyboard's outline goes round it.
    fn highlight(harness: &Harness<'_, (bool, App)>) -> Vec<(Rect, f32, bool)> {
        // Rows all span the same width; other things share the colour.
        let row = harness
            .query_all_by_label_contains("Installed. ")
            .next()
            .expect("a row")
            .rect();
        fills(harness, super::Palette::current(&harness.ctx).selection)
            .into_iter()
            .filter(|fill| fill.0.x_range() == row.x_range())
            .collect()
    }

    /// The rect of the row whose label holds `name`.
    fn row_rect(harness: &Harness<'_, (bool, App)>, name: &str) -> Rect {
        harness
            .get_by_label_contains(&format!("Installed. {name}"))
            .rect()
    }

    #[test]
    fn the_selection_slides_from_row_to_row_and_starts_in_place_after_a_gap() {
        let rows = (0..10)
            .map(|index| installed_row(&format!("fixture-{index:02}"), "apt", "1.0"))
            .collect();
        let mut harness = installed_list(rows, 900.0);
        harness.run_steps(30);
        assert!(highlight(&harness).is_empty());
        let at = |harness: &Harness<'_, (bool, App)>| {
            let [(rect, shown, _)] = highlight(harness)[..] else {
                panic!("one highlight: {:?}", highlight(harness));
            };
            (rect.top(), shown)
        };
        harness.state_mut().1.choose(2, false);
        harness.run_steps(30);
        let two = row_rect(&harness, "fixture-02");
        assert_eq!(highlight(&harness), vec![(two, 1.0, false)]);
        // A move to the next row slides there.
        harness.state_mut().1.choose(3, false);
        harness.run_steps(3);
        let three = row_rect(&harness, "fixture-03").top();
        let (top, _) = at(&harness);
        assert!(
            two.top() < top && top < three,
            "{top} between {} and {three}",
            two.top()
        );
        harness.run_steps(30);
        assert_eq!(at(&harness), (three, 1.0));
        // Cleared, it fades out where it was.
        harness.state_mut().1.selected = None;
        harness.run_steps(2);
        let (top, shown) = at(&harness);
        assert!(top == three && shown > 0.0 && shown < 1.0, "{top} {shown}");
        harness.run_steps(30);
        assert!(highlight(&harness).is_empty());
        // A new selection after the gap starts in place.
        harness.state_mut().1.choose(5, false);
        harness.run_steps(2);
        let (top, shown) = at(&harness);
        assert!(
            top == row_rect(&harness, "fixture-05").top() && shown < 1.0,
            "{top} {shown}"
        );
    }

    #[test]
    fn a_cleared_selection_past_the_end_of_a_shorter_list_fades_nowhere() {
        let rows: Vec<_> = (0..10)
            .map(|index| installed_row(&format!("fixture-{index:02}"), "apt", "1.0"))
            .collect();
        let mut harness = installed_list(rows, 900.0);
        harness.state_mut().1.choose(9, false);
        harness.run_steps(30);
        assert_eq!(highlight(&harness).len(), 1);
        let app = &mut harness.state_mut().1;
        app.rows.pop();
        app.invalidate();
        app.refresh_items();
        harness.run_steps(2);
        assert!(highlight(&harness).is_empty());
    }

    #[test]
    fn a_grouped_rows_selection_leaves_the_group_heading_clear() {
        let rows = ["apt", "flatpak"]
            .into_iter()
            .map(|source| {
                let mut row = installed_row(&format!("tool-{source}"), source, "1.0");
                row["same_app_group"] = json!("tool");
                row
            })
            .collect();
        let mut harness = installed_list(rows, 900.0);
        assert!(harness.state().1.items[0].group.is_some());
        harness.state_mut().1.choose(0, false);
        harness.run_steps(30);
        let name = harness.state().1.rows[harness.state().1.items[0].raw]
            .name
            .clone();
        let [(rect, ..)] = highlight(&harness)[..] else {
            panic!("one highlight: {:?}", highlight(&harness));
        };
        assert_eq!(rect, row_rect(&harness, &name));
    }

    #[test]
    fn the_keyboards_outline_goes_round_the_selection_only_while_keys_move_it() {
        let rows = (0..5)
            .map(|index| installed_row(&format!("fixture-{index:02}"), "apt", "1.0"))
            .collect();
        let mut harness = installed_list(rows, 900.0);
        harness.state_mut().1.ui.focus_list = true;
        harness.run_steps(2);
        harness.state_mut().1.choose(1, false);
        harness.run_steps(30);
        let app = &harness.state().1;
        assert!(app.ui.list_focused && !app.ui.keyboard_nav);
        assert_eq!(highlight(&harness).len(), 1);
        assert!(!highlight(&harness)[0].2);
        harness.key_press(egui::Key::ArrowDown);
        harness.run_steps(30);
        assert!(harness.state().1.ui.keyboard_nav);
        assert!(highlight(&harness)[0].2);
    }

    #[test]
    fn a_solid_selection_gives_its_row_the_ink_that_shows_on_it() {
        let rows = (0..3)
            .map(|index| installed_row(&format!("fixture-{index:02}"), "apt", "1.0"))
            .collect();
        let mut harness = installed_list(rows, 900.0);
        harness.state_mut().1.choose(1, false);
        let skin = super::theme::Skin {
            style: Style::Retro,
            ..super::theme::Skin::default()
        };
        super::theme::with_skin(skin, || harness.run_steps(30));
        let colour = |name: &str| title_at(&harness, name)[0].2;
        let palette = super::Palette::current(&harness.ctx);
        let ink = super::theme::with_skin(skin, || super::skin::row_selection_ink(&palette));
        assert_eq!(Some(colour("fixture-01")), ink);
        assert_ne!(colour("fixture-00"), colour("fixture-01"));
    }

    #[test]
    fn a_row_just_changed_flashes_and_fades_over_a_second() {
        let mut harness = installed_list(vec![installed_row("tool", "apt", "1.0")], 900.0);
        harness.run_steps(30);
        let app = &mut harness.state_mut().1;
        let identity = app.rows[0].identity();
        let at = std::time::Instant::now() - std::time::Duration::from_millis(250);
        app.flashes.insert(identity, at);
        harness.step();
        let success = super::Palette::current(&harness.ctx).success;
        let found: Vec<f32> = fills(&harness, success).iter().map(|f| f.1).collect();
        // A fifth of the colour at first, three quarters of that left after
        // a quarter second.
        let [shown] = found[..] else {
            panic!("one flash: {found:?}");
        };
        assert!((shown - 0.15).abs() < 0.02, "{shown}");
    }

    #[test]
    fn a_selected_row_shows_no_hover_under_the_pointer() {
        let rows = (0..3)
            .map(|index| installed_row(&format!("fixture-{index:02}"), "apt", "1.0"))
            .collect();
        let mut harness = installed_list(rows, 900.0);
        harness.state_mut().1.choose(1, false);
        harness.run_steps(30);
        let ink = super::Palette::current(&harness.ctx).ink;
        for (name, hovered) in [("fixture-00", true), ("fixture-01", false)] {
            let rect = row_rect(&harness, name);
            harness.hover_at(rect.center());
            harness.run_steps(30);
            let shown: Vec<f32> = fills(&harness, ink)
                .into_iter()
                .filter(|fill| fill.0 == rect)
                .map(|fill| fill.1)
                .collect();
            assert_eq!(!shown.is_empty(), hovered, "{name} {shown:?}");
        }
    }

    #[test]
    fn a_row_its_own_change_is_running_on_offers_to_cancel_it() {
        let mut harness = installed_list(vec![installed_row("tool", "apt", "1.0")], 900.0);
        harness.run_steps(30);
        assert!(harness.query_by_label_contains("Remove tool").is_some());
        let app = &mut harness.state_mut().1;
        app.writing = true;
        let identity = app.rows[0].identity();
        app.active_rows.insert(identity);
        harness.run_steps(2);
        assert!(harness.query_by_label_contains("Remove tool").is_none());
        assert!(harness
            .query_by_label_contains("Cancel the change")
            .is_some());
    }

    #[test]
    fn a_row_says_user_and_system_only_when_it_stands_for_more_than_one_copy() {
        let mut harness = installed_list(vec![installed_row("tool", "flatpak", "1.0")], 900.0);
        for (copies, merged) in [(vec![], false), (vec![0], false), (vec![0, 0], true)] {
            harness.state_mut().1.items[0].variants = copies;
            harness.run_steps(2);
            let shown = harness
                .query_all_by_label_contains("User and system")
                .next()
                .is_some();
            assert_eq!(shown, merged, "{merged}");
        }
    }

    #[test]
    fn every_row_lines_up_its_versions_whatever_its_buttons() {
        let rows = vec![
            installed_row("box", "docker", "1.0"),
            installed_row("tool", "apt", "2.0"),
        ];
        let mut harness = installed_list(rows, 900.0);
        harness.run_steps(30);
        // Two buttons and one.
        assert!(harness.query_by_label_contains("Pull box").is_some());
        assert!(harness.query_by_label_contains("Remove box").is_some());
        assert!(harness.query_by_label_contains("Remove tool").is_some());
        let [one] = drawn_at(&harness, "1.0")[..] else {
            panic!("one version 1.0");
        };
        assert_eq!(drawn_at(&harness, "2.0"), vec![one]);
    }

    /// The colours drawn inside `rect`.
    fn colours_in(harness: &Harness<'_, (bool, App)>, rect: Rect) -> Vec<egui::Color32> {
        fn walk(shape: &egui::Shape, rect: Rect, out: &mut Vec<egui::Color32>) {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, rect, out)),
                shape if rect.contains_rect(shape.visual_bounding_rect()) => match shape {
                    egui::Shape::LineSegment { stroke, .. } => out.push(stroke.color),
                    egui::Shape::Path(path) => {
                        if let egui::epaint::ColorMode::Solid(color) = path.stroke.color {
                            out.push(color);
                        }
                    }
                    egui::Shape::Circle(circle) => out.push(circle.stroke.color),
                    _ => {}
                },
                _ => {}
            }
        }
        let mut out = Vec::new();
        for clipped in &harness.output().shapes {
            walk(&clipped.shape, rect, &mut out);
        }
        out
    }

    #[test]
    fn a_rows_buttons_wait_grey_while_work_runs() {
        let mut harness = installed_list(
            vec![
                installed_row("tool", "apt", "1.0"),
                installed_row("box", "docker", "1.0"),
            ],
            900.0,
        );
        let disabled = |harness: &Harness<'_, (bool, App)>, label: &str| {
            harness
                .get_by_label_contains(label)
                .accesskit_node()
                .is_disabled()
        };
        assert!(!disabled(&harness, "Remove tool"));
        assert!(!disabled(&harness, "Pull box"));
        harness.state_mut().1.busy = true;
        harness.run_steps(2);
        assert!(disabled(&harness, "Remove tool"));
        assert!(disabled(&harness, "Pull box"));
        let palette = crate::ui::theme::Palette::current(&harness.ctx);
        let button = harness.get_by_label_contains("Remove tool").rect();
        let grey = crate::ui::widgets::alpha(palette.muted, 0.42);
        // The icon draws its strokes a shade softer than the colour given.
        let drawn = colours_in(&harness, button)
            .into_iter()
            .max_by_key(|colour| colour.a())
            .unwrap();
        assert!(drawn.a().abs_diff(grey.a()) <= 6, "{drawn:?} {grey:?}");
        // Old results shown while new ones load can't be acted on either.
        let app = &mut harness.state_mut().1;
        app.busy = false;
        app.retained = Some(app.rows.clone());
        harness.run_steps(2);
        assert!(disabled(&harness, "Pull box"));
    }

    #[test]
    fn a_container_waiting_to_update_shows_its_clock_past_the_pull_button() {
        let mut row = installed_row("box", "docker", "1.0");
        row["candidate"] = json!("2.0");
        row["update"] = json!("available");
        row["waiting_until"] = json!(pkgdeck_core::release_wait::now() + 3600);
        let mut harness = installed_list(vec![row], 900.0);
        let pull = harness.get_by_label_contains("Pull box").rect();
        // The row says so to a screen reader; the clock, on hover.
        let said = |harness: &Harness<'_, (bool, App)>| {
            harness.query_all_by_label_contains("Waiting until").count()
        };
        assert_eq!(said(&harness), 1);
        // The clock takes the next 38 points left, as the buttons do.
        harness.hover_at(pull.center() - egui::vec2(38.0, 0.0));
        harness.run_steps(40);
        assert_eq!(said(&harness), 2);
    }

    #[test]
    fn with_a_page_open_a_click_on_another_row_opens_that_one() {
        let mut harness = installed_list(
            vec![
                installed_row("first", "apt", "1.0"),
                installed_row("second", "apt", "1.0"),
            ],
            900.0,
        );
        let at = |harness: &Harness<'_, (bool, App)>, name: &str| {
            harness
                .get_by_label_contains(&format!("Installed. {name}"))
                .rect()
                .center()
        };
        let first = at(&harness, "first");
        press_list(&mut harness, first);
        harness.run_steps(30);
        assert!(harness.state().1.page_open);
        let second = at(&harness, "second");
        press_list(&mut harness, second);
        harness.step();
        let app = &harness.state().1;
        assert!(app.page_open);
        assert_eq!(
            app.selected_row().map(|row| row.name.as_str()),
            Some("second")
        );
    }

    /// App icons that load at once, as a red square.
    struct Icons;

    impl egui::load::ImageLoader for Icons {
        fn id(&self) -> &str {
            concat!(module_path!(), "::Icons")
        }
        fn load(
            &self,
            _: &egui::Context,
            uri: &str,
            _: egui::load::SizeHint,
        ) -> egui::load::ImageLoadResult {
            if uri == "https://example.org/icon.png" {
                Ok(egui::load::ImagePoll::Ready {
                    image: std::sync::Arc::new(egui::ColorImage::filled(
                        [64, 64],
                        egui::Color32::RED,
                    )),
                })
            } else {
                Err(egui::load::LoadError::NotSupported)
            }
        }
        fn forget(&self, _: &str) {}
        fn forget_all(&self) {}
        fn byte_size(&self) -> usize {
            0
        }
    }

    #[test]
    fn an_app_icon_wears_its_source_on_the_corner_unless_it_failed() {
        let mut row = installed_row("tool", "apt", "1.0");
        row["icon"] = json!("https://example.org/icon.png");
        let mut harness = installed_list(vec![row], 900.0);
        harness.ctx.add_image_loader(std::sync::Arc::new(Icons));
        // The first frames, before the loader, marked it failed.
        harness.state_mut().1.ui.failed_images.clear();
        harness.run_steps(3);
        let drawn = |harness: &Harness<'_, (bool, App)>| {
            let (mut icon, mut badge) = (None, None);
            fn walk(shape: &egui::Shape, icon: &mut Option<Rect>, badge: &mut Option<egui::Pos2>) {
                match shape {
                    egui::Shape::Vec(shapes) => {
                        shapes.iter().for_each(|s| walk(s, icon, badge));
                    }
                    // A rounded image is a rectangle painted with it.
                    egui::Shape::Rect(rect) if rect.brush.is_some() => *icon = Some(rect.rect),
                    egui::Shape::Circle(circle) if circle.radius == 9.5 => {
                        *badge = Some(circle.center);
                    }
                    _ => {}
                }
            }
            for clipped in &harness.output().shapes {
                walk(&clipped.shape, &mut icon, &mut badge);
            }
            (icon, badge)
        };
        let (icon, badge) = drawn(&harness);
        let icon = icon.expect("the icon was drawn");
        let corner = icon.right_bottom() - egui::vec2(3.0, 3.0);
        let badge = badge.expect("the badge was drawn");
        // Within the half pixel the painter rounds it to.
        assert!(badge.distance(corner) <= 0.5, "{badge:?} {corner:?}");
        // One that failed to load before isn't tried again: the mark stands in.
        harness
            .state_mut()
            .1
            .ui
            .failed_images
            .insert("https://example.org/icon.png".into());
        harness.run_steps(2);
        assert_eq!(drawn(&harness), (None, None));
    }

    #[test]
    fn a_line_of_text_needs_more_than_40_points() {
        assert!(!super::room_for_text(40.0));
        assert!(super::room_for_text(40.5));
    }

    #[test]
    fn a_wide_rows_failure_takes_two_lines_across_its_middle() {
        use crate::{settings::Density, ui::theme};
        for density in [Density::Compact, Density::Normal, Density::Roomy] {
            let skin = theme::Skin {
                density,
                ..theme::Skin::default()
            };
            // Two lines and 4 points above and below them.
            assert!(
                theme::with_skin(skin, super::wide_row) >= 44.0,
                "{density:?}"
            );
        }
        const REASON: &str = "It broke because the mirror answered with a page of \
                              errors that goes on long enough to need a second line";
        let mut harness = installed_list(vec![installed_row("tool", "apt", "1.0")], 900.0);
        let key = harness.state().1.rows[0].failure_key();
        harness.state_mut().1.failed_rows.insert(key, REASON.into());
        harness.run_steps(2);
        fn find<'a>(shape: &'a egui::Shape, starts: &str) -> Option<&'a egui::epaint::TextShape> {
            match shape {
                egui::Shape::Text(text) if text.galley.text().starts_with(starts) => Some(text),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, starts)),
                _ => None,
            }
        }
        let middle = |starts: &str| {
            let text = harness
                .output()
                .shapes
                .iter()
                .find_map(|clipped| find(&clipped.shape, starts))
                .expect("it was drawn");
            (
                text.pos.y + text.galley.size().y / 2.0,
                text.galley.rows.len(),
            )
        };
        let (reason, lines) = middle("It broke");
        assert_eq!(lines, 2);
        let (version, _) = middle("1.0");
        assert!((reason - version).abs() < 0.5, "{reason} {version}");
    }

    #[test]
    fn a_compact_task_of_no_particular_type_leads_with_its_summary() {
        let task = json!({
            "kind": "cleanup", "name": "leftovers", "display_name": "Leftovers",
            "source": "apt", "cleanup_kind": "", "summary": "Fixture summary",
            "available": true, "capabilities": ["clean"],
        });
        let harness = list_on(Page::Clean, vec![task], 460.0);
        // Every task is a cache unless it says otherwise: no need to say so.
        assert!(drawn_at(&harness, "Cache").is_empty());
        assert_eq!(
            drawn_at(&harness, "Fixture summary"),
            drawn_at(&harness, "Leftovers")
        );
    }

    #[test]
    fn a_compact_row_shows_its_summary_or_failure_only_with_room_beside_the_version() {
        const LONG: &str = "1.2.3.4.5.6.7.8.9.10.11.12.13.14.15.16.17.18.19.20";
        for (card, room) in [(150.0, false), (460.0, true)] {
            let mut harness = installed_list(vec![installed_row("tool", "apt", LONG)], card);
            assert_eq!(
                !drawn_at(&harness, "Fixture summary").is_empty(),
                room,
                "{card}"
            );
            let key = harness.state().1.rows[0].failure_key();
            harness
                .state_mut()
                .1
                .failed_rows
                .insert(key, "It broke".into());
            harness.run_steps(2);
            assert_eq!(!drawn_at(&harness, "It broke").is_empty(), room, "{card}");
        }
    }

    #[test]
    fn a_waiting_update_keeps_its_version_lined_up_with_the_others() {
        let update = |name: &str, version: &str, waiting_until: Option<u64>| -> crate::model::Row {
            serde_json::from_value(json!({
                "kind": "package", "name": name, "display_name": name, "source": "apt",
                "scope": "system", "installed": "1.0", "candidate": version,
                "update": "available", "available": true, "summary": "Fixture summary",
                "waiting_until": waiting_until, "capabilities": ["search", "upgrade"],
            }))
            .unwrap()
        };
        let later = pkgdeck_core::release_wait::now() + 3600;
        for card in [900.0, 480.0] {
            let (store, settings) = Store::open(None, None);
            let mut platform = Platform::start(|| {});
            platform.record_notifications();
            platform.record_links();
            let mut app = App::with_controller(
                create_synthetic_controller(|_, _, _, _| {
                    Ok(pkgdeck_core::engine::Engine::default())
                }),
                settings,
                store,
                platform,
                Launch::default(),
            );
            app.page = Page::Updates;
            app.catalog = vec![crate::model::Source {
                source: "apt".into(),
                available: true,
                capabilities: vec!["search".into(), "upgrade".into()],
                ..crate::model::Source::default()
            }];
            app.rows = vec![
                update("waiting", "2.5.0", Some(later)),
                update("ready", "3.5.0", None),
            ];
            app.invalidate();
            app.refresh_items();
            let mut harness = Harness::builder()
                .with_size(vec2(card + 40.0, 500.0))
                .build_ui_state(
                    move |ui, (ready, app): &mut (bool, App)| {
                        if !*ready {
                            crate::setup(ui.ctx(), std::path::Path::new("/"), None);
                            *ready = true;
                            return;
                        }
                        let rect = Rect::from_min_size(pos2(20.0, 20.0), vec2(card, 400.0));
                        super::list_card(app, ui, rect);
                    },
                    (false, app),
                );
            harness.run_steps(3);
            let at = |version: &str| {
                let mut found = Vec::new();
                for clipped in &harness.output().shapes {
                    text_x(&clipped.shape, version, &mut found);
                }
                found.first().copied().expect("the version was drawn")
            };
            assert_eq!(at("2.5.0"), at("3.5.0"), "{card}");
            // It has the clock in place of a checkbox: nothing to select.
            assert!(harness.query_by_label("Select waiting").is_none());
            assert!(harness.query_by_label("Select ready").is_some());
            // Only wider lists have headings, with their own checkbox.
            let wide = card > 480.0;
            assert_eq!(harness.query_by_label("Select all tasks").is_some(), wide);
            // The arrow sits in the middle of its row, as the clock does.
            let arrow = harness.get_by_label("Update ready from APT").rect();
            let row = harness
                .get_by_label_contains("Update available. ready")
                .rect();
            assert!(
                (arrow.center().y - row.center().y).abs() < 0.25,
                "{card}: arrow {arrow:?}, row {row:?}"
            );
            // At the row's far end, not somewhere else along it.
            assert!(row.contains_rect(arrow), "{card}: {arrow:?} in {row:?}");
            assert!(arrow.right() > row.right() - 40.0, "{card}: {arrow:?}");
            // With everything waiting, so does the list's own checkbox.
            let state = harness.state_mut();
            state.1.rows.retain(|row| row.name == "waiting");
            state.1.invalidate();
            state.1.refresh_items();
            harness.run_steps(3);
            assert!(harness.query_by_label("Select all tasks").is_none());
        }
    }
}
