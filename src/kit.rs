//! What Rature adds to the design system and the kit does not have yet: the colour of links, the
//! focus ring of a control, how wide a text is, the settings' modal, the picture of who comments,
//! and what assistive technology is told of a field and of a list's row (`docs/accessibility.md`).
//! To fold back into the kit.
//!
//! The settings widen the kit's rules on three points, for them alone:
//!
//! 1. **A segmented selector is allowed in a form.** The kit's `Segmented` says "never in a
//!    form", where a choice is a `RadioChoices` or a `Select`. A setting of two or three short
//!    words, in use as soon as it is chosen, takes a `Segmented`; more choices, or words that need
//!    a line each, stay a `Select`'s or a `RadioChoices`'s.
//! 2. **A dropdown may have a search field**, its list's first item, when it holds more than can be
//!    looked through (the fonts installed). The field takes the keys as the list opens and gives
//!    them back to the button as it closes; the rows under it scroll, only those in sight built.
//! 3. **The settings' modal may be wider than 640 px and has no Cancel nor main action**
//!    ([`settings_modal`]): a bar of sections stands beside the settings, and each change applies
//!    at once, so that there is nothing to confirm nor to give up. Its cross, `Esc` and a click
//!    outside close it. A form that is confirmed stays the kit's `Modal`.

use gpui_design_system::color::{TEXT_CONTRAST, mix, readable};
use gpui_design_system::motion::{HOVER, MODAL, Motion, RISE};
use gpui_design_system::{
    Icon, Palette, Type, dismiss_on_navigate, fade, icon, layer, palette, typography,
};
use gpui_kit::accesskit::{ActionData, Node};
use gpui_kit::base::input::InputState;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AccessibleAction, AnyElement, App, BoxShadow, Div, ElementId, Entity, FocusHandle, Font,
    FontFeatures, FontWeight, Hsla, Image, InteractiveElement, IntoElement, MouseButton, ObjectFit,
    ParentElement, Pixels, Role, SharedString, Stateful, StatefulInteractiveElement as _, Styled,
    StyledImage as _, TestSupportExt, Window, anchored, deferred, div, font, img, point, px,
};
use std::sync::Arc;

use crate::account;
use crate::comments::{Author, Origin};

/// The colour of links: the theme's primary, or its blue when the primary is grey or near the
/// text (it would not read as a link), made to read on the page, the cards and inline code.
pub fn link(p: &Palette) -> Hsla {
    let ink = if p.acc.s < 0.2 || distance(p.acc, p.text) < 0.2 {
        p.run
    } else {
        p.acc
    };
    [p.bg, p.card, p.card2]
        .into_iter()
        .fold(ink, |ink, surface| readable(ink, surface, TEXT_CONTRAST))
}

/// How far apart two colours are, in RGB: 0 the same, about 1.7 black and white.
fn distance(a: Hsla, b: Hsla) -> f32 {
    let (a, b) = (a.to_rgb(), b.to_rgb());
    ((a.r - b.r).powi(2) + (a.g - b.g).powi(2) + (a.b - b.b).powi(2)).sqrt()
}

/// The frame of a text field, its line and its focus ring: the line darkens to the focus line and
/// the ring spreads around it as the field takes the focus, and fade back as it leaves.
pub fn focus_frame<E: Styled + FluentBuilder>(
    id: impl Into<ElementId>,
    frame: E,
    focused: bool,
    window: &mut Window,
    cx: &mut App,
) -> E {
    let at = fade(id, focused, HOVER, window, cx);
    let p = palette(cx);
    frame
        .border_1()
        .border_color(mix(p.field_line, p.focus_line, at))
        .when(at > 0.0, |d| d.shadow(vec![ring(p.focus_ring, at)]))
}

/// The focus ring alone, around a control that draws its own border or has none: a segmented
/// selector, a switch. In the focus line's colour, since no line darkens with it.
pub fn focus_ring<E: Styled + FluentBuilder>(
    id: impl Into<ElementId>,
    control: E,
    focused: bool,
    window: &mut Window,
    cx: &mut App,
) -> E {
    let at = fade(id, focused, HOVER, window, cx);
    let color = palette(cx).focus_line;
    control.when(at > 0.0, |d| d.shadow(vec![ring(color, at)]))
}

fn ring(color: Hsla, at: f32) -> BoxShadow {
    BoxShadow {
        color: color.opacity(at),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(3.),
        inset: false,
    }
}

