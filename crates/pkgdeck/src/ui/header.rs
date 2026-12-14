//! Page header, progress, notices and batch controls.

use super::{dialogs, list, settings_page::keys, widgets::*, window::Window};
use crate::{
    app::{App, ToastAction},
    model::{self, Page, Tone},
};
use gpui::{div, prelude::*, Div, FontWeight, Role};
use std::time::Instant;

// A worker can replace a notice between pressing a control and releasing
// it. The card ID protects the next frame. This check also covers actions
// delivered before the redraw. The separate restart prompt has no notice.
fn notice_action(notice: Option<usize>, action: impl Fn(&mut App) + 'static) -> impl Fn(&mut App) {
    move |app| {
        if notice.is_none_or(|id| id == app.ui.notice_id) {
            action(app);
        }
    }
}

// A press on a batch control is for the displayed rows and check marks.
// The two pages can put the same toggle at the same coordinates.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct BatchSelection {
    clean: bool,
    total: usize,
    pub(super) selected: usize,
    bytes: u64,
    pub(super) missing: bool,
    pub(super) key: u64,
}

impl BatchSelection {
    pub(super) fn of(app: &App) -> Option<Self> {
        if app.page == Page::Updates {
            let updates = app.update_summary();
            return (updates.total > 0).then_some(Self {
                clean: false,
                total: updates.total,
                selected: updates.selected,
                bytes: updates.bytes,
                missing: updates.selected < updates.total,
                key: updates.key,
            });
        }
        if app.page != Page::Clean {
            return None;
        }
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut target = DefaultHasher::new();
        app.page.hash(&mut target);
        let mut total = 0;
        let mut selected = 0;
        let mut missing = false;
        let mut bytes = 0u64;
        for row in app.items.iter().filter_map(|i| app.shown_rows().get(i.raw)) {
            if !row.batch_cleanable() {
                continue;
            }
            total += 1;
            let checked = app.row_checked(row);
            row.identity().hash(&mut target);
            checked.hash(&mut target);
            if checked {
                selected += 1;
                bytes = bytes.saturating_add(row.bytes.unwrap_or(0));
            } else if app.select_all_checks(row) {
                missing = true;
            }
        }
        if total == 0 || (selected == 0 && !missing) {
            return None;
        }
        missing.hash(&mut target);
        Some(Self {
            clean: true,
            total,
            selected,
            bytes,
            missing,
            key: target.finish(),
        })
    }

    pub(super) fn guard(self, action: impl Fn(&mut App)) -> impl Fn(&mut App) {
        move |app| {
            app.refresh_items();
            if Self::of(app) == Some(self) {
                action(app);
            }
        }
    }
}

impl Window {
    pub(super) fn badge(&self, text: String) -> Div {
        let p = self.skin.palette;
        row()
            .justify_center()
            .min_w(unit(19.))
            .h(unit(19.))
            .px(unit(5.))
            .rounded_full()
            .bg(p.accent)
            .text_color(p.accent_ink)
            .text_size(unit(11.))
            .line_height(unit(15.))
            .font_weight(FontWeight::BOLD)
            .child(text)
    }

