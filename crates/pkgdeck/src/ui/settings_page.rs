//! Settings: how PkgDeck looks, when it checks for updates, which package
//! managers it uses, where Clean looks for old projects, what it is, and
//! its keyboard shortcuts.

use super::{skin, widgets::*};
use crate::{
    app::App,
    model::{self, Tone},
    settings::{
        Accent, Appearance, DarkTheme, Density, Family, LightTheme, Style, TextSize, Typeface,
    },
    theme::{self, Palette},
};
use eframe::egui::{self, vec2, Id, Sense, Stroke, Ui, Vec2};
use pkgdeck_core::{
    backends::{ProjectSettings, WorktreeProtection},
    host::Host,
};
use std::path::{Path, PathBuf};

/// The parts of Settings, one shown at a time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Appearance,
    Updates,
    Sources,
    Clean,
    About,
}

impl Tab {
    pub const ALL: [Tab; 5] = [
        Tab::Appearance,
        Tab::Updates,
        Tab::Sources,
        Tab::Clean,
        Tab::About,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Tab::Appearance => "Appearance",
            Tab::Updates => "Updates",
            Tab::Sources => "Sources",
            Tab::Clean => "Clean",
            Tab::About => "About",
        }
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let tab = app.ui.settings_tab;
    let width = ui.available_width().min(760.0);
    let names = Tab::ALL.map(Tab::name);
    let widths = label_widths(ui, &names, width);
    ui.allocate_ui(vec2(width, 34.0), |ui| {
        if let Some(choice) = segmented_sized(
            ui,
            Id::unique("settings-tab"),
            &names,
            position(&Tab::ALL, tab),
            &widths,
        ) {
            app.ui.settings_tab = Tab::ALL[choice];
        }
    });
    ui.add_space(12.0);
    super::scrollbar::vertical()
        // Each tab keeps its own place.
        .id_salt(("settings", tab.name()))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_max_width(width);
            ui.spacing_mut().item_spacing.y = 6.0;
            let gap = 8.0;
            match tab {
                Tab::Appearance => {
                    style_section(app, ui);
                    ui.add_space(gap);
                    colours(app, ui);
                    ui.add_space(gap);
                    layout(app, ui);
                }
                Tab::Updates => {
                    checks(app, ui);
                    ui.add_space(gap);
                    automatic_updates(app, ui);
                    ui.add_space(gap);
                    new_releases(app, ui);
                    ui.add_space(gap);
                    notifications(app, ui);
                }
                Tab::Sources => sources(app, ui),
                Tab::Clean => clean(app, ui),
                Tab::About => {
                    about(app, ui);
                    ui.add_space(gap);
                    shortcuts(ui);
                }
            }
            ui.add_space(20.0);
        });
}

const SWITCH: Vec2 = vec2(40.0, 24.0);

fn section(ui: &mut Ui, title: &str, content: impl FnOnce(&mut Ui)) {
    let palette = Palette::current(ui.ctx());
    let margin = egui::Margin::symmetric(18, 16);
    // The older styles frame settings in their group boxes.
    let Some(group) = skin::group(&palette) else {
        show_card(ui, card(&palette).inner_margin(margin), |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.set_width(ui.available_width());
            if !title.is_empty() {
                caption(ui, title);
                ui.add_space(4.0);
            }
            content(ui);
        });
        return;
    };
    let font = if group.bold {
        theme::bold(group.size)
    } else {
        theme::font(group.size)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(title.to_owned(), font, palette.ink);
    let title_height = galley.size().y;
    if group.on_line {
        ui.add_space(title_height / 2.0);
    }
    let shown = egui::Frame::new()
        .fill(group.fill)
        .stroke(group.stroke)
        .corner_radius(group.radius)
        .shadow(group.shadow)
        .inner_margin(margin)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.set_width(ui.available_width());
            // Room for the title, drawn once the box's size is known.
            ui.add_space(if group.on_line || title.is_empty() {
                4.0
            } else {
                title_height + 8.0
            });
            content(ui);
        });
    let rect = shown.response.rect;
    skin::paint_group(ui.painter(), rect, &palette);
    if title.is_empty() {
        return;
    }
    let at = if group.on_line {
        egui::pos2(rect.left() + 12.0, rect.top() - title_height / 2.0)
    } else {
        egui::pos2(rect.left() + 18.0, rect.top() + 14.0)
    };
    if group.on_line {
        // The title breaks the line it sits on.
        ui.painter().rect_filled(
            egui::Rect::from_min_size(at, galley.size()).expand2(vec2(5.0, 0.0)),
            egui::CornerRadius::ZERO,
            palette.canvas,
        );
    }
    ui.painter().galley(at, galley, palette.ink);
}

/// A label with an optional line under it, and a control `size` big: on
/// the right, both centred, while the text keeps room to wrap; under the
/// text when it wouldn't.
fn setting_row(ui: &mut Ui, label: &str, hint: &str, size: Vec2, control: impl FnOnce(&mut Ui)) {
    let palette = Palette::current(ui.ctx());
    let full = ui.available_width();
    // A control never runs past the card; it narrows instead.
    let size = vec2(size.x.min(full), size.y);
    let gap = 20.0;
    let beside = full - size.x - gap >= 200.0;
    let text_width = if beside { full - size.x - gap } else { full };
    // Laid out once, so what's measured is exactly what's drawn.
    let layout = |text: &str, size: f32, color| {
        ui.painter()
            .layout(text.to_owned(), theme::font(size), color, text_width)
    };
    let title = layout(label, 14.5, palette.ink);
    let note = (!hint.is_empty()).then(|| layout(hint, 12.5, palette.muted));
    let spacing = 2.0;
    let text_height = title.size().y + note.as_ref().map_or(0.0, |n| spacing + n.size().y);
    let height = if beside {
        text_height.max(size.y)
    } else {
        text_height + 8.0 + size.y
    };
    let (rect, _) = ui.allocate_exact_size(vec2(full, height), Sense::hover());
    let text_top = if beside {
        rect.center().y - text_height / 2.0
    } else {
        rect.top()
    };
    let text_rect = egui::Rect::from_min_size(
        egui::pos2(rect.left(), text_top),
        vec2(text_width, text_height),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect), |ui| {
        ui.spacing_mut().item_spacing.y = spacing;
        ui.add(egui::Label::new(title));
        if let Some(note) = note {
            ui.add(egui::Label::new(note));
        }
    });
    let control_rect = if beside {
        egui::Rect::from_min_size(
            egui::pos2(rect.right() - size.x, rect.center().y - size.y / 2.0),
            size,
        )
    } else {
        egui::Rect::from_min_size(egui::pos2(rect.left(), rect.bottom() - size.y), size)
    };
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(control_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        control,
    );
    // Each scope above moves on from its own bottom; a control centred
    // beside taller text ends above the row, so go on from the row's.
    ui.advance_cursor_after_rect(rect);
    // Clearly more than the gap between lines, so wrapped rows stay apart.
    ui.add_space(14.0);
}

fn style_section(app: &mut App, ui: &mut Ui) {
    section(ui, "Style", |ui| styles(app, ui));
}

fn colours(app: &mut App, ui: &mut Ui) {
    section(ui, "Colours", |ui| {
        setting_row(ui, "Theme", "", vec2(252.0, 34.0), |ui| {
            let all = [Appearance::System, Appearance::Light, Appearance::Dark];
            if let Some(choice) = segmented(
                ui,
                Id::unique("theme"),
                &["System", "Light", "Dark"],
                position(&all, app.settings.appearance),
            ) {
                app.settings.appearance = all[choice];
            }
        });
        // Only the colours of the appearance on screen; the other mode keeps
        // its own choice. The older styles have their own.
        if app.settings.style == Style::Modern {
            setting_row(ui, "Colours", "", vec2(252.0, 34.0), |ui| {
                if ui.ctx().theme() == egui::Theme::Dark {
                    let all = [DarkTheme::Charcoal, DarkTheme::Black, DarkTheme::Slate];
                    if let Some(choice) = segmented(
                        ui,
                        Id::unique("dark-theme"),
                        &["Charcoal", "Black", "Slate"],
                        position(&all, app.settings.dark_theme),
                    ) {
                        app.settings.dark_theme = all[choice];
                    }
                } else {
                    let all = [LightTheme::Classic, LightTheme::White, LightTheme::Paper];
                    if let Some(choice) = segmented(
                        ui,
                        Id::unique("light-theme"),
                        &["Classic", "White", "Paper"],
                        position(&all, app.settings.light_theme),
                    ) {
                        app.settings.light_theme = all[choice];
                    }
                }
            });
        }
        // As many dots in a line as fit, then the next line.
        let count = Accent::ALL.len() + 1;
        let columns = fitting(ui.available_width(), SWATCH, SWATCH_GAP, count);
        let size = vec2(
            swatches_width(columns),
            count.div_ceil(columns) as f32 * SWATCH_ROW,
        );
        setting_row(ui, "Accent", "", size, |ui| {
            if let Some(accent) = swatches(ui, &mut app.settings, columns) {
                app.settings.accent = accent;
            }
        });
        setting_row(ui, "Tint backgrounds", "", SWITCH, |ui| {
            let mut on = app.settings.tint_backgrounds;
            if switch(ui, &mut on, true, "Tint backgrounds").changed() {
                app.settings.tint_backgrounds = on;
            }
        });
        if app.settings.style.tints_window_bar() {
            setting_row(ui, "Tint window bar", "", SWITCH, |ui| {
                let style = app.settings.style;
                let mut on = app.settings.window_bar_tint(style);
                if switch(ui, &mut on, true, "Tint window bar").changed() {
                    app.settings.set_window_bar_tint(style, on);
                }
            });
        }
    });
}

fn layout(app: &mut App, ui: &mut Ui) {
    section(ui, "Layout", |ui| {
        // Windows 98 is square whatever the roundness.
        if app.settings.style.family() != Family::Retro {
            // Quarter steps from square to twice the style's own.
            let mut step = (app.settings.roundness * 4.0).round().clamp(0.0, 8.0) as usize;
            let hint = match step {
                0 => "Square".to_owned(),
                4 => "Default".to_owned(),
                _ => format!("{}%", step * 25),
            };
            setting_row(ui, "Roundness", &hint, vec2(240.0, 28.0), |ui| {
                if steps(
                    ui,
                    Id::unique("roundness"),
                    9,
                    &mut step,
                    true,
                    240.0,
                    "Roundness, slider",
                ) {
                    app.settings.roundness = step as f32 / 4.0;
                }
            });
        }
        setting_row(ui, "Density", "", vec2(252.0, 34.0), |ui| {
            let all = [Density::Compact, Density::Normal, Density::Roomy];
            if let Some(choice) = segmented(
                ui,
                Id::unique("density"),
                &["Compact", "Normal", "Roomy"],
                position(&all, app.settings.density),
            ) {
                app.settings.density = all[choice];
            }
        });
        setting_row(ui, "Font", "", vec2(252.0, 34.0), |ui| {
            let all = [Typeface::Style, Typeface::Inter, Typeface::System];
            if let Some(choice) = segmented(
                ui,
                Id::unique("typeface"),
                &["Style", "Inter", "System"],
                position(&all, app.settings.typeface),
            ) {
                app.settings.typeface = all[choice];
            }
        });
        setting_row(ui, "Text size", "", vec2(336.0, 34.0), |ui| {
            let all = [
                TextSize::Small,
                TextSize::Normal,
                TextSize::Large,
                TextSize::Larger,
            ];
            if let Some(choice) = segmented(
                ui,
                Id::unique("text-size"),
                &["Small", "Normal", "Large", "Larger"],
                position(&all, app.settings.text_size),
            ) {
                app.settings.text_size = all[choice];
            }
        });
        // The desktop can turn movement off for every app; then it stays off.
        let system = app.platform.reduce_motion();
        let hint = if system { "Off in system settings" } else { "" };
        setting_row(ui, "Animations", hint, SWITCH, |ui| {
            let mut on = !app.reduce_motion();
            if switch(ui, &mut on, !system, "Animations").changed() {
                app.settings.reduce_motion = !on;
            }
        });
    });
}

const PREVIEW: Vec2 = vec2(104.0, 74.0);
const PREVIEW_GAP: f32 = 10.0;

