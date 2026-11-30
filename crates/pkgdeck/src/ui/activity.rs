//! The Activity drawer: what ran, what runs, and what waits, newest first.

use super::widgets::*;
use crate::{
    app::App,
    model::{self, Activity, Tone},
    theme::{self, Palette},
};
use eframe::egui::{
    self, pos2, vec2, Color32, CornerRadius, CursorIcon, Id, Rect, Sense, Stroke, Ui, UiBuilder,
    Vec2,
};

pub fn drawer(app: &mut App, ui: &mut Ui, window: Rect) {
    let ctx = ui.ctx().clone();
    let shown = ease(&ctx, Id::unique("drawer"), app.drawer_open, LAYOUT);
    // Once there's something in it, it's laid out a first time out of
    // sight, so the first open doesn't stop to shape its text and icons.
    let warm_up = shown <= 0.0 && !app.ui.activity_warm && !app.activity.is_empty();
    if shown <= 0.0 && !warm_up {
        return;
    }
    app.ui.activity_warm = true;
    let palette = Palette::current(&ctx);
    // The page dims behind it; a click there closes it.
    if !warm_up {
        let scrim = egui::Area::new(Id::unique("drawer-scrim"))
            .order(egui::Order::Middle)
            .fixed_pos(window.min)
            .show(&ctx, |ui| {
                let (rect, response) = ui.allocate_exact_size(window.size(), Sense::click());
                // Inside the window's rounded corners, not over them.
                ui.painter().rect_filled(
                    rect,
                    super::frame::fit(ui.ctx(), rect),
                    scrim(palette.dark, shown),
                );
                response
            });
        if scrim.inner.clicked() {
            app.drawer_open = false;
        }
    }
    let width = 480.0f32.min(window.width() - if window.width() < 520.0 { 0.0 } else { 48.0 });
    let rect = Rect::from_min_size(
        pos2(window.right() - width * shown, window.top()),
        vec2(width, window.height()),
    );
    egui::Area::new(Id::unique("drawer-panel"))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        // It slides in from past the window's edge, so egui mustn't pull
        // it back inside.
        .constrain(false)
        .show(&ctx, |ui| {
            let (panel, _) = ui.allocate_exact_size(rect.size(), Sense::click());
            // What's past the window's edge stays out of sight, over the
            // frame some styles draw too, and it takes the window's corners.
            ui.set_clip_rect(ui.clip_rect().intersect(window));
            let seen = panel.intersect(window);
            // Its shadow would reach into the window from out of sight.
            if !warm_up {
                ui.painter().add(
                    egui::epaint::Shadow {
                        offset: [-6, 0],
                        blur: 30,
                        spread: 0,
                        color: Color32::from_black_alpha(if palette.dark { 120 } else { 40 }),
                    }
                    .as_shape(seen, CornerRadius::ZERO),
                );
            }
            ui.painter()
                .rect_filled(seen, super::frame::fit(ui.ctx(), seen), palette.surface);
            ui.painter().line_segment(
                [panel.left_top(), panel.left_bottom()],
                Stroke::new(1.0, palette.line),
            );
            ui.scope_builder(UiBuilder::new().max_rect(panel.shrink(20.0)), |ui| {
                content(app, ui);
            });
        });
}

/// How dark the page goes behind the drawer, deepening as it slides in.
fn scrim(dark: bool, shown: f32) -> Color32 {
    Color32::from_black_alpha(((if dark { 115.0 } else { 56.0 }) * shown) as u8)
}

