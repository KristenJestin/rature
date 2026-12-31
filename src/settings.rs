//! The settings: a modal over the window, a bar of sections on its left, and on its right the
//! section's settings as compact cards: each key of `config.toml` with what it does, its default
//! and a way back to it. A change is in use as soon as the file holds it: it is written off the
//! main thread, as an edit of the file that keeps everything else (`config::write`). A value
//! refused says why in its card and is not written. The names hidden are a list in their card: a
//! field that adds one, and each with its way out.
//!
//! ⚙ and `Ctrl-,` open it on its first section; `Esc`, the cross and a click outside close it.
//! The bar has the keys first: up and down go from section to section, `Tab` into the settings.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use gpui_kit::base::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::comments::Store;
use crate::config::{self, Config, Key, Problem, Theme, Value};
use crate::fonts::{self, Row};
use crate::hidden;
use crate::icons;
use crate::kit::{avatar, focus_frame, focus_ring, placeholder, settings_modal, text_input};
use crate::pictures;
use gpui_design_system::appearance;
use gpui_design_system::field::follow_theme;
use gpui_design_system::{
    Align, Button, Dropdown, Icon, Segmented, Switch, Type, enter, hoverable, icon, identity,
    palette, presence_of, selectable, space,
};

actions!(
    settings,
    [
        Close,
        NextSection,
        PreviousSection,
        NextStop,
        PreviousStop,
        NextChoice,
        PreviousChoice,
        Activate,
        NextFont,
        PreviousFont,
        CloseFonts
    ]
);

pub fn bind_keys(cx: &mut App) {
    let (at, control, list) = (Some("Settings"), Some("SettingsControl"), Some("FontList"));
    cx.bind_keys([
        KeyBinding::new("escape", Close, at),
        KeyBinding::new("down", NextSection, at),
        KeyBinding::new("up", PreviousSection, at),
        KeyBinding::new("tab", NextStop, at),
        KeyBinding::new("shift-tab", PreviousStop, at),
        // Over a field's own tab, which indents.
        KeyBinding::new("tab", NextStop, Some("Settings > Input")),
        KeyBinding::new("shift-tab", PreviousStop, Some("Settings > Input")),
        KeyBinding::new("right", NextChoice, control),
        KeyBinding::new("left", PreviousChoice, control),
        KeyBinding::new("enter", Activate, control),
        KeyBinding::new("space", Activate, control),
        KeyBinding::new("down", NextFont, list),
        KeyBinding::new("ctrl-n", NextFont, list),
        KeyBinding::new("up", PreviousFont, list),
        KeyBinding::new("ctrl-p", PreviousFont, list),
        KeyBinding::new("escape", CloseFonts, list),
        KeyBinding::new("tab", CloseFonts, Some("FontList > Input")),
        KeyBinding::new("shift-tab", CloseFonts, Some("FontList > Input")),
    ]);
}

pub enum SettingsEvent {
    /// What was typed is written, or was there already: the modal can go.
    Closed,
}

/// A section of the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Look,
    Layout,
    Reading,
    Canvas,
    Comments,
}

impl Group {
    const ALL: [Group; 5] = [
        Group::Look,
        Group::Layout,
        Group::Reading,
        Group::Canvas,
        Group::Comments,
    ];

    fn name(self) -> &'static str {
        match self {
            Group::Look => "Look",
            Group::Layout => "Layout",
            Group::Reading => "Reading",
            Group::Canvas => "Canvas",
            Group::Comments => "Comments",
        }
    }

    fn sentence(self) -> &'static str {
        match self {
            Group::Look => "The window's colours and the text's fonts.",
            Group::Layout => "Where things stand in the window, and what a folder's tree shows.",
            Group::Reading => "What a file shows beside its text, and how the window moves.",
            Group::Canvas => "How a canvas is drawn.",
            Group::Comments => "Who signs what you write beside a note.",
        }
    }

    fn glyph(self) -> Icon {
        match self {
            Group::Look => icons::LOOK,
            Group::Layout => icons::LAYOUT,
            Group::Reading => icons::READING,
            Group::Canvas => icons::CANVAS,
            Group::Comments => icons::COMMENTS,
        }
    }

    fn keys(self) -> &'static [Key] {
        match self {
            Group::Look => &[Key::Theme, Key::Font, Key::CodeFont, Key::FontSize],
            Group::Layout => &[Key::Tree, Key::TreeWidth, Key::Column, Key::Hidden],
            Group::Reading => &[Key::Changes, Key::Motion, Key::LineNumbers],
            Group::Canvas => &[Key::CanvasGrid, Key::CanvasStyle],
            Group::Comments => &[Key::CommentName, Key::CommentPicture],
        }
    }

    /// The section holding `key`.
    fn of(key: Key) -> Group {
        Group::ALL
            .into_iter()
            .find(|group| group.keys().contains(&key))
            .unwrap_or(Group::Look)
    }

    fn id(self, part: &str) -> ElementId {
        let name = self.name().to_lowercase();
        ElementId::Name(format!("settings-{part}-{name}").into())
    }
}

/// How a key is changed.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Control {
    /// One of a few words: each as the file holds it, and as it is shown.
    Choice(&'static [(&'static str, &'static str)]),
    Switch,
    /// A number of pixels, typed.
    Number,
    /// A font installed, chosen in a list with a search.
    Font,
    /// Names, added in a field and taken out one by one.
    List,
    /// A name, typed.
    Name,
    /// An image, chosen with the desktop's file chooser.
    Picture,
}

fn control(key: Key) -> Control {
    match key {
        Key::Theme => {
            Control::Choice(&[("desktop", "Desktop"), ("dark", "Dark"), ("light", "Light")])
        }
        Key::Tree => Control::Choice(&[("left", "Left"), ("right", "Right")]),
        Key::CanvasGrid => {
            Control::Choice(&[("dots", "Dots"), ("lines", "Lines"), ("none", "None")])
        }
        Key::CanvasStyle => Control::Choice(&[("clean", "Clean"), ("draw", "By hand")]),
        Key::Changes | Key::Motion | Key::LineNumbers => Control::Switch,
        Key::TreeWidth | Key::Column | Key::FontSize => Control::Number,
        Key::Font | Key::CodeFont => Control::Font,
        Key::Hidden => Control::List,
        Key::CommentName => Control::Name,
        Key::CommentPicture => Control::Picture,
    }
}

/// The keys typed in a field.
const TYPED: [Key; 4] = [Key::FontSize, Key::TreeWidth, Key::Column, Key::CommentName];

/// What `Tab` goes to, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    /// The bar of sections, and the modal itself.
    Bar,
    Control(Key),
    /// What takes out the name at this place of the list of those hidden.
    Remove(usize),
    /// The way back to the default, there only while the key is not at it.
    Reset(Key),
}

/// The list of fonts opened last; kept as it closes, the time it fades out.
struct FontList {
    key: Key,
    open: bool,
    rows: Vec<Row>,
    /// The row the keys are on, a font's.
    at: usize,
}

/// The fixed-width fonts, once measured: those installed when Rature started, for all its windows.
struct FixedWidth(Arc<HashSet<SharedString>>);

impl Global for FixedWidth {}

pub struct Settings {
    /// The modal's, which the bar of sections shows as its own.
    focus: FocusHandle,
    /// False once it is left: it fades out, then the window drops it.
    open: bool,
    group: Group,
    fields: Vec<(Key, Entity<InputState>)>,
    controls: HashMap<Key, FocusHandle>,
    resets: HashMap<Key, FocusHandle>,
    /// The config the fields last showed: a field is set again when its key changes elsewhere
    /// (the file edited by hand, a reset).
    shown: Config,
    /// The names hidden as last asked for: ahead of the config while they are being written, so
    /// that a second change is made on the first.
    listed: Vec<String>,
    removes: Vec<FocusHandle>,
    /// How many values asked for are not written yet.
    writing: usize,
    /// Where a name to hide is typed, and what was last asked from it.
    entry: Entity<InputState>,
    tried: String,
    /// Why the value asked for a key was not written, until another is.
    refused: HashMap<Key, SharedString>,
    /// What a field held when it was last refused.
    rejected: HashMap<Key, String>,
    /// The font families installed, once listed off the main thread.
    fonts: Option<Arc<Vec<SharedString>>>,
    list: Option<FontList>,
    search: Entity<InputState>,
    scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
    _listing: Task<()>,
    /// The fixed-width fonts being told, asked by the first list of the code's fonts.
    measuring: Option<Task<()>>,
    /// The picture being chosen, then copied: let go when another is, or when it is taken out.
    picking: Option<Task<()>>,
}

impl EventEmitter<SettingsEvent> for Settings {}

