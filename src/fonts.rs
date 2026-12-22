//! The fonts installed, as the settings list them, free of GPUI's elements: which ones have a
//! fixed width, told by the width of their `i` and their `M`, and the rows of a font's list, those
//! the search keeps, the fixed-width ones first for the code. Listed and measured off the main
//! thread: measuring a font loads it.
//!
//! And the slanted faces: those of Geist and Geist Mono, which the design system bundles upright
//! only, and the font an italic is drawn in when its own has none.

use std::borrow::Cow;
use std::collections::HashSet;

use gpui_design_system::typography;
use gpui_kit::{Result, SharedString, TextSystem, font, px};

/// The italics of the fonts that come with Rature, in the weights its text is drawn in: plain, and
/// bold, which Geist's semi-bold stands for. From Geist's own repository, under the licence beside
/// them.
const ITALICS: [&[u8]; 4] = [
    include_bytes!("../assets/fonts/Geist-Italic.ttf"),
    include_bytes!("../assets/fonts/Geist-SemiBoldItalic.ttf"),
    include_bytes!("../assets/fonts/GeistMono-Italic.ttf"),
    include_bytes!("../assets/fonts/GeistMono-SemiBoldItalic.ttf"),
];

/// The size a font is measured at, and how far apart two widths still count as the same: a
/// rounding, never two letters drawn for each other.
const MEASURED: f32 = 100.;
const SAME: f32 = 0.01;

/// A row of a font's list, all as high.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Heading(&'static str),
    Font(SharedString),
}

/// Adds the italics of Geist and Geist Mono to the upright faces the design system registers.
pub fn register_italics(text: &TextSystem) -> Result<()> {
    text.add_fonts(ITALICS.iter().map(|bytes| Cow::Borrowed(*bytes)).collect())
}

/// The family an italic of `family` is drawn in: itself when it has a slanted face, else the font
/// that comes with Rature, Geist Mono for the `code`. GPUI slants no face by itself: it takes the
/// upright one, and the emphasis is lost.
pub fn italic_family(family: &SharedString, code: bool, text: &TextSystem) -> SharedString {
    let upright = font(family.clone());
    let slanted = text.resolve_font(&upright.clone().italic()) != text.resolve_font(&upright);
    match (slanted, code) {
        (true, _) => family.clone(),
        (false, true) => typography::MONO.into(),
        (false, false) => typography::UI.into(),
    }
}

/// The families installed, sorted. Off the main thread.
pub fn installed(text: &TextSystem) -> Vec<SharedString> {
    text.all_font_names().into_iter().map(Into::into).collect()
}

/// Those of `families` with a fixed width. Off the main thread: each is loaded to be measured.
pub fn fixed_width(families: &[SharedString], text: &TextSystem) -> HashSet<SharedString> {
    fixed_among(families, |family| {
        let id = text.resolve_font(&font(family.clone()));
        let width = |letter| {
            let advance = text.advance(id, px(MEASURED), letter).ok()?;
            Some(f32::from(advance.width))
        };
        Some((width('i')?, width('M')?))
    })
}

/// Those of `families` whose `i` is as wide as their `M`, `widths` giving both; a font without one
/// of them (symbols, another script alone) is not one to write code in.
fn fixed_among(
    families: &[SharedString],
    widths: impl Fn(&SharedString) -> Option<(f32, f32)>,
) -> HashSet<SharedString> {
    families
        .iter()
        .filter(|family| widths(family).is_some_and(|(i, m)| i > 0. && (i - m).abs() < SAME))
        .cloned()
        .collect()
}

