//! Controls shared by the package list, detail pages, preferences and dialogs.

use super::{
    input::{Changed, Input},
    skin::Skin,
    theme::{self, Palette},
    window::Window,
};
use crate::{model::Tone, settings::Family, App};
use gpui::{
    div, img, prelude::*, px, relative, rems, Animation, AnimationExt, Div, ElementId, Focusable,
    FontWeight, Hsla, MouseButton, ObjectFit, Rems, Role, SharedString, Stateful, Toggled,
    Window as NativeWindow,
};

/// Critically damped. A switch or selection covers 96% of its travel in 100 ms.
pub(super) const CONTROL_SPRING: gpui::SpringConfig = gpui::SpringConfig::new(2500., 100., 1.);

/// Short, front-loaded motion for navigation, dialogs and new content.
/// Return None at the deadline so an idle view requests no further frames.
pub(super) fn enter_remaining(elapsed: std::time::Duration) -> Option<f32> {
    const DURATION: std::time::Duration = std::time::Duration::from_millis(120);
    (elapsed < DURATION).then(|| (1. - elapsed.div_duration_f32(DURATION)).powi(3))
}

pub(super) fn repeating(milliseconds: u64) -> Animation {
    Animation::new(std::time::Duration::from_millis(milliseconds))
        .repeat_synced()
        .with_max_fps(30.)
}

/// Scale layout and type together, independently of display pixel density.
pub fn unit(value: f32) -> Rems {
    rems(value / 16.)
}

pub(super) fn toggled(on: bool) -> Toggled {
    if on {
        Toggled::True
    } else {
        Toggled::False
    }
}

/// Keep the focus ring out of layout for controls with fixed geometry.
pub(super) fn focus_ring(ink: Hsla, width: f32) -> Vec<gpui::BoxShadow> {
    vec![gpui::BoxShadow::new(px(0.), px(0.), ink)
        .spread_radius(px(width))
        .inset()]
}

pub fn row() -> Div {
    div().flex().flex_row().items_center().min_w_0()
}
pub fn column() -> Div {
    div().flex().flex_col().min_w_0().min_h_0()
}
#[track_caller]
pub fn label(text: impl Into<SharedString>) -> Div {
    div().min_w_0().child(gpui::Text::new(
        std::panic::Location::caller().into(),
        text.into(),
    ))
}
#[track_caller]
pub fn title(text: impl Into<SharedString>) -> Div {
    label(text)
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(unit(16.))
        .line_height(unit(22.))
}

pub fn tone(palette: &Palette, tone: Tone) -> Hsla {
    match tone {
        Tone::Accent => palette.accent,
        Tone::Success => palette.success,
        Tone::Danger => palette.danger,
        Tone::Warning => palette.warning,
        Tone::Muted => palette.muted,
    }
}

struct Tooltip(Skin, SharedString);
impl Render for Tooltip {
    fn render(&mut self, _: &mut NativeWindow, _: &mut Context<Self>) -> impl IntoElement {
        self.0
            .panel()
            .shadow_md()
            .px(unit(10.))
            .py(unit(6.))
            .max_w(unit(320.))
            .bg(self.0.palette.surface)
            .text_color(self.0.palette.ink)
            .font_family(theme::font_family(self.0.scheme))
            .text_size(unit(13.))
            .line_height(unit(18.))
            .child(self.1.clone())
    }
}

