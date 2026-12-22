//! The launcher's files, as the release ships them: the icons parse as SVG and are the brand's
//! own, `tools/package.sh` puts them in the archive with the licences and the third-party notice,
//! and `install.sh --uninstall` removes each.
//! The scripts run in temporary folders, with a fake binary and no network.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The icons shipped, from `share/` in the archive and the data folder once installed, each with
/// the brand's file it is a copy of.
const ICONS: [(&str, &str); 2] = [
    ("icons/hicolor/scalable/apps/rature.svg", "icon.svg"),
    (
        "icons/hicolor/symbolic/apps/rature-symbolic.svg",
        "icon-symbolic.svg",
    ),
];
const ENTRY: &str = "applications/rature.desktop";

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// An empty folder of the test's own.
fn fresh(name: &str) -> PathBuf {
    let folder =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    folder
}

/// What a command prints, once it succeeded.
fn ran(command: &mut Command) -> String {
    let output = command.output().expect("the command starts");
    assert!(
        output.status.success(),
        "{command:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn the_icons_shipped_are_the_brand_s_and_parse_as_svg() {
    for (shipped, source) in ICONS {
        let bytes = fs::read(root().join("packaging/linux").join(shipped)).expect(shipped);
        let brand = fs::read(root().join("assets/brand").join(source)).expect(source);
        assert!(
            bytes == brand,
            "{shipped} is not {source}: run tools/brand.sh"
        );
        let tree = usvg::Tree::from_data(&bytes, &usvg::Options::default()).expect(shipped);
        assert_eq!(tree.size().width(), tree.size().height(), "{shipped}");
        assert!(tree.root().has_children(), "{shipped} draws nothing");
    }
}

#[test]
fn the_archive_holds_the_licences_the_desktop_entry_and_the_icons() {
    let folder = fresh("package");
    let binary = folder.join("rature");
    fs::write(&binary, "#!/bin/sh\n").unwrap();
    let archive = ran(Command::new(root().join("tools/package.sh"))
        .arg("1.2.3")
        .arg(&binary)
        .arg(folder.join("out")));
    let archive = archive.trim_end();
    let listed = ran(Command::new("tar").arg("-tzf").arg(archive));
    let files: Vec<&str> = listed.lines().filter(|l| !l.ends_with('/')).collect();
    let mut expected: Vec<String> = [
        "LICENSE",
        "LICENSE-dependencies.txt",
        "LICENSE-fonts.txt",
        "LICENSE-third-party.txt",
        "rature",
    ]
    .map(|file| format!("rature-1.2.3/{file}"))
    .to_vec();
    expected.push(format!("rature-1.2.3/share/{ENTRY}"));
    expected.extend(ICONS.map(|(icon, _)| format!("rature-1.2.3/share/{icon}")));
    assert_eq!(files, expected);

    let held = |file: &str| {
        ran(Command::new("tar")
            .arg("-xzOf")
            .arg(archive)
            .arg(format!("rature-1.2.3/{file}")))
    };
    let notice = held("LICENSE-third-party.txt");
    let lock = fs::read_to_string(root().join("Cargo.lock")).unwrap();
    for name in ["servo", "stylo", "webrender", "mozjs_sys", "nucleo-matcher"] {
        let version = lock
            .split_once(&format!("name = \"{name}\"\nversion = \""))
            .and_then(|(_, rest)| rest.split_once('"'))
            .map(|(version, _)| version)
            .expect(name);
        let source = format!(
            "{name} {version} (MPL-2.0)\n  source: https://static.crates.io/crates/{name}/{name}-{version}.crate\n"
        );
        assert!(notice.contains(&source), "{name} {version} is not named");
    }
    // Ours, in the repository; one offered under other licences too, which is taken under them.
    assert!(notice.contains("/rature/tree/v1.2.3/crates/gpui-servo\n"));
    assert!(!notice.contains("surfman"));
    let licence = fs::read_to_string(root().join("packaging/MPL-2.0.txt")).unwrap();
    assert!(notice.ends_with(&licence), "the licence's text is missing");

    // The others: each with the licence it is taken under, and its texts once.
    let licences = held("LICENSE-dependencies.txt");
    let (components, texts) = licences.split_once("\nTEXTS\n").expect("the texts");
    for name in ["Rust's standard library", "serde", "syntect", "mozjs_sys"] {
        assert!(components.contains(&format!("\n{name} ")), "{name}");
    }
    let (_, surfman) = components.split_once("\nsurfman ").expect("surfman");
    assert_eq!(surfman.lines().nth(1), Some("  taken under: MIT"));
    // The code carried from elsewhere, a syntax of two-face's, and a text its crate lacks.
    for carried in [
        ": freetype2/docs/FTL.TXT\n",
        ": syntaxes/02_Extra/",
        "Copyright (c) 2018 Visly Inc.",
    ] {
        assert!(texts.contains(carried), "{carried}");
    }
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn uninstall_removes_the_desktop_entry_and_the_icons() {
    let folder = fresh("uninstall");
    let data = folder.join("data");
    let installed = [ENTRY, ICONS[0].0, ICONS[1].0].map(|file| data.join(file));
    for file in &installed {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "").unwrap();
    }
    ran(Command::new("sh")
        .arg(root().join("install.sh"))
        .arg("--uninstall")
        .env("HOME", folder.join("home"))
        .env("XDG_DATA_HOME", &data));
    for file in &installed {
        assert!(!file.exists(), "{} is left", file.display());
    }
    fs::remove_dir_all(folder).unwrap();
}