/// How wide `text` is in the interface face, in pixels: letter by letter, as GPUI adds them up to
/// decide whether an ellipsis is needed.
pub fn text_width(text: &str, size: f32, weight: FontWeight, window: &Window) -> f32 {
    let system = window.text_system();
    let face = system.resolve_font(&Font {
        // The kit's own figures (`Type::ui_text`).
        features: FontFeatures(Arc::new(vec![("tnum".into(), 1)])),
        weight,
        ..font(typography::UI)
    });
    text.chars()
        .map(|c| f32::from(system.layout_width(face, px(size), c)))
        .sum()
}

/// Who `author` is, `side` wide: their `picture`, else their initials; round for the window's, square
/// for the command line's, with a prompt at its bottom right corner, a little out of it. An
/// animation stays on its first frame, having no id to play by.
pub fn avatar(author: &Author, side: Pixels, picture: Option<Arc<Image>>, cx: &App) -> AnyElement {
    let p = palette(cx);
    let by_command = author.origin == Origin::CommandLine;
    let radius = if by_command { px(5.) } else { side * 0.5 };
    // The sizes at 26 px, followed at the others.
    let at = |size: f32| px(size * f32::from(side) / 26.);
    let bare = picture.is_none();
    let shown = match picture {
        Some(picture) => img(picture)
            .size_full()
            .rounded(radius)
            .object_fit(ObjectFit::Cover)
            .into_any_element(),
        None => account::initials(&author.name).into_any_element(),
    };
    div()
        .relative()
        .flex_none()
        .size(side)
        .rounded(radius)
        .border_1()
        .border_color(if by_command { p.faint } else { p.line2 })
        .bg(p.card2)
        .text_color(p.mute)
        .text_size(at(if by_command { 9.5 } else { 10. }))
        .line_height(at(14.))
        .medium()
        .flex()
        .items_center()
        .justify_center()
        // Up and to the left, clear of the prompt.
        .when(by_command && bare, |d| d.pr(at(4.)).pb(at(6.)))
        .child(shown)
        .when(by_command, |d| {
            d.child(
                div()
                    .absolute()
                    .right(at(-6.))
                    .bottom(at(-5.))
                    .size(at(15.))
                    .rounded(at(4.))
                    .bg(p.text)
                    .shadow(vec![BoxShadow {
                        color: p.card,
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(0.),
                        spread_radius: at(2.),
                        inset: false,
                    }])
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(Icon::Terminal).size(at(10.)).text_color(p.card)),
            )
        })
        .into_any_element()
}

/// The settings' modal: wider than the kit's widest dialog, its height the same whatever the
/// section shown, so that it does not jump from one to the next.
pub const SETTINGS_WIDTH: Pixels = px(760.);
const SETTINGS_HEIGHT: Pixels = px(520.);

/// The settings' modal, `id`, its scrim `<id>-scrim`: `content` over the window, always inside it. It takes no room where it is drawn; it fades and rises as the kit's `Modal`
/// does when `open` changes, and draws nothing once closed. `focus` is the panel's: a click on it,
/// beside its controls, keeps the keys in it.
pub fn settings_modal(
    id: &'static str,
    open: bool,
    focus: &FocusHandle,
    content: AnyElement,
    on_close: impl Fn(&mut Window, &mut App) + Clone + 'static,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    // From nothing: a modal first drawn open rises too.
    let motion = window.use_keyed_state(
        ElementId::Name(format!("{id}-motion").into()),
        cx,
        |_, _| Motion::settled(0.0),
    );
    let now = cx.background_executor().now();
    let reduce = cx.reduce_motion();
    let target = if open { 1.0 } else { 0.0 };
    let motion = motion.update(cx, |motion, _| {
        if motion.target() != target {
            motion.animate(target, MODAL, now, reduce);
        }
        *motion
    });
    if motion.is_running(now) {
        window.request_animation_frame();
    }
    let at = motion.value(now);
    if !open && at == 0.0 {
        return div().absolute().into_any_element();
    }
    let p = palette(cx);
    let viewport = window.viewport_size();
    let scrim = div()
        .id(ElementId::Name(format!("{id}-scrim").into()))
        .absolute()
        .inset_0()
        .bg(p.scrim.opacity(at));
    // While it closes, nothing is over the window to take a click.
    let scrim = match open {
        true => {
            let outside = on_close.clone();
            let scrim = scrim
                .occlude()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| outside(window, cx));
            dismiss_on_navigate(scrim, on_close.clone())
        }
        false => scrim,
    };
    let panel = div()
        .id(id)
        .occlude()
        .relative()
        .top(px(RISE * (1.0 - at)))
        .opacity(at)
        .w(SETTINGS_WIDTH.min(viewport.width - px(48.)))
        .h(SETTINGS_HEIGHT.min(viewport.height - px(48.)))
        .rounded(px(14.))
        .overflow_hidden()
        .bg(p.card)
        .border_1()
        .border_color(p.line2)
        .shadow(vec![BoxShadow {
            color: p.shadow.opacity(0.6),
            offset: point(px(0.), px(24.)),
            blur_radius: px(60.),
            spread_radius: px(0.),
            inset: false,
        }])
        .ui_text()
        .text_color(p.text)
        .child(content);
    let panel = dismiss_on_navigate(panel, on_close)
        .test_support()
        .track_focus(focus);
    let over = deferred(
        anchored().position(point(px(0.), px(0.))).child(
            div()
                .w(viewport.width)
                .h(viewport.height)
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .child(scrim.test_support())
                .child(panel),
        ),
    )
    .priority(layer::MODAL);
    div().absolute().child(over).into_any_element()
}

