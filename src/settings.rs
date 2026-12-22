//! The settings page: each key of `config.toml` with what it does, its default and a way back to
//! it, changed where it is shown. A change is in use as soon as the file holds it: it is written
//! off the main thread, as an edit of the file that keeps everything else (`config::write`). A
//! value refused says why under its field and is not written. The bar's "Open" menu and `Ctrl-,`
//! open it; `Esc` or "Back" leave it.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use gpui_kit::base::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::config::{self, Config, Key, Problem, Side, Theme, Value};
use crate::kit::{focus_frame, text_input};
use gpui_design_system::appearance;
use gpui_design_system::field::follow_theme;
use gpui_design_system::{
    Button, Field, PageHeader, RadioChoices, Section, Switch, Type, enter, identity, palette, space,
};

actions!(settings, [Close]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", Close, Some("Settings"))]);
}

pub enum SettingsEvent {
    /// What was typed is written, or was there already: the page can go.
    Closed,
}

/// The keys typed in a field, and the field's width.
const TYPED: [(Key, f32); 5] = [
    (Key::Font, 280.),
    (Key::CodeFont, 280.),
    (Key::FontSize, 96.),
    (Key::TreeWidth, 96.),
    (Key::Column, 96.),
];

pub struct Settings {
    focus: FocusHandle,
    fields: Vec<(Key, Entity<InputState>)>,
    /// The config the fields last showed: a field is set again when its key changes elsewhere
    /// (the file edited by hand, a reset).
    shown: Config,
    /// Why the value asked for a key was not written, until another is.
    refused: HashMap<Key, SharedString>,
    /// The font families installed, once listed off the main thread.
    fonts: Option<Arc<Vec<String>>>,
    _subscriptions: Vec<Subscription>,
    _listing: Task<()>,
}

impl EventEmitter<SettingsEvent> for Settings {}

impl Settings {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let config = cx.global::<Config>().clone();
        let mut fields = Vec::new();
        let mut subscriptions = Vec::new();
        for (key, _) in TYPED {
            let text = config.shown(key);
            let field = cx.new(|cx| {
                let mut field = InputState::new(window, cx);
                field.set_value(text, window, cx);
                follow_theme(&mut field, cx);
                field
            });
            subscriptions.push(cx.subscribe_in(
                &field,
                window,
                move |this: &mut Self, _, event: &InputEvent, _, cx| match event {
                    InputEvent::PressEnter { .. } | InputEvent::Blur => {
                        this.commit(key, cx);
                    }
                    // The complaint folds away as the value is typed again.
                    InputEvent::Change => {
                        if this.refused.remove(&key).is_some() {
                            cx.notify();
                        }
                    }
                    InputEvent::Focus => {}
                },
            ));
            fields.push((key, field));
        }
        let text_system = cx.text_system().clone();
        let listing = cx.spawn(async move |this, cx| {
            let fonts = cx
                .background_executor()
                .spawn(async move { text_system.all_font_names() })
                .await;
            this.update(cx, |this, cx| {
                this.fonts = Some(Arc::new(fonts));
                cx.notify();
            })
            .ok();
        });
        Self {
            focus: cx.focus_handle(),
            fields,
            shown: config,
            refused: HashMap::new(),
            fonts: None,
            _subscriptions: subscriptions,
            _listing: listing,
        }
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    fn field(&self, key: Key) -> Option<&Entity<InputState>> {
        self.fields
            .iter()
            .find(|(at, _)| *at == key)
            .map(|(_, field)| field)
    }

    /// Writes `value` for `key`, unless the config holds it already: in use once the file holds
    /// it, or refused with the reason under its field.
    fn ask(&mut self, key: Key, value: Value, cx: &mut Context<Self>) {
        if self.refused.remove(&key).is_some() {
            cx.notify();
        }
        if cx.global::<Config>().holds(key, &value) {
            return;
        }
        let written = config::write_later(config::path(), key, value);
        cx.spawn(async move |this, cx| {
            let Ok(written) = written.await else {
                return;
            };
            match written {
                Ok(text) => cx.update(|cx| {
                    config::put_text(&text, cx);
                    // The folder may be new: it is followed from now on.
                    config::follow(cx);
                }),
                Err(why) => {
                    this.update(cx, |this, cx| {
                        this.refused.insert(key, why.into());
                        cx.notify();
                    })
                    .ok();
                }
            }
        })
        .detach();
    }