/// The rows of the list of `families` the search `query` keeps, whatever the case, each group
/// under its heading: what comes with Rature first, then, for the code (`fixed` given), the
/// fixed-width fonts before the others. A group the search empties has no heading.
pub fn rows(
    families: &[SharedString],
    fixed: Option<&HashSet<SharedString>>,
    code: bool,
    query: &str,
) -> Vec<Row> {
    let query = query.trim().to_lowercase();
    let bundled: &[&str] = match code {
        true => &[typography::MONO],
        false => &[typography::UI, typography::MONO],
    };
    let kept = |family: &&SharedString| family.to_lowercase().contains(&query);
    let (own, rest): (Vec<_>, Vec<_>) = families
        .iter()
        .filter(kept)
        .partition(|family| bundled.contains(&family.as_str()));
    let is_fixed = |family: &&SharedString| fixed.is_some_and(|fixed| fixed.contains(*family));
    let groups = match (code, fixed) {
        (true, Some(_)) => {
            let (fixed, others) = rest.into_iter().partition(is_fixed);
            vec![
                ("COMES WITH RATURE", own),
                ("FIXED WIDTH", fixed),
                ("OTHERS", others),
            ]
        }
        _ => vec![("COMES WITH RATURE", own), ("INSTALLED", rest)],
    };
    groups
        .into_iter()
        .filter(|(_, families)| !families.is_empty())
        .flat_map(|(heading, families)| {
            std::iter::once(Row::Heading(heading))
                .chain(families.into_iter().cloned().map(Row::Font))
        })
        .collect()
}

/// The row of the font the keys move to from `at`, down (`forward`) or up, over the headings; it
/// stays where it is at either end.
pub fn moved(rows: &[Row], at: usize, forward: bool) -> usize {
    let is_font = |ix: &usize| matches!(rows.get(*ix), Some(Row::Font(_)));
    let next = match forward {
        true => (at + 1..rows.len()).find(is_font),
        false => (0..at.min(rows.len())).rev().find(is_font),
    };
    next.unwrap_or(at)
}

