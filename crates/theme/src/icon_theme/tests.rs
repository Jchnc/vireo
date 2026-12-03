use std::fs;

use tempfile::TempDir;

use super::*;

fn registry() -> IconThemeRegistry {
    IconThemeRegistry::with_builtins()
}

fn theme(json: &str) -> IconTheme {
    let file: IconThemeFile = serde_json::from_str(json).expect("valid JSON");
    compile(&file, BTreeMap::new()).expect("compiles")
}

/// `(glyph, color)` of the file called `name` in the bundled theme `theme`.
fn named(theme: &str, name: &str) -> (String, IconColor) {
    let registry = registry();
    let icon = registry
        .get(theme)
        .expect("bundled")
        .file(name, || None)
        .clone();
    (glyph(&icon), icon.color)
}

fn glyph(icon: &Icon) -> String {
    icon.path
        .strip_prefix("icons/")
        .and_then(|rest| rest.strip_suffix(".svg"))
        .unwrap_or(&icon.path)
        .to_owned()
}

fn vireo(name: &str) -> (String, IconColor) {
    named("Vireo", name)
}

fn tone(tone: Tone) -> IconColor {
    IconColor::Tone(tone)
}

fn write(dir: &TempDir, file: &str, text: &str) {
    fs::write(dir.path().join(file), text).expect("temp file is writable");
}

const PRIORITY: &str = r#"{
  "name": "Priority",
  "file": "default",
  "folder": "closed",
  "folder_open": "opened",
  "icons": {
    "name": { "lucide": "a-name" },
    "glob": { "lucide": "a-glob" },
    "ext": { "lucide": "an-extension" },
    "lang": { "lucide": "a-language" }
  },
  "file_names": { "Special.ts": "name" },
  "file_globs": [{ "pattern": "*.ts", "icon": "glob" }],
  "file_extensions": { "ts": "ext", "tsx": "ext" },
  "languages": { "TypeScript": "lang", "other": "lang" },
  "folder_names": { "src": "src-closed" },
  "folder_names_open": { "src": "src-open", "lonely": "src-open" }
}"#;

fn kind(theme: &IconTheme, name: &str, language: Option<&str>) -> String {
    glyph(theme.file(name, || language.map(str::to_owned)))
}

#[test]
fn the_whole_name_beats_a_pattern_beats_an_extension_beats_a_language() {
    let theme = theme(PRIORITY);
    assert_eq!(kind(&theme, "special.TS", Some("typescript")), "a-name");
    assert_eq!(kind(&theme, "other.ts", Some("typescript")), "a-glob");
    assert_eq!(
        kind(&theme, "other.tsx", Some("typescript")),
        "an-extension"
    );
    assert_eq!(kind(&theme, "other.mts", Some("TypeScript")), "a-language");
    assert_eq!(kind(&theme, "other.mts", None), "default");
    assert_eq!(kind(&theme, "other.mts", Some("unlisted")), "default");
}

#[test]
fn the_language_is_only_asked_for_when_nothing_matched_before() {
    let theme = theme(PRIORITY);
    for name in ["special.ts", "other.ts", "other.tsx"] {
        let icon = theme.file(name, || panic!("asked for the language of {name}"));
        assert_ne!(glyph(icon), "default");
    }
}

#[test]
fn a_folder_takes_the_icon_of_its_name_open_or_closed() {
    let theme = theme(PRIORITY);
    let folder = |name, open| glyph(theme.folder(name, open));
    assert_eq!(folder("src", false), "src-closed");
    assert_eq!(folder("SRC", true), "src-open");
    assert_eq!(folder("other", false), "closed");
    assert_eq!(folder("other", true), "opened");
    // Only the open variant is listed: a closed folder has nothing to take.
    assert_eq!(folder("lonely", false), "closed");
    assert_eq!(folder("lonely", true), "src-open");
}

#[test]
fn a_folder_without_an_open_variant_keeps_its_closed_icon() {
    let theme = theme(
        r#"{ "name": "T", "folder_names": { "docs": { "icon": "folder-bookmark", "color": "teal" } } }"#,
    );
    let (closed, open) = (theme.folder("docs", false), theme.folder("docs", true));
    assert_eq!(closed, open);
    assert_eq!(closed.color, tone(Tone::Teal));
    assert_ne!(theme.folder("src", true), open);
}

