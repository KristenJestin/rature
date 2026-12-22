//! The themes and the fonts a deck is drawn in, Rature's own: colours, faces and sizes, no CSS. A
//! deck names its theme in `theme`, Marp's directive, and its font in `rature-font`; a name that is
//! none of these is drawn in the first one, and stays as it is in the file.

use std::sync::OnceLock;

use gpui_design_system::color::hex;
use gpui_design_system::{Palette, typography};
use gpui_kit::{Hsla, Rgba, SharedString, TextSystem, rgb};

use crate::config::Config;

/// A slide's width at 16:9 and at 4:3, and its height: Marp's own, in its pixels. Every size below
/// is in them.
pub const WIDE: f32 = 1280.;
pub const NARROW: f32 = 960.;
pub const HEIGHT: f32 = 720.;

/// The text's size, and those of a title, a title slide's, its line, a caption and a footer.
pub const TEXT: f32 = 29.;
pub const TITLE: f32 = 54.;
pub const BIG_TITLE: f32 = 88.;
pub const SUBTITLE: f32 = 32.;
pub const CAPTION: f32 = 40.;
pub const FOOTER: f32 = 17.;

pub struct Theme {
    /// What `theme:` holds.
    pub id: &'static str,
    pub name: &'static str,
    pub hint: &'static str,
    dark: bool,
    background: u32,
    text: u32,
    muted: u32,
    accent: u32,
    card: u32,
    line: u32,
    code: u32,
}

pub const THEMES: [Theme; 4] = [
    Theme {
        id: "graphite",
        name: "Graphite",
        hint: "Rature's dark",
        dark: true,
        background: 0x151515,
        text: 0xe9e9e9,
        muted: 0x9c9c9c,
        accent: 0x6cb2f7,
        card: 0x1e1e1e,
        line: 0x303030,
        code: 0x222222,
    },
    Theme {
        id: "paper",
        name: "Paper",
        hint: "Warm light, for bright rooms",
        dark: false,
        background: 0xf7f5f0,
        text: 0x1c1b19,
        muted: 0x6a675f,
        accent: 0xb0542b,
        card: 0xffffff,
        line: 0xdedad0,
        code: 0xece9e1,
    },
    Theme {
        id: "moss",
        name: "Moss",
        hint: "Dark, a green accent",
        dark: true,
        background: 0x171c18,
        text: 0xe4e8e1,
        muted: 0x95a08f,
        accent: 0x9ec48a,
        card: 0x1f2620,
        line: 0x313b32,
        code: 0x222a23,
    },
    Theme {
        id: "dusk",
        name: "Dusk",
        hint: "Dark blue, an amber accent",
        dark: true,
        background: 0x141925,
        text: 0xe6e8ee,
        muted: 0x949bb0,
        accent: 0xe3a857,
        card: 0x1c2232,
        line: 0x2c3448,
        code: 0x1d2333,
    },
];

impl Theme {
    /// The theme a deck names, else the first; whether it is one of these. Marp's `default`, or no
    /// theme at all, asks for none in particular.
    pub fn of(name: &str) -> (&'static Self, bool) {
        match THEMES.iter().find(|theme| theme.id == name) {
            Some(theme) => (theme, true),
            None => (&THEMES[0], name.is_empty() || name == "default"),
        }
    }

    pub fn accent(&self) -> Hsla {
        hex(self.accent)
    }

    pub fn background(&self) -> Hsla {
        hex(self.background)
    }

    pub fn text(&self) -> Hsla {
        hex(self.text)
    }

    /// The colours a page is drawn with, in this theme; `text` and `background` a slide's own.
    pub fn palette(&self, text: Option<Hsla>, background: Option<Hsla>) -> Palette {
        let base = match self.dark {
            true => Palette::base(),
            false => Palette::light(),
        };
        let accent = self.accent();
        Palette {
            body: hex(self.background),
            bg: background.unwrap_or(hex(self.background)),
            card: hex(self.card),
            card2: hex(self.code),
            line: hex(self.line),
            line2: hex(self.line),
            text: text.unwrap_or(hex(self.text)),
            mute: hex(self.muted),
            // A list's markers and a caption's marks.
            faint: accent,
            acc: accent,
            run: accent,
            ..base
        }
    }
}

pub struct Face {
    /// What `rature-font:` holds.
    pub id: &'static str,
    pub name: &'static str,
    pub hint: &'static str,
}

pub const FACES: [Face; 3] = [
    Face {
        id: "geist",
        name: "Geist",
        hint: "Rature's own sans",
    },
    Face {
        id: "serif",
        name: "Serif",
        hint: "A book serif for the whole slide",
    },
    Face {
        id: "mono",
        name: "Geist Mono headings",
        hint: "Mono titles, sans text",
    },
];