/// A common hit target, keyboard focus outline and accessible name for all
/// button variants. Icon-only buttons also show their name on hover.
pub struct Button {
    text: SharedString,
    id: Option<ElementId>,
    job: Option<(&'static str, usize)>,
    icon: Option<SharedString>,
    compact: bool,
    enabled: bool,
    primary: bool,
    selected: bool,
    plain: bool,
    danger: bool,
    icon_only: bool,
    tooltip: Option<SharedString>,
}

impl Button {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            id: None,
            job: None,
            icon: None,
            compact: false,
            enabled: true,
            primary: false,
            selected: false,
            plain: false,
            danger: false,
            icon_only: false,
            tooltip: None,
        }
    }
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }
    // A cancel button belongs to one job, even if the next job has the
    // same label. The id covers redraws and the click check covers old listeners.
    pub(super) fn for_job(mut self, app: &App, key: &'static str) -> Self {
        self.job = Some((key, app.ui.job_id));
        self
    }
    pub fn icon(mut self, name: impl Into<SharedString>) -> Self {
        self.icon = Some(name.into());
        self
    }
    pub fn compact(mut self, value: bool) -> Self {
        self.compact = value;
        self
    }
    pub fn enabled(mut self, value: bool) -> Self {
        self.enabled = value;
        self
    }
    pub fn primary(mut self, value: bool) -> Self {
        self.primary = value;
        self
    }
    pub fn selected(mut self, value: bool) -> Self {
        self.selected = value;
        self
    }
    pub fn plain(mut self, value: bool) -> Self {
        self.plain = value;
        self
    }
    pub fn danger(mut self, value: bool) -> Self {
        self.danger = value;
        self
    }
    pub fn icon_only(mut self, value: bool) -> Self {
        self.icon_only = value;
        self
    }
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    // GPUI can carry a mouse press across a redraw. Give each review its own
    // controls, and check the same identity if the release beats that redraw.
    pub(super) fn answer(
        self,
        view: &Window,
        cx: &mut Context<Window>,
        approve: bool,
    ) -> Stateful<Div> {
        let id = view.app.ui.confirmation_id;
        self.id((if approve { "approve" } else { "reject" }, id))
            .show(view, cx, move |app| {
                if app.ui.confirmation_id == id {
                    app.confirm(approve);
                }
            })
    }

    pub fn show(
        self,
        view: &Window,
        cx: &mut Context<Window>,
        action: impl Fn(&mut App) + 'static,
    ) -> Stateful<Div> {
        self.on(view, cx, move |view, _, _| action(&mut view.app))
    }

    pub fn on(
        self,
        view: &Window,
        cx: &mut Context<Window>,
        action: impl Fn(&mut Window, &mut NativeWindow, &mut Context<Window>) + 'static,
    ) -> Stateful<Div> {
        let skin = view.skin;
        let p = skin.palette;
        let height = if self.compact { 30. } else { 36. };
        let tip = self
            .tooltip
            .or_else(|| self.icon_only.then(|| self.text.clone()));
        let mut base = if self.primary && self.danger {
            skin.destructive_button()
        } else if self.selected {
            skin.selection()
                .text_color(skin.selected_ink().unwrap_or(p.accent))
        } else if self.plain {
            div()
                .rounded(skin.round(7.))
                .border_1()
                .border_color(gpui::transparent_black())
        } else {
            skin.button(self.primary)
        };
        // Classic gradients paint over the background. Put their hover
        // highlight above the artwork, still behind the label and symbol.
        let family = skin.scheme.style.family();
        let painted = !self.plain && matches!(family, Family::Luna | Family::Glass | Family::Gel);
        if painted && self.enabled && !self.primary && !self.selected {
            base = base.group("button-face").child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(skin.round(9.))
                    .when(family == Family::Gel, |d| d.rounded_full())
                    .group_hover("button-face", |d| d.bg(p.accent.opacity(0.14))),
            );
        }
        // Inherit the ink chosen for the face, including for an icon.
        let ink = if self.danger && !self.primary {
            p.danger
        } else {
            base.text_style().color.unwrap_or(p.ink)
        };
        let id = self
            .job
            .map(ElementId::from)
            .or(self.id)
            .unwrap_or_else(|| self.text.clone().into());
        // An outline uses two pixels, while each face reserves either one
        // or none. Keep their sum with the label padding stable on Tab.
        let padding = unit(if self.compact { 9. } else { 12. });
        let rem = px(16. * view.scale);
        let edge = base
            .style()
            .border_widths
            .left
            .unwrap_or_default()
            .to_pixels(rem);
        base.id(id)
            .role(Role::Button)
            .debug_selector(|| self.text.to_string())
            .aria_label(self.text.clone())
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .min_w(unit(height))
            .h(unit(height))
            .flex_shrink_0()
            .gap(unit(6.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(ink)
            .text_size(unit(if self.compact { 13. } else { 14. }))
            .line_height(unit(18.))
            .when(!self.icon_only, |d| d.px(padding))
            .when(self.selected, |d| d.aria_selected(true))
            .when(!self.enabled, |d| {
                d.opacity(0.5)
                    .a11y_synthetic_children(|tree| tree.parent_node().set_disabled())
            })
            .when(self.enabled, |d| {
                d.keyboard_control()
                    .cursor_pointer()
                    .hover(|d| {
                        if self.primary || self.selected {
                            d.opacity(0.94)
                        } else if painted {
                            d
                        } else {
                            d.bg(p.hover)
                        }
                    })
                    .active(|d| d.opacity(0.82))
                    .focus_visible(|d| {
                        let d = d.border_2().border_color(p.accent);
                        if self.icon_only {
                            d
                        } else {
                            d.px(padding.to_pixels(rem) + edge - px(2.))
                        }
                    })
                    .on_click(cx.listener(move |view, _, window, cx| {
                        cx.stop_propagation();
                        if self.job.is_none_or(|(_, id)| id == view.app.ui.job_id) {
                            action(view, window, cx);
                            view.changed(cx);
                        }
                    }))
            })
            .when_some(tip, move |d, tip| {
                let blocked = view.tooltips_blocked();
                d.aria_description(tip.clone()).when(!blocked, |d| {
                    d.tooltip(move |_, cx| cx.new(|_| Tooltip(skin, tip.clone())).into())
                })
            })
            .when_some(self.icon, |d, name| {
                let size = if self.compact { 15. } else { 17. };
                d.child(if self.selected || self.primary || self.danger {
                    view.symbol(&name, size, ink)
                } else {
                    view.icon(&name, size, ink)
                })
            })
            .when(!self.icon_only, |d| {
                d.child(div().min_w_0().child(self.text).truncate())
            })
    }
}

