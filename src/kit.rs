//! What Rature adds to the design system and the kit does not have yet: the colour of links, the
//! focus ring of a control, how wide a text is, and the settings' modal. To fold back into the kit.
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
use gpui_design_system::{Palette, Type, dismiss_on_navigate, fade, layer, palette, typography};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, BoxShadow, ElementId, FocusHandle, Font, FontFeatures, FontWeight, Hsla,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Styled, TestSupportExt,
    Window, anchored, deferred, div, font, point, px,
};
use std::sync::Arc;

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

#[cfg(test)]
mod tests {
    use gpui_design_system::color::{contrast, hex};
    use gpui_design_system::omarchy::palette_from_toml;
    use gpui_design_system::theme::Shade;

    use super::*;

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
