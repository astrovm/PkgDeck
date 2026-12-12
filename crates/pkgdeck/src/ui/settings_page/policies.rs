use super::*;
use crate::settings::{FoundUpdates, TrayIcon};
use pkgdeck_core::unattended::{unattended, Unattended};

/// Why a switch that needs background checks is off.
pub(super) const NEEDS_BACKGROUND: &str = "Needs Background checks";

/// The sources automatic updates can install from: found, turned on, and
/// able to update without you. By name.
pub(super) fn automatic_sources(
    catalog: &[model::Source],
    enabled: &std::collections::HashSet<String>,
) -> Vec<String> {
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

/// Turns background checks on or off. Off also stops starting at login;
/// false when that couldn't be undone.
pub(super) fn set_background(app: &mut App, on: bool) -> bool {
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

/// The sources whose new releases can wait: found, turned on and able to
/// update. By name.
pub(super) fn waiting_sources(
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

/// Package managers that manage repositories in PkgDeck.
const REPOSITORY_SOURCES: [&str; 5] = ["flatpak", "fwupd", "apt", "dnf", "zypper"];

/// The package managers worth a switch: found here, or found but failing
/// their check, by name.
pub(super) fn shown_sources(catalog: &[model::Source]) -> Vec<model::Source> {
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

pub(super) fn set_login(app: &mut App, on: bool) {
    if app.settings.background_mode && app.platform.tray_available() && app.c().set_autostart(on) {
        app.settings.autostart = on;
    }
}

pub(super) fn tray_hint(background: bool, icon: TrayIcon) -> String {
    match icon {
        _ if !background => NEEDS_BACKGROUND.into(),
        TrayIcon::Never => format!("Open PkgDeck from your apps. Quit with {}", keys("Ctrl+Q")),
        _ => String::new(),
    }
}

pub(super) fn install_state(app: &App, source: &str) -> (bool, bool) {
    let enabled =
        !app.settings.system_approval.is_empty() || unattended(source) != Unattended::Approved;
    (
        enabled && app.settings.installs_automatically(source),
        enabled,
    )
}

pub(super) fn set_install(app: &mut App, source: &str, on: bool) {
    app.settings.set_installs_automatically(source, on);
    let manual = app.settings.manual_sources.clone();
    app.c().set_manual_sources(manual);
}

pub(super) fn set_wait(app: &mut App, source: &str, on: bool) {
    let mut wait = app.release_wait.clone();
    wait.skipped.retain(|s| s != source);
    if !on {
        wait.skipped.push(source.to_owned());
    }
    app.set_release_wait(wait);
}

pub(super) fn password_visible(app: &App) -> bool {
    app.settings.auto_update || !app.settings.system_approval.is_empty()
}

pub(super) fn test_available(app: &App) -> bool {
    app.settings.background_mode && app.platform.notifications_available()
}

impl Window {
    pub(in crate::ui) fn auto_update_row(&mut self, cx: &mut Context<Self>) -> Div {
        let background = self.app.settings.background_mode;
        self.toggle_setting(
            "Update automatically",
            if background {
                "After each check"
            } else {
                NEEDS_BACKGROUND
            },
            self.app.settings.auto_update,
            background,
            cx,
            |app, on| {
                app.settings.auto_update = on;
                app.c().set_auto_update(on);
            },
        )
    }
    pub(in crate::ui) fn auto_clean_row(&mut self, cx: &mut Context<Self>) -> Div {
        let background = self.app.settings.background_mode;
        self.toggle_setting(
            "Clean automatically",
            if background {
                "Once a day. Cleans what's checked on Clean"
            } else {
                NEEDS_BACKGROUND
            },
            self.app.settings.auto_clean,
            background,
            cx,
            |app, on| {
                app.settings.auto_clean = on;
                let at = app.settings.auto_cleaned_at;
                app.c().set_auto_clean(on, at);
            },
        )
    }
    pub(in crate::ui) fn password_row(&mut self, enabled: bool, cx: &mut Context<Self>) -> Div {
        let error = self.app.ctl.approval_error().to_string();
        let control = self.toggle_setting(
            "Skip the password",
            "For automatic updates of system packages",
            !self.app.settings.system_approval.is_empty(),
            enabled,
            cx,
            |app, on| {
                app.c().allow_system_updates(on);
                app.react();
            },
        );
        column()
            .gap(unit(4.))
            .child(control)
            .when(!error.is_empty(), |d| {
                d.child(
                    label(error.clone())
                        .id("approval-error")
                        .role(Role::Alert)
                        .aria_label(error)
                        .text_color(self.skin.palette.danger),
                )
            })
    }
    pub(in crate::ui) fn login_row(&mut self, cx: &mut Context<Self>) -> Div {
        let background = self.app.settings.background_mode;
        self.toggle_setting(
            "Start at login",
            if background { "" } else { NEEDS_BACKGROUND },
            self.app.settings.autostart,
            background && self.app.platform.tray_available(),
            cx,
            set_login,
        )
    }

    pub(super) fn charger_row(&self, hint: &str, cx: &mut Context<Self>) -> Div {
        self.toggle_setting(
            "Wait for the charger",
            hint,
            self.app.settings.wait_for_charger,
            true,
            cx,
            |app, on| {
                app.settings.wait_for_charger = on;
                app.apply_waits();
            },
        )
    }

    fn status_line(&self, icon: &str, text: String, color: Hsla) -> Div {
        row()
            .gap(unit(8.))
            .text_color(color)
            .child(self.icon(icon, 18., color))
            .child(
                label(text.clone())
                    .id(format!("status-{text}"))
                    .role(Role::Status)
                    .aria_label(text)
                    .flex_1(),
            )
    }

    pub(super) fn update_settings(
        &mut self,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) -> Div {
        column()
            .child(self.checks_section(window, cx))
            .child(self.automatic_section(window, cx))
            .child(self.releases_section(window, cx))
            .child(self.notifications_section(cx))
    }

    fn checks_section(&mut self, window: &mut NativeWindow, cx: &mut Context<Self>) -> Div {
        let background = self.app.settings.background_mode;
        let mut section = self.settings_section("Checks").child(self.toggle_setting(
            "Background checks",
            "Keeps checking after you close the window",
            background,
            true,
            cx,
            |app, on| {
                set_background(app, on);
            },
        ));
        if self.app.platform.tray_available() {
            let name = if cfg!(target_os = "macos") {
                "Menu bar icon"
            } else {
                "Tray icon"
            };
            let icons = [TrayIcon::Always, TrayIcon::Updates, TrayIcon::Never];
            let selected = self.app.settings.tray_icon;
            let index = icons
                .iter()
                .position(|i| *i == selected)
                .unwrap_or_default();
            let control = Segments::new(name, vec!["Always", "With updates", "Never"], index)
                .render(self, window, cx, move |app, i| {
                    app.settings.tray_icon = icons[i];
                    app.sync_tray();
                });
            section =
                section.child(self.setting_row(name, &tray_hint(background, selected), control));
        }
        section = section.child(self.duration_row(DurationSetting::Interval, window, cx));
        if cfg!(any(target_os = "linux", target_os = "macos")) {
            section = section.child(self.login_row(cx));
        }
        if let Some(at) = self.app.background.last_check {
            let count = self.app.background.available;
            let text = format!(
                "Checked {}, {count} update{}",
                model::short_datetime(at),
                if count == 1 { "" } else { "s" }
            );
            section = section.child(self.status_line("refresh", text, self.skin.palette.muted));
        }
        section
    }

    fn manager_switch(
        &self,
        group: &'static str,
        source: &str,
        hint: &str,
        state: (bool, bool),
        cx: &mut Context<Self>,
        change: impl Fn(&mut App, &str, bool) + 'static,
    ) -> Div {
        let name = model::source_name(source);
        let id = format!("{group}-{source}");
        let key = source.to_owned();
        let switch = self.setting_switch(id, name, hint, state, cx, move |app, on| {
            change(app, &key, on)
        });
        row()
            .gap(unit(8.))
            .min_h(unit(30.))
            .child(self.icon(source, 20., self.skin.palette.accent))
            .child(
                row()
                    .id(format!("label-{group}-{source}"))
                    .flex_1()
                    .flex_wrap()
                    .gap_x(unit(8.))
                    .child(label(name.to_owned()))
                    .when(!hint.is_empty(), |d| d.child(self.muted(hint.to_owned()))),
            )
            .child(switch)
    }

    fn automatic_section(&mut self, window: &NativeWindow, cx: &mut Context<Self>) -> Div {
        let background = self.app.settings.background_mode;
        let name = "When updates are found";
        let index = FoundUpdates::ALL
            .iter()
            .position(|i| *i == self.app.settings.found_updates())
            .unwrap_or_default();
        let control = Segments::new(
            name,
            FoundUpdates::ALL.map(FoundUpdates::name).to_vec(),
            index,
        )
        .render(self, window, cx, |app, i| {
            app.settings.set_found_updates(FoundUpdates::ALL[i]);
            let auto = app.settings.auto_update;
            app.c().set_auto_update(auto);
        });
        let mut section = self
            .settings_section("Automatic updates")
            .child(self.setting_row(
                name,
                if background {
                    "After each check"
                } else {
                    NEEDS_BACKGROUND
                },
                control,
            ));
        if self.app.settings.auto_update {
            let sources = automatic_sources(&self.app.catalog, &self.app.enabled_sources());
            if !sources.is_empty() {
                let list = column()
                    .id("install-from")
                    .role(Role::Group)
                    .aria_label("Install from")
                    .gap(unit(4.))
                    .child(label("Install from"))
                    .children(sources.iter().map(|source| {
                        let state = install_state(&self.app, source);
                        let hint = if state.1 {
                            ""
                        } else {
                            "Needs Skip the password"
                        };
                        self.manager_switch("install", source, hint, state, cx, set_install)
                    }));
                section = section.child(list);
            }
            section = section
                .child(self.toggle_setting(
                    "Allow removals",
                    "Like an old kernel replaced by a new one",
                    self.app.settings.allow_removals,
                    true,
                    cx,
                    |app, on| {
                        app.settings.allow_removals = on;
                        app.c().set_allow_removals(on);
                    },
                ))
                .child(self.charger_row("Cleaning waits too", cx));
            if cfg!(target_os = "linux") {
                section = section.child(self.toggle_setting(
                    "Wait on metered connections",
                    "Like a phone's hotspot",
                    self.app.settings.wait_for_unmetered,
                    true,
                    cx,
                    |app, on| {
                        app.settings.wait_for_unmetered = on;
                        app.apply_waits();
                    },
                ));
            }
        }
        if password_visible(&self.app) {
            section = section.child(self.password_row(true, cx));
        }
        if let Some(waiting) = self
            .app
            .background
            .waiting_text()
            .filter(|_| background && self.app.settings.auto_update)
        {
            section = section.child(self.status_line("clock", waiting, self.skin.palette.muted));
        }
        section
    }

    fn releases_section(&mut self, window: &mut NativeWindow, cx: &mut Context<Self>) -> Div {
        let mut section = self
            .settings_section("New releases")
            .child(self.toggle_setting(
                "Wait for new releases",
                "Automatic updates and Update all skip what's too new. System updates never wait",
                self.app.release_wait.enabled,
                true,
                cx,
                |app, on| {
                    let mut wait = app.release_wait.clone();
                    wait.enabled = on;
                    app.set_release_wait(wait);
                },
            ));
        if self.app.release_wait.enabled {
            section = section.child(self.duration_row(DurationSetting::Release, window, cx));
            let sources = waiting_sources(&self.app.catalog, &self.app.enabled_sources());
            if !sources.is_empty() {
                section = section.child(column().gap(unit(4.)).child(label("Wait for")).children(
                    sources.iter().map(|source| {
                        self.manager_switch(
                            "wait",
                            source,
                            "",
                            (!self.app.release_wait.skipped.contains(source), true),
                            cx,
                            set_wait,
                        )
                    }),
                ));
            }
        }
        if let Some(error) = &self.app.release_wait_error {
            section = section.child(self.status_line(
                "warning",
                error.clone(),
                self.skin.palette.warning,
            ));
        }
        section
    }

    fn notifications_section(&self, cx: &mut Context<Self>) -> Div {
        let platform = &self.app.platform;
        let warning = if !platform.tray_available() {
            Some(if cfg!(target_os = "macos") {
                "No menu bar icon, so no notifications"
            } else {
                "No system tray, so no notifications"
            })
        } else if !platform.notifications_available() {
            Some(if cfg!(target_os = "macos") {
                "Off in System Settings"
            } else {
                "This system tray can't show notifications"
            })
        } else if platform.permission_needed() {
            Some("Allow PkgDeck to show its own icon")
        } else {
            None
        };
        let available = test_available(&self.app);
        let actions = row()
            .flex_wrap()
            .gap(unit(8.))
            .child(
                Button::new("Test notification")
                    .icon("bell")
                    .compact(true)
                    .enabled(available)
                    .show(self, cx, |app| {
                        if app.platform.permission_needed() {
                            app.platform.request_permission();
                        }
                        app.platform
                            .notify("PkgDeck test", "Notifications are working.");
                    })
                    .when(!available, |d| {
                        d.a11y_synthetic_children(|tree| tree.parent_node().set_disabled())
                    }),
            )
            .when(platform.permission_needed(), |d| {
                d.child(
                    Button::new("Notification settings")
                        .compact(true)
                        .show(self, cx, |app| app.platform.open_notification_settings()),
                )
            });
        self.settings_section("Notifications")
            .when_some(warning, |d, text| {
                d.child(self.status_line("warning", text.into(), self.skin.palette.warning))
            })
            .child(actions)
    }

    pub(super) fn source_settings(&self, cx: &mut Context<Self>) -> Div {
        let enabled = self.app.enabled_sources();
        let mut section = self
            .settings_section("Package managers")
            .gap(unit(6.))
            .when(self.app.catalog.is_empty(), |d| {
                d.child(
                    self.muted("Looking for package managers…")
                        .id("checking-sources")
                        .role(Role::Status)
                        .aria_label("Looking for package managers…"),
                )
            });
        for entry in shown_sources(&self.app.catalog) {
            let on = enabled.contains(&entry.source);
            let can = !self.app.writing && (!on || self.app.can_turn_off(&entry.source));
            section = section.child(self.manager_switch(
                "source",
                &entry.source,
                "",
                (on, can),
                cx,
                |app, key, on| app.set_source_enabled(key, on),
            ));
            if entry.check_failed {
                section = section.child(
                    row()
                        .gap(unit(8.))
                        .child(
                            self.muted(entry.summary.clone())
                                .id(format!("failure-{}", entry.source))
                                .role(Role::Alert)
                                .aria_label(entry.summary)
                                .flex_1()
                                .text_color(self.skin.palette.danger),
                        )
                        .child(
                            Button::new("Retry")
                                .id(format!("retry-{}", entry.source))
                                .icon("refresh")
                                .compact(true)
                                .plain(true)
                                .show(self, cx, |app| {
                                    app.c().recheck_sources();
                                    app.react();
                                }),
                        ),
                );
            }
        }
        if REPOSITORY_SOURCES.iter().any(|id| self.app.available(id)) {
            section = section.child(
                row().pt(unit(6.)).child(
                    Button::new("Repositories")
                        .icon("sources")
                        .compact(true)
                        .enabled(!self.app.busy)
                        .show(self, cx, |app| {
                            app.ui.repos_open = true;
                            app.c().load_repositories();
                            app.react();
                        })
                        .when(self.app.busy, |d| {
                            d.a11y_synthetic_children(|tree| tree.parent_node().set_disabled())
                        }),
                ),
            );
        }
        section
    }
}