#[test]
fn defaults_fall_back_to_plain_lucide_icons() {
    let theme = theme(r#"{ "name": "T" }"#);
    assert_eq!(&*theme.default_file().path, "icons/file.svg");
    assert_eq!(&*theme.default_folder(false).path, "icons/folder.svg");
    assert_eq!(&*theme.default_folder(true).path, "icons/folder-open.svg");
    assert_eq!(theme.default_file().color, IconColor::NEUTRAL);
}

#[test]
fn a_color_of_the_entry_beats_the_color_of_the_icon() {
    let theme = theme(
        r##"{
          "name": "T",
          "icons": { "crab": { "lucide": "bug", "color": "orange" } },
          "file_extensions": {
            "a": "crab",
            "b": { "icon": "crab", "color": "#102030" },
            "c": { "icon": "crab" },
            "d": { "icon": "bug", "color": "Pink" }
          }
        }"##,
    );
    let color = |name| theme.file(name, || None).color;
    assert_eq!(color("x.a"), tone(Tone::Orange));
    assert_eq!(color("x.b"), IconColor::Fixed(Color::rgb(0x10, 0x20, 0x30)));
    assert_eq!(color("x.c"), tone(Tone::Orange));
    assert_eq!(color("x.d"), tone(Tone::Pink));
}

#[test]
fn an_extension_may_have_several_parts_and_the_longest_wins() {
    let theme = theme(
        r#"{ "name": "T", "file_extensions": { "ts": "ts", "d.ts": "types", "gz": "gz", "tar.gz": "tar" } }"#,
    );
    assert_eq!(kind(&theme, "types.d.ts", None), "types");
    assert_eq!(kind(&theme, "app.test.ts", None), "ts");
    assert_eq!(kind(&theme, "site.tar.gz", None), "tar");
    assert_eq!(kind(&theme, "a.b.tar.gz", None), "tar");
    assert_eq!(kind(&theme, "site.gz", None), "gz");
}

#[test]
fn a_leading_dot_is_not_an_extension() {
    let theme = theme(r#"{ "name": "T", "file_extensions": { "gitignore": "x", "rs": "rs" } }"#);
    assert_eq!(kind(&theme, ".gitignore", None), "file");
    assert_eq!(kind(&theme, ".rs", None), "file");
    assert_eq!(kind(&theme, "trailing.", None), "file");
    assert_eq!(kind(&theme, ".config.rs", None), "rs");
}

#[test]
fn patterns_are_tried_in_the_order_written() {
    let theme = theme(
        r#"{ "name": "T", "file_globs": [
            { "pattern": "*.test.ts", "icon": "tests" },
            { "pattern": "*.ts", "icon": "any-ts" }
        ] }"#,
    );
    assert_eq!(kind(&theme, "a.test.ts", None), "tests");
    assert_eq!(kind(&theme, "a.ts", None), "any-ts");
}

#[test]
fn a_theme_may_extend_another_and_override_it() {
    let dir = tempfile::tempdir().expect("a directory");
    write(
        &dir,
        "mine.json",
        r##"{
          "name": "Mine",
          "extends": "Vireo",
          "file_extensions": { "rs": { "icon": "bug", "color": "#ff0000" } },
          "file_globs": [{ "pattern": "*.test.*", "icon": "cherry" }]
        }"##,
    );
    let mut registry = registry();
    assert!(registry.load_dir(dir.path()).is_empty());
    let mine = registry.get("Mine").expect("loaded");
    let (rust, python) = (mine.file("a.rs", || None), mine.file("a.py", || None));
    assert_eq!(glyph(rust), "bug");
    assert_eq!(rust.color, IconColor::Fixed(Color::rgb(255, 0, 0)));
    let vireo = registry.get("Vireo").expect("bundled");
    assert_eq!(python, vireo.file("a.py", || None));
    assert_eq!(glyph(mine.file("app.test.ts", || None)), "cherry");
    assert_eq!(mine.folder("src", false), vireo.folder("src", false));
    assert_ne!(vireo.file("a.rs", || None), rust);
}