/// The row of `family`, else the first font's, else the top.
pub fn row_of(rows: &[Row], family: Option<&str>) -> usize {
    let named = |row: &Row| matches!(row, Row::Font(name) if Some(name.as_str()) == family);
    rows.iter()
        .position(named)
        .or_else(|| rows.iter().position(|row| matches!(row, Row::Font(_))))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{TestAppContext, TestDispatcher};

    fn families() -> Vec<SharedString> {
        [
            "Cantarell",
            "Fira Code",
            "Geist",
            "Geist Mono",
            "Noto Sans",
            "Noto Sans Mono",
            "Symbols",
        ]
        .map(SharedString::from)
        .to_vec()
    }

    /// The widths of `i` and `M`, as the text system would give them.
    fn widths(family: &SharedString) -> Option<(f32, f32)> {
        match family.as_str() {
            "Fira Code" | "Geist Mono" | "Noto Sans Mono" => Some((60., 60.)),
            "Symbols" => None,
            _ => Some((25.8, 90.7)),
        }
    }

    fn names(rows: &[Row]) -> Vec<&str> {
        rows.iter()
            .map(|row| match row {
                Row::Heading(heading) => *heading,
                Row::Font(name) => name.as_str(),
            })
            .collect()
    }

    /// GPUI's test platform with the text system the window has on Linux, no window opened: its
    /// faces are those of the font files.
    fn with_real_fonts(check: impl FnOnce(&TextSystem)) {
        let platform = gpui_kit::platform::current_platform(true);
        let mut cx = TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            platform.text_system(),
        );
        cx.update(|cx| {
            gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
            check(cx.text_system());
        });
        cx.quit();
    }

    #[test]
    fn the_fonts_that_come_with_rature_have_an_italic_face() {
        with_real_fonts(|text| {
            register_italics(text).unwrap();
            for family in [typography::UI, typography::MONO] {
                let (plain, bold) = (font(family), font(family).bold());
                let fonts = [
                    plain.clone(),
                    plain.clone().italic(),
                    bold.clone(),
                    bold.clone().italic(),
                ];
                let faces = fonts.map(|font| text.resolve_font(&font));
                for (ix, face) in faces.iter().enumerate() {
                    assert!(!faces[..ix].contains(face), "{family}: face {ix}");
                }
                let family = SharedString::from(family);
                for code in [false, true] {
                    assert_eq!(italic_family(&family, code, text), family);
                }
            }
        });
    }

    #[test]
    fn an_italic_keeps_its_code_as_wide() {
        with_real_fonts(|text| {
            register_italics(text).unwrap();
            let mono = font(typography::MONO);
            let width = |font: &gpui_kit::Font, letter: char| {
                let id = text.resolve_font(font);
                text.advance(id, px(MEASURED), letter).unwrap().width
            };
            assert_eq!(width(&mono.clone().italic(), 'i'), width(&mono, 'M'));
        });
    }

    #[test]
    fn a_font_with_no_italic_borrows_the_one_that_comes_with_rature() {
        // GPUI's test text system has one face for every font: none is slanted.
        let cx = TestAppContext::single();
        let text = cx.text_system();
        let family = SharedString::from("Upright Only");
        let borrowed = |code| italic_family(&family, code, text);
        assert_eq!(borrowed(false).as_str(), typography::UI);
        assert_eq!(borrowed(true).as_str(), typography::MONO);
        cx.quit();
    }

    #[test]
    fn a_font_has_a_fixed_width_when_its_i_is_as_wide_as_its_m() {
        let fixed = fixed_among(&families(), widths);
        let mut fixed: Vec<&str> = fixed.iter().map(SharedString::as_str).collect();
        fixed.sort_unstable();
        assert_eq!(fixed, ["Fira Code", "Geist Mono", "Noto Sans Mono"]);
        // A font that draws nothing for either is not one.
        assert!(fixed_among(&families(), |_| Some((0., 0.))).is_empty());
    }

    #[test]
    fn the_fixed_width_fonts_come_first_for_the_code() {
        let families = families();
        let fixed = fixed_among(&families, widths);
        let code = rows(&families, Some(&fixed), true, "");
        assert_eq!(
            names(&code),
            [
                "COMES WITH RATURE",
                "Geist Mono",
                "FIXED WIDTH",
                "Fira Code",
                "Noto Sans Mono",
                "OTHERS",
                "Cantarell",
                "Geist",
                "Noto Sans",
                "Symbols"
            ]
        );
        // The text's font: by name alone.
        assert_eq!(
            names(&rows(&families, Some(&fixed), false, "")),
            [
                "COMES WITH RATURE",
                "Geist",
                "Geist Mono",
                "INSTALLED",
                "Cantarell",
                "Fira Code",
                "Noto Sans",
                "Noto Sans Mono",
                "Symbols"
            ]
        );
        // Not measured yet: listed all the same.
        assert_eq!(rows(&families, None, true, "").len(), 9);
    }

    #[test]
    fn the_search_keeps_the_fonts_holding_it_whatever_the_case() {
        let families = families();
        let fixed = fixed_among(&families, widths);
        assert_eq!(
            names(&rows(&families, Some(&fixed), true, " noto ")),
            ["FIXED WIDTH", "Noto Sans Mono", "OTHERS", "Noto Sans"]
        );
        assert!(rows(&families, Some(&fixed), true, "comic").is_empty());
    }

    #[test]
    fn the_keys_move_from_font_to_font_over_the_headings() {
        let families = families();
        let rows = rows(&families, None, false, "");
        let geist = row_of(&rows, Some("Geist"));
        assert_eq!(geist, 1, "under its heading");
        let mono = moved(&rows, geist, true);
        assert_eq!(rows[mono], Row::Font("Geist Mono".into()));
        let next = moved(&rows, mono, true);
        assert_eq!(rows[next], Row::Font("Cantarell".into()), "over INSTALLED");
        assert_eq!(moved(&rows, next, false), mono);
        assert_eq!(moved(&rows, geist, false), geist, "the first one");
        let last = rows.len() - 1;
        assert_eq!(moved(&rows, last, true), last);
        // A font no longer listed: the first one.
        assert_eq!(row_of(&rows, Some("Comic Neue")), geist);
        assert_eq!(moved(&[], 0, true), 0);
    }
}
