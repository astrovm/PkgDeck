//! Editors are scoped to the installed AppImage, including unsaved text
//! and validation errors. The parent owns the GPUI input entities.

use super::{controls, line, title, unit, App, Button, LaunchDraft, Variable, Window};
use crate::{model::LaunchSettings, ui::widgets::Field};
use gpui::{prelude::*, Div, KeyDownEvent, Role, Window as NativeWindow};

impl LaunchDraft {
    pub(super) fn new(identity: &str, settings: &LaunchSettings) -> Self {
        Self {
            identity: identity.into(),
            arguments: settings.arguments.clone(),
            environment: settings.environment.clone(),
            from: (settings.arguments.clone(), settings.environment.clone()),
        }
    }

    pub(super) fn current(&self, identity: &str, settings: &LaunchSettings) -> bool {
        self.identity == identity
            && self.from.0 == settings.arguments
            && self.from.1 == settings.environment
    }

    pub(super) fn edited(&self) -> bool {
        self.arguments != self.from.0 || self.environment != self.from.1
    }

    pub(super) fn variables_json(&self) -> String {
        serde_json::Value::Array(
            self.environment
                .iter()
                .map(|variable| serde_json::json!({"name": variable.name, "value": variable.value}))
                .collect(),
        )
        .to_string()
    }
}

fn save_launch(app: &mut App, raw: usize) {
    let Some(draft) = app.ui.launch_draft.as_ref().filter(|draft| draft.edited()) else {
        return;
    };
    let arguments = draft.arguments.clone();
    let variables = draft.variables_json();
    let error = app
        .c()
        .save_app_launch_settings(raw as i32, arguments.into(), variables.into())
        .to_string();
    if error.is_empty() {
        app.reread_app_info();
        app.ui.launch_draft = None;
    }
    app.ui.launch_save_error = error;
}

fn save_source(app: &mut App, raw: usize) {
    let Some((_, text)) = &app.ui.source_draft else {
        return;
    };
    if text == app.update_source.github.as_deref().unwrap_or_default() {
        return;
    }
    let github = text.clone();
    let error = app
        .c()
        .save_app_update_source(raw as i32, github.into())
        .to_string();
    if error.is_empty() {
        app.reread_app_info();
        app.ui.source_draft = None;
    }
    app.ui.source_save_error = error;
}

impl Window {
    pub(super) fn appimage_editors(
        &mut self,
        raw: usize,
        identity: &str,
        width: f32,
        parts: &mut Vec<Div>,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) {
        if let Some(error) = &self.app.launch_settings.error {
            parts.push(self.page_error(error));
        } else if self.app.launch_settings.editable {
            let settings = &self.app.launch_settings;
            let ui = &mut self.app.ui;
            if ui
                .launch_draft
                .as_ref()
                .is_none_or(|draft| !draft.current(identity, settings))
            {
                ui.launch_draft = Some(LaunchDraft::new(identity, settings));
                ui.launch_save_error.clear();
            }
            if let Some(draft) = ui.launch_draft.clone() {
                parts.push(
                    gpui::div().mt(unit(6.)).child(
                        title("Launch settings")
                            .id("editor-title")
                            .role(Role::Heading)
                            .aria_label("Launch settings"),
                    ),
                );
                parts.push(self.muted("Command line arguments"));
                parts.push(
                    line().child(
                        self.field(
                            Field::Arguments,
                            "Command line arguments",
                            "--example",
                            &draft.arguments,
                            window,
                            cx,
                        )
                        .font_family("monospace"),
                    ),
                );
                parts.push(self.muted("Environment variables"));
                for (index, variable) in draft.environment.iter().enumerate() {
                    parts.push(self.variable_editor(index, variable, width, window, cx));
                }
                parts.push(
                    controls()
                        .child(Button::new("Add variable").compact(true).icon("add").on(
                            self,
                            cx,
                            |view, _, _| {
                                if let Some(draft) = &mut view.app.ui.launch_draft {
                                    view.focused_field =
                                        Some(Field::VariableName(draft.environment.len()));
                                    draft.environment.push(Variable::default());
                                }
                            },
                        ))
                        .child(
                            Button::new("Save")
                                .id("save-launch")
                                .compact(true)
                                .primary(true)
                                .enabled(draft.edited())
                                .show(self, cx, move |app| save_launch(app, raw))
                                .aria_description("Save launch settings"),
                        ),
                );
                if !self.app.ui.launch_save_error.is_empty() {
                    parts.push(self.page_error(&self.app.ui.launch_save_error));
                }
            }
        }
        let source = &self.app.update_source;
        if let Some(error) = &source.error {
            parts.push(self.page_error(error));
        } else if source.editable {
            let saved = source.github.as_deref().unwrap_or_default();
            let ui = &mut self.app.ui;
            if ui
                .source_draft
                .as_ref()
                .is_none_or(|(id, _)| id != identity)
            {
                ui.source_draft = Some((identity.to_owned(), saved.to_owned()));
                ui.source_save_error.clear();
            }
            if let Some((_, text)) = ui.source_draft.clone() {
                let edited = text != saved;
                let field = self
                    .field(
                        Field::UpdateSource,
                        "Updates from GitHub",
                        "owner/name",
                        text,
                        window,
                        cx,
                    )
                    .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "enter"
                            && !event.keystroke.modifiers.modified()
                            && !event.is_held
                        {
                            save_source(&mut view.app, raw);
                            window.prevent_default();
                            cx.stop_propagation();
                            view.changed(cx);
                        }
                    }));
                let save = Button::new("Save")
                    .id("save-update-source")
                    .compact(true)
                    .primary(true)
                    .enabled(edited)
                    .show(self, cx, move |app| save_source(app, raw))
                    .aria_description("Save update source");
                parts.push(
                    gpui::div().mt(unit(6.)).child(
                        title("Updates from GitHub")
                            .id("editor-title")
                            .role(Role::Heading)
                            .aria_label("Updates from GitHub"),
                    ),
                );
                if width < 230. {
                    parts.push(line().child(field));
                    parts.push(line().child(save));
                } else {
                    parts.push(line().gap(unit(8.)).child(field).child(save));
                }
            }
            if !self.app.ui.source_save_error.is_empty() {
                parts.push(self.page_error(&self.app.ui.source_save_error));
            }
        }
    }

    fn variable_editor(
        &mut self,
        index: usize,
        variable: &Variable,
        width: f32,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) -> Div {
        let name = self
            .field(
                Field::VariableName(index),
                &format!("Variable {} name", index + 1),
                "NAME",
                &variable.name,
                window,
                cx,
            )
            .font_family("monospace");
        let value = self
            .field(
                Field::VariableValue(index),
                &format!("Variable {} value", index + 1),
                "value",
                &variable.value,
                window,
                cx,
            )
            .font_family("monospace");
        let remove = Button::new("Remove variable")
            .id(("remove-variable", index))
            .icon("remove")
            .plain(true)
            .compact(true)
            .icon_only(true)
            .show(self, cx, move |app| {
                if let Some(draft) = &mut app.ui.launch_draft {
                    if index < draft.environment.len() {
                        draft.environment.remove(index);
                    }
                }
            })
            .aria_description(format!("Variable {}", index + 1));
        let mut fields = line().gap(unit(6.));
        if width < 250. {
            fields = fields.child(
                super::column()
                    .gap(unit(4.))
                    .flex_1()
                    .child(line().child(name))
                    .child(line().child(value)),
            );
        } else {
            fields = fields.child(name).child(self.muted("=")).child(value);
        }
        fields.child(remove)
    }
}
