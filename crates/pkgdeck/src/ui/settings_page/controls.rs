//! Shared settings controls, including the four rows used during setup.
use super::*;
use gpui::{
    accesskit::ActionData, AccessibleAction, AnimationExt, Bounds, KeyDownEvent, MouseButton,
    Orientation, Pixels, SpringAnimation, SpringPlayback,
};
use std::{cell::Cell, rc::Rc};

fn spring(view: &Window, target: f32) -> SpringAnimation<f32> {
    SpringAnimation::new(crate::ui::widgets::CONTROL_SPRING)
        .to(target)
        .playback(if view.app.reduce_motion() {
            SpringPlayback::Completed
        } else {
            SpringPlayback::Running
        })
}

pub(super) fn toggled(on: bool) -> Toggled {
    on.into()
}

pub(super) fn disabled(d: Stateful<Div>) -> Stateful<Div> {
    d.opacity(0.5)
        .a11y_synthetic_children(|tree| tree.parent_node().set_disabled())
}

impl Window {
    pub(super) fn setting_text_width(
        &self,
        window: &NativeWindow,
        text: &'static str,
        size: f32,
    ) -> f32 {
        let mut font = gpui::font(theme::font_family(self.skin.scheme));
        font.weight = FontWeight::SEMIBOLD;
        let run = gpui::TextRun {
            len: text.len(),
            font,
            color: self.skin.palette.ink,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let width = window
            .text_system()
            .layout_line(text, gpui::px(size * self.scale), &[run], None)
            .width;
        f32::from(width) / self.scale
    }

    /// When the text would have under 200 points, wrap the control below it.
    pub(super) fn setting_row(
        &self,
        name: &'static str,
        hint: &str,
        control: impl IntoElement,
    ) -> Div {
        row()
            .w_full()
            .flex_wrap()
            .gap_x(unit(20.))
            .gap_y(unit(8.))
            .child(
                column()
                    .id(format!("setting-{name}"))
                    .flex_basis(unit(200.))
                    .flex_grow_1()
                    .gap(unit(2.))
                    .child(label(name))
                    .when(!hint.is_empty(), |d| {
                        d.child(self.muted(hint.to_owned()).text_size(unit(12.5)))
                    }),
            )
            .child(control)
    }

    pub(super) fn toggle_setting(
        &self,
        name: &'static str,
        hint: &str,
        on: bool,
        enabled: bool,
        cx: &mut Context<Self>,
        change: impl Fn(&mut App, bool) + 'static,
    ) -> Div {
        let switch = self.setting_switch(name.to_owned(), name, hint, (on, enabled), cx, change);
        self.setting_row(name, hint, switch)
    }

    pub(super) fn setting_switch(
        &self,
        id: String,
        name: &str,
        hint: &str,
        state: (bool, bool),
        cx: &mut Context<Self>,
        change: impl Fn(&mut App, bool) + 'static,
    ) -> Stateful<Div> {
        let (on, enabled) = state;
        if !self.skin.scheme.style.family().flat() {
            return self
                .checkbox(id, name.to_owned(), on, enabled, cx, change)
                .aria_description(hint.to_owned())
                .when(!enabled, disabled);
        }
        let p = self.skin.palette;
        row()
            .debug_selector(|| id.clone())
            .id(id)
            .role(Role::CheckBox)
            .aria_label(name.to_owned())
            .aria_description(hint.to_owned())
            .aria_toggled(toggled(on))
            .w(unit(40.))
            .h(unit(24.))
            .flex_shrink_0()
            .rounded_full()
            .bg(if on { p.accent } else { p.strong_line })
            .border_1()
            .border_color(p.line)
            .child(
                div()
                    .size(unit(18.))
                    .rounded_full()
                    .bg(gpui::white())
                    .shadow_sm()
                    .with_spring(
                        "switch-thumb",
                        spring(self, if on { 18. } else { 2. }),
                        |d, x| d.ml(unit(x)),
                    ),
            )
            .when(!enabled, disabled)
            .when(enabled, |d| {
                d.cursor_pointer()
                    .keyboard_control()
                    .hover(|d| d.border_color(p.ink))
                    .focus_visible(|d| d.border_color(p.ink).shadow(focus_ring(p.ink, 2.)))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        change(&mut view.app, !on);
                        view.changed(cx);
                    }))
            })
    }

    pub(super) fn choices<T: Copy + PartialEq + 'static, const N: usize>(
        &self,
        name: &'static str,
        choices: [(&'static str, T); N],
        current: T,
        window: &NativeWindow,
        cx: &mut Context<Self>,
        set: impl Fn(&mut App, T) + Copy + 'static,
    ) -> Div {
        let selected = choices
            .iter()
            .position(|(_, value)| *value == current)
            .unwrap_or_default();
        let control = Segments::new(
            name,
            choices.iter().map(|(label, _)| *label).collect(),
            selected,
        )
        .equal()
        .render(self, window, cx, move |app, index| {
            set(app, choices[index].1)
        });
        self.setting_row(name, "", control)
    }
}