/// `text` laid out in one line, and in a smaller size when it would run
/// wider than `max`.
fn fitted(
    painter: &egui::Painter,
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
    max: f32,
) -> std::sync::Arc<egui::Galley> {
    let galley = painter.layout_no_wrap(text.to_owned(), font.clone(), color);
    if galley.size().x <= max {
        return galley;
    }
    let size = (font.size * max / galley.size().x).floor().max(8.0);
    painter.layout_no_wrap(text.to_owned(), egui::FontId::new(size, font.family), color)
}

/// A small window drawn in each style, the current one ringed.
fn styles(app: &mut App, ui: &mut Ui) {
    let palette = Palette::current(ui.ctx());
    let width = ui.available_width();
    let columns = fitting(width, PREVIEW.x, PREVIEW_GAP, 6);
    // Automatic first, showing the style it picks here, then each style.
    let cards: Vec<Option<Style>> = std::iter::once(None).chain(Style::ALL.map(Some)).collect();
    let rows = cards.len().div_ceil(columns);
    let cell = vec2(PREVIEW.x, PREVIEW.y + 24.0);
    let (rect, _) = ui.allocate_exact_size(
        vec2(width, rows as f32 * (cell.y + PREVIEW_GAP)),
        Sense::hover(),
    );
    for (index, card_style) in cards.into_iter().enumerate() {
        let style = card_style.unwrap_or_else(|| super::desktop().style());
        let label = card_style.map_or("Automatic", Style::name);
        let at = rect.min
            + vec2(
                (index % columns) as f32 * (cell.x + PREVIEW_GAP),
                (index / columns) as f32 * (cell.y + PREVIEW_GAP),
            );
        let card = egui::Rect::from_min_size(at, PREVIEW);
        let response = ui
            .interact(card, Id::unique("style").with(index), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let current = match card_style {
            None => app.settings.automatic_style,
            Some(style) => !app.settings.automatic_style && app.settings.style == style,
        };
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::RadioButton, true, current, label)
        });
        let mut scheme = theme::Scheme::of(&app.settings);
        scheme.style = style;
        // Each card shows the window bar tint that style keeps.
        scheme.tint_window_bar = app.settings.window_bar_tint(style);
        let look = Palette::of(scheme, palette.dark);
        let skin = theme::Skin {
            style,
            roundness: scheme.roundness,
            density: scheme.density,
        };
        let painter = ui.painter_at(card);
        theme::with_skin(skin, || preview(&painter, card, &look));
        let hover = ease(
            ui.ctx(),
            response.id.with("hover"),
            response.hovered(),
            FEEDBACK,
        );
        let ring = ease(ui.ctx(), response.id.with("on"), current, FEEDBACK);
        let ring_color = mix(alpha(palette.strong_line, hover), palette.accent, ring);
        ui.painter().rect_stroke(
            card.expand(3.0),
            theme::round(12),
            Stroke::new(2.0, ring_color),
            egui::StrokeKind::Inside,
        );
        let ink = if current { palette.ink } else { palette.muted };
        let font = if current {
            theme::bold(13.0)
        } else {
            theme::font(13.0)
        };
        // A long name shrinks rather than run into its neighbour.
        let name = fitted(ui.painter(), label, font, ink, PREVIEW.x + PREVIEW_GAP);
        let at = egui::pos2(card.center().x, card.bottom() + 14.0) - name.size() / 2.0;
        ui.painter().galley(at, name, ink);
        if response.clicked() && !current {
            app.settings.automatic_style = card_style.is_none();
            app.settings.style = style;
        }
    }
}

/// A window in miniature: a sidebar with a chosen entry, a panel with a
/// title strip and a button.
fn preview(painter: &egui::Painter, rect: egui::Rect, palette: &Palette) {
    skin::paint_canvas(painter, rect, palette);
    let sidebar = egui::Rect::from_min_size(rect.min, vec2(30.0, rect.height()));
    let pill = egui::Rect::from_min_size(sidebar.min + vec2(5.0, 16.0), vec2(20.0, 9.0));
    let logo = egui::Rect::from_min_size(sidebar.min + vec2(5.0, 6.0), vec2(20.0, 4.0));
    let entries =
        egui::Rect::from_min_max(pill.min, egui::pos2(pill.right(), rect.bottom() - 10.0));
    skin::paint_sidebar(painter, sidebar, logo, entries, palette);
    skin::paint_selection(painter, pill, palette);
    for row in 1..4 {
        let line = egui::Rect::from_min_size(
            sidebar.min + vec2(7.0, 16.0 + row as f32 * 13.0 + 3.0),
            vec2(14.0, 3.0),
        );
        painter.rect_filled(line, egui::CornerRadius::same(1), alpha(palette.muted, 0.5));
    }
    let panel = egui::Rect::from_min_max(
        egui::pos2(sidebar.right() + 8.0, rect.top() + 9.0),
        rect.max - vec2(8.0, 9.0),
    );
    skin::paint_panel(painter, panel, palette, false, skin::panel_stroke(palette));
    let strip = egui::Rect::from_min_size(panel.min, vec2(panel.width(), 13.0)).shrink(1.0);
    if skin::paint_title_strip(painter, strip, palette).is_none() {
        let caption = egui::Rect::from_min_size(panel.min + vec2(7.0, 6.0), vec2(24.0, 3.0));
        painter.rect_filled(
            caption,
            egui::CornerRadius::same(1),
            alpha(palette.muted, 0.6),
        );
    }
    for row in 0..2 {
        let line = egui::Rect::from_min_size(
            panel.min + vec2(7.0, 20.0 + row as f32 * 8.0),
            vec2(panel.width() * (0.7 - row as f32 * 0.2), 3.0),
        );
        painter.rect_filled(line, egui::CornerRadius::same(1), alpha(palette.ink, 0.35));
    }
    let button = egui::Rect::from_min_size(
        egui::pos2(panel.right() - 36.0, panel.bottom() - 18.0),
        vec2(29.0, 12.0),
    );
    skin::paint_button(
        painter,
        button,
        skin::Weight::Strong,
        palette.accent,
        Stroke::NONE,
        skin::State {
            hover: 0.0,
            press: 0.0,
            opacity: 1.0,
        },
        palette,
    );
}

/// The last swatch: a colour picked by hand.
fn custom_swatch(ui: &mut Ui, settings: &mut crate::settings::Settings, cell: egui::Rect) {
    let palette = Palette::current(ui.ctx());
    let response = ui
        .interact(cell, Id::unique("custom-accent"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Pick a colour");
    let current = settings.accent == Accent::Custom;
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, true, current, "Custom accent")
    });
    let center = cell.center();
    let hovered = if response.hovered() { 1.0 } else { 0.0 };
    let radius = SWATCH / 2.0 - 4.0 + 2.0 * hovered;
    let picked = theme::parse_hex(&settings.custom_accent);
    match picked.filter(|_| current) {
        Some(color) => {
            ui.painter().circle_filled(center, radius, color);
            ui.painter()
                .circle_stroke(center, SWATCH / 2.0 - 1.0, Stroke::new(2.0, color));
        }
        None => paint_wheel(ui.painter(), center, radius),
    }
    egui::Popup::menu(&response)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            let mut color = picked.unwrap_or(palette.accent);
            if egui::color_picker::color_picker_color32(
                ui,
                &mut color,
                egui::color_picker::Alpha::Opaque,
            ) {
                settings.accent = Accent::Custom;
                settings.custom_accent = theme::hex(color);
            }
        });
}

/// A colour wheel, for the custom accent before one is picked.
fn paint_wheel(painter: &egui::Painter, center: egui::Pos2, radius: f32) {
    let steps = 24;
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, egui::Color32::WHITE);
    for step in 0..=steps {
        let turn = step as f32 / steps as f32;
        let angle = turn * std::f32::consts::TAU;
        let color = egui::ecolor::Hsva::new(turn, 0.75, 0.95, 1.0).into();
        mesh.colored_vertex(center + radius * vec2(angle.cos(), angle.sin()), color);
    }
    for step in 0..steps {
        mesh.add_triangle(0, step + 1, step + 2);
    }
    painter.add(mesh);
}

fn position<T: PartialEq>(all: &[T], current: T) -> usize {
    all.iter().position(|item| *item == current).unwrap_or(0)
}

const SWATCH: f32 = 26.0;
const SWATCH_GAP: f32 = 8.0;

const SWATCH_ROW: f32 = 34.0;

/// How many things `size` wide, `gap` apart, fit in `width`: at least one,
/// at most `most`.
fn fitting(width: f32, size: f32, gap: f32, most: usize) -> usize {
    (((width + gap) / (size + gap)).floor() as usize).clamp(1, most)
}

/// How wide `columns` dots are.
fn swatches_width(columns: usize) -> f32 {
    let columns = columns as f32;
    columns * SWATCH + (columns - 1.0) * SWATCH_GAP
}

/// A dot of each accent, in this appearance's shade, the current one
/// ringed, `columns` to a line, and last the custom colour. Returns a new
/// preset choice.
fn swatches(
    ui: &mut Ui,
    settings: &mut crate::settings::Settings,
    columns: usize,
) -> Option<Accent> {
    let palette = Palette::current(ui.ctx());
    let current = settings.accent;
    let count = Accent::ALL.len() + 1;
    let (rect, _) = ui.allocate_exact_size(
        vec2(
            swatches_width(columns),
            count.div_ceil(columns) as f32 * SWATCH_ROW,
        ),
        Sense::hover(),
    );
    let center_of = |index: usize| {
        egui::pos2(
            rect.left() + SWATCH / 2.0 + (index % columns) as f32 * (SWATCH + SWATCH_GAP),
            rect.top() + SWATCH_ROW / 2.0 + (index / columns) as f32 * SWATCH_ROW,
        )
    };
    custom_swatch(
        ui,
        settings,
        egui::Rect::from_center_size(center_of(Accent::ALL.len()), Vec2::splat(SWATCH)),
    );
    let mut chosen = None;
    for (index, accent) in Accent::ALL.into_iter().enumerate() {
        let center = center_of(index);
        let cell = egui::Rect::from_center_size(center, Vec2::splat(SWATCH));
        let response = ui
            .interact(cell, Id::unique("accent").with(index), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(accent.name());
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::Role::RadioButton,
                true,
                accent == current,
                accent.name(),
            )
        });
        let color = Palette::of(
            theme::Scheme {
                accent,
                ..Default::default()
            },
            palette.dark,
        )
        .accent;
        let shown = ease(
            ui.ctx(),
            response.id.with("on"),
            accent == current,
            FEEDBACK,
        );
        let hovered = if response.hovered() { 1.0 } else { 0.0 };
        ui.painter()
            .circle_filled(center, SWATCH / 2.0 - 4.0 + 2.0 * hovered, color);
        if shown > 0.0 {
            ui.painter().circle_stroke(
                center,
                SWATCH / 2.0 - 1.0,
                Stroke::new(2.0, alpha(color, shown)),
            );
        }
        if response.clicked() && accent != current {
            chosen = Some(accent);
        }
    }
    chosen
}

/// Choices side by side with a sliding marker. Returns a new choice.
fn segmented(ui: &mut Ui, id: Id, labels: &[&str], current: usize) -> Option<usize> {
    let part = (ui.available_width() / labels.len() as f32).min(84.0);
    segmented_sized(ui, id, labels, current, &vec![part; labels.len()])
}

/// Widths for choices sized to their labels, together no wider than `max`.
fn label_widths(ui: &Ui, labels: &[&str], max: f32) -> Vec<f32> {
    let widths: Vec<f32> = labels
        .iter()
        .map(|label| {
            let galley = ui.painter().layout_no_wrap(
                label.to_string(),
                theme::bold(13.5),
                egui::Color32::WHITE,
            );
            (galley.size().x + 32.0).max(84.0)
        })
        .collect();
    let total: f32 = widths.iter().sum();
    let scale = (max / total).min(1.0);
    widths.into_iter().map(|width| width * scale).collect()
}