#[test]
fn broken_files_are_reported_and_the_others_still_load() {
    let dir = tempfile::tempdir().expect("a directory");
    write(&dir, "good.json", r#"{ "name": "Good" }"#);
    write(&dir, "syntax.json", "{ not json");
    write(&dir, "nameless.json", "{}");
    write(
        &dir,
        "orphan.json",
        r#"{ "name": "Orphan", "extends": "Nobody" }"#,
    );
    write(&dir, "clash.json", r#"{ "name": "Vireo" }"#);
    write(
        &dir,
        "icon.json",
        r#"{ "name": "Icon", "file": "Not An Icon" }"#,
    );
    write(
        &dir,
        "color.json",
        r#"{ "name": "Color", "file": { "icon": "file", "color": "mauve" } }"#,
    );
    write(
        &dir,
        "glob.json",
        r#"{ "name": "Glob", "file_globs": [{ "pattern": "{", "icon": "file" }] }"#,
    );
    write(
        &dir,
        "both.json",
        r#"{ "name": "Both", "icons": { "a": { "lucide": "x", "svg": "x.svg" } }, "file": "a" }"#,
    );
    write(&dir, "ignored.txt", "{}");
    let mut registry = registry();
    let errors = registry.load_dir(dir.path());
    assert_eq!(errors.len(), 8, "{errors:?}");
    assert!(registry.get("Good").is_some());
    for name in ["Orphan", "Icon", "Color", "Glob", "Both"] {
        assert!(registry.get(name).is_none(), "{name}");
    }
    // The built-in keeps its name.
    let vireo = registry.get("Vireo").expect("bundled");
    assert_eq!(vireo.file("a.rs", || None).color, tone(Tone::Orange));
}

#[test]
fn themes_that_extend_each_other_in_a_loop_are_refused() {
    let dir = tempfile::tempdir().expect("a directory");
    write(&dir, "a.json", r#"{ "name": "A", "extends": "B" }"#);
    write(&dir, "b.json", r#"{ "name": "B", "extends": "A" }"#);
    let mut registry = registry();
    let errors = registry.load_dir(dir.path());
    assert_eq!(errors.len(), 2);
    assert!(errors.iter().all(|err| err.to_string().contains("cyclic")));
}

#[test]
fn a_theme_may_carry_svg_files_of_its_own() {
    let dir = tempfile::tempdir().expect("a directory");
    write(
        &dir,
        "crab.svg",
        r#"<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="8"/></svg>"#,
    );
    write(
        &dir,
        "crabby.json",
        r#"{ "name": "Crabby", "extends": "Nobody", "icons": { "crab": { "svg": "crab.svg" } },
            "file_extensions": { "rs": "crab" } }"#,
    );
    write(
        &dir,
        "crabs.json",
        r#"{ "name": "Crabs", "icons": { "crab": { "svg": "crab.svg" } }, "file_extensions": { "rs": "crab" } }"#,
    );
    write(
        &dir,
        "escape.json",
        r#"{ "name": "Escape", "icons": { "x": { "svg": "../crab.svg" } }, "file": "x" }"#,
    );
    let mut registry = registry();
    let errors = registry.load_dir(dir.path());
    assert_eq!(errors.len(), 2, "{errors:?}");
    let crabs = registry.get("Crabs").expect("loaded");
    let icon = crabs.file("main.rs", || None);
    assert!(icon.path.starts_with("file-icons/"));
    let svgs: Vec<_> = crabs.svgs().collect();
    assert_eq!(svgs.len(), 1);
    assert_eq!(svgs[0].0, &icon.path);
}

#[test]
fn reloading_a_directory_replaces_its_themes() {
    let dir = tempfile::tempdir().expect("a directory");
    write(
        &dir,
        "a.json",
        r#"{ "name": "A", "file_extensions": { "rs": "bug" } }"#,
    );
    let mut registry = registry();
    assert!(registry.load_dir(dir.path()).is_empty());
    write(
        &dir,
        "a.json",
        r#"{ "name": "A", "file_extensions": { "rs": "cherry" } }"#,
    );
    assert!(registry.load_dir(dir.path()).is_empty());
    assert_eq!(
        glyph(registry.get("A").expect("loaded").file("a.rs", || None)),
        "cherry"
    );
    fs::remove_file(dir.path().join("a.json")).expect("removed");
    assert!(registry.load_dir(dir.path()).is_empty());
    assert!(registry.get("A").is_none());
}

#[test]
fn a_single_file_is_loaded_and_reloaded_by_path() {
    let dir = tempfile::tempdir().expect("a directory");
    write(&dir, "a.json", r#"{ "name": "A" }"#);
    let path = dir.path().join("a.json");
    let mut registry = registry();
    assert!(registry.load_file(&path).is_empty());
    assert!(registry.load_file(&path).is_empty());
    assert!(registry.get("A").is_some());
}

#[test]
fn a_loaded_file_is_forgotten_by_path() {
    let dir = tempfile::tempdir().expect("a directory");
    write(&dir, "a.json", r#"{ "name": "A" }"#);
    let path = dir.path().join("a.json");
    let mut registry = registry();
    assert!(registry.load_file(&path).is_empty());
    registry.remove_file(&path);
    assert!(registry.get("A").is_none());
    assert!(registry.get(IconThemeRegistry::DEFAULT).is_some());
}

#[test]
fn the_bundled_themes_are_listed_and_the_default_exists() {
    let registry = registry();
    let names: Vec<_> = registry.names().collect();
    assert!(
        names.contains(&"Vireo") && names.contains(&"Vireo Minimal"),
        "{names:?}"
    );
    assert!(registry.get(IconThemeRegistry::DEFAULT).is_some());
}

#[test]
fn every_icon_of_the_bundled_themes_is_a_lucide_icon_or_one_of_its_own_files() {
    let registry = registry();
    for name in registry.names() {
        let theme = registry.get(name).expect("listed");
        let svgs: Vec<_> = theme.svgs().map(|(path, _)| path.clone()).collect();
        for icon in theme.icons() {
            let own = icon.path.starts_with("file-icons/");
            assert!(own == svgs.contains(&icon.path), "{name}: {}", icon.path);
        }
    }
}

#[test]
fn minimal_has_no_color() {
    let registry = registry();
    let theme = registry.get("Vireo Minimal").expect("bundled");
    assert!(theme.icons().all(|icon| icon.color == IconColor::NEUTRAL));
    // It still tells the kinds of file apart.
    let glyphs = ["a.rs", "a.json", "a.md", "a.png", "a.lock", "Cargo.toml"]
        .map(|name| glyph(theme.file(name, || None)));
    for (at, one) in glyphs.iter().enumerate() {
        assert!(!glyphs[..at].contains(one), "{glyphs:?}");
    }
}

#[test]
fn the_extension_picks_the_language() {
    assert_eq!(vireo("main.rs"), ("file-code".into(), tone(Tone::Orange)));
    assert_eq!(vireo("app.ts"), ("file-code".into(), tone(Tone::Blue)));
    assert_eq!(vireo("app.tsx"), ("file-code".into(), tone(Tone::Cyan)));
    assert_eq!(vireo("app.js"), ("file-code".into(), tone(Tone::Yellow)));
    assert_eq!(vireo("tool.py"), ("file-code".into(), tone(Tone::Green)));
    assert_eq!(vireo("main.go"), ("file-code".into(), tone(Tone::Teal)));
    assert_eq!(vireo("lib.cpp"), ("file-code".into(), tone(Tone::Blue)));
    assert_eq!(
        vireo("Program.cs"),
        ("file-code".into(), tone(Tone::Violet))
    );
    assert_eq!(vireo("Main.java"), ("file-code".into(), tone(Tone::Red)));
    assert_eq!(
        vireo("index.html"),
        ("file-code".into(), tone(Tone::Orange))
    );
    assert_eq!(vireo("site.scss"), ("file-code".into(), tone(Tone::Pink)));
}

#[test]
fn data_and_documents_have_their_own_glyphs() {
    assert_eq!(vireo("data.json").0, "file-braces");
    assert_eq!(vireo("ci.yml").0, "file-cog");
    assert_eq!(vireo("rustfmt.toml").0, "file-cog");
    assert_eq!(vireo("notes.md").0, "file-text");
    assert_eq!(vireo("notes.txt"), ("file-text".into(), IconColor::NEUTRAL));
    assert_eq!(vireo("schema.sql").0, "database");
    assert_eq!(vireo("build.sh").0, "file-terminal");
    assert_eq!(vireo("profile.ps1").0, "file-terminal");
    assert_eq!(vireo("logo.png").0, "file-image");
    assert_eq!(vireo("bundle.zip").0, "file-archive");
    assert_eq!(vireo("inter.woff2").0, "file-type");
    assert_eq!(vireo("yarn.lock").0, "file-lock");
}

#[test]
fn well_known_names_beat_the_extension() {
    assert_eq!(vireo("Cargo.toml"), ("package".into(), tone(Tone::Orange)));
    assert_eq!(vireo("package.json"), ("package".into(), tone(Tone::Red)));
    assert_eq!(vireo("Makefile"), ("hammer".into(), IconColor::NEUTRAL));
    assert_eq!(
        vireo(".gitignore"),
        ("git-branch".into(), IconColor::NEUTRAL)
    );
    assert_eq!(vireo("package-lock.json").0, "file-lock");
    assert_eq!(vireo("tsconfig.json").0, "file-cog");
}

#[test]
fn readme_and_license_match_with_or_without_an_extension() {
    for name in ["README", "README.md", "readme.txt", "Readme.rst"] {
        assert_eq!(
            vireo(name),
            ("book-open".into(), tone(Tone::Teal)),
            "{name}"
        );
    }
    for name in ["LICENSE", "LICENSE-MIT", "license_apache", "LICENSE.txt"] {
        assert_eq!(vireo(name), ("scale".into(), IconColor::NEUTRAL), "{name}");
    }
    // Not documents about the project.
    assert_eq!(vireo("readme-banner.png").0, "file-image");
    assert_eq!(vireo("readme.rs").0, "file-code");
    assert_eq!(vireo("LICENSEE"), ("file".into(), IconColor::NEUTRAL));
}

#[test]
fn name_variants_share_the_icon_of_their_family() {
    for name in ["Dockerfile", "Dockerfile.dev", "docker-compose.yml"] {
        assert_eq!(
            vireo(name),
            ("container".into(), tone(Tone::Cyan)),
            "{name}"
        );
    }
    for name in [".env", ".env.local", ".ENV.example", "prod.env"] {
        assert_eq!(
            vireo(name),
            ("file-key".into(), tone(Tone::Green)),
            "{name}"
        );
    }
    assert_eq!(vireo(".envrc"), ("file".into(), IconColor::NEUTRAL));
    for name in ["Makefile.am", "rules.mk"] {
        assert_eq!(vireo(name), ("hammer".into(), IconColor::NEUTRAL), "{name}");
    }
}

#[test]
fn test_files_and_tool_configuration_have_icons_of_their_own() {
    for name in [
        "app.test.ts",
        "app.spec.tsx",
        "main_test.go",
        "test_tool.py",
    ] {
        assert_eq!(
            vireo(name),
            ("flask-conical".into(), tone(Tone::Green)),
            "{name}"
        );
    }
    for name in [
        "vite.config.ts",
        "eslint.config.js",
        ".eslintrc.json",
        "tsconfig.app.json",
    ] {
        assert_eq!(vireo(name).0, "file-cog", "{name}");
    }
    assert_eq!(vireo("types.d.ts"), ("file-code".into(), tone(Tone::Teal)));
}

#[test]
fn case_does_not_matter() {
    assert_eq!(vireo("MAIN.RS"), vireo("main.rs"));
    assert_eq!(vireo("Cargo.TOML"), vireo("cargo.toml"));
    assert_eq!(vireo("MAKEFILE"), vireo("Makefile"));
    assert_eq!(vireo("DOCKERFILE"), vireo("Dockerfile"));
    assert_eq!(vireo("Photo.JPG"), vireo("photo.jpg"));
}

#[test]
fn unknown_files_take_the_default_icon() {
    let registry = registry();
    let theme = registry.get("Vireo").expect("bundled");
    for name in ["", "data.xyz", "no_extension", "trailing.", &"x".repeat(80)] {
        assert_eq!(theme.file(name, || None), theme.default_file(), "{name:?}");
    }
}

#[test]
fn a_known_language_gives_an_icon_to_files_with_no_other_match() {
    let registry = registry();
    let theme = registry.get("Vireo").expect("bundled");
    let by_language = theme.file("script.unknownext", || Some("Rust".into()));
    assert_eq!(
        (glyph(by_language), by_language.color),
        ("file-code".into(), tone(Tone::Orange))
    );
}

#[test]
fn non_ascii_names_are_safe() {
    assert_eq!(vireo("ñandú.rs"), vireo("a.rs"));
    assert_eq!(vireo("日本語"), ("file".into(), IconColor::NEUTRAL));
    assert_eq!(vireo("é.RS"), vireo("a.rs"));
}

#[test]
fn common_folders_have_icons_of_their_own_and_open_ones_are_open() {
    let registry = registry();
    let theme = registry.get("Vireo").expect("bundled");
    for name in [
        "src",
        "tests",
        "docs",
        ".github",
        ".vscode",
        "node_modules",
        "target",
        "build",
        "dist",
        "assets",
        "public",
        "config",
        "scripts",
        "migrations",
    ] {
        let (closed, open) = (theme.folder(name, false), theme.folder(name, true));
        assert_ne!(closed, theme.default_folder(false), "{name}");
        assert_eq!(glyph(open), "folder-open", "{name}");
        assert_eq!(closed.color, open.color, "{name}");
    }
    assert_eq!(theme.folder("anything", false), theme.default_folder(false));
    assert_eq!(theme.folder("Anything", true), theme.default_folder(true));
}

#[test]
fn every_tone_has_a_name_and_a_color() {
    let palette = FileIconColors {
        red: Color::rgb(1, 0, 0),
        orange: Color::rgb(2, 0, 0),
        yellow: Color::rgb(3, 0, 0),
        green: Color::rgb(4, 0, 0),
        teal: Color::rgb(5, 0, 0),
        cyan: Color::rgb(6, 0, 0),
        blue: Color::rgb(7, 0, 0),
        violet: Color::rgb(8, 0, 0),
        pink: Color::rgb(9, 0, 0),
    };
    assert_eq!(Tone::Neutral.in_palette(&palette), None);
    let reds: Vec<u8> = Tone::ALL[1..]
        .iter()
        .map(|(name, tone)| {
            assert_eq!(name.parse::<IconColor>().ok(), Some(IconColor::Tone(*tone)));
            tone.in_palette(&palette).expect("a hue").r
        })
        .collect();
    assert_eq!(reds, [1, 2, 3, 4, 5, 6, 7, 8, 9]);
    assert_eq!(
        IconColor::Fixed(Color::rgb(9, 9, 9)).in_palette(&palette),
        Some(Color::rgb(9, 9, 9))
    );
    assert!("mauve".parse::<IconColor>().is_err());
}

#[test]
fn vivid_draws_its_own_glyphs_in_the_colors_of_vireo() {
    let registry = registry();
    let vivid = registry.get("Vireo Vivid").expect("bundled");
    let vireo = registry.get("Vireo").expect("bundled");
    let rust = vivid.file("main.rs", || None);
    assert!(rust.path.starts_with("file-icons/"), "{}", rust.path);
    assert_eq!(rust.color, vireo.file("main.rs", || None).color);
    // Names Vivid does not mention keep what Vireo says.
    assert_eq!(vivid.file("a.unlisted", || None).color, IconColor::NEUTRAL);
    assert!(vivid.folder("src", true).path.starts_with("file-icons/"));
    assert_ne!(vivid.folder("src", true), vivid.folder("src", false));
    assert_eq!(vivid.svgs().count(), 66);
}

#[test]
fn every_file_of_vivid_is_an_svg_that_draws_in_one_color() {
    let registry = registry();
    let vivid = registry.get("Vireo Vivid").expect("bundled");
    for (path, bytes) in vivid.svgs() {
        let text = std::str::from_utf8(bytes).expect("text");
        assert!(
            text.starts_with("<svg") && text.contains("viewBox=\"0 0 24 24\""),
            "{path}"
        );
        assert!(text.len() < 2048, "{path} is {} bytes", text.len());
        // A single color: everything inherits it.
        assert!(!text.contains('#') && !text.contains("rgb"), "{path}");
    }
}

#[test]
fn a_disabled_icon_theme_leaves_the_list_and_comes_back() {
    let mut registry = registry();
    assert_eq!(
        registry.names().collect::<Vec<_>>(),
        ["Vireo", "Vireo Minimal", "Vireo Vivid"]
    );
    registry.set_disabled(&["Vireo Vivid"]);
    assert_eq!(
        registry.names().collect::<Vec<_>>(),
        ["Vireo", "Vireo Minimal"]
    );
    assert!(registry.get("Vireo Vivid").is_none());
    registry.set_disabled(&[]);
    assert!(registry.get("Vireo Vivid").is_some());
}

#[test]
fn the_default_icon_theme_cannot_be_disabled() {
    let mut registry = registry();
    registry.set_disabled(&["Vireo", "Vireo Minimal"]);
    assert_eq!(
        registry.names().collect::<Vec<_>>(),
        ["Vireo", "Vireo Vivid"]
    );
    assert!(registry.get(IconThemeRegistry::DEFAULT).is_some());
    assert_eq!(
        &*registry.fallback().file("main.rs", || None).path,
        "icons/file-code.svg"
    );
}
