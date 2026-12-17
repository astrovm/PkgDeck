use super::*;

/// `path` with the home folder written as `~`.
pub(super) fn shown_folder(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// Saves `projects` when they differ from `before`. None when there is
/// nothing to save, else why saving failed, if it did.
pub(super) fn save_changed(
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

impl State {
    fn projects(&mut self) -> &mut ProjectSettings {
        self.projects
            .get_or_insert_with(|| ProjectSettings::load(&Host::current()))
    }

    pub(super) fn edit_projects(&mut self, edit: impl FnOnce(&mut ProjectSettings)) {
        let projects = self.projects();
        let before = projects.clone();
        edit(projects);
        if let Some(error) = save_changed(&Host::current(), projects, &before) {
            self.project_error = error;
        }
    }
}

impl Window {
    pub(super) fn clean_settings(
        &mut self,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) -> Div {
        let background = self.app.settings.background_mode;
        let mut automatic = self
            .settings_section("Automatic cleaning")
            .child(self.auto_clean_row(cx))
            .child(self.toggle_setting(
                "Clean finished worktrees",
                if background {
                    "Once a day. Keeps branches"
                } else {
                    NEEDS_BACKGROUND
                },
                self.app.settings.auto_clean_worktrees,
                background,
                cx,
                |app, on| {
                    app.settings.auto_clean_worktrees = on;
                    app.ctl.set_auto_clean_worktrees(on);
                },
            ));
        if self.app.settings.auto_clean || self.app.settings.auto_clean_worktrees {
            automatic = automatic.child(self.charger_row("Automatic updates wait too", cx));
        }
        let actions = row()
            .flex_wrap()
            .gap(unit(8.))
            .when(!background, |d| {
                d.child(Button::new("Turn on Background checks").compact(true).show(
                    self,
                    cx,
                    |app| {
                        set_background(app, true);
                    },
                ))
            })
            .child(
                Button::new("Choose what to clean")
                    .icon("remove")
                    .compact(true)
                    .show(self, cx, |app| {
                        app.ui.cleanup_choices_open = true;
                        app.open_page(model::Page::Clean);
                    }),
            );
        let projects = self.app.ui.settings.projects();
        let protection = projects.worktree_protection;
        let folders = projects.folders.clone();
        let old = self
            .settings_section("Old projects")
            .child(self.duration_row(DurationSetting::Projects, window, cx))
            .child(self.protection_choices(protection, cx))
            .child(self.project_folders(folders, cx));
        column().child(automatic.child(actions)).child(old)
    }

    fn protection_choices(&self, current: WorktreeProtection, cx: &mut Context<Self>) -> Div {
        let p = self.skin.palette;
        let heading = "Worktrees with uncommitted files";
        let choices = column()
            .id("worktree-protection")
            .role(Role::RadioGroup)
            .aria_label(heading)
            .children(WorktreeProtection::ALL.into_iter().map(|choice| {
                let selected = choice == current;
                let color = if choice == WorktreeProtection::AnyLocalFiles {
                    p.muted
                } else {
                    p.warning
                };
                let dot = row()
                    .size(unit(18.))
                    .flex_shrink_0()
                    .mt(unit(2.))
                    .rounded_full()
                    .border_2()
                    .border_color(if selected { p.accent } else { p.strong_line })
                    .justify_center()
                    .when(selected, |d| {
                        d.child(div().size(unit(8.)).rounded_full().bg(p.accent))
                    });
                row()
                    .id(choice.name())
                    .debug_selector(|| choice.name().to_owned())
                    .role(Role::RadioButton)
                    .aria_label(choice.name())
                    .aria_description(choice.description())
                    .aria_toggled(controls::toggled(selected))
                    .items_start()
                    .gap(unit(10.))
                    .py(unit(4.))
                    .keyboard_control()
                    .cursor_pointer()
                    .rounded(self.skin.round(6.))
                    .hover(|d| d.bg(p.hover))
                    .focus_visible(|d| d.border_2().border_color(p.accent))
                    .child(dot)
                    .child(
                        column()
                            .flex_1()
                            .child(
                                label(choice.name())
                                    .when(selected, |d| d.font_weight(FontWeight::SEMIBOLD)),
                            )
                            .child(self.muted(choice.description()).text_color(color)),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.app
                            .ui
                            .settings
                            .edit_projects(|projects| projects.worktree_protection = choice);
                        view.changed(cx);
                    }))
            }));
        column().gap(unit(4.)).child(label(heading)).child(choices)
    }

    fn project_folders(&self, paths: Vec<PathBuf>, cx: &mut Context<Self>) -> Div {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let mut folders = column().gap(unit(6.)).child(label("Folders"));
        for (index, path) in paths.into_iter().enumerate() {
            let shown = shown_folder(&path, home.as_deref());
            let remove = Button::new(format!("Remove folder {shown}"))
                .id(("remove-folder", index))
                .icon("remove")
                .icon_only(true)
                .plain(true)
                .compact(true)
                .tooltip("Remove folder")
                .show(self, cx, move |app| {
                    app.ui.settings.edit_projects(|projects| {
                        if projects.folders.get(index) == Some(&path) {
                            projects.folders.remove(index);
                        }
                    })
                });
            folders = folders.child(
                row()
                    .id(("folder", index))
                    .gap(unit(6.))
                    .child(label(shown).flex_1())
                    .child(remove),
            );
        }
        folders
            .child(
                row().child(Button::new("Add folder").compact(true).icon("add").show(
                    self,
                    cx,
                    move |app| {
                        let mut dialog = rfd::FileDialog::new().set_title("Look for projects in");
                        if let Some(home) = &home {
                            dialog = dialog.set_directory(home);
                        }
                        if let Some(folder) = dialog.pick_folder() {
                            app.ui
                                .settings
                                .edit_projects(|projects| projects.add_folder(folder));
                        }
                    },
                )),
            )
            .when_some(self.app.ui.settings.project_error.clone(), |d, error| {
                d.child(
                    label(error.clone())
                        .id("project-error")
                        .role(Role::Alert)
                        .aria_label(error)
                        .text_color(self.skin.palette.danger),
                )
            })
    }
}