    /// The value typed for `key` asked for, if it is new; `false` when it is refused.
    fn commit(&mut self, key: Key, cx: &mut Context<Self>) -> bool {
        let Some(field) = self.field(key) else {
            return true;
        };
        let typed = field.read(cx).value().to_string();
        if typed.trim() == cx.global::<Config>().shown(key) {
            return true;
        }
        let fonts = self.fonts.clone();
        match config::check(key, &typed, fonts.as_deref().map(Vec::as_slice)) {
            Ok(value) => {
                self.ask(key, value, cx);
                true
            }
            Err(why) => {
                self.refused.insert(key, why.into());
                cx.notify();
                false
            }
        }
    }

    /// Every value typed and not yet asked for, asked for: `false` when one is refused.
    pub fn commit_all(&mut self, cx: &mut Context<Self>) -> bool {
        let mut all = true;
        for (key, _) in TYPED {
            all &= self.commit(key, cx);
        }
        all
    }

    /// Leaves the page, once what was typed is written; a value refused keeps it open, its reason
    /// under it.
    fn close(&mut self, _: &Close, _: &mut Window, cx: &mut Context<Self>) {
        if self.commit_all(cx) {
            cx.emit(SettingsEvent::Closed);
        }
    }

    /// The fields of the keys changed elsewhere since they were last shown, set again; a field
    /// being typed in is left alone, unless what it holds is what the file now holds.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let config = cx.global::<Config>().clone();
        if config == self.shown {
            return;
        }
        for key in Key::ALL {
            if config.value(key) != self.shown.value(key) {
                self.refused.remove(&key);
            }
        }
        for (key, field) in &self.fields {
            if config.value(*key) == self.shown.value(*key) {
                continue;
            }
            let now = config.shown(*key);
            let (focused, typed) = {
                let field = field.read(cx);
                (
                    field.focus_handle(cx).is_focused(window),
                    field.value().trim().to_string(),
                )
            };
            if !focused || typed.eq_ignore_ascii_case(&now) {
                field.update(cx, |field, cx| field.set_value(now, window, cx));
            }
        }
        self.shown = config;
    }

    /// `commit`, once what the field says of its change was heard: it takes a complaint away.
    fn commit_later(this: WeakEntity<Self>, key: Key, cx: &mut App) {
        cx.defer(move |cx| {
            this.update(cx, |this, cx| {
                this.commit(key, cx);
            })
            .ok();
        });
    }

    /// What is read under the control of `key`, for assistive technology: why a value was refused
    /// first, then a warning, then what it does and its default.
    fn description(&self, key: Key, warning: Option<&SharedString>) -> String {
        let hint = hint(key);
        let refused = self.refused.get(&key);
        let mut said: Vec<&str> = refused.into_iter().chain(warning).map(|w| &**w).collect();
        said.push(&hint);
        said.join(" ")
    }

    /// The field of `key`: its control, the way back to its default, what it does and its default
    /// under it, then why a value was refused. A key that is not typed is a group, which says what
    /// the kit's control cannot.
    fn row(
        &self,
        key: Key,
        control: impl IntoElement,
        warning: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let defaults = Config::default();
        let this = cx.entity().downgrade();
        let field = self.field(key).cloned();
        let typed = field.is_some();
        let described = self.description(key, warning.as_ref());
        let reset = Button::quiet(id(key, "reset"), "Reset")
            .tooltip(format!("Back to {}", defaults.shown(key)))
            .disabled(cx.global::<Config>().is_default(key))
            .on_click(move |_, window, cx| {
                let defaults = Config::default();
                if let Some(field) = &field {
                    field.update(cx, |field, cx| {
                        field.set_value(defaults.shown(key), window, cx)
                    });
                }
                this.update(cx, |this, cx| this.ask(key, defaults.value(key), cx))
                    .ok();
            });
        let label = words(key).0;
        let field = Field::new(
            id(key, ""),
            label,
            div()
                .flex()
                .items_start()
                .gap(space::MD)
                .child(control)
                .child(reset),
        )
        .hint(hint(key))
        .error(self.refused.get(&key).cloned())
        .warning(warning);
        div()
            .id(id(key, "setting"))
            .when(!typed, |d| {
                d.role(Role::Group)
                    .aria_label(label)
                    .aria_description(described)
            })
            .child(field)
            .test_support()
            .into_any_element()
    }

    fn typed(&self, key: Key, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let (Some(field), Some((_, width))) =
            (self.field(key), TYPED.iter().find(|(at, _)| *at == key))
        else {
            return div().into_any_element();
        };
        let focused = field.read(cx).focus_handle(cx).is_focused(window);
        let number = field
            .read(cx)
            .value()
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|number| number.is_finite());
        let frame = div()
            .id(id(key, "frame"))
            .h(px(32.))
            .w(px(*width))
            .px(space::SM)
            .rounded(px(7.))
            .bg(p.field);
        let this = cx.entity().downgrade();
        let frame = text_input(frame, field, words(key).0, window, cx)
            .aria_description(self.description(key, None))
            // A value given is the change asked for: nobody is there to press Enter.
            .on_a11y_action(AccessibleAction::SetValue, move |_, _, cx| {
                Self::commit_later(this.clone(), key, cx);
            })
            // As a number too: AT-SPI can set a number, and no text.
            .when_some(key.bounds().zip(number), |d, ((low, high), number)| {
                d.aria_numeric_value(number)
                    .aria_min_numeric_value(low)
                    .aria_max_numeric_value(high)
            });
        focus_frame(id(key, "frame"), frame, focused, window, cx)
            .flex()
            .items_center()
            .text_size(px(13.))
            .text_color(p.text)
            .child(div().flex_1().min_w_0().child(Input::new(field)))
            .test_support()
            .into_any_element()
    }

    /// A key chosen among a few: its choices, each with a line.
    fn chosen(
        &self,
        key: Key,
        choices: &[(&'static str, &'static str, SharedString)],
        cx: &mut Context<Self>,
    ) -> RadioChoices {
        let now = cx.global::<Config>().value(key);
        let keys: Vec<&'static str> = choices.iter().map(|(at, _, _)| *at).collect();
        let chosen = keys
            .iter()
            .position(|at| now == Value::Text((*at).into()))
            .unwrap_or(0);
        let this = cx.entity().downgrade();
        let radio = choices.iter().fold(
            RadioChoices::new(id(key, "choices"), words(key).0),
            |radio, (at, title, line)| radio.choice(*at, *title, line.clone()),
        );
        radio.chosen(chosen).on_choose(move |index, _, cx| {
            if let Some(at) = keys.get(index) {
                let value = Value::Text((*at).into());
                this.update(cx, |this, cx| this.ask(key, value, cx)).ok();
            }
        })
    }

    fn switch(&self, key: Key, label: &'static str, cx: &mut Context<Self>) -> Switch {
        let on = cx.global::<Config>().value(key) == Value::Switch(true);
        let this = cx.entity().downgrade();
        Switch::new(id(key, "switch"), on, label).on_click(move |_, _, cx| {
            this.update(cx, |this, cx| this.ask(key, Value::Switch(!on), cx))
                .ok();
        })
    }

    /// Why the desktop's theme is not the one shown, when it is the one chosen.
    fn theme_warning(&self, cx: &App) -> Option<SharedString> {
        if cx.global::<Config>().theme != Theme::Desktop {
            return None;
        }
        match identity(cx).desktops.first() {
            Some(desktop) => appearance::refused(desktop.id(), cx).map(Into::into),
            None => Some("No desktop theme is read here: the window uses Rature's colours.".into()),
        }
    }
}