pub(super) struct Segments {
    name: &'static str,
    labels: Vec<&'static str>,
    index: usize,
    tabs: bool,
    enabled: bool,
    compact: bool,
    equal: bool,
}

impl Segments {
    pub(super) fn new(name: &'static str, labels: Vec<&'static str>, index: usize) -> Self {
        Self {
            name,
            labels,
            index,
            tabs: false,
            enabled: true,
            compact: false,
            equal: false,
        }
    }
    fn equal(mut self) -> Self {
        self.equal = true;
        self
    }
    pub(super) fn tabs(mut self) -> Self {
        self.tabs = true;
        self
    }
    pub(super) fn units(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self.compact = true;
        self
    }

    pub(super) fn render(
        self,
        view: &Window,
        window: &NativeWindow,
        cx: &mut Context<Window>,
        set: impl Fn(&mut App, usize) + Copy + 'static,
    ) -> Stateful<Div> {
        let Self {
            name,
            labels,
            index,
            tabs,
            enabled,
            compact,
            equal,
        } = self;
        let p = view.skin.palette;
        let family = view.skin.scheme.style.family();
        let font = if compact { 12. } else { 13.5 };
        let measured: Vec<_> = labels
            .iter()
            .map(|text| view.setting_text_width(window, text, font))
            .collect();
        let widths: Vec<_> = measured
            .iter()
            .map(|w| {
                if equal {
                    84.
                } else if compact {
                    w + 12.
                } else {
                    (w + 32.).max(84.)
                }
            })
            .collect();
        let total: f32 = widths.iter().sum();
        let left = widths[..index].iter().sum::<f32>() / total;
        let knob = if family.flat() {
            div()
                .bg(p.surface)
                .border_1()
                .border_color(p.line)
                .rounded(view.skin.round(8.))
        } else {
            view.skin.button(family == Family::Gel)
        };
        let base = if family.flat() {
            row().bg(p.hover).rounded(view.skin.round(10.))
        } else {
            view.skin.field(false).flex().items_center()
        };
        let container = base
            .id(format!("segments-{name}"))
            .role(if tabs {
                Role::TabList
            } else {
                Role::RadioGroup
            })
            .aria_label(name)
            .relative()
            .min_w_0()
            .max_w_full()
            .w(unit(total))
            .h(unit(34.))
            .flex_shrink_0()
            .when(compact, |d| d.flex_1())
            .when(!enabled, disabled)
            .child(
                div().absolute().inset_0().child(
                    div()
                        .absolute()
                        .h_full()
                        .w(relative(widths[index] / total))
                        .p(unit(3.))
                        .child(knob.size_full())
                        .with_spring("marker", spring(view, left), |d, x| d.left(relative(x))),
                ),
            );
        let inset = if tabs {
            0.
        } else if compact {
            130.
        } else {
            54.
        };
        let available = (view.content_width() - inset).max(80.).min(total);
        let last = labels.len() - 1;
        container.children(labels.into_iter().enumerate().map(|(i, text)| {
            let chosen = i == index;
            let fraction = widths[i] / total;
            let size = (font * (available * fraction - 6.) / measured[i].max(1.)).clamp(8., font);
            row()
                .id(i)
                .debug_selector(|| format!("{name}-{text}"))
                .role(if tabs { Role::Tab } else { Role::RadioButton })
                .aria_label(text)
                .when(tabs, |d| d.aria_selected(chosen))
                .when(!tabs, |d| d.aria_toggled(toggled(chosen)))
                .w(relative(fraction))
                .h_full()
                .justify_center()
                .rounded(view.skin.round(8.))
                .text_size(unit(size))
                .line_height(unit(16.))
                .text_color(if chosen && family == Family::Gel {
                    p.accent_ink
                } else if chosen {
                    p.ink
                } else {
                    p.muted
                })
                .when(chosen, |d| d.font_weight(FontWeight::SEMIBOLD))
                .child(label(text).text_center())
                .map(|d| {
                    if !enabled {
                        return d.a11y_synthetic_children(|tree| tree.parent_node().set_disabled());
                    }
                    d.cursor_pointer()
                        .keyboard_control()
                        .hover(|d| d.bg(p.hover))
                        .focus_visible(|d| d.border_2().border_color(p.accent))
                        .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                            let next = match event.keystroke.key.as_str() {
                                "left" | "up" if i > 0 => {
                                    window.focus_prev(cx);
                                    i - 1
                                }
                                "right" | "down" if i < last => {
                                    window.focus_next(cx);
                                    i + 1
                                }
                                _ => return,
                            };
                            cx.stop_propagation();
                            set(&mut view.app, next);
                            view.changed(cx);
                        }))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            cx.stop_propagation();
                            if !chosen {
                                set(&mut view.app, i);
                                view.changed(cx);
                            }
                        }))
                })
        }))
    }
}