    pub(super) fn header(&self, cx: &mut Context<Self>) -> Div {
        let app = &self.app;
        let page = app.page;
        let width = self.content_width();
        let lists = page.lists() && app.opened.is_none();
        let p = self.skin.palette;
        let failures = if lists && !app.items.is_empty() {
            app.read_failures()
        } else {
            Vec::new()
        };
        let adoptable = if page == Page::Installed && lists {
            app.rows
                .iter()
                .filter(|row| row.source == "appimage" && model::can_adopt(row, &app.catalog))
                .count()
        } else {
            0
        };
        let open = page == Page::Search && lists && !model::file_patterns(&app.catalog).is_empty();
        let filtered = lists
            && (app.page_sources.contains_key(&page)
                || (page == Page::Installed && app.duplicates_only));
        let slots = 1
            + 2 * usize::from(lists)
            + usize::from(open || adoptable > 1)
            + usize::from(!failures.is_empty())
            + usize::from(filtered);
        let stacked = width < 145. + 42. * slots as f32;
        let room = if stacked { width } else { width - 190. };
        let compact = room < slots as f32 * 118.;
        let tight = room < slots as f32 * 42.;
        let mut heading = column().flex_1().gap(unit(1.)).child(
            title(page.name())
                .id("page-heading")
                .role(Role::Heading)
                .aria_label(page.name())
                .aria_level(1)
                .text_size(unit(24.))
                .line_height(unit(30.)),
        );
        if lists {
            let (line, hover) = list::subtitle(app);
            let line = row()
                .id("status")
                .gap(unit(6.))
                .child(self.muted(line).truncate())
                .when(
                    ((app.busy && !app.writing) || app.refreshing) && !app.items.is_empty(),
                    |d| d.child(self.icon("spinner", 14., p.accent)),
                );
            heading = heading.child(line.when_some(hover, |d, tip| hint(d, self.skin, tip)));
        }
        let mut controls = row().flex_shrink_0().gap(unit(if tight { 3. } else { 8. }));
        if open {
            controls = controls.child(
                Button::new("Install from file…")
                    .icon("package")
                    .icon_only(compact)
                    .compact(tight)
                    .tooltip("Install from a file or link")
                    .enabled(!app.writing)
                    .show(self, cx, |app| {
                        app.c().check_sources();
                        app.react();
                        app.ui.open_link.clear();
                        app.ui.open_dialog = true;
                    }),
            );
        }
        if adoptable > 1 {
            controls = controls.child(
                Button::new(format!("Manage {adoptable} AppImages"))
                    .icon("install")
                    .icon_only(compact)
                    .compact(tight)
                    .tooltip(format!("Manage {adoptable} AppImages with PkgDeck"))
                    .enabled(app.can_act() && app.retained.is_none())
                    .show(self, cx, |app| app.propose("adopt-all")),
            );
        }
        if !failures.is_empty() {
            let caption = model::failure_title(&failures);
            let tip = if page == Page::Updates {
                format!("{caption}. Update all will retry the check.")
            } else {
                caption.clone()
            };
            controls = controls.child(
                Button::new(caption)
                    .icon("warning")
                    .icon_only(compact || room < 650.)
                    .compact(tight)
                    .tooltip(tip)
                    .show(self, cx, |app| app.ui.checks_open = true)
                    .text_color(p.warning),
            );
        }
        if lists {
            let reading = app.busy && (!app.writing || app.checking_updates);
            let refresh = if reading {
                Button::new("Cancel")
                    .for_job(app, "cancel-check")
                    .icon("cancel")
                    .tooltip(if app.opening {
                        "Cancel reading package data"
                    } else {
                        "Cancel this check"
                    })
            } else {
                Button::new("Refresh")
                    .icon("refresh")
                    .tooltip(format!("Refresh this page ({})", keys("Ctrl+R")))
                    .enabled(!app.busy && app.confirmation.is_none())
            };
            controls = controls.child(refresh.icon_only(compact).compact(tight).show(
                self,
                cx,
                move |app| {
                    if reading {
                        app.cancel();
                    } else {
                        app.refresh_page();
                    }
                },
            ));
        }
        let count = app.queued_count() + usize::from(app.writing);
        let mut activity = Button::new(if app.writing { "Working" } else { "Activity" })
            .id("open-activity")
            .icon("activity")
            .icon_only(compact)
            .compact(tight)
            .selected(app.writing)
            .tooltip(format!("Activity ({})", keys("Ctrl+J")))
            .show(self, cx, App::toggle_activity)
            .relative();
        if count > 0 {
            activity = activity.child(
                self.badge(count.to_string())
                    .absolute()
                    .top(unit(-6.))
                    .right(unit(-6.)),
            );
        } else if app.failure_unseen {
            activity = activity.child(
                div()
                    .absolute()
                    .top(unit(-3.))
                    .right(unit(-3.))
                    .size(unit(11.))
                    .rounded_full()
                    .bg(p.warning)
                    .border_1()
                    .border_color(p.surface)
                    .id("failure-dot")
                    .role(Role::Status)
                    .aria_label("Change failed"),
            );
        }
        controls = controls.child(activity);
        if app.opened.is_none() && page.filters_sources() {
            let caption = match (
                app.page_sources.contains_key(&page),
                page == Page::Installed && app.duplicates_only,
            ) {
                (true, true) => format!("{}, duplicates", app.source_summary(page)),
                (false, true) => "Duplicates".into(),
                _ => app.source_summary(page),
            };
            controls = controls.child(
                Button::new(caption.clone())
                    .id("filter-sources")
                    .icon("filter")
                    .icon_only(compact || caption.chars().count() > 22)
                    .compact(tight)
                    .selected(filtered)
                    .show(self, cx, dialogs::open_picker),
            );
            if filtered {
                controls = controls.child(
                    Button::new("Clear filter")
                        .icon("cancel")
                        .icon_only(true)
                        .compact(tight)
                        .plain(true)
                        .show(self, cx, dialogs::clear_filter),
                );
            }
        }
        if stacked {
            column()
                .gap(unit(6.))
                .flex_shrink_0()
                .child(heading.flex_none())
                .child(controls.flex_wrap().w_full())
        } else {
            row()
                .gap(unit(8.))
                .min_h(unit(40.))
                .flex_shrink_0()
                .child(heading)
                .child(controls)
        }
    }