#[derive(Clone, Copy, Eq, PartialEq, Hash, Debug)]
pub(super) enum Field {
    Search,
    Filter,
    Picker,
    Link,
    RepoName,
    RepoUrl,
    Arguments,
    VariableName(usize),
    VariableValue(usize),
    UpdateSource,
    Setting(&'static str),
}

impl Window {
    pub(super) fn tooltips_blocked(&self) -> bool {
        self.modal.is_some() && !self.rendering_overlay
    }

    #[track_caller]
    pub(super) fn muted(&self, text: impl Into<SharedString>) -> Div {
        label(text)
            .text_color(self.skin.palette.muted)
            .text_size(unit(13.))
            .line_height(unit(18.))
    }

    fn draw_symbol(
        &self,
        name: &str,
        size: f32,
        ink: Hsla,
        style: Option<crate::settings::Style>,
    ) -> Div {
        let size = size * self.scale;
        if name == "spinner" && !self.app.reduce_motion() {
            return div()
                .size(gpui::px(size))
                .flex_none()
                .child(
                    div().with_animation("spin", repeating(1100), move |_, turn| {
                        theme::icon_at("spinner", size, ink, style, turn)
                    }),
                );
        }
        match style {
            Some(style) => theme::icon(name, size, ink, style).flex_shrink_0(),
            None => theme::icon_at(name, size, ink, None, 0.),
        }
    }

    /// Use the surrounding control's ink even on desktops with coloured toolbar icons.
    pub(super) fn symbol(&self, name: &str, size: f32, ink: Hsla) -> Div {
        self.draw_symbol(name, size, ink, None)
    }

    fn sweep_segment(
        &self,
        id: &'static str,
        period_ms: u64,
        width: f32,
        rest_left: f32,
        fill: Div,
    ) -> gpui::AnyElement {
        let segment = fill.relative().w(relative(width));
        if self.app.reduce_motion() {
            return segment.left(relative(rest_left)).into_any_element();
        }
        let travel = 1.0 + width;
        segment
            .with_animation(id, repeating(period_ms), move |d, phase| {
                let t = (phase + 0.35).fract();
                let eased = t * t * (3. - 2. * t);
                d.left(relative(travel * eased - width))
            })
            .into_any_element()
    }

