//! Activity keeps the controller's newest entry at the top. A list asks
//! for only the visible cards, so opening it does not clone all the logs.
use super::{widgets::*, window::Window};
use crate::{
    app::App,
    model::{self, Activity, Tone},
};
use gpui::{
    div, list, prelude::*, px, ClipboardItem, Div, FontWeight, Role, Window as NativeWindow,
};

impl Window {
    pub(super) fn activity_drawer(
        &self,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let app = &self.app;
        let p = self.skin.palette;
        let width = 480f32.min(self.width - if self.width < 520. { 0. } else { 48. });
        let mut drawer = column()
            .w(unit(width))
            .h_full()
            .self_end()
            .p(unit(if width < 380. { 12. } else { 20. }))
            .gap(unit(12.))
            .bg(p.canvas)
            .border_l_1()
            .border_color(p.line)
            .shadow_lg()
            .id("drawer")
            .role(Role::Dialog)
            .a11y_synthetic_children(|tree| tree.parent_node().set_modal())
            .aria_label("Activity")
            .child(
                row()
                    .gap(unit(8.))
                    .flex_shrink_0()
                    .child(title("Activity").text_size(unit(20.)).flex_1())
                    .when(app.queued_count() > 0, |d| {
                        d.child(
                            Button::new("Cancel queued")
                                .for_job(app, "cancel-queued")
                                .compact(true)
                                .show(self, cx, |app| {
                                    app.c().cancel_queued();
                                    app.react();
                                }),
                        )
                    })
                    .child(
                        Button::new("Close (Esc)")
                            .icon("cancel")
                            .icon_only(true)
                            .plain(true)
                            .show(self, cx, |app| app.drawer_open = false),
                    ),
            );
        if !app.failure.is_empty() {
            drawer = drawer.child(self.failure_card(window, cx));
        }
        if app.activity.is_empty() && app.failure.is_empty() {
            return drawer.child(
                column()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(unit(12.))
                    .text_center()
                    .child(self.icon("activity", 40., p.muted))
                    .child(title("Nothing has run yet"))
                    .child(self.muted("Your installs, removals and updates show here.")),
            );
        }
        if self.activity_list.item_count() != app.activity.len() {
            self.activity_list
                .reset_with_uniform_height(app.activity.len(), px(66. * self.scale));
        }
        if !app.activity.is_empty() {
            let entries = list(
                self.activity_list.clone(),
                cx.processor(|view, index, window, cx| {
                    let Some(entry) = view.app.activity.iter().rev().nth(index) else {
                        return div().into_any_element();
                    };
                    view.entry_card(entry, window, cx).into_any_element()
                }),
            )
            .size_full()
            .pr(unit(self.scrollbar_width()));
            drawer = drawer.child(
                self.scrolling_list(self.activity_list.clone(), entries, 66., window, cx)
                    .follow_list_focus(&self.activity_list),
            );
        }
        drawer
    }

    fn failure_card(&self, window: &mut NativeWindow, cx: &mut Context<Self>) -> Div {
        let app = &self.app;
        let failure = &app.failure;
        let expanded = app.ui.notice_output;
        let p = self.skin.palette;
        let mut buttons = row().flex_wrap().gap(unit(6.));
        if failure.retry {
            buttons = buttons.child(
                Button::new("Retry")
                    .compact(true)
                    .icon("refresh")
                    .enabled(!app.busy)
                    .show(self, cx, |app| {
                        app.c().retry_change();
                        app.react();
                    }),
            );
        }
        if !failure.output.is_empty() {
            buttons = buttons.child(
                Button::new(if expanded {
                    "Hide output"
                } else {
                    "Show output"
                })
                .id("failure-output-toggle")
                .plain(true)
                .compact(true)
                .show(self, cx, |app| app.ui.notice_output = !app.ui.notice_output)
                .aria_expanded(expanded),
            );
        }
        buttons = buttons.child(Button::new("Dismiss").plain(true).compact(true).show(
            self,
            cx,
            |app| {
                app.c().dismiss_failure();
                app.react();
                app.ui.notice_output = false;
            },
        ));
        column()
            .rounded(self.skin.round(12.))
            .border_1()
            .border_color(p.warning.opacity(0.3))
            .bg(p.warning.opacity(0.1))
            .gap(unit(6.))
            .p(unit(12.))
            .child(
                row()
                    .gap(unit(8.))
                    .child(self.icon("warning", 18., p.warning))
                    .child(label(failure.title.clone()).font_weight(FontWeight::SEMIBOLD)),
            )
            .when(!failure.detail.is_empty(), |d| {
                d.child(self.muted(failure.detail.clone()))
            })
            .child(buttons)
            .when(expanded && !failure.output.is_empty(), |d| {
                d.child(self.output(failure.output.clone(), "failure-output", window, cx))
            })
    }