fn content(app: &mut App, ui: &mut Ui) {
    let palette = Palette::current(ui.ctx());
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("Activity")
                .font(theme::bold(20.0))
                .color(palette.ink),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icon_button(ui, "cancel", "Close (Esc)", palette.muted, true).clicked() {
                app.drawer_open = false;
            }
            if app.queued_count() > 0
                && Button::new(Look::Secondary, "Cancel queued")
                    .small()
                    .show(ui)
                    .clicked()
            {
                app.c().cancel_queued();
                app.react();
            }
        });
    });
    ui.add_space(10.0);
    failure_card(app, ui);
    if app.activity.is_empty() && app.failure.is_empty() {
        let center = ui.available_rect_before_wrap().center() - vec2(0.0, 60.0);
        theme::paint_icon(
            ui.painter(),
            Rect::from_center_size(center - vec2(0.0, 44.0), Vec2::splat(34.0)),
            "activity",
            palette.muted,
        );
        ui.painter().text(
            center,
            egui::Align2::CENTER_CENTER,
            "Nothing has run yet",
            theme::bold(16.0),
            palette.ink,
        );
        ui.painter().text(
            center + vec2(0.0, 26.0),
            egui::Align2::CENTER_CENTER,
            "Your installs, removals and updates show here.",
            theme::font(13.5),
            palette.muted,
        );
        return;
    }
    super::scrollbar::vertical()
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            ui.spacing_mut().item_spacing.y = 8.0;
            // Borrowed out, not copied: logs can be long. A card that
            // cancels may read a newer list, which then stays.
            let entries = std::mem::take(&mut app.activity);
            let mut heights = std::mem::take(&mut app.ui.activity_heights);
            super::scrollbar::in_view(
                ui,
                viewport,
                entries.iter().rev(),
                &mut heights,
                |entry| entry.id,
                |_| CARD_HEIGHT,
                |ui, entry| entry_card(app, ui, entry),
            );
            app.ui.activity_heights = heights;
            if app.activity.is_empty() {
                app.activity = entries;
            }
        });
}

/// A card's height before it was ever shown: one line, collapsed.
const CARD_HEIGHT: f32 = 58.0;

/// The last change that failed: why, with Retry and what it printed. It
/// stays until dismissed, retried, or a later look shows it fixed.
fn failure_card(app: &mut App, ui: &mut Ui) {
    let failure = app.failure.clone();
    if failure.is_empty() {
        return;
    }
    let palette = Palette::current(ui.ctx());
    egui::Frame::new()
        .fill(alpha(
            palette.warning,
            if palette.dark { 0.10 } else { 0.07 },
        ))
        .stroke(Stroke::new(1.0, alpha(palette.warning, 0.3)))
        .corner_radius(theme::round(12))
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (icon, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                theme::paint_icon(ui.painter(), icon, "warning", palette.warning);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&failure.title)
                            .font(theme::bold(14.5))
                            .color(palette.ink),
                    )
                    .wrap(),
                );
            });
            if !failure.detail.is_empty() {
                ui.add(
                    egui::Label::new(egui::RichText::new(&failure.detail).color(palette.muted))
                        .wrap(),
                );
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if failure.retry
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
                if !failure.output.is_empty() {
                    let label = if app.ui.notice_output {
                        "Hide output"
                    } else {
                        "Show output"
                    };
                    if Button::new(Look::Flat, label).small().show(ui).clicked() {
                        app.ui.notice_output = !app.ui.notice_output;
                    }
                }
                if Button::new(Look::Flat, "Dismiss")
                    .small()
                    .show(ui)
                    .clicked()
                {
                    app.c().dismiss_failure();
                    app.react();
                    app.ui.notice_output = false;
                }
            });
            if app.ui.notice_output && !failure.output.is_empty() {
                egui::Frame::new()
                    .fill(palette.canvas)
                    .stroke(Stroke::new(1.0, palette.line))
                    .corner_radius(theme::round(8))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        super::scrollbar::vertical()
                            .max_height(200.0)
                            .id_salt("failure-output")
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&failure.output)
                                            .font(theme::mono(12.5))
                                            .color(palette.ink),
                                    )
                                    .selectable(true),
                                );
                            });
                    });
                if Button::new(Look::Flat, "Copy").small().show(ui).clicked() {
                    ui.ctx().copy_text(failure.output.clone());
                }
            }
        });
    ui.add_space(10.0);
}