    /// Slim indeterminate progress hairline for loading/refreshing list panels.
    pub(super) fn loading_bar(&self, id: impl Into<ElementId>) -> gpui::Stateful<Div> {
        let p = self.skin.palette;
        let fill = div().h_full().rounded_full().bg(p.accent);
        div()
            .id(id)
            .h(unit(2.5))
            .w_full()
            .flex_shrink_0()
            .overflow_hidden()
            .bg(p.accent.opacity(0.14))
            .child(self.sweep_segment("list-sweep", 1200, 0.32, 0.34, fill))
    }

    pub(super) fn icon(&self, name: &str, size: f32, color: Hsla) -> Div {
        self.draw_symbol(name, size, color, Some(self.skin.scheme.style))
    }

    /// Keep the progress value, animation and screen reader description
    /// identical in the page, details and activity views.
    pub(super) fn progress_bar(
        &self,
        id: impl Into<ElementId>,
        description: String,
        fraction: Option<f32>,
    ) -> Stateful<Div> {
        let p = self.skin.palette;
        let track = div()
            .id(id)
            .role(Role::ProgressIndicator)
            .aria_label(description)
            .when_some(fraction, |d, n| {
                d.aria_min_numeric_value(0.)
                    .aria_max_numeric_value(1.)
                    .aria_numeric_value(n.into())
            })
            .h(unit(5.))
            .flex_shrink_0()
            .rounded_full()
            .bg(p.line)
            .overflow_hidden();
        let fill = div().h_full().rounded_full().bg(p.accent);
        if let Some(n) = fraction.filter(|n| *n > 0.) {
            return track.child(fill.w(relative(n.clamp(0., 1.))));
        }
        // Start in view, including when a system preference freezes animations.
        track.child(self.sweep_segment("sweep", 1250, 0.3, 0.35, fill))
    }

