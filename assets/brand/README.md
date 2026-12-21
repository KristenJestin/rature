# The brand of Rature

The logo is a reviewer glancing sideways over half-moon glasses, near black on a red tile. It is
drawn in `icon.svg` and `icon-symbolic.svg` alone: `tools/brand.sh` composes the favicon, the
marks and the icon of the social previews from them, then renders the PNGs, all committed. To
change the logo, edit these two and run it again; `tests/brand.rs` checks that the others follow.

| Source | For |
| --- | --- |
| `icon.svg` | the icon: the reviewer on the red tile, a rounded square; the launcher's icon, and the start page's in the theme's colours |
| `icon-symbolic.svg` | the icon in one colour, `currentColor`, with no tile: the desktop's symbolic icon |
| `favicon.svg` | the icon for 16 to 64 pixels: its drawing larger on the tile, on whole pixels at 16; made from `icon.svg` |
| `mark.svg` | the mark alone, with no tile, for a dark background (the default); made from `icon-symbolic.svg` |
| `mark-on-light.svg` | the same for a light background |
| `social-preview.svg` | the social preview of the repository (1280 by 640): the icon, put between its two comments from `icon.svg`, the name and the tagline |
| `social-preview-fr.svg` | the same with the French tagline, for French pages |

The colours: the icon's drawing `#161412` on the tile `#E0512F`; the mark `#EDE6D8` on a dark
ground, `#1B1A18` on a light one. The name is set in Geist SemiBold and the tagline in Geist
Regular (SIL Open Font License), both turned into outlines: no SVG of this folder needs a font.

## What is generated

`favicon.svg`, `mark.svg` and `mark-on-light.svg`, whole; the icon in the social previews.

`png/`: the icon at 128, 256, 512 and 1024 pixels (`icon-*.png`), the favicon at 16, 32 and 64,
the marks at 512, `social-preview.png` and `social-preview-fr.png` (1280 by 640).
`tools/brand.sh` needs `rsvg-convert` (librsvg), and also copies `icon.svg` to
`packaging/linux/icons/hicolor/scalable/apps/rature.svg` and `icon-symbolic.svg` to
`packaging/linux/icons/hicolor/symbolic/apps/rature-symbolic.svg`, the icons `install.sh`
installs.

`png/social-preview.png` is uploaded by hand in the repository's settings on GitHub (Settings,
General, Social preview), as GitHub offers no other way.