/// `segmented`, each choice as wide as `widths` says.
fn segmented_sized(
    ui: &mut Ui,
    id: Id,
    labels: &[&str],
    current: usize,
    widths: &[f32],
) -> Option<usize> {
    let palette = Palette::current(ui.ctx());
    let starts: Vec<f32> = widths
        .iter()
        .scan(0.0, |at, width| {
            let start = *at;
            *at += width;
            Some(start)
        })
        .collect();
    let (rect, _) = ui.allocate_exact_size(vec2(widths.iter().sum(), 34.0), Sense::hover());
    let modern = theme::skin().family().flat();
    if modern {
        ui.painter()
            .rect_filled(rect, theme::round(10), palette.hover_solid());
    } else {
        skin::paint_field(ui.painter(), rect, theme::round(10), &palette, 0.0);
    }
    let x = glide(
        ui.ctx(),
        id.with("knob"),
        rect.left() + starts[current],
        LAYOUT,
    );
    let knob_width = glide(ui.ctx(), id.with("knob-width"), widths[current], LAYOUT);
    let knob =
        egui::Rect::from_min_size(egui::pos2(x, rect.top()), vec2(knob_width, rect.height()))
            .shrink(3.0);
    let mut chosen_ink = palette.ink;
    if modern {
        ui.painter().rect(
            knob,
            theme::round(8),
            palette.surface,
            Stroke::new(1.0, palette.line),
            egui::StrokeKind::Inside,
        );
    } else {
        // Aqua's chosen segment is blue gel; Windows 98's is pressed in.
        let family = theme::skin().family();
        if let Some(ink) = skin::paint_button(
            ui.painter(),
            knob,
            if family == Family::Gel {
                skin::Weight::Strong
            } else {
                skin::Weight::Normal
            },
            palette.surface,
            Stroke::new(1.0, palette.line),
            skin::State {
                hover: 0.0,
                press: if family == Family::Retro { 1.0 } else { 0.0 },
                opacity: 1.0,
            },
            &palette,
        ) {
            chosen_ink = ink;
        }
    }
    let mut chosen = None;
    for (index, label) in labels.iter().enumerate() {
        let cell = egui::Rect::from_min_size(
            egui::pos2(rect.left() + starts[index], rect.top()),
            vec2(widths[index], rect.height()),
        );
        let response = ui
            .interact(cell, id.with(index), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::RadioButton, true, index == current, *label)
        });
        let color = if index == current {
            chosen_ink
        } else {
            palette.muted
        };
        // A long label shrinks rather than run into its neighbour.
        let text = fitted(
            ui.painter(),
            label,
            if index == current {
                theme::bold(13.5)
            } else {
                theme::font(13.5)
            },
            color,
            widths[index] - 10.0,
        );
        ui.painter()
            .galley(cell.center() - text.size() / 2.0, text, color);
        if response.clicked() && index != current {
            chosen = Some(index);
        }
    }
    chosen
}

/// Why a switch that needs background checks is off.
const NEEDS_BACKGROUND: &str = "Needs Background checks";

/// The switches Settings shares with the first-run dialog. Each needs
/// background checks.
pub(super) fn auto_update_row(app: &mut App, ui: &mut Ui) {
    let background = app.settings.background_mode;
    let hint = if background {
        "After each check"
    } else {
        NEEDS_BACKGROUND
    };
    setting_row(ui, "Update automatically", hint, SWITCH, |ui| {
        let mut on = app.settings.auto_update;
        if switch(ui, &mut on, background, "Update automatically").changed() {
            app.settings.auto_update = on;
            app.c().set_auto_update(on);
        }
    });
}

pub(super) fn auto_clean_row(app: &mut App, ui: &mut Ui) {
    let background = app.settings.background_mode;
    let hint = if background {
        "Once a day. Cleans what's checked on Clean"
    } else {
        NEEDS_BACKGROUND
    };
    setting_row(ui, "Clean automatically", hint, SWITCH, |ui| {
        let mut on = app.settings.auto_clean;
        if switch(ui, &mut on, background, "Clean automatically").changed() {
            app.settings.auto_clean = on;
            let at = app.settings.auto_cleaned_at;
            app.c().set_auto_clean(on, at);
        }
    });
}

/// Turning it on or off asks for the password, then the result comes back
/// through the controller.
pub(super) fn password_row(app: &mut App, ui: &mut Ui, enabled: bool) {
    let palette = Palette::current(ui.ctx());
    setting_row(
        ui,
        "Skip the password",
        "For automatic updates of system packages",
        SWITCH,
        |ui| {
            let mut on = !app.settings.system_approval.is_empty();
            if switch(ui, &mut on, enabled, "Skip the password").changed() {
                app.c().allow_system_updates(on);
                app.react();
            }
        },
    );
    let error = app.ctl.approval_error().to_string();
    if !error.is_empty() {
        ui.label(egui::RichText::new(error).color(palette.danger));
    }
}

pub(super) fn login_row(app: &mut App, ui: &mut Ui) {
    let can = app.settings.background_mode && app.platform.tray_available();
    let hint = if app.settings.background_mode {
        ""
    } else {
        NEEDS_BACKGROUND
    };
    setting_row(ui, "Start at login", hint, SWITCH, |ui| {
        let mut on = app.settings.autostart;
        if switch(ui, &mut on, can, "Start at login").changed() && app.c().set_autostart(on) {
            app.settings.autostart = on;
        }
    });
}

/// What a background check does with the updates it finds.
fn found_updates_row(app: &mut App, ui: &mut Ui) {
    use crate::settings::FoundUpdates;
    let hint = if app.settings.background_mode {
        "After each check"
    } else {
        NEEDS_BACKGROUND
    };
    let labels = FoundUpdates::ALL.map(FoundUpdates::name);
    let widths = label_widths(ui, &labels, ui.available_width());
    let size = vec2(widths.iter().sum(), 34.0);
    setting_row(ui, "When updates are found", hint, size, |ui| {
        let current = position(&FoundUpdates::ALL, app.settings.found_updates());
        if let Some(choice) =
            segmented_sized(ui, Id::unique("found-updates"), &labels, current, &widths)
        {
            app.settings.set_found_updates(FoundUpdates::ALL[choice]);
            let auto = app.settings.auto_update;
            app.c().set_auto_update(auto);
        }
    });
}

/// When the menu bar or tray icon shows. Without it, PkgDeck opens from
/// the app menu or a notification.
fn tray_row(app: &mut App, ui: &mut Ui) {
    use crate::settings::TrayIcon;
    const CHOICES: [TrayIcon; 3] = [TrayIcon::Always, TrayIcon::Updates, TrayIcon::Never];
    let never = format!("Open PkgDeck from your apps. Quit with {}", keys("Ctrl+Q"));
    let hint = match app.settings.tray_icon {
        _ if !app.settings.background_mode => NEEDS_BACKGROUND,
        TrayIcon::Never => &never,
        _ => "",
    };
    let label = if cfg!(target_os = "macos") {
        "Menu bar icon"
    } else {
        "Tray icon"
    };
    let labels = ["Always", "With updates", "Never"];
    let widths = label_widths(ui, &labels, ui.available_width());
    let size = vec2(widths.iter().sum(), 34.0);
    setting_row(ui, label, hint, size, |ui| {
        let current = position(&CHOICES, app.settings.tray_icon);
        if let Some(choice) =
            segmented_sized(ui, Id::unique("tray-icon"), &labels, current, &widths)
        {
            app.settings.tray_icon = CHOICES[choice];
            app.sync_tray();
        }
    });
}

/// The sources automatic updates can install from: found, turned on, and
/// able to update without you. By name.
fn automatic_sources(
    catalog: &[model::Source],
    enabled: &std::collections::HashSet<String>,
) -> Vec<String> {
    use pkgdeck_core::unattended::{unattended, Unattended};
    let mut sources: Vec<String> = catalog
        .iter()
        .filter(|entry| entry.available && enabled.contains(&entry.source))
        .filter(|entry| entry.capabilities.iter().any(|c| c == "upgrade"))
        .filter(|entry| !pkgdeck_core::backends::inventory_only(&entry.source))
        .filter(|entry| unattended(&entry.source) != Unattended::Never)
        .map(|entry| entry.source.clone())
        .collect();
    sources.sort_by_key(|source| model::source_name(source).to_lowercase());
    sources
}

/// A switch for each source automatic updates can install from. System
/// managers need the password skipped first.
fn install_from(app: &mut App, ui: &mut Ui) {
    use pkgdeck_core::unattended::{unattended, Unattended};
    let palette = Palette::current(ui.ctx());
    let sources = automatic_sources(&app.catalog, &app.enabled_sources());
    if sources.is_empty() {
        return;
    }
    ui.label(
        egui::RichText::new("Install from")
            .font(theme::font(14.5))
            .color(palette.ink),
    );
    let approved = !app.settings.system_approval.is_empty();
    for source in &sources {
        let can = approved || unattended(source) != Unattended::Approved;
        ui.horizontal(|ui| {
            ui.set_min_height(SWITCH.y + 6.0);
            let (icon, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
            theme::paint_source_icon(ui.painter(), icon, source, palette.accent);
            let name = model::source_name(source);
            ui.label(
                egui::RichText::new(name)
                    .font(theme::font(14.5))
                    .color(palette.ink),
            );
            if !can {
                ui.label(
                    egui::RichText::new("Needs Skip the password")
                        .font(theme::font(12.5))
                        .color(palette.muted),
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut on = can && app.settings.installs_automatically(source);
                if switch(ui, &mut on, can, name).changed() {
                    app.settings.set_installs_automatically(source, on);
                    let manual = app.settings.manual_sources.clone();
                    app.c().set_manual_sources(manual);
                }
            });
        });
    }
    ui.add_space(8.0);
}

/// Whether automatic updates and cleaning wait while on battery.
fn charger_row(app: &mut App, ui: &mut Ui, hint: &str) {
    setting_row(ui, "Wait for the charger", hint, SWITCH, |ui| {
        let mut on = app.settings.wait_for_charger;
        if switch(ui, &mut on, true, "Wait for the charger").changed() {
            app.settings.wait_for_charger = on;
            app.apply_waits();
        }
    });
}

/// Whether automatic updates wait on a metered connection. Only Linux can
/// tell, from NetworkManager.
fn metered_row(app: &mut App, ui: &mut Ui) {
    if !cfg!(target_os = "linux") {
        return;
    }
    setting_row(
        ui,
        "Wait on metered connections",
        "Like a phone's hotspot",
        SWITCH,
        |ui| {
            let mut on = app.settings.wait_for_unmetered;
            if switch(ui, &mut on, true, "Wait on metered connections").changed() {
                app.settings.wait_for_unmetered = on;
                app.apply_waits();
            }
        },
    );
}

/// Turns background checks on or off. Off also stops starting at login;
/// false when that couldn't be undone.
fn set_background(app: &mut App, on: bool) -> bool {
    if !on && app.settings.autostart && !app.c().set_autostart(false) {
        return false;
    }
    if !on {
        app.settings.autostart = false;
    }
    app.settings.background_mode = on;
    app.sync_tray();
    true
}

/// A line with an icon, for what is happening now.
fn status_line(ui: &mut Ui, icon: &str, text: &str, color: egui::Color32) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
        theme::paint_icon(ui.painter(), rect, icon, color);
        ui.label(egui::RichText::new(text).color(color));
    });
}

fn checks(app: &mut App, ui: &mut Ui) {
    let palette = Palette::current(ui.ctx());
    section(ui, "Checks", |ui| {
        let background = app.settings.background_mode;
        setting_row(
            ui,
            "Background checks",
            "Keeps checking after you close the window",
            SWITCH,
            |ui| {
                let mut on = background;
                if switch(ui, &mut on, true, "Background checks").changed() {
                    set_background(app, on);
                }
            },
        );
        if app.platform.tray_available() {
            tray_row(app, ui);
        }
        let mut minutes = u32::try_from(app.settings.check_interval)
            .unwrap_or(0)
            .clamp(*model::INTERVAL_RANGE.start(), *model::INTERVAL_RANGE.end());
        setting_row(
            ui,
            "Check every",
            &model::minutes_text(minutes),
            DURATION,
            |ui| {
                if duration(
                    ui,
                    Id::unique("interval"),
                    &mut minutes,
                    &model::INTERVALS,
                    &MINUTE_UNITS,
                    model::INTERVAL_RANGE,
                    background,
                    "Check every",
                ) {
                    let minutes = i32::try_from(minutes).unwrap_or(i32::MAX);
                    app.settings.check_interval = minutes;
                    app.c().set_check_interval(minutes);
                }
            },
        );
        if cfg!(any(target_os = "linux", target_os = "macos")) {
            login_row(app, ui);
        }
        if let Some(at) = app.background.last_check {
            let count = app.background.available;
            let text = format!(
                "Checked {}, {count} update{}",
                model::short_datetime(at),
                if count == 1 { "" } else { "s" }
            );
            status_line(ui, "refresh", &text, palette.muted);
        }
    });
}

