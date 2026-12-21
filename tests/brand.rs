//! The brand's files, as `tools/brand.sh` makes them: each SVG composed from the logo parses and
//! holds the drawing of `icon.svg` as it is, and each PNG is there at its size.

use std::fs;
use std::path::PathBuf;

fn brand(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("assets/brand")
        .join(name)
}

fn svg(name: &str) -> String {
    fs::read_to_string(brand(name)).expect(name)
}

/// The paths of an SVG's drawing, one a line.
fn paths(svg: &str) -> Vec<&str> {
    svg.lines()
        .map(str::trim)
        .filter(|line| line.starts_with("<path "))
        .collect()
}

#[test]
fn the_svgs_parse_and_hold_the_logo_of_the_icon() {
    let icon = svg("icon.svg");
    let logo = paths(&icon);
    assert_eq!(logo.len(), 3);
    // Each with its size, and the paths it draws besides the logo: the name and the tagline.
    for (name, size, others) in [
        ("icon.svg", (256., 256.), 0),
        ("icon-symbolic.svg", (16., 16.), 0),
        ("favicon.svg", (256., 256.), 0),
        ("mark.svg", (256., 256.), 0),
        ("mark-on-light.svg", (256., 256.), 0),
        ("social-preview.svg", (1280., 640.), 2),
        ("social-preview-fr.svg", (1280., 640.), 2),
    ] {
        let text = svg(name);
        let tree = usvg::Tree::from_str(&text, &usvg::Options::default()).expect(name);
        assert_eq!((tree.size().width(), tree.size().height()), size, "{name}");
        let drawn = paths(&text);
        assert!(
            drawn.starts_with(&logo),
            "{name} does not hold the logo of icon.svg: run tools/brand.sh"
        );
        assert_eq!(
            text.matches("<path ").count(),
            logo.len() + others,
            "{name}"
        );
    }
}

#[test]
fn the_pngs_are_there_at_their_size() {
    let mut expected: Vec<(String, u32, u32)> = Vec::new();
    for size in [128, 256, 512, 1024] {
        expected.push((format!("icon-{size}.png"), size, size));
    }
    for size in [16, 32, 64] {
        expected.push((format!("favicon-{size}.png"), size, size));
    }
    for name in ["mark", "mark-on-light"] {
        expected.push((format!("{name}-512.png"), 512, 512));
    }
    for name in ["social-preview", "social-preview-fr"] {
        expected.push((format!("{name}.png"), 1280, 640));
    }
    for (name, width, height) in expected {
        let bytes = fs::read(brand("png").join(&name)).expect(&name);
        // The signature, then the header's chunk: its length, its name, the width, the height.
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "{name}");
        assert_eq!(&bytes[12..16], b"IHDR", "{name}");
        let side = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((side(16), side(20)), (width, height), "{name}");
    }
}