/// A key's label, and the line that says what it does.
fn words(key: Key) -> (&'static str, String) {
    let bounds = |what: &str| match key.bounds() {
        Some((low, high)) => format!("{what}, in pixels, from {low} to {high}."),
        None => format!("{what}."),
    };
    match key {
        Key::Theme => ("Theme", "Where the window's colours come from.".into()),
        Key::Tree => (
            "Tree side",
            "Where a folder's tree stands beside the page.".into(),
        ),
        Key::TreeWidth => ("Tree width", bounds("How wide a folder's tree is")),
        Key::Column => ("Reading column", bounds("The widest the text read runs")),
        Key::Font => (
            "Font",
            "The text read: a font installed. Geist comes with Rature.".into(),
        ),
        Key::CodeFont => (
            "Code font",
            "Code, raw text and data: a font installed. Geist Mono comes with Rature.".into(),
        ),
        Key::FontSize => ("Text size", bounds("The size of the text read")),
        Key::Changes => (
            "What changed",
            "A file or a canvas read again shows what changed since it was last read.".into(),
        ),
        Key::Motion => (
            "Motion",
            "Pages, the tree's highlight, blocks and cards move into place. Off, everything shows \
             in its final state at once."
                .into(),
        ),
    }
}

/// The line under a key's control: what it does, and its default.
fn hint(key: Key) -> String {
    let default = Config::default().shown(key);
    format!("{} Default: {default}.", words(key).1)
}