fn automatic_updates(app: &mut App, ui: &mut Ui) {
    let palette = Palette::current(ui.ctx());
    section(ui, "Automatic updates", |ui| {
        found_updates_row(app, ui);
        let approved = !app.settings.system_approval.is_empty();
        if app.settings.auto_update {
            install_from(app, ui);
            setting_row(
                ui,
                "Allow removals",
                "Like an old kernel replaced by a new one",
                SWITCH,
                |ui| {
                    let mut on = app.settings.allow_removals;
                    if switch(ui, &mut on, true, "Allow removals").changed() {
                        app.settings.allow_removals = on;
                        app.c().set_allow_removals(on);
                    }
                },
            );
            charger_row(app, ui, "Cleaning waits too");
            metered_row(app, ui);
        }
        // Still there to turn off once automatic updates are.
        if app.settings.auto_update || approved {
            password_row(app, ui, true);
        }
        if let Some(waiting) = app
            .background
            .waiting_text()
            .filter(|_| app.settings.background_mode && app.settings.auto_update)
        {
            status_line(ui, "clock", &waiting, palette.muted);
        }
    });
}

/// The sources whose new releases can wait: found, turned on and able to
/// update. By name.
fn waiting_sources(
    catalog: &[model::Source],
    enabled: &std::collections::HashSet<String>,
) -> Vec<String> {
    let mut sources: Vec<String> = catalog
        .iter()
        .filter(|entry| entry.available && enabled.contains(&entry.source))
        .filter(|entry| entry.capabilities.iter().any(|c| c == "upgrade"))
        .filter(|entry| pkgdeck_core::release_wait::can_wait(&entry.source))
        .map(|entry| entry.source.clone())
        .collect();
    sources.sort_by_key(|source| model::source_name(source).to_lowercase());
    sources
}

fn new_releases(app: &mut App, ui: &mut Ui) {
    let palette = Palette::current(ui.ctx());
    section(ui, "New releases", |ui| {
        setting_row(
            ui,
            "Wait for new releases",
            "Automatic updates and Update all skip what's too new. System updates never wait",
            SWITCH,
            |ui| {
                let mut on = app.release_wait.enabled;
                if switch(ui, &mut on, true, "Wait for new releases").changed() {
                    let mut wait = app.release_wait.clone();
                    wait.enabled = on;
                    app.set_release_wait(wait);
                }
            },
        );
        if app.release_wait.enabled {
            let mut hours = app.release_wait.hours;
            let hint = pkgdeck_core::release_wait::hours_text(hours);
            setting_row(ui, "Wait", &hint, DURATION, |ui| {
                if duration(
                    ui,
                    Id::unique("release-wait"),
                    &mut hours,
                    &RELEASE_WAIT_HOURS,
                    &HOUR_UNITS,
                    pkgdeck_core::release_wait::HOUR_RANGE,
                    true,
                    "Wait",
                ) {
                    let mut wait = app.release_wait.clone();
                    wait.hours = hours;
                    app.set_release_wait(wait);
                }
            });
            let sources = waiting_sources(&app.catalog, &app.enabled_sources());
            if !sources.is_empty() {
                ui.label(
                    egui::RichText::new("Wait for")
                        .font(theme::font(14.5))
                        .color(palette.ink),
                );
            }
            for source in &sources {
                ui.horizontal(|ui| {
                    ui.set_min_height(SWITCH.y + 6.0);
                    let (icon, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                    theme::paint_source_icon(ui.painter(), icon, source, palette.accent);
                    let name = model::source_name(source);
                    ui.label(
                        egui::RichText::new(name)
                            .font(theme::font(14.5))
                            .color(palette.ink),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mut on = !app.release_wait.skipped.contains(source);
                        if switch(ui, &mut on, true, name).changed() {
                            let mut wait = app.release_wait.clone();
                            wait.skipped.retain(|skipped| skipped != source);
                            if !on {
                                wait.skipped.push(source.clone());
                            }
                            app.set_release_wait(wait);
                        }
                    });
                });
            }
        }
        if let Some(error) = app.release_wait_error.clone() {
            status_line(ui, "warning", &error, palette.warning);
        }
    });
}

fn notifications(app: &mut App, ui: &mut Ui) {
    let palette = Palette::current(ui.ctx());
    section(ui, "Notifications", |ui| {
        let warning = if !app.platform.tray_available() {
            Some(if cfg!(target_os = "macos") {
                "No menu bar icon, so no notifications"
            } else {
                "No system tray, so no notifications"
            })
        } else if !app.platform.notifications_available() {
            Some(if cfg!(target_os = "macos") {
                "Off in System Settings"
            } else {
                "This system tray can't show notifications"
            })
        } else if app.platform.permission_needed() {
            Some("Allow PkgDeck to show its own icon")
        } else {
            None
        };
        // Said, not hidden behind a hover: it is why nothing pops up.
        if let Some(warning) = warning {
            status_line(ui, "warning", warning, palette.warning);
        }
        ui.horizontal(|ui| {
            if Button::new(Look::Soft(Tone::Accent), "Test notification")
                .icon("bell")
                .small()
                .enabled(app.settings.background_mode && app.platform.notifications_available())
                .show(ui)
                .clicked()
            {
                if app.platform.permission_needed() {
                    app.platform.request_permission();
                }
                app.platform
                    .notify("PkgDeck test", "Notifications are working.");
            }
            if app.platform.permission_needed()
                && Button::new(Look::Secondary, "Notification settings")
                    .small()
                    .show(ui)
                    .clicked()
            {
                app.platform.open_notification_settings();
            }
        });
    });
}

/// How long a project stays untouched before Clean offers its build
/// files, in hours: the slider's stops. Every day up to a week, every week
/// up to a month, then months. Any number in between can be typed.
const PROJECT_HOURS: [u32; 19] = [
    6, 12, 24, 48, 72, 96, 120, 144, 168, 336, 504, 720, 1440, 2160, 2880, 3600, 4320, 6480, 8760,
];
/// How long a new release waits, in hours: the slider's stops. Hours up to a
/// day, every day up to a week, then weeks. Any number in between can be
/// typed.
const RELEASE_WAIT_HOURS: [u32; 15] = [
    1, 3, 6, 12, 24, 48, 72, 96, 120, 144, 168, 336, 504, 672, 1344,
];
/// The shortest and longest Old after, in hours: five years at most.
const PROJECT_RANGE: std::ops::RangeInclusive<u32> = 1..=43_800;
/// The units a time can be typed in, and how many of the smallest each is.
const HOUR_UNITS: [(&str, u32); 3] = [("Hours", 1), ("Days", 24), ("Weeks", 168)];
const MINUTE_UNITS: [(&str, u32); 4] = [
    ("Minutes", 1),
    ("Hours", 60),
    ("Days", 1440),
    ("Weeks", 10_080),
];
/// How wide and tall a time control is: the slider, and under it the
/// number with its unit.
const DURATION: Vec2 = vec2(240.0, 68.0);

/// The unit `value` reads in: the one picked, while `value` is a whole
/// number of it, or else the largest it is a whole number of.
fn duration_unit(units: &[(&str, u32)], value: u32, picked: Option<usize>) -> usize {
    picked
        .filter(|&unit| {
            units
                .get(unit)
                .is_some_and(|(_, size)| value.is_multiple_of(*size))
        })
        .unwrap_or_else(|| {
            units
                .iter()
                .rposition(|(_, size)| value.is_multiple_of(*size))
                .unwrap_or(0)
        })
}

/// A time picked on a slider with `stops`, or typed as a number of a unit
/// for any value in `range`. `value` counts the smallest unit. Returns true
/// when it changed.
#[allow(clippy::too_many_arguments)]
fn duration(
    ui: &mut Ui,
    id: Id,
    value: &mut u32,
    stops: &[u32],
    units: &[(&str, u32)],
    range: std::ops::RangeInclusive<u32>,
    enabled: bool,
    label: &str,
) -> bool {
    let before = *value;
    let unit_id = id.with("unit");
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        let width = ui.available_width();
        let mut index = model::nearest(stops, *value);
        if steps(
            ui,
            id.with("slider"),
            stops.len(),
            &mut index,
            enabled,
            width,
            &format!("{label}, slider"),
        ) {
            *value = stops[index];
            ui.data_mut(|data| data.remove::<usize>(unit_id));
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let picked = ui.data(|data| data.get_temp::<usize>(unit_id));
            let unit = duration_unit(units, *value, picked);
            let size = units[unit].1;
            let most = range.end() / size;
            let typed = number_field(ui, id.with("number"), *value / size, most, enabled, label);
            if let Some(count) = typed {
                *value = (count * size).clamp(*range.start(), *range.end());
            }
            let labels: Vec<&str> = units.iter().map(|(name, _)| *name).collect();
            let widths = label_widths(ui, &labels, ui.available_width());
            let chosen =
                segmented_sized(ui, id.with("units"), &labels, unit, &widths).filter(|_| enabled);
            if let Some(chosen) = chosen {
                // The same number, counted in the new unit.
                let count = *value / size;
                *value = (count * units[chosen].1).clamp(*range.start(), *range.end());
                ui.data_mut(|data| data.insert_temp(unit_id, chosen));
            }
        });
    });
    *value != before
}

/// A box a whole number from 1 to `most` is typed in. Returns the number
/// once what's typed is one.
fn number_field(
    ui: &mut Ui,
    id: Id,
    number: u32,
    most: u32,
    enabled: bool,
    label: &str,
) -> Option<u32> {
    let palette = Palette::current(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(64.0, 34.0), Sense::hover());
    let text_id = id.with("text");
    let focused = ui.memory(|memory| memory.has_focus(id));
    let focus = ease(ui.ctx(), id.with("focus"), focused, REVEAL);
    skin::paint_field(
        ui.painter(),
        rect,
        theme::round(theme::CONTROL_RADIUS),
        &palette,
        focus,
    );
    // While typing, what's typed shows, even when it isn't a number yet.
    let mut text = ui
        .data(|data| data.get_temp::<String>(text_id))
        .filter(|_| focused)
        .unwrap_or_else(|| number.to_string());
    let edit = egui::TextEdit::singleline(&mut text)
        .id(id)
        .font(theme::font(14.5))
        .frame(egui::Frame::NONE)
        .margin(egui::Margin::symmetric(0, 0))
        .align(egui::Align2::CENTER_CENTER)
        .char_limit(5)
        .interactive(enabled)
        .desired_width(rect.width() - 16.0);
    let response = ui.put(rect.shrink2(vec2(8.0, 0.0)), edit);
    let name = format!("{label}, number");
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_label(name));
    text.retain(|c| c.is_ascii_digit());
    ui.data_mut(|data| data.insert_temp(text_id, text.clone()));
    response
        .changed()
        .then(|| text.parse::<u32>().ok())
        .flatten()
        .filter(|count| (1..=most).contains(count))
}

/// `path` with the home folder written as `~`.
fn shown_folder(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// Package managers that manage repositories in PkgDeck.
const REPOSITORY_SOURCES: [&str; 5] = ["flatpak", "fwupd", "apt", "dnf", "zypper"];

/// Every package manager found on this computer, with a switch, and the
/// repositories of those that have them.
fn sources(app: &mut App, ui: &mut Ui) {
    let palette = Palette::current(ui.ctx());
    let shown = shown_sources(&app.catalog);
    let enabled = app.enabled_sources();
    section(ui, "Package managers", |ui| {
        if app.catalog.is_empty() {
            ui.label(egui::RichText::new("Looking for package managers…").color(palette.muted));
        }
        for entry in &shown {
            let on_now = enabled.contains(&entry.source);
            ui.horizontal(|ui| {
                ui.set_min_height(SWITCH.y + 6.0);
                let (icon, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                theme::paint_source_icon(ui.painter(), icon, &entry.source, palette.accent);
                ui.label(
                    egui::RichText::new(model::source_name(&entry.source))
                        .font(theme::font(14.5))
                        .color(palette.ink),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut on = on_now;
                    let can = !app.writing && !(on_now && !app.can_turn_off(&entry.source));
                    if switch(ui, &mut on, can, model::source_name(&entry.source)).changed() {
                        app.set_source_enabled(&entry.source, on);
                    }
                });
            });
            if entry.check_failed {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(&entry.summary)
                            .font(theme::font(12.5))
                            .color(palette.danger),
                    );
                    if Button::new(Look::Flat, "Retry")
                        .icon("refresh")
                        .small()
                        .show(ui)
                        .clicked()
                    {
                        app.c().recheck_sources();
                        app.react();
                    }
                });
            }
        }
        if REPOSITORY_SOURCES.iter().any(|id| app.available(id)) {
            ui.add_space(6.0);
            if Button::new(Look::Secondary, "Repositories")
                .icon("sources")
                .small()
                .enabled(!app.busy)
                .show(ui)
                .clicked()
            {
                app.ui.repos_open = true;
                app.c().load_repositories();
                app.react();
            }
        }
    });
}