    pub(super) fn checkbox(
        &self,
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
        checked: bool,
        enabled: bool,
        cx: &mut Context<Self>,
        change: impl Fn(&mut App, bool) + 'static,
    ) -> Stateful<Div> {
        let p = self.skin.palette;
        let text = text.into();
        row()
            .id(id)
            .debug_selector(|| text.to_string())
            .role(Role::CheckBox)
            .aria_label(text)
            .aria_toggled(toggled(checked))
            .flex_shrink_0()
            .size(unit(32.))
            .justify_center()
            .rounded(self.skin.round(6.))
            .when(!enabled, |d| {
                d.opacity(0.5)
                    .a11y_synthetic_children(|tree| tree.parent_node().set_disabled())
            })
            .when(enabled, |d| {
                d.keyboard_control()
                    .cursor_pointer()
                    .hover(|d| d.bg(p.hover))
                    .focus_visible(|d| d.border_2().border_color(p.accent))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        change(&mut view.app, !checked);
                        view.changed(cx);
                    }))
            })
            .child(
                row()
                    .size(unit(18.))
                    .justify_center()
                    .border_1()
                    .rounded(self.skin.round(4.))
                    .bg(p.surface)
                    .border_color(p.strong_line)
                    .when(checked, |d| {
                        d.bg(p.accent).border_color(p.accent).child(self.symbol(
                            "installed",
                            14.,
                            p.accent_ink,
                        ))
                    }),
            )
    }

    fn edited(&mut self, field: Field, value: &str, cx: &mut Context<Self>) {
        let app = &mut self.app;
        // Native text input can commit without a keyboard event.
        if app.shutting_down() {
            return;
        }
        match field {
            Field::Search => {
                app.query = value.to_owned();
                app.typed_query();
            }
            Field::Filter => app.set_filter(value),
            Field::Picker => app.ui.picker_search = value.to_owned(),
            Field::Link => app.ui.open_link = value.to_owned(),
            Field::RepoName | Field::RepoUrl => {
                if let Some(repo) = &mut app.ui.add_repo {
                    if field == Field::RepoName {
                        repo.name = value.to_owned()
                    } else {
                        repo.url = value.to_owned()
                    }
                }
            }
            Field::Arguments => {
                if let Some(draft) = &mut app.ui.launch_draft {
                    draft.arguments = value.to_owned()
                }
            }
            Field::VariableName(i) | Field::VariableValue(i) => {
                if let Some(var) = app
                    .ui
                    .launch_draft
                    .as_mut()
                    .and_then(|d| d.environment.get_mut(i))
                {
                    if field == Field::VariableName(i) {
                        var.name = value.to_owned()
                    } else {
                        var.value = value.to_owned()
                    }
                }
            }
            Field::UpdateSource => {
                if let Some((_, text)) = &mut app.ui.source_draft {
                    *text = value.to_owned()
                }
            }
            Field::Setting(key) => self.setting_changed(key, value, cx),
        }
        self.changed(cx);
    }

    pub(super) fn field(
        &mut self,
        field: Field,
        name: &str,
        placeholder: &str,
        value: impl AsRef<str>,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) -> Div {
        self.fields_in_use.insert(field);
        let input = self
            .inputs
            .entry(field)
            .or_insert_with(|| {
                let input = cx.new(|cx| Input::new(name, placeholder, cx));
                cx.subscribe(&input, move |view, _, Changed(value), cx| {
                    view.edited(field, value, cx)
                })
                .detach();
                input
            })
            .clone();
        let p = self.skin.palette;
        input.update(cx, |input, cx| {
            input.set_text(value.as_ref(), cx);
            input.set_colors(p.muted, p.accent, cx);
        });
        let focus = input.focus_handle(cx);
        if self.focused_field == Some(field) {
            self.focused_field = None;
            focus.focus(window, cx);
            if matches!(field, Field::Search | Field::Filter) {
                input.update(cx, Input::select_all);
            }
        }
        let icon = match field {
            Field::Search | Field::Picker => Some("search"),
            Field::Filter => Some("filter"),
            _ => None,
        };
        let clear = icon.is_some() && !value.as_ref().is_empty();
        let activate = focus.clone();
        self.skin
            .field(focus.is_focused(window))
            .focus_target()
            .flex()
            .flex_row()
            .items_center()
            .flex_1()
            .min_w_0()
            .h(unit(38.))
            .px(unit(9.))
            .gap(unit(7.))
            .cursor(gpui::CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                activate.focus(window, cx)
            })
            .when_some(icon, |d, name| d.child(self.icon(name, 17., p.muted)))
            .child(input)
            .when(clear, |d| {
                d.child(
                    Button::new("Clear")
                        .id(format!("clear-{field:?}"))
                        .icon("cancel")
                        .icon_only(true)
                        .plain(true)
                        .compact(true)
                        .on(self, cx, move |view, window, cx| {
                            view.edited(field, "", cx);
                            focus.focus(window, cx);
                        }),
                )
            })
    }

    /// The media worker enforces download limits. GPUI decodes the resulting
    /// bytes and reads local icons from disk on its background executor.
    pub(super) fn picture(
        &self,
        uri: &str,
        fallback: &str,
        description: impl Into<SharedString>,
    ) -> Div {
        let style = self.skin.scheme.style;
        let color = self.skin.palette.muted;
        let size = 23. * self.scale;
        let name = SharedString::from(fallback.to_owned());
        let placeholder = move || theme::icon(&name, size, color, style).into_any_element();
        let display = |image: gpui::Img| {
            image
                .size_full()
                .object_fit(ObjectFit::Contain)
                .with_loading(placeholder.clone())
                .with_fallback(placeholder.clone())
        };
        let mut remote_loading = false;
        let content = if uri.starts_with("https://") {
            match self.media.as_ref().map(|media| media.load(uri)) {
                Some(Ok(Some(image))) => Some(
                    DownloadedPicture {
                        content: display(img(image.clone())),
                        image,
                    }
                    .into_any_element(),
                ),
                Some(Ok(None)) => {
                    remote_loading = true;
                    None
                }
                _ => None,
            }
        } else if uri.is_empty() {
            None
        } else {
            self.local_pictures.as_ref().map(|cache| {
                display(img(crate::backdrop::file_path(uri)).image_cache(cache)).into_any_element()
            })
        };
        let fallback_node = || {
            let node = placeholder();
            if remote_loading && !self.app.reduce_motion() {
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(node)
                    .with_animation("picture-pulse", repeating(1500), |d, phase| {
                        let alpha = 0.65 + 0.35 * (phase * std::f32::consts::TAU).sin();
                        d.opacity(alpha)
                    })
                    .into_any_element()
            } else {
                node
            }
        };
        row()
            .justify_center()
            .overflow_hidden()
            .flex_shrink_0()
            .child(
                row()
                    .id(format!("picture-{uri}"))
                    .size_full()
                    .justify_center()
                    .role(Role::Image)
                    .aria_label(description.into())
                    .child(content.unwrap_or_else(fallback_node)),
            )
    }
}