impl Settings {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let config = cx.global::<Config>().clone();
        let mut fields = Vec::new();
        let mut subscriptions = Vec::new();
        for key in TYPED {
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
                move |this: &mut Self, field, event: &InputEvent, _, cx| match event {
                    InputEvent::PressEnter { .. } | InputEvent::Blur => {
                        this.commit(key, cx);
                    }
                    // The complaint folds away as the value is typed again; the field says it
                    // changed after an Enter too, its text the same.
                    InputEvent::Change => {
                        let now = field.read(cx).value().to_string();
                        if this.rejected.get(&key) != Some(&now)
                            && this.refused.remove(&key).is_some()
                        {
                            cx.notify();
                        }
                    }
                    InputEvent::Focus => {}
                },
            ));
            fields.push((key, field));
        }
        let search = cx.new(|cx| {
            let mut field = InputState::new(window, cx).placeholder("Search the fonts installed");
            follow_theme(&mut field, cx);
            field
        });
        subscriptions.push(cx.subscribe_in(
            &search,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.list_rows(cx),
                InputEvent::PressEnter { .. } => this.pick_marked(window, cx),
                // The keys went elsewhere (a click, a shortcut): the list goes, they stay there.
                InputEvent::Blur => this.shut_list(cx),
                InputEvent::Focus => {}
            },
        ));
        let entry = cx.new(|cx| {
            let mut field =
                InputState::new(window, cx).placeholder("A name, or a pattern such as *.log");
            follow_theme(&mut field, cx);
            field
        });
        subscriptions.push(cx.subscribe_in(
            &entry,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.add(window, cx),
                // The complaint goes once the name is typed again; the field says it changed
                // after an Enter too, its text the same.
                InputEvent::Change => {
                    if this.entry.read(cx).value().trim() != this.tried
                        && this.refused.remove(&Key::Hidden).is_some()
                    {
                        cx.notify();
                    }
                }
                InputEvent::Blur | InputEvent::Focus => {}
            },
        ));
        let text_system = cx.text_system().clone();
        let listing = cx.spawn(async move |this, cx| {
            let fonts = cx
                .background_executor()
                .spawn(async move { fonts::installed(&text_system) })
                .await;
            this.update(cx, |this, cx| {
                this.fonts = Some(Arc::new(fonts));
                // A list opened meanwhile was empty.
                if let Some(FontList {
                    key, open: true, ..
                }) = this.list
                {
                    this.measure(key, cx);
                    this.list_rows(cx);
                }
            })
            .ok();
        });
        let listed = config.hidden.clone();
        Self {
            focus: cx.focus_handle(),
            removes: listed.iter().map(|_| cx.focus_handle()).collect(),
            listed,
            writing: 0,
            entry,
            tried: String::new(),
            open: true,
            group: Group::Look,
            fields,
            controls: Key::ALL.map(|key| (key, cx.focus_handle())).into(),
            resets: Key::ALL.map(|key| (key, cx.focus_handle())).into(),
            shown: config,
            refused: HashMap::new(),
            rejected: HashMap::new(),
            fonts: None,
            list: None,
            search,
            scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
            _listing: listing,
            measuring: None,
            picking: None,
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
    /// it, or refused with the reason in its card.
    fn ask(&mut self, key: Key, value: Value, cx: &mut Context<Self>) {
        if self.refused.remove(&key).is_some() {
            cx.notify();
        }
        if let Value::List(entries) = &value {
            self.list(entries.clone(), cx);
        }
        // One being written may be of this key: the config does not hold it yet.
        if self.writing == 0 && cx.global::<Config>().holds(key, &value) {
            return;
        }
        self.writing += 1;
        let written = config::write_later(config::path(), key, value);
        cx.spawn(async move |this, cx| {
            let written = written.await;
            this.update(cx, |this, _| this.writing -= 1).ok();
            let Ok(written) = written else {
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

    /// Shows `entries` as the names hidden, each with its way out.
    fn list(&mut self, entries: Vec<String>, cx: &mut Context<Self>) {
        while self.removes.len() < entries.len() {
            self.removes.push(cx.focus_handle());
        }
        self.listed = entries;
        cx.notify();
    }

    /// The name typed hidden too, its field emptied for the next; or why it cannot be.
    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.entry.read(cx).value().trim().to_string();
        self.tried = typed.clone();
        if typed.is_empty() {
            return;
        }
        if let Err(why) = hidden::check(&typed) {
            self.refused.insert(Key::Hidden, why.into());
            return cx.notify();
        }
        self.entry
            .update(cx, |field, cx| field.set_value("", window, cx));
        let mut entries = self.listed.clone();
        if !entries.contains(&typed) {
            entries.push(typed);
        }
        self.ask(Key::Hidden, Value::List(entries), cx);
    }

    /// The name at `at` hidden no more, the keys on the one that takes its place.
    fn remove(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let mut entries = self.listed.clone();
        if at >= entries.len() {
            return;
        }
        entries.remove(at);
        let next = match entries.len().checked_sub(1) {
            Some(last) => Stop::Remove(at.min(last)),
            None => Stop::Control(Key::Hidden),
        };
        self.ask(Key::Hidden, Value::List(entries), cx);
        self.go_to(next, window, cx);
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
        match config::check(key, &typed) {
            Ok(value) => {
                self.ask(key, value, cx);
                true
            }
            Err(why) => {
                self.refused.insert(key, why.into());
                self.rejected.insert(key, typed);
                cx.notify();
                false
            }
        }
    }

    /// Every value typed and not yet asked for, asked for: the first one refused, if one is.
    fn commit_all(&mut self, cx: &mut Context<Self>) -> Option<Key> {
        let mut refused = None;
        for key in TYPED {
            if !self.commit(key, cx) {
                refused = refused.or(Some(key));
            }
        }
        refused
    }

    /// Whether the modal can go, what was typed in it written: a value refused is shown with its
    /// reason, whatever the section it is in, and keeps the modal open.
    pub fn can_leave(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(key) = self.commit_all(cx) else {
            return true;
        };
        self.group = Group::of(key);
        self.go_to(Stop::Control(key), window, cx);
        false
    }

    /// Left: what was typed and not refused is written, and the modal fades out.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        self.commit_all(cx);
        self.shut_list(cx);
        self.open = false;
        cx.notify();
    }

    fn close(&mut self, _: &Close, window: &mut Window, cx: &mut Context<Self>) {
        if self.open && self.can_leave(window, cx) {
            cx.emit(SettingsEvent::Closed);
        }
    }

    /// Shows the section `group`, the keys on the bar.
    fn show(&mut self, group: Group, window: &mut Window, cx: &mut Context<Self>) {
        self.group = group;
        self.go_to(Stop::Bar, window, cx);
    }

    /// Shows who signs the comments: asked for from the field one is typed in.
    pub fn show_comments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show(Group::Comments, window, cx);
    }

    fn move_section(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        // From a setting, the keys are the setting's.
        if self.stop(window, cx) != Stop::Bar {
            return cx.propagate();
        }
        let at = Group::ALL.iter().position(|group| *group == self.group);
        let at = crate::open_menu::moved(at.unwrap_or(0), Group::ALL.len(), forward);
        self.show(Group::ALL[at], window, cx);
    }

    /// The stops of the section shown, in the order `Tab` goes to them.
    fn stops(&self, cx: &App) -> Vec<Stop> {
        let config = cx.global::<Config>();
        let settings = self.group.keys().iter().flat_map(|key| {
            let reset = (!config.is_default(*key)).then_some(Stop::Reset(*key));
            let entries = match control(*key) {
                Control::List => self.listed.len(),
                _ => 0,
            };
            std::iter::once(Stop::Control(*key))
                .chain((0..entries).map(Stop::Remove))
                .chain(reset)
        });
        std::iter::once(Stop::Bar).chain(settings).collect()
    }

    fn handle(&self, stop: Stop, cx: &App) -> FocusHandle {
        match stop {
            Stop::Bar => self.focus.clone(),
            Stop::Control(Key::Hidden) => self.entry.read(cx).focus_handle(cx),
            Stop::Remove(at) => self.removes[at].clone(),
            Stop::Control(key) => match self.field(key) {
                Some(field) => field.read(cx).focus_handle(cx),
                None => self.controls[&key].clone(),
            },
            Stop::Reset(key) => self.resets[&key].clone(),
        }
    }

    /// The stop that has the keys; the bar when none of the settings does.
    fn stop(&self, window: &Window, cx: &App) -> Stop {
        self.stops(cx)
            .into_iter()
            .find(|stop| self.handle(*stop, cx).is_focused(window))
            .unwrap_or(Stop::Bar)
    }

    fn go_to(&mut self, stop: Stop, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.handle(stop, cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    fn move_stop(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (stops, now) = (self.stops(cx), self.stop(window, cx));
        let at = stops.iter().position(|stop| *stop == now).unwrap_or(0);
        let step = if forward { 1 } else { stops.len() - 1 };
        self.go_to(stops[(at + step) % stops.len()], window, cx);
    }

    /// The choice beside the one chosen, asked for; a switch is on to the right, off to the left.
    fn move_choice(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Stop::Control(key) = self.stop(window, cx) else {
            return;
        };
        match control(key) {
            Control::Choice(choices) => {
                let at = chosen(key, choices, cx);
                let at = crate::open_menu::moved(at, choices.len(), forward);
                self.ask(key, Value::Text(choices[at].0.into()), cx);
            }
            Control::Switch => self.ask(key, Value::Switch(forward), cx),
            Control::Number | Control::Font | Control::List | Control::Name | Control::Picture => {}
        }
    }

    fn activate(&mut self, _: &Activate, window: &mut Window, cx: &mut Context<Self>) {
        match self.stop(window, cx) {
            Stop::Reset(key) => self.reset(key, window, cx),
            Stop::Remove(at) => self.remove(at, window, cx),
            Stop::Control(key) => match control(key) {
                Control::Switch => self.toggle(key, cx),
                Control::Font => self.open_list(key, window, cx),
                Control::Picture => self.choose(cx),
                Control::Choice(_) | Control::Number | Control::List | Control::Name => {}
            },
            Stop::Bar => {}
        }
    }

    fn toggle(&mut self, key: Key, cx: &mut Context<Self>) {
        let on = cx.global::<Config>().value(key) == Value::Switch(true);
        self.ask(key, Value::Switch(!on), cx);
    }

    /// The desktop's file chooser, for the picture beside the name: the file chosen is copied off
    /// the main thread, then the copy asked for, or the card says why it cannot be. Closed with
    /// nothing chosen, it changes nothing.
    fn choose(&mut self, cx: &mut Context<Self>) {
        let key = Key::CommentPicture;
        if self.refused.remove(&key).is_some() {
            cx.notify();
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        self.picking = Some(cx.spawn(async move |this, cx| {
            let kept = match chosen.await {
                Ok(Ok(paths)) => {
                    let Some(path) = paths.into_iter().flatten().next() else {
                        return;
                    };
                    cx.background_executor()
                        .spawn(async move { Store::open().keep_picture(&path) })
                        .await
                        .map_err(|error| format!("It cannot be your picture: {error}."))
                }
                Ok(Err(error)) => Err(format!("The file chooser did not open: {error}")),
                Err(_) => return,
            };
            this.update(cx, |this, cx| match kept {
                Ok(name) => this.ask(key, Value::Text(name), cx),
                Err(why) => {
                    this.refused.insert(key, why.into());
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// `key` back to its default, the keys on its control: the button goes.
    fn reset(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        if key == Key::CommentPicture {
            self.picking = None;
        }
        let defaults = Config::default();
        if let Some(field) = self.field(key).cloned() {
            field.update(cx, |field, cx| {
                field.set_value(defaults.shown(key), window, cx)
            });
        }
        self.ask(key, defaults.value(key), cx);
        self.go_to(Stop::Control(key), window, cx);
    }

    /// The fields of the keys changed elsewhere since they were last shown, set again; a field
    /// being typed in is left alone, unless what it holds is what the file now holds.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let config = cx.global::<Config>().clone();
        // Changed elsewhere, or not written.
        if self.writing == 0 && self.listed != config.hidden {
            self.list(config.hidden.clone(), cx);
        }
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

    fn list_open(&self, key: Key) -> bool {
        self.list
            .as_ref()
            .is_some_and(|list| list.open && list.key == key)
    }

    /// Opens the list of the fonts for `key`, on the one in use, its search empty and typed in.
    fn open_list(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |search, cx| search.set_value("", window, cx));
        self.list = Some(FontList {
            key,
            open: true,
            rows: Vec::new(),
            at: 0,
        });
        self.measure(key, cx);
        self.list_rows(cx);
        let focus = self.search.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    }

    /// The list goes, the keys left where they are.
    fn shut_list(&mut self, cx: &mut Context<Self>) {
        if let Some(list) = self.list.as_mut().filter(|list| list.open) {
            list.open = false;
            cx.notify();
        }
    }

    /// The list goes, the keys back on the setting it was opened from.
    fn close_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = self.list.as_ref().filter(|l| l.open).map(|l| l.key) {
            self.shut_list(cx);
            self.go_to(Stop::Control(key), window, cx);
        }
    }

    /// Tells the fixed-width fonts for the code's list, off the main thread, once for the process:
    /// the list shows meanwhile without them apart.
    fn measure(&mut self, key: Key, cx: &mut Context<Self>) {
        if key != Key::CodeFont || self.measuring.is_some() || cx.has_global::<FixedWidth>() {
            return;
        }
        let Some(fonts) = self.fonts.clone() else {
            return;
        };
        let text_system = cx.text_system().clone();
        self.measuring = Some(cx.spawn(async move |this, cx| {
            let fixed = cx
                .background_executor()
                .spawn(async move { fonts::fixed_width(&fonts, &text_system) })
                .await;
            this.update(cx, |this, cx| {
                cx.set_global(FixedWidth(Arc::new(fixed)));
                this.list_rows(cx);
            })
            .ok();
        }));
    }

    /// The rows of the list open worked out again, from what is searched: the first font found is
    /// marked, or the one in use while nothing is searched.
    fn list_rows(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().to_string();
        let Some(list) = self.list.as_mut().filter(|list| list.open) else {
            return;
        };
        let fixed = cx.try_global::<FixedWidth>().map(|fixed| &*fixed.0);
        let families = self.fonts.as_deref().map_or(&[][..], Vec::as_slice);
        list.rows = fonts::rows(families, fixed, list.key == Key::CodeFont, &query);
        let used = cx.global::<Config>().shown(list.key);
        let used = query.trim().is_empty().then_some(used.as_str());
        list.at = fonts::row_of(&list.rows, used);
        // From the top, its heading in sight, unless the font is further down.
        let row = if list.at <= 1 { 0 } else { list.at };
        self.scroll.scroll_to_item(row, ScrollStrategy::Center);
        cx.notify();
    }

    fn move_font(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some(list) = &mut self.list {
            list.at = fonts::moved(&list.rows, list.at, forward);
            let row = if list.at <= 1 { 0 } else { list.at };
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn pick_marked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let marked =
            self.list
                .as_ref()
                .filter(|list| list.open)
                .and_then(|l| match l.rows.get(l.at)? {
                    Row::Font(name) => Some(name.clone()),
                    Row::Heading(_) => None,
                });
        if let Some(name) = marked {
            self.pick(name, window, cx);
        }
    }

    fn pick(&mut self, name: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = self.list.as_ref().map(|list| list.key) {
            self.ask(key, Value::Text(name.to_string()), cx);
            self.close_list(window, cx);
        }
    }

    /// The rows of the list in sight, each font in its own face.
    fn font_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = palette(cx);
        let Some(list) = &self.list else {
            return Vec::new();
        };
        let used = cx.global::<Config>().shown(list.key);
        let this = cx.entity().downgrade();
        range
            .filter_map(|ix| Some((ix, list.rows.get(ix)?.clone())))
            .map(|(ix, row)| {
                let line = div()
                    .w_full()
                    .h(px(ROW))
                    .px(space::SM)
                    .flex()
                    .items_center();
                let name = match row {
                    Row::Heading(heading) => {
                        return line
                            .mono(11.)
                            .medium()
                            .text_color(p.faint)
                            .child(heading)
                            .into_any_element();
                    }
                    Row::Font(name) => name,
                };
                let (marked, this) = (ix == list.at, this.clone());
                let line = line
                    .id(ElementId::Name(format!("settings-font-row-{name}").into()))
                    .gap(space::SM)
                    .rounded(px(6.))
                    .cursor_pointer()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(14.))
                            .font_family(name.clone())
                            .child(name.clone()),
                    )
                    .when(used == name.as_str(), |d| {
                        d.child(icon(Icon::Check).text_color(p.text))
                    })
                    .on_click(move |_, window, cx| {
                        this.update(cx, |this, cx| this.pick(name.clone(), window, cx))
                            .ok();
                    });
                hoverable(line, move |d, hover| {
                    d.bg(if marked {
                        p.sel
                    } else {
                        p.hover.opacity(hover)
                    })
                })
                .into_any_element()
            })
            .collect()
    }

    /// The font in use for `key`, in its own face, and the list it opens: a search, then the
    /// fonts it keeps.
    fn font_control(&self, key: Key, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let used = cx.global::<Config>().shown(key);
        let this = cx.entity().downgrade();
        let mut dropdown = Dropdown::new(id(key, "list"), cut(&used))
            .align(Align::End)
            .width(px(280.))
            .open(self.list_open(key))
            // The button's click, and a click outside the open list.
            .on_toggle(move |window, cx| {
                this.update(cx, |this, cx| match this.list_open(key) {
                    true => this.close_list(window, cx),
                    false => this.open_list(key, window, cx),
                })
                .ok();
            });
        if let Some(list) = self.list.as_ref().filter(|list| list.key == key) {
            let search = div().id("settings-font-search");
            let name = placeholder(&self.search, cx);
            let search = text_input(search, &self.search, name, window, cx)
                .h(px(32.))
                .px(space::SM)
                .flex()
                .items_center()
                .gap(space::SM)
                .text_size(px(13.))
                .child(icon(Icon::Search).text_color(p.faint))
                .child(div().flex_1().min_w_0().child(Input::new(&self.search)))
                .test_support();
            let line = div().h(px(1.)).my(px(4.)).bg(p.line);
            let count = list.rows.len();
            let view = cx
                .processor(|this: &mut Self, range: Range<usize>, _, cx| this.font_rows(range, cx));
            let rows = match count {
                0 => div()
                    .id("settings-font-none")
                    .px(space::SM)
                    .py(space::MD)
                    .text_size(px(12.5))
                    .text_color(p.faint)
                    .child(match self.fonts {
                        Some(_) => "No font installed has that name.",
                        None => "Listing the fonts installed…",
                    })
                    .test_support()
                    .into_any_element(),
                _ => uniform_list("settings-font-rows", count, view)
                    .w_full()
                    .h(px(ROW * count.min(ROWS) as f32))
                    .track_scroll(&self.scroll)
                    .into_any_element(),
            };
            let sorting = key == Key::CodeFont && !cx.has_global::<FixedWidth>();
            let foot = div()
                .px(space::SM)
                .py(px(4.))
                .text_size(px(11.5))
                .text_color(p.faint)
                .child(match sorting {
                    true => "Finding the fixed-width ones…",
                    false => "↑↓ move · Enter choose · Esc close",
                });
            let after = div().h(px(1.)).my(px(4.)).bg(p.line);
            dropdown = dropdown
                .item(search)
                .item(line)
                .item(rows)
                .item(after)
                .item(foot);
        }
        div()
            .rounded(px(8.))
            .border_1()
            .border_color(p.field_line)
            .bg(p.field)
            .font_family(SharedString::from(used))
            .child(dropdown)
            .into_any_element()
    }

    /// The field `key` is typed in: a number of pixels, or a name.
    fn typed_control(&self, key: Key, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let pixels = control(key) == Control::Number;
        let Some(field) = self.field(key) else {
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
            .id(id(key, "field"))
            .h(px(28.))
            .w(px(if pixels { 64. } else { 180. }))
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
        let frame = focus_frame(id(key, "frame"), frame, focused, window, cx)
            .flex()
            .items_center()
            .text_size(px(13.))
            .when(pixels, |d| d.mono(13.))
            .text_color(p.text)
            .child(div().flex_1().min_w_0().child(Input::new(field)))
            .test_support();
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(frame)
            .when(pixels, |d| {
                d.child(div().mono(12.).text_color(p.faint).child("px"))
            })
            .into_any_element()
    }

    /// The picture in use, or the initials that stand for it, and what chooses another.
    fn picture_control(&self, key: Key, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let author = config::author(cx);
        let kept = author.picture.as_deref();
        let picture = kept.and_then(|name| pictures::get(name, cx));
        let label = if kept.is_some() {
            "Change…"
        } else {
            "Choose…"
        };
        let this = cx.entity().downgrade();
        let choose = Button::secondary(id(key, "choose"), label).on_click(move |_, _, cx| {
            this.update(cx, |this, cx| this.choose(cx)).ok();
        });
        let held = self
            .held(id(key, "held"), &self.controls[&key], window, cx)
            .key_context("SettingsControl")
            .child(choose);
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(space::MD)
            .child(avatar(&author.name, px(40.), picture, cx))
            .child(held)
            .into_any_element()
    }

    /// The names hidden, under the words of their card: the field that adds one, then each with
    /// what takes it out.
    fn list_control(&self, key: Key, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let focused = self.entry.read(cx).focus_handle(cx).is_focused(window);
        let frame = div()
            .id(id(key, "field"))
            .flex_1()
            .min_w_0()
            .h(px(28.))
            .px(space::SM)
            .rounded(px(7.))
            .bg(p.field);
        let name = placeholder(&self.entry, cx);
        let frame = text_input(frame, &self.entry, name, window, cx)
            .aria_description(self.description(key, None));
        let frame = focus_frame(id(key, "frame"), frame, focused, window, cx)
            .flex()
            .items_center()
            .mono(13.)
            .text_color(p.text)
            .child(div().flex_1().min_w_0().child(Input::new(&self.entry)))
            .test_support();
        let this = cx.entity().downgrade();
        let add = Button::icon(id(key, "add"), Icon::Plus, "Hide it  Enter").on_click(
            move |_, window, cx| {
                this.update(cx, |this, cx| this.add(window, cx)).ok();
            },
        );
        let mut rows = Vec::new();
        for (at, entry) in self.listed.iter().enumerate() {
            let this = cx.entity().downgrade();
            let part = format!("remove-{at}");
            let remove = Button::icon(id(key, &part), Icon::Close, format!("Remove {entry}"))
                .on_click(move |_, window, cx| {
                    this.update(cx, |this, cx| this.remove(at, window, cx)).ok();
                });
            let held = id(key, &format!("{part}-held"));
            let held = self
                .held(held, &self.removes[at], window, cx)
                .key_context("SettingsControl")
                .child(remove);
            let name = div()
                .flex_1()
                .min_w_0()
                .truncate()
                .mono(12.5)
                .child(entry.clone());
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .pl(space::SM)
                    .child(name)
                    .child(held),
            );
        }
        div()
            .mt(px(6.))
            .flex()
            .flex_col()
            .child(
                div()
                    .mb(px(4.))
                    .flex()
                    .items_center()
                    .child(frame)
                    .child(add),
            )
            .children(rows)
            .into_any_element()
    }

    /// The control of `key`, with the ring of the keys on it; a field has its own.
    fn control(&self, key: Key, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        let element = match control(key) {
            Control::Number | Control::Name => return self.typed_control(key, window, cx),
            Control::Picture => return self.picture_control(key, window, cx),
            // Under the words, too tall to stand beside them.
            Control::List => return div().into_any_element(),
            Control::Font => self.font_control(key, window, cx),
            Control::Choice(choices) => Segmented::new(
                id(key, "choices"),
                words(key).0,
                choices.iter().copied(),
                chosen(key, choices, cx),
            )
            .on_choose(move |index, _, cx| {
                let value = Value::Text(choices[index].0.into());
                this.update(cx, |this, cx| this.ask(key, value, cx)).ok();
            })
            .into_any_element(),
            Control::Switch => {
                let on = cx.global::<Config>().value(key) == Value::Switch(true);
                Switch::new(id(key, "switch"), on, if on { "On" } else { "Off" })
                    .on_click(move |_, _, cx| {
                        this.update(cx, |this, cx| this.toggle(key, cx)).ok();
                    })
                    .into_any_element()
            }
        };
        self.held(id(key, "held"), &self.controls[&key], window, cx)
            // While its list is open, the keys are the list's.
            .key_context(match self.list_open(key) {
                true => "FontList",
                false => "SettingsControl",
            })
            .child(element)
            .into_any_element()
    }

    /// What holds a control that has no focus of its own: the keys, and their ring around it.
    fn held(
        &self,
        id: ElementId,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let held = div().flex_none().rounded(px(8.));
        focus_ring(id, held, focus.is_focused(window), window, cx).track_focus(focus)
    }

    /// The card of `key`: its label, what it does and its default always in sight, then its
    /// control and the way back to the default; why a value was refused under the words. A key that
    /// is not typed is a group, which says what the kit's control cannot.
    fn card(
        &self,
        key: Key,
        first: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let label = words(key).0;
        let note = |part: &str, color: Hsla| {
            let line_id = id(key, part);
            move |text: SharedString| {
                div()
                    .id(line_id)
                    .aria_label(text.clone())
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(color)
                    .child(text)
                    .test_support()
                    .into_any_element()
            }
        };
        let warning = (key == Key::Theme)
            .then(|| self.theme_warning(cx))
            .flatten();
        let described = self.description(key, warning.as_ref());
        let said = SharedString::from(hint(key));
        let text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .text_size(px(13.))
                    .line_height(px(19.))
                    .medium()
                    .child(label),
            )
            .child(
                div()
                    .id(id(key, "line"))
                    .aria_label(said.clone())
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(p.mute)
                    .child(said)
                    .test_support(),
            )
            .child(presence_of(
                id(key, "error-fold"),
                self.refused.get(&key).cloned(),
                note("error", p.fail),
            ))
            .child(presence_of(
                id(key, "warning-fold"),
                warning,
                note("warning", p.wait),
            ));
        let list = (control(key) == Control::List).then(|| self.list_control(key, window, cx));
        let text = text.children(list);
        let controls = self.control(key, window, cx);
        // Its place is kept: the controls stay in line whether it is there or not.
        let mut reset = div().flex_none().size(px(28.));
        if !cx.global::<Config>().is_default(key) {
            let this = cx.entity().downgrade();
            let (glyph, does) = match control(key) {
                Control::Picture => (Icon::Close, "Take the picture out".to_string()),
                _ => (icons::RESET, format!("Back to {}", default_shown(key))),
            };
            let button =
                Button::icon(id(key, "reset"), glyph, does).on_click(move |_, window, cx| {
                    this.update(cx, |this, cx| this.reset(key, window, cx)).ok();
                });
            reset = reset.child(
                self.held(id(key, "reset-held"), &self.resets[&key], window, cx)
                    .key_context("SettingsControl")
                    .child(button),
            );
        }
        div()
            .id(id(key, ""))
            .when(self.field(key).is_none(), |d| {
                d.role(Role::Group)
                    .aria_label(label)
                    .aria_description(described)
            })
            .min_h(px(42.))
            .py(px(7.))
            .pl(space::MD)
            .pr(space::SM)
            .flex()
            .items_center()
            .gap(space::MD)
            .when(!first, |d| d.border_t_1().border_color(p.line))
            .child(text)
            .child(controls)
            .child(reset)
            .test_support()
            .into_any_element()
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

    /// The bar of sections, the one shown lit; the ring is on it while the bar has the keys.
    fn bar(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let on_bar = self.focus.is_focused(window);
        let sections = Group::ALL.map(|group| {
            let shown = group == self.group;
            let this = cx.entity().downgrade();
            let item = div()
                .id(group.id("section"))
                .aria_label(group.name())
                .aria_selected(shown)
                .h(px(32.))
                .px(px(10.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .gap(space::SM)
                .text_size(px(13.))
                .cursor_pointer()
                .when(shown, |d| d.medium())
                .child(icon(group.glyph()).text_color(if shown { p.text } else { p.mute }))
                .child(group.name())
                .on_click(move |_, window, cx| {
                    this.update(cx, |this, cx| this.show(group, window, cx))
                        .ok();
                });
            let item = focus_ring(group.id("ring"), item, shown && on_bar, window, cx);
            selectable(item, shown, move |d, hover, chosen| {
                let ground = match shown {
                    true => p.sel.opacity(chosen),
                    false => p.hover.opacity(hover.max(chosen)),
                };
                let ink = if shown { p.text } else { p.mute };
                d.bg(ground).text_color(ink)
            })
        });
        div()
            .flex_none()
            .w(px(168.))
            .h_full()
            .px(space::SM)
            .py(px(10.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .bg(p.side)
            .border_r_1()
            .border_color(p.line)
            .children(sections)
    }
}

/// The height of a row of a font's list, and how many are in sight.
const ROW: f32 = 30.;
const ROWS: usize = 10;

/// The place among `choices` of what `key` is now.
fn chosen(key: Key, choices: &[(&'static str, &'static str)], cx: &App) -> usize {
    let now = cx.global::<Config>().value(key);
    choices
        .iter()
        .position(|(at, _)| now == Value::Text((*at).into()))
        .unwrap_or(0)
}

/// The default of `key` as its control shows it.
fn default_shown(key: Key) -> String {
    let default = Config::default().shown(key);
    match control(key) {
        Control::Choice(choices) => choices
            .iter()
            .find(|(at, _)| *at == default)
            .map_or(default, |(_, shown)| (*shown).to_string()),
        Control::Number => format!("{default} px"),
        Control::Switch | Control::Font | Control::List | Control::Name | Control::Picture => {
            default
        }
    }
}

/// A font's name on its button: a long one cut, the card's words keep their room.
fn cut(name: &str) -> String {
    const MOST: usize = 24;
    match name.chars().count() > MOST {
        true => name.chars().take(MOST - 1).chain(['…']).collect(),
        false => name.to_string(),
    }
}

/// A key's label, and the line that says what it does.
fn words(key: Key) -> (&'static str, String) {
    let bounds = |what: &str| match key.bounds() {
        Some((low, high)) => format!("{what}, from {low} to {high}."),
        None => format!("{what}."),
    };
    match key {
        Key::Theme => (
            "Theme",
            "Where the window's colours come from: Desktop follows the desktop's theme.".into(),
        ),
        Key::Tree => (
            "Tree side",
            "Where a folder's tree stands beside the page.".into(),
        ),
        Key::TreeWidth => ("Tree width", bounds("How wide a folder's tree is")),
        Key::Column => ("Reading column", bounds("The widest the text read runs")),
        Key::Font => ("Font", "The text read. Geist comes with Rature.".into()),
        Key::CodeFont => (
            "Code font",
            "Code, raw text and data. Geist Mono comes with Rature.".into(),
        ),
        Key::FontSize => ("Text size", bounds("The size of the text read")),
        Key::Changes => (
            "What changed",
            "A file or a canvas read again shows what changed since it was last read.".into(),
        ),
        Key::Motion => (
            "Motion",
            "Pages, the tree's highlight, blocks and cards move into place. Off, everything shows \
             at once."
                .into(),
        ),
        Key::LineNumbers => (
            "Line numbers",
            "Beside code, raw text and an HTML file's source. Never beside Markdown.".into(),
        ),
        Key::Hidden => (
            "Hidden files",
            "What a folder's tree and the file finder leave out, in any folder. What git ignores is \
             greyed in the tree, not hidden."
                .into(),
        ),
        Key::CanvasGrid => (
            "Grid",
            "The grid drawn on a canvas, which cards snap to. None: nothing snaps.".into(),
        ),
        Key::CanvasStyle => (
            "Outlines",
            "How cards, groups and edges are drawn; each may choose for itself.".into(),
        ),
        Key::CommentName => (
            "Name",
            "Signs what you send from this window; what is already sent keeps its name.".into(),
        ),
        Key::CommentPicture => (
            "Picture",
            "Beside your name. Without one, your initials stand there. It is copied: the original \
             may go."
                .into(),
        ),
    }
}

/// The line under a key's label: what it does, and its default.
fn hint(key: Key) -> String {
    let whose = match key {
        Key::CommentName => ", the name of this computer's account",
        _ => "",
    };
    format!("{} Default: {}{whose}.", words(key).1, default_shown(key))
}

/// The element `settings-<key>-<part>`, the card itself without a part.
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
        let this = cx.entity().downgrade();
        let close = move |window: &mut Window, cx: &mut App| {
            this.update(cx, |this, cx| this.close(&Close, window, cx))
                .ok();
        };
        let cross = close.clone();
        let header = div()
            .flex_none()
            .h(px(52.))
            .pl(space::XL)
            .pr(space::LG)
            .flex()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .text_size(px(15.))
                    .semibold()
                    .child("Settings"),
            )
            .child(
                Button::icon("settings-close", Icon::Close, "Close  Esc")
                    .on_click(move |_, window, cx| cross(window, cx)),
            );
        let problem = cx
            .try_global::<Problem>()
            .and_then(|problem| problem.0.clone())
            .map(|why| {
                div()
                    .id("settings-problem")
                    .flex_none()
                    .px(space::XL)
                    .pb(space::MD)
                    .text_size(px(12.5))
                    .text_color(p.fail)
                    .child(format!("{why} The settings in use are shown."))
            });
        let group = self.group;
        let mut cards = Vec::new();
        for (ix, key) in group.keys().iter().enumerate() {
            cards.push(self.card(*key, ix == 0, window, cx));
        }
        let section = div()
            .flex()
            .flex_col()
            .child(div().text_size(px(14.)).semibold().child(group.name()))
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(p.mute)
                    .child(group.sentence()),
            )
            .child(
                div()
                    .mt(px(10.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(p.line)
                    .bg(p.bg)
                    .flex()
                    .flex_col()
                    .children(cards),
            );
        let pane = div()
            .id(group.id("pane"))
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .px(px(20.))
            .py(space::LG)
            .child(enter(group.id("enter"), 0, section))
            .test_support();
        let footer = div()
            .flex_none()
            .h(px(36.))
            .px(space::XL)
            .flex()
            .items_center()
            .gap(px(6.))
            .border_t_1()
            .border_color(p.line)
            .text_size(px(12.))
            .text_color(p.faint)
            .child(div().flex_none().child("Saved as you change it, in"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .mono(11.5)
                    .text_color(p.mute)
                    .child(shown_path(&config::path())),
            )
            .child(div().flex_none().child("Esc closes"));
        let content = div()
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .children(problem)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .border_t_1()
                    .border_color(p.line)
                    .child(self.bar(window, cx))
                    .child(pane),
            )
            .child(footer)
            .into_any_element();
        let modal = settings_modal(
            "settings-modal",
            self.open,
            &self.focus,
            content,
            close,
            window,
            cx,
        );
        div()
            .absolute()
            .key_context("Settings")
            .on_action(cx.listener(Self::close))
            .on_action(
                cx.listener(|this, _: &NextSection, window, cx| {
                    this.move_section(true, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &PreviousSection, window, cx| {
                this.move_section(false, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &NextStop, window, cx| this.move_stop(true, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &PreviousStop, window, cx| this.move_stop(false, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &NextChoice, window, cx| this.move_choice(true, window, cx)),
            )
            .on_action(cx.listener(|this, _: &PreviousChoice, window, cx| {
                this.move_choice(false, window, cx)
            }))
            .on_action(cx.listener(Self::activate))
            .on_action(cx.listener(|this, _: &NextFont, _, cx| this.move_font(true, cx)))
            .on_action(cx.listener(|this, _: &PreviousFont, _, cx| this.move_font(false, cx)))
            .on_action(cx.listener(|this, _: &CloseFonts, window, cx| this.close_list(window, cx)))
            .child(modal)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use gpui_kit::accesskit::ActionData;
    use gpui_kit::test::TestWindowExt as _;
    // Not the glob: gpui_kit's own `test` attribute would come with it.
    use gpui_kit::{AnyWindowHandle, Role, TestAppContext, VisualTestContext};

    use super::{
        Arc, Config, Context, Control, ElementId, Entity, Group, Key, Path, Problem, Row, Settings,
        SharedString, Stop, Store, TYPED, Value, Window, config, control, cut, default_shown, hint,
        id, pictures, shown_path, words,
    };
    use crate::canvas_sketch::Style;
    use crate::comments::Origin;
    use crate::config::{Grid, Side, Theme};
    use crate::image_kind::samples;
    use crate::instance::Ask;
    use crate::kit::set_value;
    use crate::state::State;
    use crate::windows;
    use crate::workspace::{ToggleTree, Workspace};

    #[gpui_kit::test]
    fn each_setting_says_its_name_its_value_and_why_one_is_refused(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
            cx.set_reduce_motion(true);
            cx.set_global(Config::default());
        });
        let (settings, cx) = cx.add_window_view(Settings::new);
        cx.run_until_parked();
        for group in Group::ALL {
            update(cx, &settings, |settings, window, cx| {
                settings.show(group, window, cx)
            });
            cx.update(|window, cx| {
                window.render_frame(cx);
                for key in group.keys().iter().copied() {
                    let typed = TYPED.contains(&key);
                    let (part, role) = match typed {
                        true => ("field", Role::TextInput),
                        false => ("", Role::Group),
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
        }

        // Out of its bounds: refused, so nothing is written.
        let key = Key::TreeWidth;
        update(cx, &settings, |settings, window, cx| {
            settings.show(Group::of(key), window, cx)
        });
        cx.update(|window, cx| {
            let field = settings.read(cx).field(key).unwrap().clone();
            set_value(&field, Some(&ActionData::NumericValue(9999.)), window, cx);
            Settings::commit_later(settings.downgrade(), key, cx);
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find(id(key, "field")).value(), Some("9999"));
            let settings = settings.read(cx);
            let why = settings.refused.get(&key).expect("refused");
            let said = format!("{why} {}", hint(key));
            assert_eq!(settings.description(key, None), said);
        });
    }

    #[test]
    fn every_key_of_the_config_is_in_one_section_with_its_words() {
        let shown: Vec<Key> = Group::ALL
            .iter()
            .flat_map(|group| group.keys().iter().copied())
            .collect();
        assert_eq!(shown.len(), Key::ALL.len());
        for key in Key::ALL {
            assert_eq!(shown.iter().filter(|at| **at == key).count(), 1, "{key:?}");
            let typed = matches!(control(key), Control::Number | Control::Name);
            assert_eq!(TYPED.contains(&key), typed);
            let (label, line) = words(key);
            assert!(!label.is_empty() && line.ends_with('.'), "{key:?}");
            // Every choice shown is a value the file reads as itself.
            if let Control::Choice(choices) = control(key) {
                for (at, _) in choices {
                    let text = format!("{} = \"{at}\"\n", key.name());
                    let read = Config::parse(&text).unwrap();
                    assert_eq!(read.value(key), Value::Text((*at).into()), "{text}");
                }
            }
        }
        assert_eq!(
            Group::ALL.map(Group::name),
            ["Look", "Layout", "Reading", "Canvas", "Comments"]
        );
        assert_eq!(
            words(Key::TreeWidth).1,
            "How wide a folder's tree is, from 120 to 800."
        );
        assert_eq!(default_shown(Key::CanvasStyle), "Clean");
        assert_eq!(default_shown(Key::FontSize), "16 px");
        assert_eq!(default_shown(Key::Motion), "on");
        assert!(default_shown(Key::Hidden).starts_with(".git, .hg, "));
        let whose = "Default: Reader, the name of this computer's account.";
        assert!(hint(Key::CommentName).ends_with(whose));
        assert!(hint(Key::CommentPicture).ends_with(" Default: none."));
        assert_eq!(
            id(Key::CodeFont, "reset"),
            ElementId::Name("settings-code-font-reset".into())
        );
        assert_eq!(id(Key::Font, ""), ElementId::Name("settings-font".into()));
        assert_eq!(cut("Geist"), "Geist");
        assert_eq!(cut(&"é".repeat(40)).chars().count(), 24);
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

    /// A user's config: a comment, a key Rature does not know, and no motion, so that everything
    /// shows in its final state at once.
    const WRITTEN: &str = "# My reader.\nunknown = \"kept\"\nmotion = false\n";

    const CANVAS: &str = r#"{"nodes":[{"id":"a","type":"text","text":"One","x":0,"y":0,"width":200,"height":100}],"edges":[]}"#;

    /// A folder with a config and a canvas, removed at the end.
    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Folder {
        fn config(&self) -> String {
            std::fs::read_to_string(self.0.join("config.toml")).unwrap()
        }
    }

    /// A window of Rature as it runs, on GPUI's test platform, showing a canvas.
    fn window(
        name: &str,
        cx: &mut TestAppContext,
    ) -> (Folder, Entity<Workspace>, VisualTestContext) {
        // The files are written and watched on threads of their own.
        cx.executor().allow_parking();
        let folder =
            std::env::temp_dir().join(format!("rature-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let folder = Folder(folder.canonicalize().unwrap());
        std::fs::write(folder.0.join("config.toml"), WRITTEN).unwrap();
        let board = folder.0.join("board.canvas");
        std::fs::write(&board, CANVAS).unwrap();
        config::use_folder(&folder.0);
        let (handle, workspace): (AnyWindowHandle, Entity<Workspace>) = cx.update(|cx| {
            gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
            config::start(config::load(), cx);
            cx.set_global(State::default());
            crate::reader::bind_keys(cx);
            crate::canvas_view::bind_keys(cx);
            crate::live::bind_keys(cx);
            crate::tree::bind_keys(cx);
            crate::picker::bind_keys(cx);
            crate::start::bind_keys(cx);
            super::bind_keys(cx);
            crate::workspace::bind_keys(cx);
            windows::init(cx);
            windows::open(Ask::Open(board), true, cx, |_| {}).expect("a window")
        });
        let mut cx = VisualTestContext::from_window(handle, cx);
        let reader = workspace.read_with(&cx, |workspace, _| workspace.reader().clone());
        until(&mut cx, "the canvas is shown", |_, cx| {
            reader.read(cx).board().is_some()
        });
        (folder, workspace, cx)
    }

    /// Lets the window and its threads run until `done`.
    fn until(
        cx: &mut VisualTestContext,
        what: &str,
        mut done: impl FnMut(&mut Window, &mut gpui_kit::App) -> bool,
    ) {
        for _ in 0..500 {
            cx.executor().advance_clock(Duration::from_millis(16));
            cx.run_until_parked();
            let done = cx.update(|window, cx| {
                window.render_frame(cx);
                done(window, cx)
            });
            if done {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("in time: {what}");
    }

    fn press(cx: &mut VisualTestContext, key: &str) {
        cx.update(|window, cx| window.press(key, cx));
        cx.run_until_parked();
        cx.update(|window, cx| window.render_frame(cx));
    }

    fn click(cx: &mut VisualTestContext, id: impl Into<ElementId>) {
        let id = id.into();
        cx.update(|window, cx| window.click(id, cx));
        cx.run_until_parked();
        cx.update(|window, cx| window.render_frame(cx));
    }

    fn there(cx: &mut VisualTestContext, id: impl Into<ElementId>) -> bool {
        let id = id.into();
        cx.update(|window, _| window.try_find(id).is_some())
    }

    fn open(cx: &mut VisualTestContext, workspace: &Entity<Workspace>) -> Entity<Settings> {
        press(cx, "ctrl-,");
        workspace
            .read_with(cx, |workspace, _| workspace.settings().cloned())
            .expect("the settings open")
    }

    fn update<R>(
        cx: &mut VisualTestContext,
        settings: &Entity<Settings>,
        f: impl FnOnce(&mut Settings, &mut Window, &mut Context<Settings>) -> R,
    ) -> R {
        cx.update(|window, cx| settings.update(cx, |settings, cx| f(settings, window, cx)))
    }

    fn at(cx: &mut VisualTestContext, settings: &Entity<Settings>) -> (Group, Stop) {
        update(cx, settings, |settings, window, cx| {
            (settings.group, settings.stop(window, cx))
        })
    }

    #[gpui_kit::test]
    fn ctrl_comma_and_the_button_open_the_modal_on_its_first_section(cx: &mut TestAppContext) {
        let (_folder, workspace, mut cx) = window("open", cx);
        let cx = &mut cx;
        assert!(!there(cx, "settings-modal"));
        let settings = open(cx, &workspace);
        assert_eq!(at(cx, &settings), (Group::Look, Stop::Bar));
        let modal = cx.update(|window, _| window.find("settings-modal").bounds());
        assert_eq!(modal.size.width, crate::kit::SETTINGS_WIDTH);
        // Over the window, which stays behind it, and each setting's line in sight unhovered.
        for id in ["settings-theme-line", "settings-font-size-line"] {
            assert!(cx.update(|window, _| window.find(id).visible()), "{id}");
        }
        assert!(there(cx, "settings"), "the bar behind it");
        assert!(!there(cx, "settings-tree"), "another section's");
        // Again closes it; the button opens it on the first section, whatever the last one shown.
        press(cx, "down");
        press(cx, "ctrl-,");
        assert!(!there(cx, "settings-modal"));
        click(cx, "settings");
        let settings = workspace
            .read_with(cx, |workspace, _| workspace.settings().cloned())
            .expect("the settings open");
        assert_eq!(at(cx, &settings), (Group::Look, Stop::Bar));
        assert!(there(cx, "settings-modal"));
        // A click outside closes it too.
        cx.update(|window, cx| {
            let corner = gpui_kit::point(gpui_kit::px(5.), gpui_kit::px(5.));
            window.click_at("settings-modal-scrim", corner, cx);
        });
        cx.run_until_parked();
        assert!(workspace.read_with(cx, |workspace, _| workspace.settings().is_none()));
    }

    #[gpui_kit::test]
    fn the_keys_go_through_the_sections_and_the_settings_and_esc_closes(cx: &mut TestAppContext) {
        let (folder, workspace, mut cx) = window("keys", cx);
        let cx = &mut cx;
        let settings = open(cx, &workspace);
        for group in [
            Group::Layout,
            Group::Reading,
            Group::Canvas,
            Group::Comments,
            Group::Comments,
        ] {
            press(cx, "down");
            assert_eq!(at(cx, &settings), (group, Stop::Bar));
        }
        for stop in [Key::CommentName, Key::CommentPicture].map(Stop::Control) {
            press(cx, "tab");
            assert_eq!(at(cx, &settings).1, stop);
        }
        press(cx, "tab");
        assert_eq!(at(cx, &settings).1, Stop::Bar);
        press(cx, "up");
        assert!(there(cx, "settings-canvas-grid"));
        press(cx, "up");
        assert_eq!(at(cx, &settings).0, Group::Reading);
        // Into the settings, then round to the bar; Motion, changed, has its way back too.
        for stop in [
            Stop::Control(Key::Changes),
            Stop::Control(Key::Motion),
            Stop::Reset(Key::Motion),
            Stop::Control(Key::LineNumbers),
            Stop::Bar,
        ] {
            press(cx, "tab");
            assert_eq!(at(cx, &settings), (Group::Reading, stop));
        }
        press(cx, "shift-tab");
        assert_eq!(at(cx, &settings).1, Stop::Control(Key::LineNumbers));
        press(cx, "shift-tab");
        assert_eq!(at(cx, &settings).1, Stop::Reset(Key::Motion));
        // Through a field too, whose own Tab indents.
        press(cx, "shift-tab");
        update(cx, &settings, |settings, window, cx| {
            settings.show(Group::Layout, window, cx)
        });
        for stop in [Key::Tree, Key::TreeWidth, Key::Column].map(Stop::Control) {
            press(cx, "tab");
            assert_eq!(at(cx, &settings), (Group::Layout, stop));
        }
        // A value refused keeps the modal open, wherever it is, with why.
        press(cx, "ctrl-a");
        cx.update(|window, cx| window.input("9", cx));
        update(cx, &settings, |settings, window, cx| {
            settings.show(Group::Look, window, cx)
        });
        press(cx, "escape");
        assert_eq!(
            at(cx, &settings),
            (Group::Layout, Stop::Control(Key::Column))
        );
        assert!(there(cx, "settings-column-error"));
        assert_eq!(folder.config(), WRITTEN);
        update(cx, &settings, |settings, window, cx| {
            settings.reset(Key::Column, window, cx)
        });
        press(cx, "escape");
        assert!(workspace.read_with(cx, |workspace, _| workspace.settings().is_none()));
        until(cx, "the modal gone", |window, _| {
            window.try_find("settings-modal").is_none()
        });
        // The keys are the page's again.
        let reader = workspace.read_with(cx, |workspace, _| workspace.reader().clone());
        assert!(cx.update(|window, cx| reader.read(cx).focus_handle().is_focused(window)));
    }

    /// Waits for `key` to be `value` in use, then checks the file holds it, and all it held.
    fn written(cx: &mut VisualTestContext, folder: &Folder, key: Key, value: Value) {
        until(cx, key.name(), |_, cx| {
            cx.global::<Config>().holds(key, &value)
        });
        let file = folder.config();
        assert!(Config::parse(&file).unwrap().holds(key, &value), "{file}");
        assert!(
            file.starts_with("# My reader.\nunknown = \"kept\"\n"),
            "{file}"
        );
    }

    #[gpui_kit::test]
    fn each_setting_is_written_and_in_use_at_once(cx: &mut TestAppContext) {
        let (folder, workspace, mut cx) = window("each", cx);
        let cx = &mut cx;
        let settings = open(cx, &workspace);
        let text = |text: &str| Value::Text(text.into());

        click(cx, "settings-theme-choices-light");
        written(cx, &folder, Key::Theme, text("light"));
        // The fonts installed, as the system would list them.
        update(cx, &settings, |settings, _, _| {
            settings.fonts = Some(Arc::new(vec!["Geist".into(), "Noto Sans".into()]));
        });
        click(cx, "settings-font-list");
        click(cx, "settings-font-row-Noto Sans");
        written(cx, &folder, Key::Font, text("Noto Sans"));
        update(cx, &settings, |settings, window, cx| {
            settings.open_list(Key::CodeFont, window, cx);
            settings.pick("Noto Sans Mono".into(), window, cx);
        });
        written(cx, &folder, Key::CodeFont, text("Noto Sans Mono"));
        assert_eq!(
            at(cx, &settings).1,
            Stop::Control(Key::CodeFont),
            "the keys back on the setting"
        );
        type_value(cx, Key::FontSize, "18.5");
        written(cx, &folder, Key::FontSize, Value::Number(18.5));

        click(cx, "settings-section-layout");
        click(cx, "settings-tree-choices-right");
        written(cx, &folder, Key::Tree, text("right"));
        type_value(cx, Key::TreeWidth, "300");
        written(cx, &folder, Key::TreeWidth, Value::Number(300.));
        type_value(cx, Key::Column, "900");
        written(cx, &folder, Key::Column, Value::Number(900.));

        click(cx, "settings-section-reading");
        click(cx, "settings-changes-switch");
        written(cx, &folder, Key::Changes, Value::Switch(true));
        // With the keys.
        press(cx, "tab");
        press(cx, "tab");
        press(cx, "space");
        written(cx, &folder, Key::Motion, Value::Switch(true));
        cx.update(|_, cx| assert!(!cx.reduce_motion()));
        click(cx, "settings-line-numbers-switch");
        written(cx, &folder, Key::LineNumbers, Value::Switch(false));

        // What Rature reads when it starts again.
        let config = config::load().unwrap();
        assert_eq!((config.theme, config.tree), (Theme::Light, Side::Right));
        assert!(!config.line_numbers);
    }

    fn type_value(cx: &mut VisualTestContext, key: Key, value: &str) {
        click(cx, id(key, "field"));
        press(cx, "ctrl-a");
        cx.update(|window, cx| window.input(value, cx));
        press(cx, "enter");
    }

    #[gpui_kit::test]
    fn the_name_typed_signs_until_reset_brings_the_accounts_back(cx: &mut TestAppContext) {
        let (folder, workspace, mut cx) = window("comment-name", cx);
        let cx = &mut cx;
        let settings = open(cx, &workspace);
        let key = Key::CommentName;
        let signed = |cx: &mut VisualTestContext| cx.update(|_, cx| config::author(cx));
        let field = |cx: &mut VisualTestContext| {
            update(cx, &settings, |settings, _, cx| {
                settings.field(key).unwrap().read(cx).value().to_string()
            })
        };
        assert_eq!(signed(cx).name, "Reader");
        click(cx, "settings-section-comments");
        assert_eq!(field(cx), "Reader");
        assert!(!there(cx, "settings-comment-name-reset"), "at its default");

        type_value(cx, key, "Ada Lune");
        written(cx, &folder, key, Value::Text("Ada Lune".into()));
        let author = signed(cx);
        assert_eq!(author.name, "Ada Lune");
        assert_eq!((author.picture, author.origin), (None, Origin::Window));

        // Refused with why, and nothing written.
        type_value(cx, key, &"a".repeat(61));
        assert!(there(cx, "settings-comment-name-error"));
        assert_eq!(config::load().unwrap().comment_name, "Ada Lune");
        assert_eq!(signed(cx).name, "Ada Lune");

        click(cx, "settings-comment-name-reset");
        written(cx, &folder, key, Value::Text(String::new()));
        assert_eq!(signed(cx).name, "Reader");
        assert_eq!(field(cx), "Reader");
        assert!(!there(cx, "settings-comment-name-reset"));
        assert!(!there(cx, "settings-comment-name-error"));
    }

    /// Chooses the file at `path` for the picture, as the desktop's chooser gives it.
    fn choose(cx: &mut VisualTestContext, path: &Path) {
        click(cx, "settings-comment-picture-choose");
        assert!(cx.did_prompt_for_paths());
        cx.simulate_path_prompt_response(|_| Some(vec![path.to_path_buf()]));
    }

    #[gpui_kit::test]
    fn a_picture_is_copied_and_taken_out_and_no_picture_is_refused(cx: &mut TestAppContext) {
        let (folder, workspace, mut cx) = window("comment-picture", cx);
        let cx = &mut cx;
        let settings = open(cx, &workspace);
        let key = Key::CommentPicture;
        click(cx, "settings-section-comments");

        let notes = folder.0.join("notes.png");
        std::fs::write(&notes, "some text").unwrap();
        choose(cx, &notes);
        until(cx, "why it is refused", |window, _| {
            window.try_find("settings-comment-picture-error").is_some()
        });
        cx.update(|_, cx| {
            let why = &settings.read(cx).refused[&key];
            assert!(why.contains("not an image"), "{why}");
        });
        assert_eq!(folder.config(), WRITTEN, "nothing is written");

        let me = folder.0.join("me.png");
        let [(_, _, png), ..] = samples::whole();
        std::fs::write(&me, png).unwrap();
        choose(cx, &me);
        until(cx, "the picture is in use", |_, cx| {
            config::author(cx).picture.is_some()
        });
        let name = config::load().unwrap().comment_picture;
        written(cx, &folder, key, Value::Text(name.clone()));
        assert!(!there(cx, "settings-comment-picture-error"));
        // Drawn from its copy: the original may go.
        std::fs::remove_file(&me).unwrap();
        assert!(Store::open().picture(&name).unwrap().exists());
        until(cx, "the picture is read", |_, cx| {
            pictures::get(&name, cx).is_some()
        });

        // With the keys, as the mouse does.
        update(cx, &settings, |settings, window, cx| {
            settings.go_to(Stop::Reset(key), window, cx)
        });
        press(cx, "enter");
        written(cx, &folder, key, Value::Text(String::new()));
        assert_eq!(at(cx, &settings).1, Stop::Control(key));
        assert!(cx.update(|_, cx| config::author(cx).picture.is_none()));
        assert!(!there(cx, "settings-comment-picture-reset"));
        // Closed with nothing chosen, the chooser changes nothing.
        press(cx, "enter");
        assert!(cx.did_prompt_for_paths());
        cx.simulate_path_prompt_response(|_| None);
        cx.run_until_parked();
        assert!(cx.update(|_, cx| config::author(cx).picture.is_none()));
    }

    /// Types `entry` in the field of the names hidden and gives it.
    fn hide(cx: &mut VisualTestContext, entry: &str) {
        click(cx, "settings-hidden-field");
        press(cx, "ctrl-a");
        cx.update(|window, cx| window.input(entry, cx));
        press(cx, "enter");
    }

    #[gpui_kit::test]
    fn the_names_hidden_are_added_removed_and_reset_in_the_tree_open(cx: &mut TestAppContext) {
        let (folder, workspace, mut cx) = window("hidden", cx);
        let cx = &mut cx;
        std::fs::create_dir(folder.0.join(".git")).unwrap();
        std::fs::create_dir(folder.0.join("node_modules")).unwrap();
        for file in [".env", "a.log"] {
            std::fs::write(folder.0.join(file), "").unwrap();
        }
        cx.update(|window, cx| window.dispatch_action(Box::new(ToggleTree), cx));
        cx.run_until_parked();
        let tree = workspace
            .read_with(cx, |workspace, _| workspace.tree().cloned())
            .expect("a tree");
        let listed = |cx: &mut VisualTestContext| -> Vec<String> {
            let rows = tree.read_with(cx, |tree, _| tree.listed());
            rows.into_iter().map(|(name, _)| name).collect()
        };
        let all = [".env", "a.log", "board.canvas", "config.toml"];
        assert_eq!(listed(cx), all);
        let mut entries = Config::default().hidden;
        let list = |entries: &[String]| Value::List(entries.to_vec());

        let settings = open(cx, &workspace);
        click(cx, "settings-section-layout");
        assert!(!there(cx, "settings-hidden-reset"), "at its default");
        hide(cx, "*.log");
        entries.push("*.log".into());
        written(cx, &folder, Key::Hidden, list(&entries));
        assert_eq!(listed(cx), [".env", "board.canvas", "config.toml"]);
        let field = |cx: &mut VisualTestContext| {
            cx.update(|window, _| {
                let field = window.find("settings-hidden-field");
                field.value().map(str::to_string)
            })
        };
        assert_eq!(field(cx).as_deref(), Some(""), "ready for the next");

        // Refused with why, and nothing else touched.
        hide(cx, "[a");
        assert!(there(cx, "settings-hidden-error"));
        assert_eq!(field(cx).as_deref(), Some("[a"));
        assert_eq!(config::load().unwrap().hidden, entries);

        // Two taken out one right after the other, before the first is written: `.git`, `.hg`.
        update(cx, &settings, |settings, window, cx| {
            settings.remove(0, window, cx);
            settings.remove(0, window, cx);
        });
        entries.drain(..2);
        written(cx, &folder, Key::Hidden, list(&entries));
        assert_eq!(listed(cx), [".git", ".env", "board.canvas", "config.toml"]);
        assert!(!there(cx, "settings-hidden-error"));
        // With the keys, then the mouse: `.svn`, `node_modules`.
        assert_eq!(at(cx, &settings).1, Stop::Remove(0));
        press(cx, "enter");
        entries.remove(0);
        written(cx, &folder, Key::Hidden, list(&entries));
        click(cx, "settings-hidden-remove-0");
        entries.remove(0);
        written(cx, &folder, Key::Hidden, list(&entries));
        assert_eq!(listed(cx)[..2], [".git", "node_modules"]);
        // What Rature reads when it starts again.
        assert_eq!(config::load().unwrap().hidden, entries);

        click(cx, "settings-hidden-reset");
        written(
            cx,
            &folder,
            Key::Hidden,
            Config::default().value(Key::Hidden),
        );
        assert_eq!(listed(cx), all);
        assert!(!there(cx, "settings-hidden-reset"));
    }

    #[gpui_kit::test]
    fn a_hidden_name_that_is_no_pattern_is_said_and_breaks_nothing(cx: &mut TestAppContext) {
        let (_folder, workspace, mut cx) = window("hidden-bad", cx);
        let cx = &mut cx;
        open(cx, &workspace);
        assert!(!there(cx, "settings-problem"));
        let text = "hidden = [\"[a\", \"*.log\"]\nmotion = false\n";
        cx.update(|_, cx| config::put_text(text, cx));
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.render_frame(cx);
            let problem = cx.global::<Problem>().0.clone().expect("said");
            assert!(problem.contains("[a"), "{problem}");
            assert_eq!(cx.global::<Config>().hidden, ["[a", "*.log"]);
        });
        cx.update(|_, cx| config::put_text("motion = false\n", cx));
        cx.update(|_, cx| assert!(cx.global::<Problem>().0.is_none()));
    }

    #[gpui_kit::test]
    fn the_canvas_settings_change_the_canvas_open_behind(cx: &mut TestAppContext) {
        let (folder, workspace, mut cx) = window("canvas", cx);
        let cx = &mut cx;
        let board = workspace
            .read_with(cx, |workspace, cx| workspace.reader().read(cx).board())
            .expect("a canvas");
        let drawn = |cx: &mut VisualTestContext| board.read_with(cx, |board, _| board.drawn_as());
        assert_eq!(drawn(cx), (Grid::Dots, Style::Clean));
        open(cx, &workspace);
        for _ in 0..3 {
            press(cx, "down");
        }
        press(cx, "tab");
        press(cx, "right");
        written(cx, &folder, Key::CanvasGrid, Value::Text("lines".into()));
        assert_eq!(drawn(cx), (Grid::Lines, Style::Clean));
        click(cx, "settings-canvas-grid-choices-none");
        written(cx, &folder, Key::CanvasGrid, Value::Text("none".into()));
        assert_eq!(drawn(cx), (Grid::None, Style::Clean));
        click(cx, "settings-canvas-style-choices-draw");
        written(cx, &folder, Key::CanvasStyle, Value::Text("draw".into()));
        assert_eq!(drawn(cx), (Grid::None, Style::Draw), "with the modal open");
        assert!(there(cx, "settings-modal"));
    }

    #[gpui_kit::test]
    fn reset_brings_the_default_back(cx: &mut TestAppContext) {
        let (folder, workspace, mut cx) = window("reset", cx);
        let cx = &mut cx;
        let settings = open(cx, &workspace);
        let default = Config::default();
        assert!(!there(cx, "settings-font-size-reset"), "at its default");
        type_value(cx, Key::FontSize, "20");
        written(cx, &folder, Key::FontSize, Value::Number(20.));
        click(cx, "settings-font-size-reset");
        written(cx, &folder, Key::FontSize, default.value(Key::FontSize));
        let field = update(cx, &settings, |settings, _, cx| {
            settings.field(Key::FontSize).unwrap().read(cx).value()
        });
        assert_eq!(field.as_ref(), "16", "the field too");
        assert!(!there(cx, "settings-font-size-reset"));
        // With the keys, for a canvas's.
        click(cx, "settings-section-canvas");
        click(cx, "settings-canvas-style-choices-draw");
        written(cx, &folder, Key::CanvasStyle, Value::Text("draw".into()));
        update(cx, &settings, |settings, window, cx| {
            settings.go_to(Stop::Reset(Key::CanvasStyle), window, cx)
        });
        press(cx, "enter");
        written(
            cx,
            &folder,
            Key::CanvasStyle,
            default.value(Key::CanvasStyle),
        );
        assert_eq!(at(cx, &settings).1, Stop::Control(Key::CanvasStyle));
    }

    #[gpui_kit::test]
    fn the_font_list_is_searched_and_chosen_from_with_the_keys(cx: &mut TestAppContext) {
        let (folder, workspace, mut cx) = window("fonts", cx);
        let cx = &mut cx;
        let settings = open(cx, &workspace);
        update(cx, &settings, |settings, _, _| {
            settings.fonts = Some(Arc::new(
                [
                    "Cantarell",
                    "Geist",
                    "Geist Mono",
                    "Noto Sans",
                    "Noto Serif",
                ]
                .map(SharedString::from)
                .to_vec(),
            ));
        });
        press(cx, "tab");
        press(cx, "tab");
        assert_eq!(at(cx, &settings).1, Stop::Control(Key::Font));
        press(cx, "enter");
        let fonts = |cx: &mut VisualTestContext| {
            update(cx, &settings, |settings, _, _| {
                let list = settings.list.as_ref().expect("a list");
                let names: Vec<String> = list
                    .rows
                    .iter()
                    .filter_map(|row| match row {
                        Row::Font(name) => Some(name.to_string()),
                        Row::Heading(_) => None,
                    })
                    .collect();
                (list.open, names)
            })
        };
        assert_eq!(fonts(cx).1.len(), 5);
        assert!(there(cx, "settings-font-row-Cantarell"));
        cx.update(|window, _| {
            let search = window.find("settings-font-search");
            assert_eq!(search.role(), Some(Role::TextInput));
            assert_eq!(search.label(), Some("Search the fonts installed"));
        });
        // A space is typed, not the control's.
        cx.update(|window, cx| window.input("noto s", cx));
        cx.run_until_parked();
        cx.update(|window, cx| window.render_frame(cx));
        assert_eq!(
            fonts(cx),
            (true, vec!["Noto Sans".into(), "Noto Serif".into()])
        );
        assert!(!there(cx, "settings-font-row-Cantarell"));
        assert!(there(cx, "settings-font-row-Noto Serif"));
        press(cx, "down");
        press(cx, "enter");
        assert!(!fonts(cx).0, "chosen, the list closed");
        written(cx, &folder, Key::Font, Value::Text("Noto Serif".into()));
        // Esc closes the list alone, then the modal.
        press(cx, "enter");
        assert!(fonts(cx).0);
        press(cx, "escape");
        assert!(!fonts(cx).0);
        assert!(workspace.read_with(cx, |workspace, _| workspace.settings().is_some()));
        assert_eq!(at(cx, &settings).1, Stop::Control(Key::Font));
    }
}