pub(super) struct Slider {
    pub name: &'static str,
    pub last: usize,
    pub index: usize,
    pub text: String,
    pub enabled: bool,
    pub gradient: Option<Div>,
}

pub(super) fn slider_key(key: &str, index: usize, last: usize) -> Option<usize> {
    match key {
        "left" | "down" => Some(index.saturating_sub(1)),
        "right" | "up" => Some((index + 1).min(last)),
        "home" => Some(0),
        "end" => Some(last),
        _ => None,
    }
}

pub(super) fn slider_position(x: f32, width: f32, last: usize) -> usize {
    ((x / width.max(1.)).clamp(0., 1.) * last as f32).round() as usize
}

impl Slider {
    pub(super) fn render(
        self,
        view: &Window,
        cx: &mut Context<Window>,
        set: impl Fn(&mut App, usize) + Copy + 'static,
    ) -> Stateful<Div> {
        let Self {
            name,
            last,
            index,
            text,
            enabled,
            gradient,
        } = self;
        let p = view.skin.palette;
        let at = index as f32 / last as f32;
        let track = gradient.unwrap_or_else(|| {
            row()
                .h(unit(4.))
                .w_full()
                .rounded_full()
                .bg(p.strong_line)
                .child(
                    div()
                        .absolute()
                        .h_full()
                        .rounded_full()
                        .bg(p.accent)
                        .w(relative(at)),
                )
                .justify_between()
                .children((0..=last).map(|i| {
                    div().size(unit(4.)).rounded_full().bg(if i <= index {
                        p.accent_ink
                    } else {
                        p.muted
                    })
                }))
        });
        let bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let measured = bounds.clone();
        let thumb = div()
            .absolute()
            .size(unit(18.))
            .ml(unit(-9.))
            .rounded_full()
            .border_2()
            .border_color(p.accent)
            .bg(gpui::white())
            .shadow_sm()
            // Keep the thumb and the track on the same step while dragging.
            .with_spring(
                "thumb",
                if view.app.dragging {
                    spring(view, at).playback(SpringPlayback::Completed)
                } else {
                    spring(view, at)
                },
                |d, x| d.left(relative(x)),
            );
        let base = row()
            .w_full()
            .h(unit(28.))
            .px(unit(10.))
            .rounded(view.skin.round(7.))
            .on_children_prepainted(move |children, _, _| {
                measured.set(children.first().copied().unwrap_or_default());
            })
            .child(row().relative().w_full().h_full().child(track).child(thumb))
            .id(format!("slider-{name}"))
            .debug_selector(|| format!("{name}-slider"))
            .role(Role::Slider)
            .aria_label(format!("{name}, slider"))
            .aria_value(text)
            .aria_numeric_value(index as f64)
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(last as f64)
            .aria_orientation(Orientation::Horizontal)
            .aria_numeric_value_step(1.);
        if !enabled {
            return disabled(base);
        }
        let change = move |view: &mut Window, next: usize, cx: &mut Context<Window>| {
            if next != index {
                set(&mut view.app, next);
                view.changed(cx);
            }
        };
        let pointer = move |x: Pixels| {
            let b = bounds.get();
            slider_position((x - b.origin.x).into(), b.size.width.into(), last)
        };
        let mut slider = base
            .keyboard_control()
            .cursor_pointer()
            .hover(|d| d.bg(p.hover))
            .focus_visible(|d| d.border_2().border_color(p.accent))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &gpui::MouseDownEvent, _, cx| {
                    // GPUI starts a drag after the first motion. Keep the
                    // original track and apply the release position even if
                    // that was the only motion the compositor delivered.
                    let tab = view.app.ui.settings_tab;
                    let last_step = Cell::new(index);
                    let step = pointer.clone();
                    let slide: Slide = Rc::new(move |app, x| {
                        if app.page == model::Page::Settings && app.ui.settings_tab == tab {
                            let next = step(x);
                            if last_step.replace(next) != next {
                                set(app, next);
                            }
                        }
                    });
                    slide(&mut view.app, event.position.x);
                    view.drag = Some(crate::ui::Drag::Slider(slide));
                    view.app.dragging = true;
                    view.changed(cx);
                }),
            )
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, _, cx| {
                if let Some(next) = slider_key(&event.keystroke.key, index, last) {
                    cx.stop_propagation();
                    change(view, next, cx);
                }
            }));
        for action in [
            AccessibleAction::Increment,
            AccessibleAction::Decrement,
            AccessibleAction::SetValue,
        ] {
            slider = slider.on_a11y_action(
                action,
                slider_action(action, index, last, cx.weak_entity(), change),
            );
        }
        slider
    }
}

pub(super) fn slider_action(
    action: AccessibleAction,
    index: usize,
    last: usize,
    view: gpui::WeakEntity<Window>,
    change: impl Fn(&mut Window, usize, &mut Context<Window>) + 'static,
) -> impl Fn(Option<&ActionData>, &mut NativeWindow, &mut gpui::App) {
    move |data, _, cx| {
        let next = match (action, data) {
            (AccessibleAction::Increment, _) => (index + 1).min(last),
            (AccessibleAction::Decrement, _) => index.saturating_sub(1),
            (AccessibleAction::SetValue, Some(ActionData::NumericValue(n))) if n.is_finite() => {
                n.round().clamp(0., last as f64) as usize
            }
            _ => return,
        };
        let _ = view.update(cx, |view, cx| {
            // Accessibility value changes bypass keyboard and mouse dispatch.
            if !view.app.shutting_down() {
                change(view, next, cx);
            }
        });
    }
}