// GPUI bypasses Img::image_cache for encoded bytes. Claim the shared decode
// once per displayed picture and release it when the element leaves the window.
#[derive(IntoElement)]
struct DownloadedPicture {
    image: std::sync::Arc<gpui::Image>,
    content: gpui::Img,
}

impl RenderOnce for DownloadedPicture {
    fn render(self, window: &mut NativeWindow, cx: &mut gpui::App) -> impl IntoElement {
        let image = self.image;
        window.use_keyed_state(("download", image.id()), cx, |_, cx| {
            image.claim_asset(cx);
            cx.on_release(move |_, cx| image.release_asset(cx)).detach();
        });
        self.content
    }
}

pub(super) fn hint(item: Stateful<Div>, skin: Skin, tip: impl Into<SharedString>) -> Stateful<Div> {
    let tip = tip.into();
    tooltip(item.aria_description(tip.clone()), skin, tip)
}

/// When the control already announces the full text, only add its hover preview.
pub(super) fn tooltip(item: Stateful<Div>, skin: Skin, tip: SharedString) -> Stateful<Div> {
    item.tooltip(move |_, cx| cx.new(|_| Tooltip(skin, tip.clone())).into())
}

const OUTPUT_LINE: f32 = 17.;

#[derive(Clone, Copy, PartialEq, gpui::Action)]
#[action(namespace = pkgdeck, no_json)]
enum ScrollOutput {
    Home,
    End,
    Line(f32),
    Page(f32),
}

// The root captures navigation keys before the dialog or its children.
// Only an output pane on the focused element's path handles this action.
pub(super) fn scroll_output(key: &str, window: &mut NativeWindow, cx: &mut gpui::App) -> bool {
    let action = match key {
        "home" => ScrollOutput::Home,
        "end" => ScrollOutput::End,
        "up" => ScrollOutput::Line(-1.),
        "down" => ScrollOutput::Line(1.),
        "pageup" => ScrollOutput::Page(-0.9),
        "pagedown" => ScrollOutput::Page(0.9),
        _ => return false,
    };
    if !window.is_action_available(&action, cx) {
        return false;
    }
    window.dispatch_action(Box::new(action), cx);
    true
}

