//! `~/.config/rature/config.toml`: every key is optional.
//!
//! ```toml
//! tree = "left"        # or "right": where a folder's tree stands
//! tree_width = 260
//! column = 760         # the reading column's width
//! font = "Geist"       # the text read; Geist and Geist Mono are bundled
//! code_font = "Geist Mono"
//! font_size = 16
//! changes = false     # true: a file or canvas read again shows what changed since
//! motion = true       # false: nothing animates, everything shows in its final state at once
//! canvas_grid = "dots" # or "lines", or "none": a canvas's grid, which cards snap to
//! canvas_style = "clean" # or "draw": a canvas's outlines drawn by hand
//! ```
//!
//! With `motion` left on, the desktop's own wish for reduced motion is followed.

use std::path::PathBuf;

use gpui_design_system::typography;
use gpui_kit::Global;
use serde::Deserialize;

use crate::canvas_sketch::Style;

#[derive(Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub tree: Side,
    pub tree_width: f32,
    pub column: f32,
    pub font: String,
    pub code_font: String,
    pub font_size: f32,
    /// Whether a Markdown file or a canvas read again shows what changed since it was last read
    /// (or since git's `HEAD`). Off, it shows it as it is now, with no mark at all.
    pub changes: bool,
    /// Whether anything animates: a new page, the tree's highlight, blocks and cards arriving,
    /// fades and slides. Off, everything shows in its final state at once.
    pub motion: bool,
    /// The grid drawn on a canvas, whose step cards snap to when moved, resized and nudged.
    pub canvas_grid: Grid,
    /// How a canvas's cards, groups and edges are outlined, unless one chooses for itself with
    /// its own [`crate::canvas_sketch::FIELD`].
    pub canvas_style: Style,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Grid {
    Dots,
    Lines,
    /// No grid, and nothing snaps.
    None,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            tree: Side::Left,
            tree_width: 260.,
            column: 760.,
            // Both registered with the text system by `gpui_design_system::init`.
            font: typography::UI.into(),
            code_font: typography::MONO.into(),
            font_size: 16.,
            changes: false,
            motion: true,
            canvas_grid: Grid::Dots,
            canvas_style: Style::Clean,
        }
    }
}

impl Global for Config {}

impl Config {
    /// The file's, or the defaults with the reason on the standard error when it does not read.
    pub fn load() -> Self {
        let path = folder().join("config.toml");
        match std::fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text).unwrap_or_else(|error| {
                eprintln!("rature: {}: {error}", path.display());
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    /// A file's text, its text size at least 1 px: a canvas's zoom divides by it.
    pub(crate) fn parse(text: &str) -> Result<Self, toml::de::Error> {
        let mut config: Self = toml::from_str(text)?;
        config.font_size = config.font_size.max(1.);
        Ok(config)
    }
}

fn folder() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"))
        .join("rature")
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| "/".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_partial_file_keeps_the_other_defaults() {
        let config: Config = toml::from_str("tree = \"right\"\nfont_size = 18\n").unwrap();
        assert!(config.tree == Side::Right);
        assert_eq!(config.font_size, 18.);
        assert_eq!(config.column, 760.);
        assert_eq!(config.font, "Geist");
    }

    #[test]
    fn a_text_size_of_nothing_is_one_pixel() {
        assert_eq!(Config::parse("font_size = 0\n").unwrap().font_size, 1.);
        assert_eq!(Config::parse("font_size = -4\n").unwrap().font_size, 1.);
        assert_eq!(Config::parse("font_size = nan\n").unwrap().font_size, 1.);
        assert_eq!(Config::parse("font_size = 15\n").unwrap().font_size, 15.);
    }

    #[test]
    fn the_fonts_can_be_overridden() {
        let config: Config = toml::from_str("font = \"Noto Sans\"\n").unwrap();
        assert_eq!(config.font, "Noto Sans");
        assert_eq!(config.code_font, "Geist Mono");
    }

    #[test]
    fn change_marks_are_off_unless_asked_for() {
        let config: Config = toml::from_str("").unwrap();
        assert!(!config.changes);
        let config: Config = toml::from_str("changes = true\n").unwrap();
        assert!(config.changes);
        assert_eq!(config.font_size, 16.);
    }

    #[test]
    fn motion_is_on_unless_turned_off() {
        assert!(Config::parse("").unwrap().motion);
        assert!(Config::default().motion);
        let config = Config::parse("motion = false\n").unwrap();
        assert!(!config.motion);
        assert_eq!(config.column, 760.);
        assert!(Config::parse("motion = true\n").unwrap().motion);
    }

    #[test]
    fn a_canvas_has_a_grid_of_dots_unless_set() {
        assert_eq!(Config::parse("").unwrap().canvas_grid, Grid::Dots);
        for (text, grid) in [("lines", Grid::Lines), ("none", Grid::None)] {
            let config = Config::parse(&format!("canvas_grid = \"{text}\"\n")).unwrap();
            assert_eq!(config.canvas_grid, grid);
        }
        assert!(Config::parse("canvas_grid = \"squares\"\n").is_err());
    }

    #[test]
    fn a_canvas_is_outlined_clean_unless_drawn_by_hand() {
        assert_eq!(Config::parse("").unwrap().canvas_style, Style::Clean);
        let config = Config::parse("canvas_style = \"draw\"\n").unwrap();
        assert_eq!(config.canvas_style, Style::Draw);
        assert_eq!(config.canvas_grid, Grid::Dots);
        let config = Config::parse("canvas_style = \"clean\"\n").unwrap();
        assert_eq!(config.canvas_style, Style::Clean);
        assert!(Config::parse("canvas_style = \"sketch\"\n").is_err());
    }
}