    fn entry_card(
        &self,
        entry: &Activity,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) -> Div {
        let app = &self.app;
        let p = self.skin.palette;
        let color = tone(&p, entry.tone());
        let id = entry.id;
        let others = entry.others();
        let expandable = !others.is_empty() || entry.has_log() || entry.finished_at.is_some();
        let expanded = app.expanded.contains(&id);
        let mut when = model::time_or_date(entry.started_at, model::now());
        if entry.frontend == "auto" {
            when = format!("Automatic, {when}");
        }
        let title = entry.title();
        let header = row()
            .id(("entry", id))
            .gap(unit(6.))
            .role(Role::Button)
            .debug_selector(|| title.clone())
            .aria_label(title.clone())
            .aria_expanded(expanded)
            .when(expandable, |d| {
                d.keyboard_control()
                    .cursor_pointer()
                    .hover(|d| d.bg(p.hover))
                    .focus_visible(|d| d.border_1().border_color(p.accent))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if !view.app.expanded.remove(&id) {
                            view.app.expanded.insert(id);
                        }
                        view.changed(cx);
                    }))
            })
            .child(
                column()
                    .flex_1()
                    .gap(unit(2.))
                    .child(
                        row()
                            .gap(unit(6.))
                            .child(
                                label(title.clone())
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate(),
                            )
                            .when(!others.is_empty(), |d| {
                                d.child(
                                    self.muted(format!("and {} more", others.len()))
                                        .flex_shrink_0(),
                                )
                            }),
                    )
                    .child(
                        row()
                            .gap(unit(10.))
                            .child(self.muted(when).truncate())
                            .when(entry.tone() != Tone::Success, |d| {
                                d.child(self.muted(entry.result()).text_color(color))
                            }),
                    ),
            )
            .when(expandable, |d| {
                d.child(self.icon(if expanded { "up" } else { "down" }, 16., p.muted))
            });
        let mut card = self
            .skin
            .panel()
            .flex()
            .flex_col()
            .w_full()
            .gap(unit(6.))
            .px(unit(12.))
            .py(unit(9.))
            .border_l_2()
            .border_color(color)
            .child(header);
        if entry.running() {
            let live = app.progress.activity_id == Some(id);
            if live {
                card = card.child(
                    row()
                        .gap(unit(6.))
                        .child(self.muted(app.progress.label.clone()).flex_1().truncate())
                        .child(self.muted(app.progress.count()))
                        .when(app.writing, |d| {
                            d.child(
                                Button::new("Cancel")
                                    .for_job(app, "cancel-activity")
                                    .compact(true)
                                    .plain(true)
                                    .show(self, cx, App::cancel),
                            )
                        }),
                );
            }
            let fraction = if live { app.progress.bar() } else { None };
            card = card.child(self.progress_bar(("progress", id), title, fraction));
        }
        if expanded {
            card = card.children(
                entry
                    .detail_lines()
                    .into_iter()
                    .enumerate()
                    .map(|(i, text)| self.muted(text).id(("line", i))),
            );
            if let Some(timing) = entry.timing(model::now()) {
                card = card.child(self.muted(timing));
            }
            let log = entry.log_text();
            if !log.is_empty() {
                card = card
                    .child(
                        self.output(log.clone(), format!("log-{id}"), window, cx)
                            .bg(p.canvas),
                    )
                    .child(
                        row().justify_end().child(
                            Button::new("Copy output")
                                .id(("copy-log", id))
                                .compact(true)
                                .on(self, cx, move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(log.clone()))
                                }),
                        ),
                    );
            }
        }
        div().w_full().pb(unit(8.)).child(card.id(("activity", id)))
    }
}