/// What `field` says while it is empty: the name of a field without a label beside it.
pub fn placeholder(field: &Entity<InputState>, cx: &App) -> SharedString {
    field.read(cx).presentation().placeholder().clone()
}

/// `frame`, drawn around `field`, as assistive technology sees it: a text field named `label`, its
/// text, and the actions that focus it and write in it. The kit's bare `Input` says nothing of
/// itself. The frame does not track the field's focus, which the field does: twice in the tab
/// order, `Shift-Tab` would not leave it.
pub fn text_input(
    frame: Stateful<Div>,
    field: &Entity<InputState>,
    label: impl Into<SharedString>,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let placeholder = placeholder(field, cx);
    // Copied only for a client that reads it: this runs at every frame.
    let value = (window.is_a11y_active() || cfg!(test)).then(|| field.read(cx).value());
    let (focused, written) = (field.clone(), field.clone());
    frame
        .role(Role::TextInput)
        .aria_label(label)
        .when(!placeholder.is_empty(), |d| d.aria_placeholder(placeholder))
        .when_some(value, |d, value| {
            let run = text_run(&value);
            d.aria_value(value).a11y_synthetic_children(move |node| {
                let id = node.synthetic_node_id("text");
                node.push_child(id, run);
            })
        })
        .on_a11y_action(AccessibleAction::Focus, move |_, window, cx| {
            focused.update(cx, |field, cx| field.focus(window, cx));
        })
        .on_a11y_action(AccessibleAction::SetValue, move |data, window, cx| {
            set_value(&written, data, window, cx);
        })
}

/// `frame`, drawn around a text of the page being edited, as assistive technology sees it: a text
/// field, its `text` copied only for a client that reads it. The frame holds the keys itself, so
/// that GPUI says when it is focused and focuses it when asked.
pub fn live_input(frame: Stateful<Div>, one_line: bool, text: Option<String>) -> Stateful<Div> {
    let role = match one_line {
        true => Role::TextInput,
        false => Role::MultilineTextInput,
    };
    frame
        .role(role)
        .aria_label("Text being edited")
        .when_some(text, |d, text| {
            let runs = text_runs(&text);
            d.aria_value(text).a11y_synthetic_children(move |node| {
                for (ix, run) in runs.into_iter().enumerate() {
                    let id = node.synthetic_node_id(("text", ix));
                    node.push_child(id, run);
                }
            })
        })
}

/// A text of several lines as AT-SPI reads it: a run for each, its line break in it.
fn text_runs(text: &str) -> Vec<Node> {
    match text.is_empty() {
        true => vec![text_run(text)],
        false => text.split_inclusive('\n').map(text_run).collect(),
    }
}

/// A field's text as AT-SPI reads it: from the runs inside the field, never from its value.
fn text_run(text: &str) -> Node {
    let mut run = Node::new(Role::TextRun);
    run.set_value(text);
    run.set_character_lengths(text.chars().map(|c| c.len_utf8() as u8).collect::<Vec<_>>());
    run
}

/// Writes in `field` the value an assistive technology gives, as if it were typed: undone by
/// `Ctrl-z`, and told to who listens to the field.
pub fn set_value(
    field: &Entity<InputState>,
    data: Option<&ActionData>,
    window: &mut Window,
    cx: &mut App,
) {
    let text = match data {
        Some(ActionData::Value(text)) => text.to_string(),
        // All AT-SPI can give: it has no way to a text here.
        Some(ActionData::NumericValue(number)) => number.to_string(),
        _ => return,
    };
    field.update(cx, |field, cx| field.replace_all(text, window, cx));
}

/// `row` as assistive technology sees it: a choice of a list, with what its second line says, and
/// whether it is the one the keys are on.
pub fn list_option(
    row: Stateful<Div>,
    label: impl Into<SharedString>,
    line: impl Into<SharedString>,
    selected: bool,
) -> Stateful<Div> {
    let line = line.into();
    row.role(Role::ListBoxOption)
        .aria_label(label)
        .aria_selected(selected)
        .when(!line.is_empty(), |d| d.aria_description(line))
}