impl Window {
    pub(super) fn output(
        &self,
        text: String,
        id: impl Into<SharedString>,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = id.into();
        let state = window.use_keyed_state(format!("output-scroll-{id}"), cx, |_, _| {
            gpui::ScrollHandle::new()
        });
        let scroll = state.read(cx).clone();
        let viewport = scroll.clone();
        let line = gpui::px(OUTPUT_LINE * self.scale);
        // Reserve the focus border so Tab cannot change the log's height and
        // leave the final line below the viewport when focus returns.
        let label = super::text::selectable_label(id.clone(), text, self.skin, window, cx)
            .border_1()
            .border_color(gpui::transparent_black());
        div()
            .id(id)
            .max_h(unit(162.))
            .track_scroll(&scroll)
            .on_action(move |action: &ScrollOutput, window, _| {
                let mut offset = scroll.offset();
                offset.y = match *action {
                    ScrollOutput::Home => gpui::px(0.),
                    ScrollOutput::End => -scroll.max_offset().y,
                    ScrollOutput::Line(lines) => offset.y - line * lines,
                    ScrollOutput::Page(pages) => offset.y - scroll.bounds().size.height * pages,
                };
                scroll.set_offset(offset);
                window.refresh();
            })
            .on_action(move |action: &RevealFocus, _, cx| {
                // Reveal the pane, even if the text inside it is much taller.
                action.target.set(Some(viewport.bounds()));
                cx.propagate();
            })
            .overflow_y_scroll()
            .p(unit(10.))
            .font_family("monospace")
            .text_size(unit(12.))
            .line_height(unit(OUTPUT_LINE))
            .child(column().child(label))
    }
}

/// Report the focused control's rectangle on the way up the dispatch tree.
/// Nested scroll areas can each reveal their part of it, innermost first.
#[derive(Clone, Debug, Default, PartialEq, gpui::Action)]
#[action(namespace = pkgdeck, no_json)]
pub(super) struct RevealFocus {
    target: std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>,
}

// The measurement canvas sits inside the control's border. Include its
// focus outline when there is room, and show the start of oversized text.
fn reveal_offset(
    area: gpui::Bounds<gpui::Pixels>,
    target: &mut gpui::Bounds<gpui::Pixels>,
    margin: gpui::Pixels,
) -> gpui::Pixels {
    target.size.height = target.size.height.min(area.size.height);
    let padding = margin.min((area.size.height - target.size.height) / 2.);
    (area.top() + padding - target.top()).max(gpui::px(0.))
        + (area.bottom() - padding - target.bottom()).min(gpui::px(0.))
}

pub(super) trait FocusScrolling: ParentElement + InteractiveElement {
    fn focus_target(self) -> Self {
        let bounds = std::rc::Rc::new(std::cell::Cell::new(None));
        let measured = bounds.clone();
        self.child(
            gpui::canvas(move |area, _, _| measured.set(Some(area)), |_, _, _, _| {})
                .absolute()
                .inset_0()
                .size_full(),
        )
        .on_action(move |action: &RevealFocus, _, cx| {
            action.target.set(bounds.get());
            cx.propagate();
        })
    }

    fn keyboard_control(self) -> Self
    where
        Self: StatefulInteractiveElement,
    {
        self.focusable().tab_stop(true).focus_target()
    }

    fn follow_list_focus(self, list: &gpui::ListState) -> Self {
        let list = list.clone();
        self.on_action(move |action: &RevealFocus, window, cx| {
            // Clicking in a long preview must not move the text under the pointer.
            if !window.last_input_was_keyboard() {
                return;
            }
            let revealed = action.target.get().map(|mut target| {
                let change = reveal_offset(list.viewport_bounds(), &mut target, window.rem_size());
                list.scroll_by(-change);
                target.origin.y += change;
                window.refresh();
                target
            });
            action.target.set(revealed);
            cx.propagate();
        })
    }

    fn follow_focus(self, scroll: &gpui::ScrollHandle) -> Self
    where
        Self: StatefulInteractiveElement,
    {
        let scroll = scroll.clone();
        self.track_scroll(&scroll)
            .on_action(move |action: &RevealFocus, window, cx| {
                if let Some(mut target) = action.target.get() {
                    let change = reveal_offset(scroll.bounds(), &mut target, window.rem_size());
                    let mut offset = scroll.offset();
                    if change != gpui::px(0.) {
                        let next = (offset.y + change).clamp(-scroll.max_offset().y, gpui::px(0.));
                        target.origin.y += next - offset.y;
                        offset.y = next;
                        scroll.set_offset(offset);
                        action.target.set(Some(target));
                        window.refresh();
                    }
                }
                cx.propagate();
            })
    }
}
impl<T: ParentElement + InteractiveElement> FocusScrolling for T {}

#[cfg(test)]
mod tests;