/// The element `settings-<key>-<part>`, the field itself without a part.
fn id(key: Key, part: &str) -> ElementId {
    let name = key.name().replace('_', "-");
    match part {
        "" => ElementId::Name(format!("settings-{name}").into()),
        part => ElementId::Name(format!("settings-{name}-{part}").into()),
    }
}

/// The file's path as a person reads it: under `~` when it is in the home folder.
fn shown_path(path: &Path) -> String {
    match path.strip_prefix(config::home()) {
        Ok(inside) => format!("~/{}", inside.display()),
        Err(_) => path.display().to_string(),
    }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync(window, cx);
        let p = palette(cx);
        let config = cx.global::<Config>().clone();
        let problem = cx.try_global::<Problem>().and_then(|p| p.0.clone());
        let back = cx.entity().downgrade();
        let header = PageHeader::new("settings-header", "Settings")
            .path(shown_path(&config::path()))
            .action("settings-back", "Back", None, move |window, cx| {
                back.update(cx, |this, cx| this.close(&Close, window, cx))
                    .ok();
            });
        let problem = problem.map(|why| {
            div()
                .id("settings-problem")
                .text_size(px(13.))
                .text_color(p.fail)
                .child(format!("{why} The settings in use are shown."))
        });

        let desktop = identity(cx)
            .desktops
            .first()
            .map(|desktop| desktop.name())
            .map_or_else(
                || SharedString::from("The desktop's theme, where Rature reads one."),
                |name| format!("{name}'s theme, followed as it changes.").into(),
            );
        let theme = self.chosen(
            Key::Theme,
            &[
                ("desktop", "Desktop", desktop),
                ("dark", "Dark", "Rature's own colours, dark.".into()),
                ("light", "Light", "Rature's own colours, light.".into()),
            ],
            cx,
        );
        let warning = self.theme_warning(cx);
        let look = Section::new("settings-look", "Look")
            .sentence("The window's colours and the text's fonts.")
            .child(self.row(Key::Theme, theme, warning, cx))
            .child({
                let control = self.typed(Key::Font, window, cx);
                self.row(Key::Font, control, None, cx)
            })
            .child({
                let control = self.typed(Key::CodeFont, window, cx);
                self.row(Key::CodeFont, control, None, cx)
            })
            .child({
                let control = self.typed(Key::FontSize, window, cx);
                self.row(Key::FontSize, control, None, cx)
            });

        let side = match config.tree {
            Side::Left => "left",
            Side::Right => "right",
        };
        let tree = self.chosen(
            Key::Tree,
            &[
                ("left", "Left", "The tree, then the page.".into()),
                ("right", "Right", "The page, then the tree.".into()),
            ],
            cx,
        );
        let layout = Section::new("settings-layout", "Layout")
            .sentence(format!(
                "Where things stand in the window: the tree is on the {side} now."
            ))
            .child(self.row(Key::Tree, tree, None, cx))
            .child({
                let control = self.typed(Key::TreeWidth, window, cx);
                self.row(Key::TreeWidth, control, None, cx)
            })
            .child({
                let control = self.typed(Key::Column, window, cx);
                self.row(Key::Column, control, None, cx)
            });

        let changes = self.switch(Key::Changes, "Mark what changed", cx);
        let motion = self.switch(Key::Motion, "Animate", cx);
        let reading = Section::new("settings-reading", "Reading")
            .sentence("What a file read again shows, and how the window moves.")
            .child(self.row(Key::Changes, changes, None, cx))
            .child(self.row(Key::Motion, motion, None, cx));

        div()
            .id("settings")
            .key_context("Settings")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::close))
            .size_full()
            .overflow_y_scroll()
            .bg(p.bg)
            .text_color(p.text)
            .ui_text()
            .child(
                div().w_full().flex().justify_center().child(
                    div()
                        .w_full()
                        .max_w(space::COLUMN)
                        .p(space::XXL)
                        .flex()
                        .flex_col()
                        .gap(space::XXL)
                        .child(header)
                        .children(problem)
                        .child(enter("settings-look-enter", 0, look))
                        .child(enter("settings-layout-enter", 1, layout))
                        .child(enter("settings-reading-enter", 2, reading)),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    // Not the glob: gpui_kit's own `test` attribute would come with it.
    use super::{ElementId, Key, Path, Settings, TYPED, config, hint, id, shown_path, words};
    use crate::config::Config;
    use crate::kit::set_value;
    use gpui_kit::accesskit::ActionData;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Role, TestAppContext};

    #[gpui_kit::test]
    fn each_setting_says_its_name_its_value_and_why_one_is_refused(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
            cx.set_reduce_motion(true);
            cx.set_global(Config::default());
        });
        let (settings, cx) = cx.add_window_view(Settings::new);
        cx.run_until_parked();
        cx.update(|window, cx| {
            for key in Key::ALL {
                let typed = TYPED.iter().any(|(at, _)| *at == key);
                let (part, role) = match typed {
                    true => ("frame", Role::TextInput),
                    false => ("setting", Role::Group),
                };
                let shown = window.find(id(key, part));
                assert_eq!(shown.role(), Some(role), "{key:?}");
                assert_eq!(shown.label(), Some(words(key).0), "{key:?}");
                if typed {
                    let value = Config::default().shown(key);
                    assert_eq!(shown.value(), Some(value.as_str()), "{key:?}");
                }
                assert_eq!(settings.read(cx).description(key, None), hint(key));
            }
        });

        // Out of its bounds: refused, so nothing is written.
        let key = Key::TreeWidth;
        cx.update(|window, cx| {
            let field = settings.read(cx).field(key).unwrap().clone();
            set_value(&field, Some(&ActionData::NumericValue(9999.)), window, cx);
            Settings::commit_later(settings.downgrade(), key, cx);
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            assert_eq!(window.find(id(key, "frame")).value(), Some("9999"));
            let settings = settings.read(cx);
            let why = settings.refused.get(&key).expect("refused");
            let said = format!("{why} {}", hint(key));
            assert_eq!(settings.description(key, None), said);
        });
    }

    #[test]
    fn every_key_of_the_config_is_on_the_page_with_its_words() {
        // Typed in a field, or chosen: each key once.
        let code = include_str!("settings.rs")
            .split_once("#[cfg(test)]")
            .expect("the tests' module")
            .0;
        for key in Key::ALL {
            let typed = TYPED.iter().any(|(at, _)| *at == key);
            let variant = format!("{key:?}");
            let shown = code.matches(&format!("self.row(Key::{variant},")).count();
            assert_eq!(shown, 1, "{variant} shown once");
            assert_eq!(
                code.contains(&format!("self.typed(Key::{variant},")),
                typed,
                "{variant}"
            );
            let (label, line) = words(key);
            assert!(!label.is_empty() && line.ends_with('.'), "{variant}");
        }
        assert_eq!(
            words(Key::TreeWidth).1,
            "How wide a folder's tree is, in pixels, from 120 to 800."
        );
        assert_eq!(
            id(Key::CodeFont, "reset"),
            ElementId::Name("settings-code-font-reset".into())
        );
        assert_eq!(id(Key::Font, ""), ElementId::Name("settings-font".into()));
    }

    #[test]
    fn the_path_is_shown_under_the_home_folder() {
        let home = config::home();
        assert_eq!(
            shown_path(&home.join(".config/rature/config.toml")),
            "~/.config/rature/config.toml"
        );
        assert_eq!(shown_path(Path::new("/etc/x.toml")), "/etc/x.toml");
    }
}
