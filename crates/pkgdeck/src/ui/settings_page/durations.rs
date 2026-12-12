use super::*;
use gpui::Focusable;
use std::ops::RangeInclusive;

/// Project age stops from six hours through one year. Other ages can be typed.
pub(super) const PROJECT_HOURS: [u32; 19] = [
    6, 12, 24, 48, 72, 96, 120, 144, 168, 336, 504, 720, 1440, 2160, 2880, 3600, 4320, 6480, 8760,
];
/// How long a new release waits, in hours: the slider's stops. Hours up to a
/// day, every day up to a week, then weeks. Any number in between can be
/// typed.
const RELEASE_WAIT_HOURS: [u32; 15] = [
    1, 3, 6, 12, 24, 48, 72, 96, 120, 144, 168, 336, 504, 672, 1344,
];
/// The shortest and longest Old after, in hours: five years at most.
pub(super) const PROJECT_RANGE: std::ops::RangeInclusive<u32> = 1..=43_800;
/// The units a time can be typed in, and how many of the smallest each is.
pub(super) const HOUR_UNITS: [(&str, u32); 3] = [("Hours", 1), ("Days", 24), ("Weeks", 168)];
pub(super) const MINUTE_UNITS: [(&str, u32); 4] = [
    ("Minutes", 1),
    ("Hours", 60),
    ("Days", 1440),
    ("Weeks", 10_080),
];

/// The unit `value` reads in: the one picked, while `value` is a whole
/// number of it, or else the largest it is a whole number of.
pub(super) fn duration_unit(units: &[(&str, u32)], value: u32, picked: Option<usize>) -> usize {
    picked
        .filter(|&unit| {
            units
                .get(unit)
                .is_some_and(|(_, size)| value.is_multiple_of(*size))
        })
        .unwrap_or_else(|| {
            units
                .iter()
                .rposition(|(_, size)| value.is_multiple_of(*size))
                .unwrap_or(0)
        })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DurationSetting {
    Interval,
    Release,
    Projects,
}

impl DurationSetting {
    fn name(self) -> &'static str {
        match self {
            Self::Interval => "Check every",
            Self::Release => "Wait",
            Self::Projects => "Old after",
        }
    }
    fn units(self) -> &'static [(&'static str, u32)] {
        match self {
            Self::Interval => &MINUTE_UNITS,
            _ => &HOUR_UNITS,
        }
    }
    fn range(self) -> RangeInclusive<u32> {
        match self {
            Self::Interval => model::INTERVAL_RANGE,
            Self::Release => pkgdeck_core::release_wait::HOUR_RANGE,
            Self::Projects => PROJECT_RANGE,
        }
    }
    fn stops(self) -> &'static [u32] {
        match self {
            Self::Interval => &model::INTERVALS,
            Self::Release => &RELEASE_WAIT_HOURS,
            Self::Projects => &PROJECT_HOURS,
        }
    }
    fn enabled(self, app: &App) -> bool {
        match self {
            Self::Interval => app.settings.background_mode,
            Self::Release => app.release_wait.enabled,
            Self::Projects => app.ui.settings.projects.is_some(),
        }
    }
    fn value(self, app: &App) -> u32 {
        let value = match self {
            Self::Interval => u32::try_from(app.settings.check_interval).unwrap_or_default(),
            Self::Release => app.release_wait.hours,
            Self::Projects => app
                .ui
                .settings
                .projects
                .as_ref()
                .map_or(0, |projects| projects.hours),
        };
        let range = self.range();
        value.clamp(*range.start(), *range.end())
    }
    fn save(self, app: &mut App, value: u32) {
        if !self.enabled(app) || self.value(app) == value {
            return;
        }
        match self {
            Self::Interval => {
                let minutes = i32::try_from(value).unwrap_or(i32::MAX);
                app.settings.check_interval = minutes;
                app.c().set_check_interval(minutes);
            }
            Self::Release => {
                let mut wait = app.release_wait.clone();
                wait.hours = value;
                app.set_release_wait(wait);
            }
            Self::Projects => app
                .ui
                .settings
                .edit_projects(|projects| projects.hours = value),
        }
    }
    fn selected_unit(self, app: &App) -> usize {
        duration_unit(
            self.units(),
            self.value(app),
            app.ui.settings.units[self as usize],
        )
    }

    pub(super) fn select(self, app: &mut App, index: usize) {
        if !self.enabled(app) {
            return;
        }
        let count = self.value(app) / self.units()[self.selected_unit(app)].1;
        let range = self.range();
        let value = (count * self.units()[index].1).clamp(*range.start(), *range.end());
        app.ui.settings.units[self as usize] = Some(index);
        self.save(app, value);
    }

    pub(super) fn type_count(self, app: &mut App, text: &str) {
        if !self.enabled(app) {
            return;
        }
        let index = self.selected_unit(app);
        let size = self.units()[index].1;
        let range = self.range();
        if let Ok(count) = digits(text).parse::<u32>() {
            if (1..=*range.end() / size).contains(&count) {
                // Keep the same unit as the digits accumulate, even when
                // the intermediate number happens to make a whole week.
                app.ui.settings.units[self as usize] = Some(index);
                self.save(app, (count * size).max(*range.start()));
            }
        }
    }
    pub(super) fn slide(self, app: &mut App, index: usize) {
        if !self.enabled(app) {
            return;
        }
        app.ui.settings.units[self as usize] = None;
        self.save(app, self.stops()[index]);
    }
}

fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).take(5).collect()
}

impl Window {
    pub(in crate::ui) fn setting_changed(
        &mut self,
        key: &'static str,
        value: &str,
        _cx: &mut Context<Self>,
    ) {
        if key == appearance::CUSTOM_HEX {
            if let Some(color) = theme::parse_hex(value) {
                appearance::set_custom(&mut self.app, color);
            }
        } else if let Some(setting) = [
            DurationSetting::Interval,
            DurationSetting::Release,
            DurationSetting::Projects,
        ]
        .into_iter()
        .find(|s| s.name() == key)
        {
            setting.type_count(&mut self.app, value);
        }
    }

    /// A focused editor owns its draft. On blur, restore the last valid value.
    pub(super) fn setting_field(
        &mut self,
        key: &'static str,
        name: &str,
        value: String,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) -> Div {
        let field = Field::Setting(key);
        let text = self
            .inputs
            .get(&field)
            .filter(|input| input.focus_handle(cx).is_focused(window))
            .map(|input| input.read(cx).text())
            .map(|text| {
                if key == appearance::CUSTOM_HEX {
                    text.to_owned()
                } else {
                    digits(text)
                }
            })
            .unwrap_or(value);
        self.field(field, name, "", text, window, cx)
            .debug_selector(|| format!("{key}-field"))
    }

    pub(super) fn duration_row(
        &mut self,
        setting: DurationSetting,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) -> Div {
        let value = setting.value(&self.app);
        let name = setting.name();
        let units = setting.units();
        let selected = setting.selected_unit(&self.app);
        let number = (value / units[selected].1).to_string();
        let enabled = setting.enabled(&self.app);
        let hint = match setting {
            DurationSetting::Interval => model::minutes_text(value),
            DurationSetting::Release => pkgdeck_core::release_wait::hours_text(value),
            DurationSetting::Projects => format!(
                "{} without changes",
                model::minutes_text(value.saturating_mul(60))
            ),
        };
        let stops = setting.stops();
        let slider = Slider {
            name,
            index: model::nearest(stops, value),
            last: stops.len() - 1,
            enabled,
            text: hint.clone(),
            gradient: None,
        }
        .render(self, cx, move |app, index| setting.slide(app, index));
        let editor_name = format!("{name}, number");
        let editor = if enabled {
            self.setting_field(name, &editor_name, number, window, cx)
        } else {
            div().flex_1().child(controls::disabled(
                self.skin
                    .field(false)
                    .id("disabled-interval")
                    .role(Role::TextInput)
                    .aria_label(editor_name)
                    .aria_value(number.clone())
                    .h(unit(38.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(label(number)),
            ))
        };
        let options = Segments::new(name, units.iter().map(|u| u.0).collect(), selected)
            .units(enabled)
            .render(self, window, cx, move |app, index| {
                setting.select(app, index)
            });
        let width = if setting == DurationSetting::Interval {
            302.
        } else {
            252.
        };
        let control = column()
            .w(unit(width))
            .max_w_full()
            .gap(unit(6.))
            .child(slider)
            .child(
                row()
                    .w_full()
                    .flex_wrap()
                    .gap(unit(8.))
                    .child(row().w(unit(68.)).child(editor))
                    .child(options),
            );
        self.setting_row(name, &hint, control)
    }
}