/// The package managers worth a switch: found here, or found but failing
/// their check, by name.
fn shown_sources(catalog: &[model::Source]) -> Vec<model::Source> {
    let mut shown: Vec<model::Source> = catalog
        .iter()
        .filter(|entry| entry.available || entry.check_failed)
        .filter(|entry| {
            entry.capabilities.is_empty()
                || entry
                    .capabilities
                    .iter()
                    .any(|capability| capability != "clean")
        })
        .cloned()
        .collect();
    shown.sort_by_key(|entry| model::source_name(&entry.source).to_lowercase());
    shown
}

/// Where Clean looks for old projects, kept in PkgDeck's own config file
/// for the engine and `pkd` to read too.
fn clean(app: &mut App, ui: &mut Ui) {
    let palette = Palette::current(ui.ctx());
    let id = Id::unique("project-settings");
    let mut projects = ui
        .data_mut(|data| data.get_temp::<ProjectSettings>(id))
        .unwrap_or_else(|| ProjectSettings::load(&Host::current()));
    let before = projects.clone();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    section(ui, "Automatic cleaning", |ui| {
        auto_clean_row(app, ui);
        let background = app.settings.background_mode;
        setting_row(
            ui,
            "Clean finished worktrees",
            if background {
                "Once a day. Keeps branches"
            } else {
                NEEDS_BACKGROUND
            },
            SWITCH,
            |ui| {
                let mut on = app.settings.auto_clean_worktrees;
                if switch(ui, &mut on, background, "Clean finished worktrees").changed() {
                    app.settings.auto_clean_worktrees = on;
                    app.c().set_auto_clean_worktrees(on);
                }
            },
        );
        if app.settings.auto_clean || app.settings.auto_clean_worktrees {
            charger_row(app, ui, "Automatic updates wait too");
        }
        ui.horizontal(|ui| {
            if !background
                && Button::new(Look::Soft(Tone::Accent), "Turn on Background checks")
                    .small()
                    .show(ui)
                    .clicked()
            {
                set_background(app, true);
            }
            if Button::new(Look::Secondary, "Choose what to clean")
                .icon("remove")
                .small()
                .show(ui)
                .clicked()
            {
                app.open_page(model::Page::Clean);
            }
        });
    });
    ui.add_space(8.0);
    section(ui, "Old projects", |ui| {
        setting_row(
            ui,
            "Old after",
            &format!(
                "{} without changes",
                model::minutes_text(projects.hours.saturating_mul(60))
            ),
            DURATION,
            |ui| {
                duration(
                    ui,
                    Id::unique("project-hours"),
                    &mut projects.hours,
                    &PROJECT_HOURS,
                    &HOUR_UNITS,
                    PROJECT_RANGE,
                    true,
                    "Old after",
                );
            },
        );
        worktree_protection(ui, &mut projects);
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new("Folders")
                .font(theme::font(14.5))
                .color(palette.ink),
        );
        let mut removed = None;
        for (index, folder) in projects.folders.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(shown_folder(folder, home.as_deref()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(ui, "remove", "Remove folder", palette.muted, true).clicked() {
                        removed = Some(index);
                    }
                });
            });
        }
        if let Some(index) = removed {
            projects.folders.remove(index);
        }
        if Button::new(Look::Secondary, "Add folder")
            .icon("add")
            .small()
            .show(ui)
            .clicked()
        {
            let mut dialog = rfd::FileDialog::new().set_title("Look for projects in");
            if let Some(home) = &home {
                dialog = dialog.set_directory(home);
            }
            if let Some(folder) = dialog.pick_folder() {
                projects.add_folder(folder);
            }
        }
        let error_id = Id::unique("project-settings-error");
        if let Some(error) = ui.data_mut(|data| data.get_temp::<String>(error_id)) {
            ui.label(egui::RichText::new(error).color(palette.danger));
        }
    });
    if let Some(error) = save_changed(&Host::current(), &projects, &before) {
        ui.data_mut(|data| match error {
            Some(error) => {
                data.insert_temp(Id::unique("project-settings-error"), error);
            }
            None => data.remove::<String>(Id::unique("project-settings-error")),
        });
    }
    ui.data_mut(|data| data.insert_temp(id, projects));
}

/// Saves `projects` when they differ from `before`. None when there is
/// nothing to save, else why saving failed, if it did.
fn save_changed(
    host: &Host,
    projects: &ProjectSettings,
    before: &ProjectSettings,
) -> Option<Option<String>> {
    (projects != before).then(|| {
        projects.save(host).err().map(|error| {
            format!(
                "Couldn't save: {}",
                pkgdeck_core::process::without_os_code(&error.to_string())
            )
        })
    })
}

/// What a finished worktree with uncommitted files needs before it goes:
/// one choice each, its cost said under it, the safest first.
fn worktree_protection(ui: &mut Ui, projects: &mut ProjectSettings) {
    let palette = Palette::current(ui.ctx());
    ui.add_space(4.0);
    ui.label(
        egui::RichText::new("Worktrees with uncommitted files")
            .font(theme::font(14.5))
            .color(palette.ink),
    );
    for choice in WorktreeProtection::ALL {
        let risky = choice != WorktreeProtection::AnyLocalFiles;
        if radio(
            ui,
            choice == projects.worktree_protection,
            choice.name(),
            choice.description(),
            if risky {
                palette.warning
            } else {
                palette.muted
            },
        ) {
            projects.worktree_protection = choice;
        }
    }
}

/// A round choice with a line under it. True when clicked.
fn radio(ui: &mut Ui, on: bool, label: &str, hint: &str, hint_color: egui::Color32) -> bool {
    let palette = Palette::current(ui.ctx());
    let width = ui.available_width();
    let dot = 18.0;
    let text_left = dot + 10.0;
    let title = ui.painter().layout(
        label.to_owned(),
        if on {
            theme::bold(14.0)
        } else {
            theme::font(14.0)
        },
        palette.ink,
        width - text_left,
    );
    let note = ui.painter().layout(
        hint.to_owned(),
        theme::font(12.5),
        hint_color,
        width - text_left,
    );
    let height = (title.size().y + 2.0 + note.size().y).max(dot) + 8.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, label));
    // The line under it is read with it.
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_description(hint.to_owned()));
    let center = egui::pos2(
        rect.left() + dot / 2.0,
        rect.top() + 4.0 + title.size().y / 2.0,
    );
    let shown = ease(ui.ctx(), response.id.with("on"), on, FEEDBACK);
    let hover = ease(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        FEEDBACK,
    );
    ui.painter().circle_stroke(
        center,
        dot / 2.0 - 1.0,
        Stroke::new(
            1.5,
            mix(
                mix(palette.strong_line, palette.ink, hover * 0.4),
                palette.accent,
                shown,
            ),
        ),
    );
    if shown > 0.0 {
        ui.painter()
            .circle_filled(center, (dot / 2.0 - 5.0) * shown, palette.accent);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            theme::round(6),
            Stroke::new(2.0, palette.accent),
            egui::StrokeKind::Outside,
        );
    }
    let text = egui::pos2(rect.left() + text_left, rect.top() + 4.0);
    let title_height = title.size().y;
    ui.painter().galley(text, title, palette.ink);
    ui.painter()
        .galley(text + vec2(0.0, title_height + 2.0), note, hint_color);
    response.clicked() && !on
}

fn about(app: &mut App, ui: &mut Ui) {
    let palette = Palette::current(ui.ctx());
    // The tab already says what this is.
    section(ui, "", |ui| {
        ui.horizontal(|ui| {
            let (logo, _) = ui.allocate_exact_size(Vec2::splat(40.0), egui::Sense::hover());
            theme::paint_logo(ui.painter(), logo, &palette);
            ui.vertical(|ui| {
                ui.label(
                    egui::RichText::new(format!("PkgDeck {}", app.ctl.version()))
                        .font(theme::bold(16.0))
                        .color(palette.ink),
                );
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(egui::RichText::new("Made with").color(palette.muted));
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                    theme::paint_icon(ui.painter(), rect, "heart", palette.heart);
                    ui.label(egui::RichText::new("by astro").color(palette.muted));
                });
            });
            right(ui, |ui| {
                if Button::new(Look::Secondary, "GitHub")
                    .icon("external")
                    .show(ui)
                    .clicked()
                {
                    app.platform.open("https://github.com/astrovm/PkgDeck");
                }
            });
        });
    });
}

/// "⇧⌘U" on a Mac, the text as written elsewhere.
pub fn keys(text: &str) -> String {
    if !cfg!(target_os = "macos") {
        return text.to_owned();
    }
    let mut out = String::new();
    let parts: Vec<&str> = text.split('+').collect();
    let (key, modifiers) = parts.split_last().map_or(("", &[][..]), |(k, m)| (*k, m));
    for (name, symbol) in [("Alt", "⌥"), ("Shift", "⇧"), ("Ctrl", "⌘")] {
        if modifiers.contains(&name) {
            out.push_str(symbol);
        }
    }
    out.push_str(key);
    out
}

const SHORTCUTS: &[(&str, &str)] = &[
    ("Search", "Ctrl+1"),
    ("Installed", "Ctrl+2"),
    ("Updates", "Ctrl+3"),
    ("Clean", "Ctrl+4"),
    ("Settings", "Ctrl+,"),
    ("Search or filter", "Ctrl+F"),
    ("Activity", "Ctrl+J"),
    ("Focus results", "Ctrl+L"),
    ("Select result", "↑ / ↓"),
    ("Open the selected row", "Space"),
    ("Install, remove or update the selected row", "Enter"),
    ("Update selected", "Ctrl+Shift+U"),
    ("Refresh or check for updates", "Ctrl+R"),
    ("Apply a confirmation", "Ctrl+Enter"),
    ("Clear search or close details", "Esc"),
    ("Quit", "Ctrl+Q"),
];

