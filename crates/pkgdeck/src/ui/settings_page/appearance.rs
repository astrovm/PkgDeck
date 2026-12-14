//! The preview cards use the same skin primitives as the window, even
//! when they show a different desktop from the one currently selected.
use super::*;
use crate::ui::shade;
use gpui::{hsla, point, KeyUpEvent, PathBuilder};

pub(super) const CUSTOM_HEX: &str = "Custom accent hex";

pub(super) fn set_custom(app: &mut App, color: Hsla) {
    // Preserve the hue through black, white, or completely grey. Converting
    // a neutral colour back from the saved hex would otherwise lose it.
    app.ui.settings.picker = Some(color);
    app.settings.accent = Accent::Custom;
    app.settings.custom_accent = theme::hex(color);
}

pub(super) fn roundness_text(step: usize) -> String {
    match step {
        0 => "Square".to_owned(),
        4 => "Default".to_owned(),
        _ => format!("{}%", step * 25),
    }
}

fn preview(skin: Skin) -> Div {
    let p = skin.palette;
    let line = |width, color| div().w(unit(width)).h(unit(3.)).rounded_full().bg(color);
    let side = skin
        .sidebar()
        .w(unit(30.))
        .h_full()
        .flex()
        .flex_col()
        .items_center()
        .pt(unit(15.))
        .child(skin.selection().w(unit(20.)).h(unit(9.)))
        .children((0..3).map(|_| line(14., p.muted.opacity(0.5)).mt(unit(9.))));
    let strip = if skin.scheme.style.tints_window_bar() {
        div().bg(if skin.scheme.style == Style::Glass {
            p.glass
        } else {
            p.bar
        })
    } else {
        skin.header()
            .child(line(24., p.muted.opacity(0.6)).mt(unit(5.)).ml(unit(6.)))
    };
    let panel = skin
        .panel()
        .w(unit(58.))
        .h(unit(56.))
        .ml(unit(8.))
        .flex()
        .flex_col()
        .rounded(skin.round(6.))
        .overflow_hidden()
        .child(strip.w_full().h(unit(13.)))
        .child(line(40., p.ink.opacity(0.35)).ml(unit(6.)).mt(unit(6.)))
        .child(line(29., p.ink.opacity(0.35)).ml(unit(6.)).mt(unit(5.)))
        .child(
            skin.button(true)
                .w(unit(29.))
                .h(unit(12.))
                .mt(unit(6.))
                .mr(unit(6.))
                .self_end(),
        );
    row()
        .w(unit(104.))
        .h(unit(74.))
        .overflow_hidden()
        .bg(p.canvas)
        .rounded(skin.round(8.))
        .child(side)
        .child(panel)
}

fn colour_wheel() -> Div {
    div().size(unit(19.)).child(shade::art(|bounds, window| {
        let radius = bounds.size.width * 0.5;
        let center = bounds.center();
        let edge = |turn: f32| {
            let angle = turn * std::f32::consts::TAU;
            center + point(radius * angle.cos(), radius * angle.sin())
        };
        for step in 0..24 {
            let hue = step as f32 / 24.;
            let mut slice = PathBuilder::fill();
            slice.add_polygon(&[center, edge(hue), edge(hue + 1.1 / 24.)], true);
            shade::paint(window, slice, hsla(hue, 0.8, 0.58, 1.));
        }
    }))
}

#[derive(Clone, Copy)]
enum Component {
    Hue,
    Saturation,
    Lightness,
}
impl Component {
    fn name(self) -> &'static str {
        match self {
            Self::Hue => "Hue",
            Self::Saturation => "Saturation",
            Self::Lightness => "Lightness",
        }
    }
    fn set(self, mut color: Hsla, value: f32) -> Hsla {
        match self {
            Self::Hue => color.h = value,
            Self::Saturation => color.s = value,
            Self::Lightness => color.l = value,
        }
        color
    }
    fn gradient(self, color: Hsla) -> Div {
        let count = match self {
            Self::Hue => 6,
            Self::Saturation => 1,
            Self::Lightness => 2,
        };
        let stop = |n| match self {
            Self::Hue => hsla(n as f32 / 6., 1., 0.5, 1.),
            _ => self.set(color, n as f32 / count as f32),
        };
        row()
            .w_full()
            .h(unit(10.))
            .rounded_full()
            .overflow_hidden()
            .children((0..count).map(|i| {
                div()
                    .h_full()
                    .flex_1()
                    .bg(shade::across(stop(i), stop(i + 1)))
            }))
    }
}