fn entry_card(app: &mut App, ui: &mut Ui, entry: &Activity) {
    let palette = Palette::current(ui.ctx());
    let color = tone(&palette, entry.tone());
    let others = entry.others();
    let expandable = !others.is_empty() || entry.has_log() || entry.finished_at.is_some();
    let expanded = app.expanded.contains(&entry.id);
    let response = egui::Frame::new()
        .fill(palette.canvas)
        .corner_radius(theme::round(12))
        .inner_margin(egui::Margin {
            left: 16,
            right: 12,
            top: 12,
            bottom: 12,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let header = ui.horizontal(|ui| {
                // Right side first, so the title gets what's left and never
                // runs under it.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if expandable {
                        let turn = ease(
                            ui.ctx(),
                            Id::unique(("chevron", entry.id)),
                            expanded,
                            REVEAL,
                        );
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                        let icon = if turn > 0.5 { "up" } else { "down" };
                        theme::paint_icon(ui.painter(), rect, icon, palette.muted);
                    }
                    let mut when = model::time_or_date(entry.started_at, model::now());
                    if entry.frontend == "auto" {
                        when = format!("Automatic, {when}");
                    }
                    ui.label(
                        egui::RichText::new(when)
                            .font(theme::font(12.0))
                            .color(palette.muted),
                    );
                    // The bar on the left already says it went well.
                    if entry.tone() != Tone::Success {
                        egui::Frame::new()
                            .fill(alpha(color, 0.14))
                            .corner_radius(theme::round(8))
                            .inner_margin(egui::Margin::symmetric(8, 2))
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new(entry.result())
                                        .font(theme::bold(11.5))
                                        .color(color),
                                );
                            });
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let title = one_line(
                            ui,
                            &entry.title(),
                            theme::bold(14.5),
                            palette.ink,
                            (ui.available_width() - 8.0).max(40.0),
                        );
                        let (rect, _) =
                            ui.allocate_exact_size(vec2(title.size().x, 20.0), Sense::hover());
                        ui.painter().galley(
                            pos2(rect.left(), rect.center().y - title.size().y / 2.0),
                            title,
                            palette.ink,
                        );
                    });
                });
            });
            if !others.is_empty() && !expanded {
                ui.label(
                    egui::RichText::new(format!("and {} more", others.len()))
                        .font(theme::font(12.5))
                        .color(palette.muted),
                );
            }
            if entry.running() {
                let live = app.progress.activity_id == Some(entry.id);
                ui.add_space(4.0);
                // Only the change running now has words to show here.
                let words = live
                    && (app.writing
                        || !app.progress.label.is_empty()
                        || !app.progress.count().is_empty());
                if words {
                    ui.horizontal(|ui| {
                        if !app.progress.label.is_empty() {
                            ui.label(
                                egui::RichText::new(&app.progress.label)
                                    .font(theme::font(12.5))
                                    .color(palette.muted),
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if live
                                && app.writing
                                && Button::new(Look::Flat, "Cancel").small().show(ui).clicked()
                            {
                                app.cancel();
                            }
                            if live {
                                let count = app.progress.count();
                                if !count.is_empty() {
                                    ui.label(
                                        egui::RichText::new(count)
                                            .font(theme::mono(12.0))
                                            .color(palette.muted),
                                    );
                                }
                            }
                        });
                    });
                }
                let (bar, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 5.0), Sense::hover());
                let fraction = if live { app.progress.bar() } else { None };
                paint_bar(
                    ui,
                    bar,
                    fraction,
                    palette.accent,
                    Id::unique(("activity-bar", entry.id)),
                );
            }
            let open = ease(
                ui.ctx(),
                Id::unique(("expanded", entry.id)),
                expanded,
                REVEAL,
            );
            if open > 0.0 && expanded {
                ui.scope(|ui| {
                    ui.multiply_opacity(open);
                    for line in entry.detail_lines() {
                        ui.label(
                            egui::RichText::new(line)
                                .font(theme::font(13.0))
                                .color(palette.ink),
                        );
                    }
                    if let Some(timing) = entry.timing(model::now()) {
                        ui.label(
                            egui::RichText::new(timing)
                                .font(theme::font(12.5))
                                .color(palette.muted),
                        );
                    }
                    let log = entry.log_text();
                    if !log.is_empty() {
                        egui::Frame::new()
                            .fill(palette.surface)
                            .stroke(Stroke::new(1.0, palette.line))
                            .corner_radius(theme::round(8))
                            .inner_margin(egui::Margin::same(8))
                            .show(ui, |ui| {
                                super::scrollbar::vertical()
                                    .id_salt(("log", entry.id))
                                    .max_height(220.0)
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&log)
                                                    .font(theme::mono(12.0))
                                                    .color(palette.ink),
                                            )
                                            .selectable(true),
                                        );
                                    });
                            });
                    }
                });
            }
            header.response
        });
    // The tone bar on the left edge.
    let rect = response.response.rect;
    ui.painter().rect_filled(
        Rect::from_min_size(rect.min + vec2(0.0, 10.0), vec2(3.0, rect.height() - 20.0)),
        theme::round(2),
        color,
    );
    if expandable {
        let click = ui
            .interact(
                response.inner.rect,
                Id::unique(("entry", entry.id)),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand);
        if click.clicked() {
            if expanded {
                app.expanded.remove(&entry.id);
            } else {
                app.expanded.insert(entry.id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app::Launch, platform::Platform, settings::Store};
    use egui_kittest::{kittest::Queryable, Harness};
    use pkgdeck_app::controller::ffi::create_synthetic_controller;
    use std::collections::HashMap;

    /// An app whose Activity holds `count` finished installs, oldest first.
    fn app(count: u64) -> App {
        let (store, settings) = Store::open(None, None);
        let mut platform = Platform::start(|| {});
        platform.record_notifications();
        let mut app = App::with_controller(
            create_synthetic_controller(|_, _, _, _| Ok(pkgdeck_core::engine::Engine::default())),
            settings,
            store,
            platform,
            Launch::default(),
        );
        app.activity = (1..=count)
            .map(|id| Activity {
                id,
                frontend: "gui".into(),
                started_at: 1_700_000_000 + id as i64,
                finished_at: Some(1_700_000_010 + id as i64),
                state: "done".into(),
                labels: vec![format!("Install fixture {id}")],
                ..Activity::default()
            })
            .collect();
        app
    }

    /// The drawer at 60 frames a second, in a 900 × 600 surface whose
    /// window is `inset` in from its edges, as inside a drawn frame.
    fn harness(app: App, reduce_motion: bool, inset: f32) -> Harness<'static, (bool, App)> {
        let mut harness = Harness::builder()
            .with_size(vec2(900.0, 600.0))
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
                    let window = ui.ctx().content_rect().shrink(inset);
                    drawer(app, ui, window);
                },
                (false, app),
            );
        harness.run_steps(4);
        harness
    }

    fn laid_out(harness: &Harness<'_, (bool, App)>) -> HashMap<u64, f32> {
        harness.state().1.ui.activity_heights.clone()
    }

    fn panel(harness: &Harness<'_, (bool, App)>) -> Rect {
        let id = Id::unique("drawer-panel");
        harness
            .ctx
            .memory(|m| m.area_rect(id))
            .expect("the panel was never laid out")
    }

    #[test]
    fn only_the_cards_in_view_are_laid_out() {
        let mut app = app(100);
        app.drawer_open = true;
        let mut harness = harness(app, true, 0.0);
        // Newest first: the top of the list, and nothing far below it.
        let shown = laid_out(&harness);
        assert!(shown.contains_key(&100) && !shown.contains_key(&1));
        assert!(shown.len() < 15, "{} cards laid out", shown.len());
        // A card never shown holds the room one line takes.
        assert_eq!(shown[&100], CARD_HEIGHT);
        // Scrolled to the end, the oldest shows too.
        harness.hover_at(pos2(700.0, 300.0));
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Wheel,
            delta: vec2(0.0, -100_000.0),
            phase: egui::TouchPhase::Move,
            modifiers: Default::default(),
        });
        harness.run_steps(60);
        let shown = laid_out(&harness);
        assert!(shown.contains_key(&1));
        assert!(shown.len() < 40, "{} cards laid out", shown.len());
    }

    /// Whether all that `harness` painted last frame is inside `window`.
    fn painted_inside(harness: &Harness<'_, (bool, App)>, window: Rect) -> bool {
        harness.output().shapes.iter().all(|clipped| {
            let seen = clipped
                .clip_rect
                .intersect(clipped.shape.visual_bounding_rect());
            !seen.is_positive() || window.expand(0.5).contains_rect(seen)
        })
    }

    #[test]
    fn it_is_laid_out_unseen_first_then_slides_in_from_past_the_edge() {
        // A window inside a 10-point frame, like the older styles draw.
        let window = Rect::from_min_max(pos2(10.0, 10.0), pos2(890.0, 590.0));
        // Nothing to show yet: nothing is laid out.
        let mut harness = harness(app(0), false, 10.0);
        assert!(!harness.state().1.ui.activity_warm);
        // Once Activity is read, the closed drawer is laid out out of sight.
        harness.state_mut().1.activity = app(3).activity;
        harness.step();
        assert!(painted_inside(&harness, Rect::NOTHING));
        harness.step();
        assert!(harness.state().1.ui.activity_warm);
        assert_eq!(laid_out(&harness).len(), 3);
        assert!(
            panel(&harness).left() >= window.right(),
            "{:?}",
            panel(&harness)
        );
        // Opening, it comes in from past the window's edge instead of
        // showing whole at once, and nothing of it shows over the frame.
        harness.state_mut().1.drawer_open = true;
        harness.step();
        let left = panel(&harness).left();
        assert!(left > 410.0 && left < window.right(), "{left}");
        assert!(painted_inside(&harness, window));
        harness.run_steps(30);
        assert_eq!(panel(&harness).left(), 410.0);
        // Closing, it slides back out the same way.
        harness.state_mut().1.drawer_open = false;
        harness.run_steps(2);
        let left = panel(&harness).left();
        assert!(left > 410.0 && left < window.right(), "{left}");
        assert!(painted_inside(&harness, window));
    }

    #[test]
    fn the_page_darkens_as_the_drawer_slides_in() {
        assert_eq!(scrim(false, 0.0), Color32::from_black_alpha(0));
        assert_eq!(scrim(false, 0.5), Color32::from_black_alpha(28));
        assert_eq!(scrim(true, 0.5), Color32::from_black_alpha(57));
        assert_eq!(scrim(true, 1.0), Color32::from_black_alpha(115));
    }

    #[test]
    fn a_narrow_window_gives_the_drawer_all_but_a_margin() {
        // 520 points wide and up, 48 stay for the page; below, all of it.
        for (inset, width) in [
            (190.0, 472.0),
            (188.0, 476.0),
            (215.0, 470.0),
            (10.0, 480.0),
        ] {
            let mut app = app(0);
            app.drawer_open = true;
            let harness = harness(app, true, inset);
            let panel = panel(&harness);
            assert_eq!(panel.width(), width, "inset {inset}");
            assert_eq!(panel.right(), 900.0 - inset, "inset {inset}");
        }
    }

    #[test]
    fn a_card_opens_to_its_log_and_closes_at_once() {
        let mut app = app(1);
        app.activity[0].labels.push("Install fixture extra".into());
        app.activity[0].log = serde_json::json!(["Setting up fixture"]);
        app.drawer_open = true;
        let started = app.activity[0].started_at;
        let mut harness = harness(app, false, 0.0);
        let when = model::time_or_date(started, model::now());
        // Folded, it counts what else it did and hides its log.
        assert!(harness.query_by_label("and 1 more").is_some());
        assert!(harness.query_by_label("Setting up fixture").is_none());
        harness.get_by_label(&when).click();
        harness.run_steps(30);
        assert!(harness.state().1.expanded.contains(&1));
        assert!(harness.query_by_label("and 1 more").is_none());
        assert!(harness.query_by_label("Setting up fixture").is_some());
        // Folding hides it on the next frame, without fading it out.
        harness.get_by_label(&when).click();
        harness.run_steps(2);
        assert!(!harness.state().1.expanded.contains(&1));
        assert!(harness.query_by_label("Setting up fixture").is_none());
    }

    #[test]
    fn the_drawer_offers_to_cancel_only_queued_work() {
        let mut done = app(1);
        done.drawer_open = true;
        let shown = harness(done, true, 0.0);
        assert!(shown.query_by_label("Cancel queued").is_none());
        let mut waiting = app(2);
        waiting.activity[1].state = "queued".into();
        waiting.activity[1].finished_at = None;
        waiting.drawer_open = true;
        let shown = harness(waiting, true, 0.0);
        assert!(shown.query_by_label("Cancel queued").is_some());
    }

    #[test]
    fn a_finished_card_opens_even_without_a_log() {
        let mut app = app(1);
        app.drawer_open = true;
        let started = app.activity[0].started_at;
        let mut harness = harness(app, true, 0.0);
        harness
            .get_by_label(&model::time_or_date(started, model::now()))
            .click();
        harness.run_steps(4);
        assert!(harness.state().1.expanded.contains(&1));
    }
}