fn shortcuts(ui: &mut Ui) {
    let palette = Palette::current(ui.ctx());
    section(ui, "Keyboard shortcuts", |ui| {
        let all = SHORTCUTS;
        let columns = if ui.available_width() >= 620.0 { 2 } else { 1 };
        let per = all.len().div_ceil(columns);
        ui.columns(columns, |cols| {
            for (col, chunk) in cols.iter_mut().zip(all.chunks(per)) {
                for (label, key) in chunk {
                    col.horizontal(|ui| {
                        ui.label(egui::RichText::new(*label).color(palette.ink));
                        right(ui, |ui| {
                            egui::Frame::new()
                                .fill(palette.canvas)
                                .stroke(Stroke::new(1.0, palette.line))
                                .corner_radius(theme::round(6))
                                .inner_margin(egui::Margin::symmetric(7, 2))
                                .show(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new(keys(key))
                                            .font(theme::mono(12.0))
                                            .color(palette.muted),
                                    );
                                });
                        });
                    });
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worktree_protection_offers_every_choice_and_says_what_each_loses() {
        use egui_kittest::{
            kittest::{NodeT, Queryable},
            Harness,
        };
        let mut harness = Harness::builder()
            .with_size(vec2(760.0, 320.0))
            .build_ui_state(
                |ui, (ready, projects)| {
                    if !*ready {
                        crate::setup(ui.ctx(), Path::new("/"), None);
                        *ready = true;
                        return;
                    }
                    worktree_protection(ui, projects);
                },
                (false, ProjectSettings::default()),
            );
        harness.run_steps(4);
        // Every choice and its cost show at once, the safest chosen.
        for choice in WorktreeProtection::ALL {
            let node =
                harness.get_by_role_and_label(egui::accesskit::Role::RadioButton, choice.name());
            assert_eq!(
                node.accesskit_node().description(),
                Some(choice.description().to_owned())
            );
        }
        assert_eq!(
            harness.state().1.worktree_protection,
            WorktreeProtection::AnyLocalFiles
        );
        for choice in [
            WorktreeProtection::UncommittedChanges,
            WorktreeProtection::EditedTrackedFiles,
            WorktreeProtection::AnyLocalFiles,
        ] {
            harness
                .get_by_role_and_label(egui::accesskit::Role::RadioButton, choice.name())
                .click();
            harness.run_steps(3);
            assert_eq!(harness.state().1.worktree_protection, choice);
        }
    }

    #[test]
    fn sources_leave_out_managers_that_only_clean() {
        let catalog: Vec<model::Source> = serde_json::from_value(serde_json::json!([
            {"source":"apt", "available":true, "capabilities":["clean","upgrade"]},
            {"source":"projects", "available":true, "capabilities":["clean"]},
            {"source":"dev-caches", "available":true, "capabilities":["clean"]}
        ]))
        .unwrap();
        assert_eq!(
            shown_sources(&catalog)
                .iter()
                .map(|source| source.source.as_str())
                .collect::<Vec<_>>(),
            ["apt"]
        );
    }

    #[test]
    fn project_waits_have_fine_stops_and_read_naturally() {
        assert_eq!(PROJECT_HOURS[model::nearest(&PROJECT_HOURS, 168)], 168);
        // A typed wait shows on the nearest stop.
        assert_eq!(PROJECT_HOURS[model::nearest(&PROJECT_HOURS, 200)], 168);
        assert_eq!(PROJECT_HOURS[model::nearest(&PROJECT_HOURS, 0)], 6);
        assert_eq!(PROJECT_HOURS[model::nearest(&PROJECT_HOURS, 99_999)], 8760);
        assert!(PROJECT_HOURS.windows(2).all(|pair| pair[0] < pair[1]));
        let said: Vec<_> = PROJECT_HOURS
            .iter()
            .map(|hours| model::minutes_text(hours * 60))
            .collect();
        assert_eq!(
            said,
            [
                "6 hours", "12 hours", "1 day", "2 days", "3 days", "4 days", "5 days", "6 days",
                "1 week", "2 weeks", "3 weeks", "1 month", "2 months", "3 months", "4 months",
                "5 months", "6 months", "9 months", "1 year"
            ]
        );
        assert!(PROJECT_RANGE.contains(&PROJECT_HOURS[0]));
        assert!(PROJECT_RANGE.contains(&PROJECT_HOURS[PROJECT_HOURS.len() - 1]));
        // The unit follows the value, unless one was picked that fits it.
        assert_eq!(duration_unit(&HOUR_UNITS, 36, None), 0);
        assert_eq!(duration_unit(&HOUR_UNITS, 48, None), 1);
        assert_eq!(duration_unit(&HOUR_UNITS, 336, None), 2);
        assert_eq!(duration_unit(&HOUR_UNITS, 336, Some(1)), 1);
        assert_eq!(duration_unit(&HOUR_UNITS, 36, Some(1)), 0);
        assert_eq!(duration_unit(&HOUR_UNITS, 36, Some(9)), 0);
        assert_eq!(duration_unit(&MINUTE_UNITS, 90, None), 0);
    }

    /// The Old after control on its own, with the hours it holds.
    /// The third value counts the frames it reported a change on.
    fn old_after(hours: u32) -> egui_kittest::Harness<'static, (bool, u32, usize)> {
        egui_kittest::Harness::builder()
            .with_size(vec2(320.0, 120.0))
            .build_ui_state(
                |ui, (ready, hours, changes): &mut (bool, u32, usize)| {
                    if !*ready {
                        crate::setup(ui.ctx(), Path::new("/"), None);
                        *ready = true;
                        return;
                    }
                    if duration(
                        ui,
                        Id::unique("old-after"),
                        hours,
                        &PROJECT_HOURS,
                        &HOUR_UNITS,
                        PROJECT_RANGE,
                        true,
                        "Old after",
                    ) {
                        *changes += 1;
                    }
                },
                (false, hours, 0),
            )
    }

    #[test]
    fn a_time_can_be_typed_counted_in_another_unit_or_picked_on_the_slider() {
        use egui::Key;
        use egui_kittest::kittest::Queryable;
        let mut harness = old_after(168);
        harness.run_steps(4);
        // A week reads as 1 of Weeks.
        let field = harness.get_by_label("Old after, number");
        assert_eq!(field.value().as_deref(), Some("1"));
        // 1 in Days is a day.
        harness.get_by_label("Days").click();
        harness.run_steps(2);
        assert_eq!(harness.state().1, 24);
        // Typed: 36 Hours.
        harness.get_by_label("Hours").click();
        harness.run_steps(2);
        assert_eq!(harness.state().1, 1);
        harness.get_by_label("Old after, number").focus();
        harness.run();
        harness.key_press(Key::Backspace);
        harness.get_by_label("Old after, number").type_text("36");
        harness.run_steps(2);
        assert_eq!(harness.state().1, 36);
        // Each digit counts as it's typed; nothing, or zero, doesn't.
        harness.key_press(Key::Backspace);
        harness.run_steps(2);
        assert_eq!(harness.state().1, 3);
        harness.key_press(Key::Backspace);
        harness.run_steps(2);
        harness.get_by_label("Old after, number").type_text("0");
        harness.run_steps(2);
        assert_eq!(harness.state().1, 3);
        // The number stays, counted in the new unit: 3 weeks.
        harness.get_by_label("Weeks").click();
        harness.run_steps(2);
        assert_eq!(harness.state().1, 504);
        // More than five years isn't taken.
        harness.get_by_label("Old after, number").focus();
        harness.run();
        harness.key_press(Key::Backspace);
        harness.get_by_label("Old after, number").type_text("999");
        harness.run_steps(2);
        assert_eq!(harness.state().1, 504);
        // The slider moves by its stops, from the one nearest.
        let slider = harness.get_by_label("Old after, slider");
        slider.focus();
        harness.run();
        harness.key_press(Key::ArrowRight);
        harness.run_steps(2);
        assert_eq!(harness.state().1, 720);
        harness.key_press(Key::End);
        harness.run_steps(2);
        assert_eq!(harness.state().1, 8760);
        harness.key_press(Key::Home);
        harness.run_steps(2);
        assert_eq!(harness.state().1, 6);
        harness.key_press(Key::ArrowLeft);
        harness.run_steps(2);
        assert_eq!(harness.state().1, 6);
    }

    #[test]
    fn a_count_typed_in_weeks_is_that_many_weeks_and_one_change() {
        use egui_kittest::kittest::Queryable;
        let mut harness = old_after(168);
        harness.run_steps(4);
        // Drawn alone, it changes nothing.
        assert_eq!(harness.state().2, 0);
        harness.get_by_label("Old after, number").focus();
        harness.run();
        harness.key_press(egui::Key::Backspace);
        harness.get_by_label("Old after, number").type_text("2");
        harness.run_steps(2);
        assert_eq!(harness.state().1, 336);
        assert_eq!(harness.state().2, 1);
    }

    #[test]
    fn a_long_style_name_shrinks_to_its_card_and_a_short_one_keeps_its_size() {
        theme::painted(|ui| {
            let max = PREVIEW.x + PREVIEW_GAP;
            let ink = egui::Color32::WHITE;
            for style in Style::ALL {
                let name = fitted(ui.painter(), style.name(), theme::bold(13.0), ink, max);
                assert!(name.size().x <= max, "{style:?}");
            }
            let short = fitted(ui.painter(), "Modern", theme::bold(13.0), ink, max);
            let plain = ui
                .painter()
                .layout_no_wrap("Modern".into(), theme::bold(13.0), ink);
            assert_eq!(short.size(), plain.size());
            // One that is far too wide for the card comes out smaller.
            let text = "Mac OS X Tiger and Panther";
            let wide = fitted(ui.painter(), text, theme::bold(13.0), ink, max);
            let full = ui
                .painter()
                .layout_no_wrap(text.into(), theme::bold(13.0), ink);
            assert!(full.size().x > max);
            assert!(wide.size().x <= max && wide.size().y < full.size().y);
        });
    }

    #[test]
    fn folders_are_shown_from_the_home() {
        let home = Path::new("/home/me");
        assert_eq!(shown_folder(home, Some(home)), "~");
        assert_eq!(
            shown_folder(Path::new("/home/me/code"), Some(home)),
            "~/code"
        );
        assert_eq!(
            shown_folder(Path::new("/srv/code"), Some(home)),
            "/srv/code"
        );
        assert_eq!(
            shown_folder(Path::new("/home/meg"), Some(home)),
            "/home/meg"
        );
        assert_eq!(
            shown_folder(Path::new("/home/me/code"), None),
            "/home/me/code"
        );
    }

    fn app() -> App {
        let (store, mut settings) = crate::settings::Store::open(None, None);
        // macOS makes the menu bar icon only for a running NSApplication,
        // which tests don't have.
        settings.tray_icon = crate::settings::TrayIcon::Never;
        App::with_controller(
            pkgdeck_app::controller::ffi::create_synthetic_controller(|_, _, _, _| {
                Ok(pkgdeck_core::engine::Engine::default())
            }),
            settings,
            store,
            crate::platform::Platform::start(|| {}),
            crate::app::Launch::default(),
        )
    }

    fn sources(json: serde_json::Value) -> Vec<model::Source> {
        serde_json::from_value(json).unwrap()
    }

    fn draw(app: App, show: fn(&mut App, &mut Ui)) -> egui_kittest::Harness<'static, (bool, App)> {
        let mut harness = egui_kittest::Harness::builder()
            .with_size(vec2(760.0, 900.0))
            .build_ui_state(
                move |ui, (ready, app): &mut (bool, App)| {
                    if !*ready {
                        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
                        crate::setup(ui.ctx(), &root, None);
                        *ready = true;
                        return;
                    }
                    show(app, ui);
                },
                (false, app),
            );
        harness.run_steps(4);
        harness
    }

    #[test]
    fn background_checks_off_also_stop_starting_at_login() {
        let folder = std::env::temp_dir().join(format!("pkgdeck-autostart-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("pkgdeck.desktop");
        std::fs::write(&file, "[Desktop Entry]\n").unwrap();
        let mut on = app();
        on.c().use_autostart_path(file.clone());
        on.settings.background_mode = true;
        on.settings.autostart = true;
        assert!(set_background(&mut on, false));
        assert!(!on.settings.background_mode);
        assert!(!on.settings.autostart);
        assert!(!file.exists());
        // Turning them on leaves starting at login as it was.
        on.settings.autostart = true;
        assert!(set_background(&mut on, true));
        assert!(on.settings.background_mode && on.settings.autostart);
        std::fs::remove_dir_all(&folder).unwrap();
        // Starting at login that can't be undone keeps the checks on.
        let mut stuck = app();
        stuck.settings.background_mode = true;
        stuck.settings.autostart = true;
        assert!(!set_background(&mut stuck, false));
        assert!(stuck.settings.background_mode && stuck.settings.autostart);
    }

    #[test]
    fn skip_the_password_stays_to_turn_off_once_automatic_updates_are() {
        use egui_kittest::kittest::Queryable;
        for (auto_update, approved, shown) in [
            (true, false, true),
            (false, true, true),
            (false, false, false),
        ] {
            let mut app = app();
            app.settings.auto_update = auto_update;
            if approved {
                app.settings.system_approval = "fixture".into();
            }
            let harness = draw(app, automatic_updates);
            assert_eq!(
                harness
                    .query_by_role_and_label(egui::accesskit::Role::CheckBox, "Skip the password")
                    .is_some(),
                shown,
                "{auto_update} {approved}"
            );
        }
    }

    #[test]
    fn only_found_turned_on_sources_that_update_and_can_wait_are_listed_by_name() {
        let catalog = sources(serde_json::json!([
            {"source":"snap", "available":true, "capabilities":["upgrade"]},
            {"source":"flatpak", "available":true, "capabilities":["upgrade"]},
            {"source":"apt", "available":true, "capabilities":["upgrade"]},
            {"source":"npm", "available":true, "capabilities":["clean"]},
            {"source":"pip", "available":true, "capabilities":["upgrade"]},
            {"source":"brew", "available":false, "capabilities":["upgrade"]}
        ]));
        let enabled = ["snap", "flatpak", "apt", "npm", "brew"]
            .map(String::from)
            .into();
        assert_eq!(waiting_sources(&catalog, &enabled), ["flatpak", "snap"]);
    }

    #[test]
    fn each_source_that_can_wait_has_its_own_switch() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let mut waits = app();
        waits.catalog = sources(serde_json::json!([
            {"source":"flatpak", "available":true, "capabilities":["upgrade"]}
        ]));
        waits.release_wait.enabled = true;
        let mut harness = draw(waits, new_releases);
        assert!(harness.query_by_label("Wait for").is_some());
        let toggled = |harness: &egui_kittest::Harness<'_, (bool, App)>| {
            harness
                .get_by_role_and_label(egui::accesskit::Role::CheckBox, "Flatpak")
                .accesskit_node()
                .toggled()
        };
        assert_eq!(toggled(&harness), Some(egui::accesskit::Toggled::True));
        harness
            .get_by_role_and_label(egui::accesskit::Role::CheckBox, "Flatpak")
            .click();
        harness.run_steps(2);
        assert_eq!(harness.state().1.release_wait.skipped, ["flatpak"]);
        assert_eq!(toggled(&harness), Some(egui::accesskit::Toggled::False));
        harness
            .get_by_role_and_label(egui::accesskit::Role::CheckBox, "Flatpak")
            .click();
        harness.run_steps(2);
        assert!(harness.state().1.release_wait.skipped.is_empty());
        // Nothing that can wait: no list to head.
        let mut none = app();
        none.catalog = sources(serde_json::json!([
            {"source":"apt", "available":true, "capabilities":["upgrade"]}
        ]));
        none.release_wait.enabled = true;
        assert!(draw(none, new_releases)
            .query_by_label("Wait for")
            .is_none());
    }

    #[test]
    fn a_test_notification_needs_background_checks() {
        use egui_kittest::kittest::{NodeT, Queryable};
        for background in [false, true] {
            let mut app = app();
            app.settings.background_mode = background;
            let available = app.platform.notifications_available();
            let harness = draw(app, notifications);
            let enabled = !harness
                .get_by_label("Test notification")
                .accesskit_node()
                .is_disabled();
            assert_eq!(enabled, background && available, "{background}");
        }
    }

    #[test]
    fn project_settings_are_saved_only_when_changed_and_say_why_not() {
        use pkgdeck_core::host::Runtime;
        use std::collections::BTreeMap;
        let config = std::env::temp_dir().join(format!("pkgdeck-clean-{}", std::process::id()));
        let host = Host::new(
            Runtime::Native,
            BTreeMap::from([("XDG_CONFIG_HOME".into(), config.clone().into_os_string())]),
        );
        let before = ProjectSettings::default();
        assert_eq!(save_changed(&host, &before, &before), None);
        assert!(!config.exists());
        let mut changed = before.clone();
        changed.hours += 24;
        assert_eq!(save_changed(&host, &changed, &before), Some(None));
        assert_eq!(ProjectSettings::load(&host), changed);
        std::fs::remove_dir_all(&config).unwrap();
        // Without a home there is nowhere to keep them.
        let homeless = Host::new(Runtime::Native, BTreeMap::new());
        assert_eq!(
            save_changed(&homeless, &changed, &before),
            Some(Some("Couldn't save: no home folder".into()))
        );
    }

    #[test]
    fn a_choice_wraps_its_words_inside_its_row() {
        use egui_kittest::kittest::Queryable;
        let label = "A choice named with enough words to need a second line";
        let hint = "And a line under it that is long enough to wrap more than once here";
        let mut harness = egui_kittest::Harness::builder()
            .with_size(vec2(220.0, 240.0))
            .build_ui_state(
                move |ui, ready: &mut bool| {
                    if !*ready {
                        crate::setup(ui.ctx(), Path::new("/"), None);
                        *ready = true;
                        return;
                    }
                    radio(ui, false, label, hint, egui::Color32::GRAY);
                },
                false,
            );
        harness.run_steps(2);
        let row = harness.get_by_label(label).rect();
        let texts: Vec<_> = crate::ui::scene::shapes(&harness)
            .into_iter()
            .filter_map(|shape| match shape {
                egui::Shape::Text(text) => Some(text),
                _ => None,
            })
            .collect();
        assert_eq!(texts.len(), 2);
        for text in texts {
            assert!(text.galley.rows.len() > 1, "{}", text.galley.text());
            let right = text.visual_bounding_rect().right();
            assert!(right <= row.right() + 0.5, "{right} {row:?}");
        }
    }

    /// A setting row in a window `width` wide, with a long title, a hint,
    /// a 40 by 24 control and a label after it. The state keeps where the
    /// row started.
    fn row_in(width: f32) -> egui_kittest::Harness<'static, (bool, egui::Rect)> {
        let mut harness = egui_kittest::Harness::builder()
            .with_size(vec2(width, 400.0))
            .build_ui_state(
                |ui, (ready, start): &mut (bool, egui::Rect)| {
                    if !*ready {
                        crate::setup(ui.ctx(), Path::new("/"), None);
                        *ready = true;
                        return;
                    }
                    *start = ui.available_rect_before_wrap();
                    setting_row(ui, &"ab ".repeat(60), "A hint", vec2(40.0, 24.0), |ui| {
                        let (_, go) = ui.allocate_exact_size(ui.available_size(), Sense::click());
                        go.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, true, "Go")
                        });
                    });
                    ui.label("After");
                },
                (false, egui::Rect::NOTHING),
            );
        harness.run_steps(2);
        harness
    }

    #[test]
    fn a_setting_row_puts_its_control_beside_the_text_with_room_else_under() {
        use egui_kittest::kittest::Queryable;
        let near = |a: f32, b: f32| (a - b).abs() < 0.01;
        let title = "ab ".repeat(60);
        // Wide: the control on the right, centred on the text, which wraps
        // in what's left beside it.
        let wide = row_in(480.0);
        let start = wide.state().1;
        let (text, hint, go, after) = (
            wide.get_by_label(&title).rect(),
            wide.get_by_label("A hint").rect(),
            wide.get_by_label("Go").rect(),
            wide.get_by_label("After").rect(),
        );
        assert!(start.width() - 60.0 >= 200.0, "{start:?}");
        assert!(text.height() > 30.0, "{text:?}");
        assert!(near(text.top(), start.top()) && near(text.left(), start.left()));
        assert!(
            text.right() <= start.right() - 60.0 + 0.5,
            "{text:?} {start:?}"
        );
        assert!(near(hint.top() - text.bottom(), 2.0), "{hint:?} {text:?}");
        assert_eq!(go.size(), vec2(40.0, 24.0));
        assert!(near(go.right(), start.right()), "{go:?} {start:?}");
        assert!(
            near(go.center().y, (text.top() + hint.bottom()) / 2.0),
            "{go:?}"
        );
        // The next item starts under the text, not under the control.
        let below = after.top() - hint.bottom();
        assert!(below > 14.0, "{after:?} {hint:?}");
        // Narrow: under the text, which takes the whole width.
        let narrow = row_in(240.0);
        let start = narrow.state().1;
        let (text, hint, go, after) = (
            narrow.get_by_label(&title).rect(),
            narrow.get_by_label("A hint").rect(),
            narrow.get_by_label("Go").rect(),
            narrow.get_by_label("After").rect(),
        );
        assert!(start.width() - 60.0 < 200.0, "{start:?}");
        assert!(
            text.right() > start.right() - 60.0 + 0.5,
            "{text:?} {start:?}"
        );
        assert!(text.right() <= start.right() + 0.5, "{text:?} {start:?}");
        assert!(near(text.top(), start.top()));
        assert!(near(hint.top() - text.bottom(), 2.0));
        assert_eq!(go.size(), vec2(40.0, 24.0));
        assert!(
            near(go.left(), start.left()) && near(go.top(), hint.bottom() + 8.0),
            "{go:?}"
        );
        assert!(near(after.top() - go.bottom(), below), "{after:?} {go:?}");
    }

    #[test]
    fn shortcuts_take_two_columns_from_620_points() {
        use egui_kittest::kittest::Queryable;
        let first = SHORTCUTS[0].0;
        let second = SHORTCUTS[SHORTCUTS.len().div_ceil(2)].0;
        for (width, columns) in [(760.0, 2), (560.0, 1)] {
            let mut harness = egui_kittest::Harness::builder()
                .with_size(vec2(width, 900.0))
                .build_ui_state(
                    |ui, ready: &mut bool| {
                        if !*ready {
                            crate::setup(ui.ctx(), Path::new("/"), None);
                            *ready = true;
                            return;
                        }
                        shortcuts(ui);
                    },
                    false,
                );
            harness.run_steps(2);
            let (a, b) = (
                harness.get_by_label(first).rect(),
                harness.get_by_label(second).rect(),
            );
            assert_eq!(if a.top() == b.top() { 2 } else { 1 }, columns, "{width}");
        }
    }

    #[test]
    fn as_many_fit_in_a_line_as_have_room() {
        // Six 26 point dots 8 apart are 196 points wide.
        assert_eq!(fitting(196.0, 26.0, 8.0, 10), 6);
        assert_eq!(fitting(195.9, 26.0, 8.0, 10), 5);
        assert_eq!(fitting(1000.0, 26.0, 8.0, 10), 10);
        assert_eq!(fitting(10.0, 26.0, 8.0, 10), 1);
    }

    #[test]
    fn accent_dots_fill_lines_of_the_given_count_and_take_their_room() {
        use egui_kittest::kittest::Queryable;
        type State = (bool, egui::Pos2, Vec2);
        let near = |a: egui::Pos2, b: egui::Pos2| (a - b).length() < 0.01;
        // Ten accents and the custom one: three lines of four, or two of ten.
        for (columns, custom, lines) in [(4, vec2(68.0, 68.0), 3.0), (10, vec2(0.0, 34.0), 2.0)] {
            let mut harness = egui_kittest::Harness::builder()
                .with_size(vec2(600.0, 400.0))
                .build_ui_state(
                    move |ui, (ready, origin, gap): &mut State| {
                        if !*ready {
                            crate::setup(ui.ctx(), Path::new("/"), None);
                            *ready = true;
                            return;
                        }
                        *origin = ui.cursor().min;
                        *gap = ui.spacing().item_spacing;
                        let mut settings = crate::settings::Settings::default();
                        ui.horizontal_top(|ui| {
                            swatches(ui, &mut settings, columns);
                            ui.label("beside");
                        });
                        ui.label("below");
                    },
                    (false, egui::Pos2::ZERO, Vec2::ZERO),
                );
            harness.run_steps(2);
            let (_, origin, gap) = *harness.state();
            // A dot is 26 points, 8 apart, in a line 34 high.
            let dot = |label: &str| harness.get_by_label(label).rect();
            for (label, at) in [
                (Accent::ALL[0].name(), vec2(0.0, 0.0)),
                (Accent::ALL[1].name(), vec2(34.0, 0.0)),
                (
                    Accent::ALL[4].name(),
                    if columns == 4 {
                        vec2(0.0, 34.0)
                    } else {
                        vec2(136.0, 0.0)
                    },
                ),
                ("Custom accent", custom),
            ] {
                let rect = dot(label);
                assert!(
                    near(rect.min, origin + at + vec2(0.0, 4.0)),
                    "{columns} {label} {rect:?}"
                );
                assert_eq!(rect.size(), Vec2::splat(26.0), "{label}");
            }
            let width = columns as f32 * 34.0 - 8.0;
            let beside = harness.get_by_label("beside").rect();
            let below = harness.get_by_label("below").rect();
            assert!(
                (beside.left() - (origin.x + width + gap.x)).abs() < 0.01,
                "{columns} {beside:?}"
            );
            assert!(
                (below.top() - (origin.y + lines * 34.0 + gap.y)).abs() < 0.01,
                "{columns} {below:?}"
            );
        }
    }

    #[test]
    fn each_accent_dot_has_its_colour_and_only_the_chosen_one_is_ringed() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let chosen = Accent::ALL[2];
        let mut app = app();
        app.settings.accent = chosen;
        let harness = draw(app, colours);
        let dark = Palette::current(&harness.ctx).dark;
        let shade = |accent| {
            Palette::of(
                theme::Scheme {
                    accent,
                    ..Default::default()
                },
                dark,
            )
            .accent
        };
        let circles: Vec<_> = crate::ui::scene::shapes(&harness)
            .into_iter()
            .filter_map(|shape| match shape {
                egui::Shape::Circle(circle) => Some(circle),
                _ => None,
            })
            .collect();
        for accent in Accent::ALL {
            let node = harness.get_by_label(accent.name());
            let toggled = if accent == chosen {
                egui::accesskit::Toggled::True
            } else {
                egui::accesskit::Toggled::False
            };
            assert_eq!(node.accesskit_node().toggled(), Some(toggled), "{accent:?}");
            let center = node.rect().center();
            let here: Vec<_> = circles
                .iter()
                .filter(|circle| (circle.center - center).length() < 0.01)
                .collect();
            assert!(
                here.iter().any(|circle| circle.fill == shade(accent)),
                "{accent:?} {here:?}"
            );
            let rings: Vec<_> = here
                .iter()
                .filter(|circle| circle.stroke.width > 0.0)
                .collect();
            if accent == chosen {
                assert!(
                    rings.len() == 1 && rings[0].stroke.color == shade(accent),
                    "{rings:?}"
                );
            } else {
                assert!(rings.is_empty(), "{accent:?} {rings:?}");
            }
        }
    }

    /// Draws `show` in a 600 point window and returns the harness.
    fn draw_ui(show: impl FnMut(&mut Ui) + 'static) -> egui_kittest::Harness<'static, bool> {
        let mut show = show;
        let mut harness = egui_kittest::Harness::builder()
            .with_size(vec2(600.0, 300.0))
            .build_ui_state(
                move |ui, ready: &mut bool| {
                    if !*ready {
                        crate::setup(ui.ctx(), Path::new("/"), None);
                        *ready = true;
                        return;
                    }
                    show(ui);
                },
                false,
            );
        harness.run_steps(2);
        harness
    }

    #[test]
    fn choices_share_their_room_up_to_84_points_each() {
        use egui_kittest::kittest::Queryable;
        for (room, each) in [(150.0, 50.0), (600.0, 84.0)] {
            let harness = draw_ui(move |ui| {
                ui.allocate_ui(vec2(room, 40.0), |ui| {
                    segmented(ui, Id::unique("choices"), &["One", "Two", "Three"], 0);
                });
            });
            let (one, two) = (
                harness.get_by_label("One").rect(),
                harness.get_by_label("Two").rect(),
            );
            assert!((one.width() - each).abs() < 0.01, "{room} {one:?}");
            assert!((two.left() - one.right()).abs() < 0.01, "{room} {two:?}");
        }
    }

    #[test]
    fn choices_sized_to_their_labels_fit_and_the_chosen_one_is_marked() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let long = "Every single time anything changes";
        let mut full = 0.0;
        for room in [10_000.0, 220.0] {
            let harness = draw_ui(move |ui| {
                let labels = ["Off", long];
                let widths = label_widths(ui, &labels, room);
                segmented_sized(ui, Id::unique("choices"), &labels, 1, &widths);
            });
            let palette = Palette::current(&harness.ctx);
            let shapes = crate::ui::scene::shapes(&harness);
            let text = |label: &str| {
                shapes
                    .iter()
                    .find_map(|shape| match shape {
                        egui::Shape::Text(text) if text.galley.text() == label => {
                            Some(text.clone())
                        }
                        _ => None,
                    })
                    .unwrap()
            };
            let (off, chosen) = (harness.get_by_label("Off"), harness.get_by_label(long));
            assert_eq!(
                off.accesskit_node().toggled(),
                Some(egui::accesskit::Toggled::False)
            );
            assert_eq!(
                chosen.accesskit_node().toggled(),
                Some(egui::accesskit::Toggled::True)
            );
            let (off, chosen) = (off.rect(), chosen.rect());
            let (off_text, long_text) = (text("Off"), text(long));
            let place = |text: &egui::epaint::TextShape| {
                egui::Rect::from_min_size(text.pos, text.galley.size())
            };
            for (cell, text) in [(off, &off_text), (chosen, &long_text)] {
                assert!(
                    (place(text).center() - cell.center()).length() < 0.01,
                    "{room} {cell:?}"
                );
            }
            let format =
                |text: &egui::epaint::TextShape| text.galley.job.sections[0].format.clone();
            assert_eq!(format(&off_text).color, palette.muted);
            assert_eq!(format(&off_text).font_id, theme::font(13.5));
            assert_ne!(format(&long_text).color, palette.muted);
            assert_eq!(format(&long_text).font_id.family, theme::bold(13.5).family);
            // The chosen one has the knob, just inside it.
            let knob = chosen.shrink(3.0);
            assert!(
                shapes
                    .iter()
                    .any(|shape| matches!(shape, egui::Shape::Rect(rect)
                    if (rect.rect.min - knob.min).length() < 0.01
                        && (rect.rect.max - knob.max).length() < 0.01)),
                "{room} {knob:?}"
            );
            if room > 1000.0 {
                // Room for all: the short one is 84 points, the long one
                // its words with 16 points each side.
                assert!((off.width() - 84.0).abs() < 0.01, "{off:?}");
                assert_eq!(format(&long_text).font_id, theme::bold(13.5));
                assert!(
                    (chosen.width() - place(&long_text).width() - 32.0).abs() < 0.01,
                    "{chosen:?}"
                );
                full = chosen.width();
            } else {
                // Too little room: both shrink alike to fill it, and the
                // long words shrink to stay 5 points inside each side.
                assert!(
                    (off.width() + chosen.width() - room).abs() < 0.01,
                    "{off:?} {chosen:?}"
                );
                assert!(
                    (off.width() / chosen.width() - 84.0 / full).abs() < 0.001,
                    "{off:?} {chosen:?}"
                );
                assert!(
                    place(&long_text).width() <= chosen.width() - 10.0 + 0.01,
                    "{chosen:?}"
                );
                assert!(format(&long_text).font_id.size < 13.5);
            }
        }
    }

    #[test]
    fn the_password_switch_shows_whether_it_is_skipped_and_why_it_failed() {
        use egui_kittest::kittest::{NodeT, Queryable};
        for (approval, error) in [("", ""), ("pkgdeck-approval", "Couldn't skip the password")] {
            let mut app = app();
            app.settings.system_approval = approval.into();
            app.c().set_approval_error(error.into());
            let harness = draw(app, |app, ui| password_row(app, ui, true));
            let toggled = harness
                .get_by_role_and_label(egui::accesskit::Role::CheckBox, "Skip the password")
                .accesskit_node()
                .toggled();
            let on = if approval.is_empty() {
                egui::accesskit::Toggled::False
            } else {
                egui::accesskit::Toggled::True
            };
            assert_eq!(toggled, Some(on), "{approval}");
            // A label shows the error, and nothing shows without one.
            let labels = harness
                .root()
                .children_recursive()
                .filter(|node| node.accesskit_node().role() == egui::accesskit::Role::Label)
                .count();
            assert_eq!(labels, if error.is_empty() { 2 } else { 3 }, "{error}");
            if !error.is_empty() {
                assert!(harness.query_by_label(error).is_some());
            }
        }
    }

    #[test]
    fn start_at_login_needs_background_checks_and_stays_off_when_it_fails() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let switch = |harness: &egui_kittest::Harness<'_, (bool, App)>| {
            harness
                .get_by_role_and_label(egui::accesskit::Role::CheckBox, "Start at login")
                .accesskit_node()
                .is_disabled()
        };
        let mut off = app();
        off.settings.background_mode = false;
        let harness = draw(off, login_row);
        assert!(switch(&harness));
        assert!(harness.query_by_label(NEEDS_BACKGROUND).is_some());
        let folder = std::env::temp_dir().join(format!("pkgdeck-login-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // A file where its folder should be: writing the entry fails.
        let blocked = folder.join("blocked");
        std::fs::write(&blocked, "").unwrap();
        for (path, works) in [
            (blocked.join("pkgdeck.desktop"), false),
            (folder.join("pkgdeck.desktop"), true),
        ] {
            let mut on = app();
            on.settings.background_mode = true;
            on.settings.autostart = false;
            on.c().use_autostart_path(path.clone());
            let mut harness = draw(on, login_row);
            assert!(!switch(&harness));
            assert!(harness.query_by_label(NEEDS_BACKGROUND).is_none());
            harness
                .get_by_role_and_label(egui::accesskit::Role::CheckBox, "Start at login")
                .click();
            harness.run_steps(2);
            assert_eq!(harness.state().1.settings.autostart, works, "{path:?}");
            assert_eq!(path.exists(), works, "{path:?}");
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_tray_hint_asks_for_background_checks_first() {
        use egui_kittest::kittest::{NodeT, Queryable};
        for background in [false, true] {
            let mut app = app();
            app.settings.background_mode = background;
            app.settings.tray_icon = crate::settings::TrayIcon::Never;
            let harness = draw(app, tray_row);
            assert_eq!(
                harness.query_by_label(NEEDS_BACKGROUND).is_some(),
                !background
            );
            let never = harness.root().children_recursive().any(|node| {
                node.accesskit_node()
                    .value()
                    .is_some_and(|label| label.starts_with("Open PkgDeck from your apps"))
            });
            assert_eq!(never, background);
        }
    }

    #[test]
    fn automatic_updates_list_found_turned_on_sources_that_update_by_name() {
        let catalog = sources(serde_json::json!([
            {"source":"snap", "available":true, "capabilities":["upgrade"]},
            {"source":"flatpak", "available":true, "capabilities":["upgrade"]},
            {"source":"npm", "available":true, "capabilities":["clean"]},
            {"source":"brew", "available":false, "capabilities":["upgrade"]},
            {"source":"pip", "available":true, "capabilities":["upgrade"]}
        ]));
        let enabled = ["snap", "flatpak", "npm", "brew"].map(String::from).into();
        assert_eq!(automatic_sources(&catalog, &enabled), ["flatpak", "snap"]);
    }

    #[test]
    fn each_source_installs_automatically_by_its_switch_and_system_ones_need_the_password_skipped()
    {
        use egui_kittest::kittest::{NodeT, Queryable};
        type Harness = egui_kittest::Harness<'static, (bool, App)>;
        let catalog = || {
            sources(serde_json::json!([
                {"source":"apt", "available":true, "capabilities":["upgrade"]},
                {"source":"npm", "available":true, "capabilities":["upgrade"]}
            ]))
        };
        let (apt, npm) = (model::source_name("apt"), model::source_name("npm"));
        let switch = |harness: &Harness, name: &str| {
            let node = harness.get_by_role_and_label(egui::accesskit::Role::CheckBox, name);
            let node = node.accesskit_node();
            (
                !node.is_disabled(),
                node.toggled() == Some(egui::accesskit::Toggled::True),
            )
        };
        for approved in [false, true] {
            let mut each = app();
            each.catalog = catalog();
            each.settings.auto_update = true;
            if approved {
                each.settings.system_approval = "fixture".into();
            }
            let harness = draw(each, install_from);
            assert!(harness.query_by_label("Install from").is_some());
            // A system manager can't until the password is skipped, and
            // shows off meanwhile.
            assert_eq!(switch(&harness, apt), (approved, approved), "{approved}");
            assert_eq!(switch(&harness, npm), (true, true), "{approved}");
            assert_eq!(
                harness.query_by_label("Needs Skip the password").is_some(),
                !approved
            );
        }
        // Turning one off leaves it for updating by hand.
        let mut by_hand = app();
        by_hand.catalog = catalog();
        by_hand.settings.auto_update = true;
        let mut harness = draw(by_hand, install_from);
        harness
            .get_by_role_and_label(egui::accesskit::Role::CheckBox, npm)
            .click();
        harness.run_steps(2);
        assert_eq!(harness.state().1.settings.manual_sources, ["npm"]);
        assert_eq!(switch(&harness, npm), (true, false));
        // Nothing to install from: no list.
        let mut none = app();
        none.catalog = sources(serde_json::json!([
            {"source":"npm", "available":true, "capabilities":["clean"]}
        ]));
        assert!(draw(none, install_from)
            .query_by_label("Install from")
            .is_none());
    }

    #[test]
    fn roundness_names_square_and_the_default() {
        use egui_kittest::kittest::Queryable;
        for (roundness, hint) in [(0.0, "Square"), (1.0, "Default"), (0.5, "50%")] {
            let mut app = app();
            app.settings.style = crate::settings::Style::Modern;
            app.settings.roundness = roundness;
            let harness = draw(app, layout);
            assert!(harness.query_by_label(hint).is_some(), "{hint}");
        }
    }

    #[test]
    fn the_custom_accent_is_chosen_only_when_it_is_the_accent() {
        use egui_kittest::kittest::{NodeT, Queryable};
        for (accent, chosen) in [(Accent::Custom, true), (Accent::ALL[0], false)] {
            let mut app = app();
            app.settings.accent = accent;
            app.settings.custom_accent = "#ff8800".into();
            let harness = draw(app, colours);
            let node = harness.get_by_label("Custom accent");
            let toggled = if chosen {
                egui::accesskit::Toggled::True
            } else {
                egui::accesskit::Toggled::False
            };
            assert_eq!(node.accesskit_node().toggled(), Some(toggled), "{accent:?}");
        }
    }
}