impl Window {
    pub(super) fn appearance_settings(
        &mut self,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) -> Div {
        column()
            .child(
                self.settings_section("Style")
                    .child(self.style_previews(window, cx)),
            )
            .child(self.colour_settings(window, cx))
            .child(self.layout_settings(window, cx))
    }

    fn style_previews(&self, window: &NativeWindow, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.skin.palette;
        row()
            .id("styles")
            .role(Role::RadioGroup)
            .aria_label("Style")
            .flex_wrap()
            // Five cards fit the widest section. Centre short rows when
            // fewer fit, without changing any card's hit target.
            .justify_center()
            .gap_x(unit(14.))
            .gap_y(unit(12.))
            .children(
                std::iter::once(None)
                    .chain(Style::ALL.map(Some))
                    .enumerate()
                    .map(|(i, choice)| {
                        let style = choice.unwrap_or_else(|| crate::ui::desktop().style());
                        let name = choice.map_or("Automatic", Style::name);
                        let current = choice
                            == (!self.app.settings.automatic_style)
                                .then_some(self.app.settings.style);
                        let scheme = theme::Scheme {
                            style,
                            tint_window_bar: self.app.settings.window_bar_tint(style),
                            ..self.skin.scheme
                        };
                        let skin = Skin {
                            scheme,
                            palette: Palette::of(scheme, p.dark),
                        };
                        let width = self.setting_text_width(window, name, 13.);
                        let size = (13. * 108. / width.max(1.)).clamp(8., 13.);
                        column()
                            .id(i)
                            .debug_selector(|| format!("style-{name}"))
                            .role(Role::RadioButton)
                            .aria_label(name)
                            .aria_toggled(controls::toggled(current))
                            .w(unit(110.))
                            .items_center()
                            .gap(unit(3.))
                            .keyboard_control()
                            .cursor_pointer()
                            .rounded(self.skin.round(12.))
                            .hover(|d| d.bg(p.hover))
                            .focus_visible(|d| d.bg(p.selection))
                            .child(
                                div()
                                    .p(unit(1.))
                                    .border_2()
                                    .rounded(self.skin.round(12.))
                                    .border_color(if current {
                                        p.accent
                                    } else {
                                        gpui::transparent_black()
                                    })
                                    .child(preview(skin)),
                            )
                            .child(
                                label(name)
                                    .text_size(unit(size))
                                    .line_height(unit(18.))
                                    .text_center()
                                    .text_color(if current { p.ink } else { p.muted })
                                    .when(current, |d| d.font_weight(FontWeight::SEMIBOLD)),
                            )
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.app.settings.automatic_style = choice.is_none();
                                view.app.settings.style = style;
                                view.changed(cx);
                            }))
                    }),
            )
    }

    fn swatches(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.skin.palette;
        let all = Accent::ALL.into_iter().chain([Accent::Custom]);
        // Eleven, six or four 26-point targets with 8-point gaps. Reserve
        // up to 56 points for the scroll track, bevel and section padding.
        // Let max_w_full wrap to three per line at the largest text size.
        let width = if self.content_width() >= 422. {
            366.
        } else if self.content_width() >= 252. {
            196.
        } else {
            128.
        };
        row()
            .id("swatches")
            .role(Role::RadioGroup)
            .aria_label("Accent")
            .flex_wrap()
            .w(unit(width))
            .max_w_full()
            .gap(unit(8.))
            .py(unit(4.))
            .children(all.map(|accent| {
                let custom = accent == Accent::Custom;
                let current = self.app.settings.accent == accent;
                let name = if custom {
                    "Custom accent"
                } else {
                    accent.name()
                };
                let color = if custom {
                    self.skin.scheme.custom_accent.unwrap_or(p.accent)
                } else {
                    Palette::of(
                        theme::Scheme {
                            accent,
                            ..Default::default()
                        },
                        p.dark,
                    )
                    .accent
                };
                let swatch = row()
                    .id(name)
                    .debug_selector(|| name.to_owned())
                    .role(if custom {
                        Role::Button
                    } else {
                        Role::RadioButton
                    })
                    .aria_label(name)
                    .aria_toggled(controls::toggled(current))
                    .when(custom, |d| {
                        d.aria_expanded(self.app.ui.settings.picker.is_some())
                    })
                    .size(unit(26.))
                    .flex_shrink_0()
                    .rounded_full()
                    .border_2()
                    .border_color(if current {
                        color
                    } else {
                        gpui::transparent_black()
                    })
                    .keyboard_control()
                    .cursor_pointer()
                    .justify_center()
                    .hover(|d| d.border_color(color.opacity(0.6)))
                    .focus_visible(|d| d.border_color(p.ink))
                    .child(if custom && !current {
                        colour_wheel()
                    } else {
                        row()
                            .size(unit(18.))
                            .rounded_full()
                            .bg(color)
                            .justify_center()
                            .when(current, |d| {
                                d.child(self.symbol(
                                    "installed",
                                    13.,
                                    crate::ui::skin::ink_on(color),
                                ))
                            })
                    })
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let state = &mut view.app.ui.settings;
                        if custom {
                            state.picker = state.picker.is_none().then_some(color);
                        } else {
                            state.picker = None;
                            view.app.settings.accent = accent;
                        }
                        view.changed(cx);
                    }));
                hint(
                    swatch,
                    self.skin,
                    if custom { "Pick a colour" } else { name },
                )
            }))
    }

    fn accent_picker(
        &mut self,
        color: Hsla,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) -> Div {
        let field = self.setting_field(
            CUSTOM_HEX,
            "Custom accent, #rrggbb",
            theme::hex(color),
            window,
            cx,
        );
        let pick = Button::new("Use colour")
            .compact(true)
            .show(self, cx, move |app| {
                set_custom(app, color);
                app.ui.settings.picker = None;
            });
        let actions = row()
            .flex_wrap()
            .gap(unit(8.))
            .child(
                div()
                    .size(unit(28.))
                    .rounded_full()
                    .bg(color)
                    .border_1()
                    .border_color(self.skin.palette.line),
            )
            .child(row().w(unit(106.)).child(field))
            .child(pick);
        column()
            .gap(unit(6.))
            .p(unit(10.))
            .bg(self.skin.palette.canvas)
            .rounded(self.skin.round(8.))
            .child(actions)
            .children(
                [Component::Hue, Component::Saturation, Component::Lightness].map(|part| {
                    let (value, last, suffix) = match part {
                        Component::Hue => (color.h, 360, "°"),
                        Component::Saturation => (color.s, 100, "%"),
                        Component::Lightness => (color.l, 100, "%"),
                    };
                    let index = (value * last as f32).round() as usize;
                    let text = format!("{index}{suffix}");
                    let slider = Slider {
                        name: part.name(),
                        index,
                        last,
                        text: text.clone(),
                        enabled: true,
                        gradient: Some(part.gradient(color)),
                    }
                    .render(self, cx, move |app, step| {
                        set_custom(app, part.set(color, step as f32 / last as f32))
                    });
                    row()
                        .id(part.name())
                        .flex_wrap()
                        .gap_x(unit(8.))
                        .child(self.muted(part.name()).w(unit(76.)))
                        .child(self.muted(text).w(unit(42.)))
                        .child(
                            div()
                                .flex_basis(unit(130.))
                                .flex_grow_1()
                                .min_w_0()
                                .child(slider),
                        )
                }),
            )
    }

    fn colour_settings(&mut self, window: &mut NativeWindow, cx: &mut Context<Self>) -> Div {
        let mut section = self.settings_section("Colours").child(self.choices(
            "Theme",
            [
                ("System", Appearance::System),
                ("Light", Appearance::Light),
                ("Dark", Appearance::Dark),
            ],
            self.app.settings.appearance,
            window,
            cx,
            |app, choice| app.settings.appearance = choice,
        ));
        let style = self.app.settings.style;
        if style == Style::Modern {
            let theme = if self.skin.palette.dark {
                self.choices(
                    "Palette",
                    [
                        ("Charcoal", DarkTheme::Charcoal),
                        ("Black", DarkTheme::Black),
                        ("Slate", DarkTheme::Slate),
                    ],
                    self.app.settings.dark_theme,
                    window,
                    cx,
                    |app, choice| app.settings.dark_theme = choice,
                )
            } else {
                self.choices(
                    "Palette",
                    [
                        ("Classic", LightTheme::Classic),
                        ("White", LightTheme::White),
                        ("Paper", LightTheme::Paper),
                    ],
                    self.app.settings.light_theme,
                    window,
                    cx,
                    |app, choice| app.settings.light_theme = choice,
                )
            };
            section = section.child(theme);
        }
        let mut accent =
            column()
                .gap(unit(6.))
                .child(self.setting_row("Accent", "", self.swatches(cx)));
        if let Some(color) = self.app.ui.settings.picker {
            accent = accent
                .child(self.accent_picker(color, window, cx))
                .on_mouse_down_out(cx.listener(|view, _, _, cx| {
                    view.app.ui.settings.picker = None;
                    view.changed(cx);
                }))
                .on_key_up(cx.listener(|view, event: &KeyUpEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        view.app.ui.settings.picker = None;
                        cx.stop_propagation();
                        view.changed(cx);
                    }
                }));
        }
        section = section.child(accent).child(self.toggle_setting(
            "Tint backgrounds",
            "",
            self.app.settings.tint_backgrounds,
            true,
            cx,
            |app, on| app.settings.tint_backgrounds = on,
        ));
        if style.tints_window_bar() {
            section = section.child(self.toggle_setting(
                "Tint window bar",
                "",
                self.app.settings.window_bar_tint(style),
                true,
                cx,
                move |app, on| app.settings.set_window_bar_tint(style, on),
            ));
        }
        section
    }

    fn layout_settings(&self, window: &NativeWindow, cx: &mut Context<Self>) -> Div {
        let s = &self.app.settings;
        let mut section = self.settings_section("Layout");
        if s.style.family() != Family::Retro {
            let index = (s.roundness * 4.).round().clamp(0., 8.) as usize;
            let text = roundness_text(index);
            let slider = Slider {
                name: "Roundness",
                last: 8,
                index,
                text: text.clone(),
                enabled: true,
                gradient: None,
            }
            .render(self, cx, |app, i| app.settings.roundness = i as f32 / 4.);
            section = section.child(self.setting_row(
                "Roundness",
                &text,
                div().w(unit(240.)).max_w_full().child(slider),
            ));
        }
        let system = self.app.platform.reduce_motion();
        section
            .child(self.choices(
                "Density",
                [
                    ("Compact", Density::Compact),
                    ("Normal", Density::Normal),
                    ("Roomy", Density::Roomy),
                ],
                s.density,
                window,
                cx,
                |app, density| app.settings.density = density,
            ))
            .child(self.choices(
                "Font",
                [
                    ("Style", Typeface::Style),
                    ("Inter", Typeface::Inter),
                    ("System", Typeface::System),
                ],
                s.typeface,
                window,
                cx,
                |app, font| app.settings.typeface = font,
            ))
            .child(self.choices(
                "Text size",
                [
                    ("Small", TextSize::Small),
                    ("Normal", TextSize::Normal),
                    ("Large", TextSize::Large),
                    ("Larger", TextSize::Larger),
                ],
                s.text_size,
                window,
                cx,
                |app, size| app.settings.text_size = size,
            ))
            .child(self.toggle_setting(
                "Animations",
                if system { "Off in system settings" } else { "" },
                !self.app.reduce_motion(),
                !system,
                cx,
                |app, on| app.settings.reduce_motion = !on,
            ))
    }
}