/// What `element` tells assistive technology.
#[cfg(test)]
pub fn told(element: &Stateful<Div>) -> Node {
    use gpui_kit::Element as _;
    let mut node = Node::new(element.a11y_role().expect("a role"));
    element.write_a11y_info(&mut node);
    node
}

#[cfg(test)]
mod tests {
    use gpui_design_system::color::{contrast, hex};
    use gpui_design_system::omarchy::palette_from_toml;
    use gpui_design_system::theme::Shade;
    use gpui_kit::{AppContext as _, TestAppContext};

    use super::*;

    #[gpui_kit::test]
    fn a_text_field_says_its_name_its_text_and_what_can_be_done(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
        });
        let cx = cx.add_empty_window();
        cx.update(|window, cx| {
            let field = cx.new(|cx| InputState::new(window, cx).placeholder("A name"));
            field.update(cx, |field, cx| field.set_value("été", window, cx));
            let node = told(&text_input(div().id("field"), &field, "Name", window, cx));
            assert_eq!(node.role(), Role::TextInput);
            assert_eq!(node.label(), Some("Name"));
            assert_eq!(node.value(), Some("été"));
            assert_eq!(node.placeholder(), Some("A name"));
            assert!(node.supports_action(AccessibleAction::Focus));
            assert!(node.supports_action(AccessibleAction::SetValue));

            let given = ActionData::Value("plan.md".into());
            set_value(&field, Some(&given), window, cx);
            assert_eq!(&*field.read(cx).value(), "plan.md");
            for (number, text) in [(320., "320"), (17.5, "17.5")] {
                let given = ActionData::NumericValue(number);
                set_value(&field, Some(&given), window, cx);
                assert_eq!(&*field.read(cx).value(), text);
            }
            set_value(&field, None, window, cx);
            assert_eq!(&*field.read(cx).value(), "17.5", "nothing given");
        });
    }

    #[test]
    fn a_fields_text_is_cut_into_its_characters() {
        let run = text_run("été");
        assert_eq!(run.role(), Role::TextRun);
        assert_eq!(run.value(), Some("été"));
        assert_eq!(run.character_lengths(), [2, 1, 2]);
        assert!(text_run("").character_lengths().is_empty());
        let lines = |text: &str| -> Vec<String> {
            let runs = text_runs(text);
            runs.iter().map(|run| run.value().unwrap().into()).collect()
        };
        assert_eq!(lines("a\nb"), ["a\n", "b"]);
        assert_eq!(lines(""), [""]);
    }

    #[test]
    fn a_row_says_its_name_its_line_and_whether_it_is_the_one() {
        let node = told(&list_option(div().id("row"), "plan.md", "docs", true));
        assert_eq!(node.role(), Role::ListBoxOption);
        assert_eq!(node.label(), Some("plan.md"));
        assert_eq!(node.description(), Some("docs"));
        assert_eq!(node.is_selected(), Some(true));
        let node = told(&list_option(div().id("row"), "plan.md", "", false));
        assert_eq!(node.description(), None);
        assert_eq!(node.is_selected(), Some(false));
    }

    fn theme(background: &str, accent: &str, selection: &str) -> Palette {
        palette_from_toml(&format!(
            "background = \"{background}\"\nforeground = \"#d8dee9\"\naccent = \"{accent}\"\n\
             blue = \"#4ea7fc\"\nselection_background = \"{selection}\"\n"
        ))
        .unwrap()
    }

    #[test]
    fn links_take_the_primary_unless_it_is_grey_or_the_text() {
        assert_eq!(link(&theme("#08090a", "#ff8226", "#2b2118")), hex(0xff8226));
        assert_eq!(
            link(&theme("#08090a", "#8d8d8d", "#2b2118")),
            hex(0x4ea7fc),
            "grey"
        );
        assert_eq!(
            link(&theme("#08090a", "#d8dee9", "#2b2118")),
            hex(0x4ea7fc),
            "the text"
        );
        let own = Palette::own(Shade::Dark);
        assert_eq!(link(&own), own.run, "the kit's own primary is grey");
    }

    #[test]
    fn links_read_on_the_page_the_cards_and_inline_code() {
        for p in [
            theme("#2e3440", "#81a1c1", "#d8dee9"),
            Palette::own(Shade::Dark),
            Palette::own(Shade::Light),
        ] {
            for surface in [p.bg, p.card, p.card2] {
                assert!(contrast(link(&p), surface) >= TEXT_CONTRAST);
            }
        }
    }
}