    pub(super) fn progress_card(&self, cx: &mut Context<Self>) -> Div {
        let progress = &self.app.progress;
        let p = self.skin.palette;
        let fraction = progress.bar();
        let count = progress.count();
        self.skin
            .panel()
            .flex()
            .flex_col()
            .gap(unit(6.))
            .px(unit(12.))
            .py(unit(8.))
            .flex_shrink_0()
            .child(
                row()
                    .gap(unit(8.))
                    .child(self.icon("spinner", 16., p.accent))
                    .child(
                        label(progress.label.clone())
                            .truncate()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .when(!count.is_empty(), |d| d.child(self.muted(count)))
                    .child(
                        Button::new("Cancel")
                            .for_job(&self.app, "cancel-progress")
                            .icon("cancel")
                            .compact(true)
                            .plain(true)
                            .icon_only(self.content_width() < 350.)
                            .show(self, cx, App::cancel),
                    ),
            )
            .child(self.progress_bar("progress", progress.label.clone(), fraction))
    }

    pub(super) fn notice_banner(
        &self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        let notice = &self.app.notice;
        if notice.is_empty() || notice.is_toast() || self.app.notice_page != self.app.page {
            return None;
        }
        let p = self.skin.palette;
        let color = if notice.kind == "error" {
            p.danger
        } else {
            p.warning
        };
        let id = self.app.ui.notice_id;
        let expanded = self.app.ui.notice_output;
        let mut card = column()
            .gap(unit(6.))
            .rounded(self.skin.round(12.))
            .border_1()
            .border_color(color.opacity(0.35))
            .bg(color.opacity(if p.dark { 0.12 } else { 0.08 }))
            .px(unit(12.))
            .py(unit(8.))
            .id(("notice", id))
            .role(Role::Alert)
            .child(
                row()
                    .gap(unit(8.))
                    .child(self.icon("warning", 18., color))
                    .child(
                        label(notice.title.clone())
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .when(notice.retry, |d| {
                        d.child(Button::new("Retry").compact(true).icon("refresh").show(
                            self,
                            cx,
                            notice_action(Some(id), |app| {
                                app.c().retry_change();
                                app.react();
                            }),
                        ))
                    })
                    .child(
                        Button::new("Dismiss")
                            .icon("cancel")
                            .icon_only(true)
                            .compact(true)
                            .plain(true)
                            .show(
                                self,
                                cx,
                                notice_action(Some(id), |app| {
                                    app.c().dismiss_notice();
                                    app.react();
                                }),
                            ),
                    ),
            );
        if !notice.detail.is_empty() {
            card = card.child(
                self.muted(notice.detail.clone())
                    .debug_selector(|| notice.detail.clone()),
            );
        }
        if !notice.output.is_empty() {
            card = card.child(
                row().child(
                    Button::new(if expanded {
                        "Hide details"
                    } else {
                        "Show details"
                    })
                    .id("notice-details-toggle")
                    .compact(true)
                    .plain(true)
                    .show(
                        self,
                        cx,
                        notice_action(Some(id), |app| app.ui.notice_output = !app.ui.notice_output),
                    )
                    .aria_expanded(expanded),
                ),
            );
            if expanded {
                card = card.child(self.output(notice.output.clone(), "notice-output", window, cx));
            }
        }
        Some(card)
    }

    pub(super) fn batch_actions(&self, selection: BatchSelection, cx: &mut Context<Self>) -> Div {
        let app = &self.app;
        let width = self.content_width();
        let BatchSelection {
            clean,
            total,
            selected,
            bytes,
            missing,
            ..
        } = selection;
        let mut buttons = row().justify_end().flex_shrink_0().gap(unit(8.));
        let toggle = Button::new(if missing { "Select all" } else { "Select none" })
            .id(("toggle-all", selection.key))
            .icon(if missing { "installed" } else { "cancel" })
            .icon_only(width < 420.);
        let toggle = if clean && missing {
            toggle.tooltip("Tasks that start unchecked stay that way until you check them")
        } else {
            toggle
        };
        let toggle = toggle.show(
            self,
            cx,
            selection.guard(move |app| {
                if clean {
                    app.set_all_checked(missing);
                } else if missing {
                    app.unchecked.clear();
                } else {
                    let now = pkgdeck_core::release_wait::now();
                    app.unchecked = app
                        .items
                        .iter()
                        .filter_map(|i| app.shown_rows().get(i.raw))
                        .filter(|row| row.selectable_update_at(now))
                        .map(model::Row::identity)
                        .collect();
                }
            }),
        );
        buttons = buttons.child(toggle.track_focus(&self.batch_footer_focus));
        if clean && selected > 0 {
            let action = if selected == total {
                "Clean all"
            } else {
                "Clean selected"
            };
            let name = if bytes == 0 {
                action.to_owned()
            } else {
                format!("{action} ({})", model::size(bytes))
            };
            buttons = buttons.child(
                Button::new(if width < 320. {
                    action.to_owned()
                } else {
                    name.clone()
                })
                .tooltip(name)
                .icon("remove")
                .primary(true)
                .danger(true)
                .enabled(app.can_act() && app.retained.is_none())
                .id(("batch-clean", selection.key))
                .show(self, cx, selection.guard(App::clean_selected)),
            );
        } else if !clean && selected > 0 {
            let name = if !missing {
                "Update all".to_owned()
            } else if width < 560. {
                "Update".to_owned()
            } else {
                format!("Update selected ({selected})")
            };
            buttons = buttons.child(
                Button::new(name)
                    .icon("updates")
                    .primary(true)
                    .tooltip(keys("Ctrl+Shift+U"))
                    .enabled(
                        app.can_propose() && !app.checking_updates && (!app.busy || app.writing),
                    )
                    .id(("batch-update", selection.key))
                    .show(self, cx, selection.guard(App::upgrade_updates)),
            );
        }
        buttons
    }

    pub(super) fn toasts(&self, cx: &mut Context<Self>) -> Option<Div> {
        let app = &self.app;
        if app.toast.is_none() && app.restart_toast.is_none() {
            return None;
        }
        let p = self.skin.palette;
        let mut stack = column()
            .absolute()
            .items_center()
            .left(unit(self.sidebar_width + self.margin()))
            .right(unit(self.margin()))
            .bottom(unit(if matches!(app.page, Page::Updates | Page::Clean) {
                72.
            } else {
                24.
            }))
            .gap(unit(10.));
        for (restart, toast) in [(false, &app.toast), (true, &app.restart_toast)] {
            let Some(toast) = toast else { continue };
            let notice = (!restart).then_some(app.ui.notice_id);
            let icon = match toast.tone {
                Tone::Success => "installed",
                Tone::Warning | Tone::Danger => "warning",
                _ => "info",
            };
            let mut card = self
                .skin
                .panel()
                .id(notice.map_or(("restart-toast", 0), |id| ("toast", id)))
                .flex()
                .flex_row()
                .items_center()
                .role(Role::Status)
                .occlude()
                .bg(p.surface)
                .shadow_lg()
                .max_w(unit(self.content_width().min(560.)))
                .gap(unit(8.))
                .px(unit(12.))
                .py(unit(10.))
                .on_hover(cx.listener(move |view, hovered: &bool, _, cx| {
                    view.toast_hovered[usize::from(restart)] = *hovered;
                    view.hold_toasts(Instant::now());
                    view.changed(cx);
                }))
                .child(self.icon(icon, 20., tone(&p, toast.tone)))
                .child(label(toast.text.clone()).line_clamp(3));
            if let Some(action) = toast.action {
                let text = match action {
                    ToastAction::Undo => "Undo",
                    ToastAction::Restart => "Restart",
                    ToastAction::Details => "Details",
                };
                let enabled = action != ToastAction::Undo || self.app.confirmation.is_none();
                card = card.child(
                    Button::new(text)
                        .compact(true)
                        .selected(true)
                        .enabled(enabled)
                        .show(
                            self,
                            cx,
                            notice_action(notice, move |app| app.toast_action(action)),
                        ),
                );
            }
            stack = stack.child(
                card.child(
                    Button::new("Close")
                        .icon("cancel")
                        .icon_only(true)
                        .compact(true)
                        .plain(true)
                        .show(
                            self,
                            cx,
                            notice_action(notice, move |app| {
                                if restart {
                                    app.restart_toast = None;
                                } else {
                                    app.hide_toast();
                                }
                            }),
                        ),
                ),
            );
        }
        Some(stack)
    }

    pub(super) fn hold_toasts(&mut self, now: Instant) {
        for (hovered, toast) in self
            .toast_hovered
            .iter_mut()
            .zip([&mut self.app.toast, &mut self.app.restart_toast])
        {
            if let Some(toast) = toast {
                if *hovered {
                    toast.shown = now;
                }
            } else {
                *hovered = false;
            }
        }
    }
}

#[cfg(test)]
mod tests;
