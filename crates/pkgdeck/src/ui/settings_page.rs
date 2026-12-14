//! Settings: how PkgDeck looks, when it checks for updates, which package
//! managers it uses, where Clean looks for old projects, what it is, and
//! its keyboard shortcuts.

use super::{
    scrollbar::Track,
    skin::Skin,
    theme::{self, Palette},
    widgets::*,
    window::Window,
};
use crate::{
    app::App,
    model,
    settings::{
        Accent, Appearance, DarkTheme, Density, Family, LightTheme, Style, TextSize, Typeface,
    },
};
use gpui::{
    div, prelude::*, relative, Div, FontWeight, Hsla, Role, Stateful, Toggled,
    Window as NativeWindow,
};
use pkgdeck_core::{
    backends::{ProjectSettings, WorktreeProtection},
    host::Host,
};
use std::path::{Path, PathBuf};

mod appearance;
mod clean;
mod controls;
mod durations;
mod policies;
#[cfg(test)]
mod tests;

use controls::{Segments, Slider};
use durations::DurationSetting;
use policies::{set_background, NEEDS_BACKGROUND};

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

pub(super) type Slide = std::rc::Rc<dyn Fn(&mut App, gpui::Pixels)>;

#[derive(Default)]
pub(super) struct State {
    projects: Option<ProjectSettings>,
    project_error: Option<String>,
    units: [Option<usize>; 3],
    picker: Option<Hsla>,
}

impl Window {
    pub(super) fn settings(&mut self, window: &mut NativeWindow, cx: &mut Context<Self>) -> Div {
        let tab = self.app.ui.settings_tab;
        let tabs = Segments::new("Settings", Tab::ALL.map(Tab::name).to_vec(), tab as usize)
            .tabs()
            .render(self, window, cx, |app, index| {
                app.ui.settings_tab = Tab::ALL[index];
                app.ui.settings.picker = None;
            });
        let body = match tab {
            Tab::Appearance => self.appearance_settings(window, cx),
            Tab::Updates => self.update_settings(window, cx),
            Tab::Sources => self.source_settings(cx),
            Tab::Clean => self.clean_settings(window, cx),
            Tab::About => self.about_settings(cx),
        };
        let scroll = self.settings_scroll[tab as usize].clone();
        let keyboard_scroll = scroll.clone();
        let page = div()
            .id(("settings-scroll", tab as usize))
            .role(Role::TabPanel)
            .aria_label(tab.name())
            .focusable()
            .tab_stop(true)
            .on_key_down(cx.listener(move |view, event: &gpui::KeyDownEvent, _, cx| {
                let distance = keyboard_scroll.bounds().size.height * 0.9;
                let mut offset = keyboard_scroll.offset();
                match event.keystroke.key.as_str() {
                    "pageup" => offset.y += distance,
                    "pagedown" => offset.y -= distance,
                    _ => return,
                }
                keyboard_scroll.set_offset(offset);
                cx.stop_propagation();
                view.changed(cx);
            }))
            .size_full()
            .overflow_y_scroll()
            .follow_focus(&scroll)
            .pr(unit(if self.skin.scheme.style.family().flat() {
                10.
            } else {
                16.
            }))
            .child(body.w_full().max_w(unit(760.)).gap(unit(14.)).pb(unit(20.)));
        column()
            .flex_1()
            .w_full()
            .gap(unit(12.))
            .child(tabs)
            .child(self.scrolling(Track::Area(scroll), page, window, cx))
    }

    fn settings_section(&self, title: &'static str) -> Div {
        let spacing = self.skin.scheme.density.scale();
        self.skin
            .panel()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .min_w_0()
            .px(unit(18.))
            .py(unit(16. * spacing))
            .gap(unit(14. * spacing))
            .text_size(unit(14.5))
            .line_height(unit(20.))
            .when(!title.is_empty(), |d| {
                d.child(
                    label(title)
                        .id(format!("settings-heading-{title}"))
                        .role(Role::Heading)
                        .aria_label(title)
                        .aria_level(2)
                        .text_size(unit(14.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
            })
    }

    fn about_settings(&self, cx: &mut Context<Self>) -> Div {
        let p = self.skin.palette;
        let s = self.skin.scheme;
        let info = row()
            .flex_wrap()
            .gap(unit(10.))
            .child(theme::logo(
                theme::logo_tint(s.accent, s.custom_accent),
                40. * self.scale,
            ))
            .child(
                column()
                    .id("about-version")
                    .role(Role::Group)
                    .aria_label(format!(
                        "PkgDeck {}. Made with love by astro",
                        self.app.ctl.version()
                    ))
                    .flex_grow_1()
                    .child(title(format!("PkgDeck {}", self.app.ctl.version())))
                    .child(
                        row()
                            .gap(unit(4.))
                            .child(self.muted("Made with"))
                            .child(self.icon("heart", 14., p.heart))
                            .child(self.muted("by astro")),
                    ),
            )
            .child(
                Button::new("GitHub")
                    .icon("external")
                    .show(self, cx, |app| {
                        app.platform.open("https://github.com/astrovm/PkgDeck")
                    }),
            );
        // Two equal columns at 620 points, stacked in reading order below that.
        let shortcuts = row().items_start().flex_wrap().gap(unit(20.)).children(
            SHORTCUTS.chunks(SHORTCUTS.len().div_ceil(2)).map(|chunk| {
                column()
                    .flex_basis(unit(300.))
                    .flex_grow_1()
                    .gap(unit(8.))
                    .children(chunk.iter().map(|(name, key)| {
                        row()
                            .id(format!("shortcut-{key}"))
                            .role(Role::Group)
                            .aria_label(*name)
                            .aria_keyshortcuts(keys(key))
                            .aria_value(keys(key))
                            .gap(unit(8.))
                            .child(label(*name).flex_1().text_size(unit(13.)))
                            .child(
                                self.muted(keys(key))
                                    .flex_shrink_0()
                                    .font_family("monospace")
                                    .text_size(unit(12.))
                                    .bg(p.canvas)
                                    .border_1()
                                    .border_color(p.line)
                                    .rounded(self.skin.round(6.))
                                    .px(unit(7.))
                                    .py(unit(2.)),
                            )
                    }))
            }),
        );
        column()
            .child(self.settings_section("").child(info))
            .child(self.settings_section("Keyboard shortcuts").child(shortcuts))
    }
}