/// Book serifs, the first one installed being drawn: none comes with Rature.
const SERIFS: [&str; 9] = [
    "Source Serif 4",
    "Source Serif Pro",
    "Charter",
    "Noto Serif",
    "Georgia",
    "DejaVu Serif",
    "Liberation Serif",
    "Tinos",
    "Times New Roman",
];

impl Face {
    pub fn of(name: &str) -> &'static Self {
        FACES
            .iter()
            .find(|face| face.id == name)
            .unwrap_or(&FACES[0])
    }

    /// The families of its titles and of its text.
    pub fn families(&self, text: &TextSystem) -> (SharedString, SharedString) {
        match self.id {
            "serif" => (serif(text), serif(text)),
            "mono" => (typography::MONO.into(), typography::UI.into()),
            _ => (typography::UI.into(), typography::UI.into()),
        }
    }

    /// `config` as a slide in this face is drawn with.
    pub fn config(&self, config: &Config, text: &TextSystem) -> Config {
        Config {
            font: self.families(text).1.to_string(),
            code_font: typography::MONO.into(),
            font_size: TEXT,
            ..config.clone()
        }
    }
}

/// The serif drawn, looked for once: the fonts installed do not change under a talk.
fn serif(text: &TextSystem) -> SharedString {
    static FOUND: OnceLock<SharedString> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            let installed = text.all_font_names();
            SERIFS
                .into_iter()
                .find(|name| installed.iter().any(|font| font == name))
                .unwrap_or(typography::UI)
                .into()
        })
        .clone()
}

/// A colour as CSS writes it, for `color` and `backgroundColor`: `#rgb`, `#rrggbb`, `rgb(…)`, or
/// one of the names most used. None for any other: the theme's is drawn.
pub fn color(css: &str) -> Option<Hsla> {
    let css = css.trim().to_lowercase();
    if css.starts_with('#') {
        return Rgba::try_from(css.as_str()).ok().map(Hsla::from);
    }
    if let Some(inside) = css
        .strip_prefix("rgba(")
        .or(css.strip_prefix("rgb("))
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let parts: Option<Vec<f32>> = inside
            .split([',', ' ', '/'])
            .filter(|part| !part.is_empty())
            .map(|part| part.parse().ok())
            .collect();
        let parts = parts.filter(|parts| matches!(parts.len(), 3 | 4))?;
        let byte = |ix: usize| (parts[ix] / 255.).clamp(0., 1.);
        return Some(
            Rgba {
                r: byte(0),
                g: byte(1),
                b: byte(2),
                a: parts.get(3).map_or(1., |a| a.clamp(0., 1.)),
            }
            .into(),
        );
    }
    let named = match css.as_str() {
        "black" => 0x000000,
        "white" => 0xffffff,
        "gray" | "grey" => 0x808080,
        "silver" => 0xc0c0c0,
        "whitesmoke" => 0xf5f5f5,
        "ivory" => 0xfffff0,
        "beige" => 0xf5f5dc,
        "red" => 0xff0000,
        "crimson" => 0xdc143c,
        "maroon" => 0x800000,
        "orange" => 0xffa500,
        "gold" => 0xffd700,
        "yellow" => 0xffff00,
        "olive" => 0x808000,
        "lime" => 0x00ff00,
        "green" => 0x008000,
        "teal" => 0x008080,
        "aqua" | "cyan" => 0x00ffff,
        "skyblue" => 0x87ceeb,
        "steelblue" => 0x4682b4,
        "blue" => 0x0000ff,
        "navy" => 0x000080,
        "indigo" => 0x4b0082,
        "purple" => 0x800080,
        "magenta" | "fuchsia" => 0xff00ff,
        "pink" => 0xffc0cb,
        "brown" => 0xa52a2a,
        _ => return None,
    };
    Some(rgb(named).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_design_system::color::contrast;

    #[test]
    fn a_theme_that_is_none_of_these_is_drawn_in_the_first_one() {
        assert_eq!(Theme::of("moss").0.id, "moss");
        for (name, known) in [("gaia", false), ("default", true), ("", true)] {
            let (theme, is_known) = Theme::of(name);
            assert_eq!((theme.id, is_known), ("graphite", known), "{name}");
        }
        assert_eq!(Face::of("anything").id, "geist");
    }

    #[test]
    fn every_theme_reads_on_its_background() {
        for theme in &THEMES {
            let p = theme.palette(None, None);
            for ink in [p.text, p.mute, p.acc] {
                assert!(contrast(ink, p.bg) >= 4.5, "{}", theme.id);
            }
        }
    }

    #[test]
    fn colours_are_read_as_css_writes_them() {
        let white = color("white").expect("a name");
        for css in ["#fff", "#FFFFFF", "rgb(255, 255, 255)", " White "] {
            let read = color(css).expect(css);
            assert!((read.l - white.l).abs() < 0.01, "{css}");
        }
        for css in ["", "var(--ink)", "rgb(1, 2)", "nothing", "#12"] {
            assert!(color(css).is_none(), "{css}");
        }
    }
}
