//! What Rature adds to the design system and the kit does not have yet: the colour of links, the
//! focus ring of a text field, and what assistive technology is told of a field and of a list's
//! row (`docs/accessibility.md`). To fold back into the kit.

use gpui_design_system::color::{TEXT_CONTRAST, mix, readable};
use gpui_design_system::motion::HOVER;
use gpui_design_system::{Palette, fade, palette};
use gpui_kit::accesskit::{ActionData, Node};
use gpui_kit::base::input::InputState;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AccessibleAction, App, BoxShadow, Div, ElementId, Entity, Hsla, Role, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled, Window, point, px,
};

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
        .when(at > 0.0, |d| {
            d.shadow(vec![BoxShadow {
                color: p.focus_ring.opacity(at),
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(3.),
                inset: false,
            }])
        })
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
    use gpui_kit::{AppContext as _, InteractiveElement as _, TestAppContext, div};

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
