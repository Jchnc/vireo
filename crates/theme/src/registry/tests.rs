use tempfile::TempDir;

use super::*;
use crate::color::Color;
use crate::theme::{Backdrop, FileIconColors};

const DARK_SOURCE: &str = include_str!("../../themes/vireo-dark.toml");

fn luminance(c: Color) -> f64 {
    let linear = |v: u8| {
        let s = f64::from(v) / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
}

fn contrast(a: Color, b: Color) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

fn write(dir: &TempDir, file: &str, text: &str) {
    fs::write(dir.path().join(file), text).expect("temp file is writable");
}

#[test]
fn builtins_are_registered_and_default_per_appearance() {
    let registry = ThemeRegistry::with_builtins();
    assert_eq!(
        registry.names().collect::<Vec<_>>(),
        [
            "Catppuccin Frappé",
            "Catppuccin Latte",
            "Catppuccin Macchiato",
            "Catppuccin Mocha",
            "Dracula",
            "GitHub Dark",
            "GitHub Light",
            "High Contrast Dark",
            "High Contrast Light",
            "One Dark",
            "One Light",
            "Vireo Dark",
            "Vireo Light",
        ]
    );
    assert_eq!(registry.default_for(Appearance::Dark).name, "Vireo Dark");
    assert_eq!(registry.default_for(Appearance::Light).name, "Vireo Light");
    assert!(registry.get("Vireo Dark").is_some());
    assert!(registry.get("missing").is_none());
}

#[test]
fn every_builtin_sets_every_capture_and_table() {
    let registry = ThemeRegistry::with_builtins();
    let reference: Vec<_> = registry
        .default_for(Appearance::Dark)
        .syntax
        .keys()
        .collect();
    for name in registry.names() {
        let theme = registry.get(name).expect("listed");
        assert_eq!(
            theme.syntax.keys().collect::<Vec<_>>(),
            reference,
            "{name}: styles a different set of captures"
        );
        assert!(theme.file_icons.is_some(), "{name}: leaves out file_icons");
        assert!(theme.merge.is_some(), "{name}: leaves out merge");
        assert!(theme.graph.is_some(), "{name}: leaves out graph");
    }
}

#[test]
fn every_builtin_styles_every_class_the_schema_lists() {
    let registry = ThemeRegistry::with_builtins();
    let mut classes: Vec<&str> = crate::theme::SYNTAX_CLASSES
        .iter()
        .map(|(class, _)| *class)
        .collect();
    classes.sort_unstable();
    for name in registry.names() {
        let theme = registry.get(name).expect("listed");
        let mut styled: Vec<&str> = theme.syntax.keys().map(String::as_str).collect();
        styled.sort_unstable();
        assert_eq!(styled, classes, "{name}");
    }
}

#[test]
fn builtin_headings_and_strong_text_are_bold_and_emphasis_is_italic() {
    let registry = ThemeRegistry::with_builtins();
    for name in registry.names() {
        let syntax = &registry.get(name).expect("listed").syntax;
        assert!(syntax["heading"].bold, "{name}: headings are not bold");
        assert!(syntax["strong"].bold, "{name}: strong text is not bold");
        assert!(syntax["emphasis"].italic, "{name}: emphasis is not italic");
    }
}

#[test]
fn github_themes_paint_with_primers_palette() {
    let registry = ThemeRegistry::with_builtins();
    for (name, appearance, canvas, keyword, string, constant) in [
        (
            "GitHub Light",
            Appearance::Light,
            "#ffffff",
            "#cf222e",
            "#0a3069",
            "#0550ae",
        ),
        (
            "GitHub Dark",
            Appearance::Dark,
            "#0d1117",
            "#ff7b72",
            "#a5d6ff",
            "#79c0ff",
        ),
    ] {
        let theme = registry.get(name).expect("bundled");
        assert_eq!(theme.appearance, appearance);
        let color = |text: &str| text.parse::<Color>().expect("a color");
        assert_eq!(theme.colors.editor_background, color(canvas));
        assert_eq!(theme.syntax["keyword"].color, Some(color(keyword)));
        assert_eq!(theme.syntax["string"].color, Some(color(string)));
        assert_eq!(theme.syntax["constant"].color, Some(color(constant)));
        // Markdown headings are Primer's `markup.heading`, in bold.
        assert_eq!(theme.syntax["heading"].color, Some(color(constant)));
        assert!(theme.syntax["heading"].bold);
        // Opaque, so the canvas is exactly Primer's and no material tints it.
        assert_eq!(theme.window.backdrop, Backdrop::Opaque);
        assert!((theme.window.opacity - 1.0).abs() < f32::EPSILON);
    }
}

#[test]
fn palette_themes_paint_with_the_colors_of_their_source() {
    let registry = ThemeRegistry::with_builtins();
    // Each theme's canvas, text and keyword are the palette's own, never adjusted.
    for (name, appearance, canvas, text, keyword) in [
        (
            "Catppuccin Latte",
            Appearance::Light,
            "#eff1f5",
            "#4c4f69",
            "#8839ef",
        ),
        (
            "Catppuccin Frappé",
            Appearance::Dark,
            "#303446",
            "#c6d0f5",
            "#ca9ee6",
        ),
        (
            "Catppuccin Macchiato",
            Appearance::Dark,
            "#24273a",
            "#cad3f5",
            "#c6a0f6",
        ),
        (
            "Catppuccin Mocha",
            Appearance::Dark,
            "#1e1e2e",
            "#cdd6f4",
            "#cba6f7",
        ),
        (
            "One Dark",
            Appearance::Dark,
            "#282c34",
            "#abb2bf",
            "#c678dd",
        ),
        (
            "One Light",
            Appearance::Light,
            "#fafafa",
            "#383a42",
            "#a626a4",
        ),
        ("Dracula", Appearance::Dark, "#282a36", "#f8f8f2", "#ff79c6"),
    ] {
        let theme = registry.get(name).expect("bundled");
        assert_eq!(theme.appearance, appearance, "{name}");
        let color = |value: &str| value.parse::<Color>().expect("a color");
        assert_eq!(theme.colors.editor_background, color(canvas), "{name}");
        assert_eq!(theme.colors.editor_foreground, color(text), "{name}");
        assert_eq!(
            theme.syntax["keyword"].color,
            Some(color(keyword)),
            "{name}"
        );
        // Opaque, so the canvas is exactly the palette's and no material tints it.
        assert_eq!(theme.window.backdrop, Backdrop::Opaque, "{name}");
        assert!((theme.window.opacity - 1.0).abs() < f32::EPSILON, "{name}");
    }
}

#[test]
fn builtin_text_meets_wcag_aa() {
    let registry = ThemeRegistry::with_builtins();
    for name in registry.names() {
        let c = &registry.get(name).expect("listed").colors;
        for (fg, bg, what) in [
            (c.text, c.background, "text on background"),
            (c.text, c.surface, "text on surface"),
            (c.text_muted, c.background, "muted text on background"),
            (c.editor_foreground, c.editor_background, "editor text"),
            (c.accent_foreground, c.accent, "accent foreground"),
        ] {
            let ratio = contrast(fg, bg);
            assert!(ratio >= 4.5, "{name}: {what} contrast {ratio:.2} < 4.5");
        }
    }
}

fn palette(colors: &FileIconColors) -> [Color; 9] {
    [
        colors.red,
        colors.orange,
        colors.yellow,
        colors.green,
        colors.teal,
        colors.cyan,
        colors.blue,
        colors.violet,
        colors.pink,
    ]
}

#[test]
fn builtin_file_icons_are_visible_and_distinct() {
    let registry = ThemeRegistry::with_builtins();
    for name in registry.names() {
        let theme = registry.get(name).expect("listed");
        let colors = theme.file_icons.expect("built-ins define the palette");
        let hues = palette(&colors);
        for hue in hues {
            // The 3:1 that WCAG asks of graphics, on the sidebar and the editor.
            for (background, what) in [
                (theme.colors.sidebar_background, "sidebar"),
                (theme.colors.editor_background, "editor"),
            ] {
                let ratio = contrast(hue, background);
                assert!(
                    ratio >= 3.0,
                    "{name}: {hue:?} on {what} contrast {ratio:.2} < 3"
                );
            }
        }
        for (at, hue) in hues.iter().enumerate() {
            assert!(
                !hues[at + 1..].contains(hue),
                "{name}: {hue:?} is listed twice"
            );
        }
    }
}

#[test]
fn a_theme_without_file_icons_borrows_the_terminal_colors() {
    let text = DARK_SOURCE
        .split("[file_icons]")
        .next()
        .expect("the palette follows the other tables");
    let theme = Theme::from_toml(text).expect("a theme from before file icons");
    assert!(theme.file_icons.is_none());
    let colors = theme.file_icon_colors();
    assert_eq!(colors.red, theme.terminal.red);
    assert_eq!(colors.blue, theme.terminal.blue);
    assert_eq!(colors.violet, theme.terminal.magenta);
}

#[test]
fn extending_a_theme_inherits_and_overrides_its_file_icons() {
    let dir = TempDir::new().expect("temp dir");
    write(
        &dir,
        "a.toml",
        "name = \"A\"
extends = \"Vireo Dark\"
[file_icons]
red = \"#ff0000\"
",
    );
    let mut registry = ThemeRegistry::with_builtins();
    assert!(registry.load_dir(dir.path()).is_empty());
    let dark = registry
        .get("Vireo Dark")
        .expect("built-in")
        .file_icon_colors();
    let a = registry.get("A").expect("loaded").file_icon_colors();
    assert_eq!(a.red, Color::rgb(255, 0, 0));
    assert_eq!(a.green, dark.green);
}

/// The classes the `[syntax]` table had before the markup ones.
const FIRST_CLASSES: [&str; 13] = [
    "keyword",
    "string",
    "comment",
    "function",
    "type",
    "constant",
    "number",
    "variable",
    "property",
    "operator",
    "punctuation",
    "attribute",
    "tag",
];

#[test]
fn a_theme_written_before_the_markup_classes_loads_and_falls_back() {
    let mut table: Table = DARK_SOURCE.parse().expect("valid TOML");
    let Some(Value::Table(syntax)) = table.get_mut("syntax") else {
        panic!("the theme styles syntax");
    };
    syntax.retain(|class, _| FIRST_CLASSES.contains(&class));
    let theme = Theme::from_table(table).expect("a theme from before the markup classes");
    assert_eq!(theme.syntax.len(), FIRST_CLASSES.len());

    // With no `heading`, titles are painted as keywords, and so on; the first key listed that
    // the theme sets wins.
    let style = |keys: &[&str]| theme.syntax_style(keys);
    assert_eq!(style(&["heading", "keyword"]), theme.syntax.get("keyword"));
    assert_eq!(style(&["link", "function"]), theme.syntax.get("function"));
    assert_eq!(
        style(&["link_url", "link", "attribute"]),
        theme.syntax.get("attribute")
    );
    assert_eq!(
        style(&["comment_doc", "comment"]),
        theme.syntax.get("comment")
    );
    // Quoted text never had a style of its own.
    assert_eq!(style(&["quote"]), None);
}

#[test]
fn a_theme_can_set_one_markup_class_and_inherit_the_rest() {
    let dir = TempDir::new().expect("temp dir");
    write(
        &dir,
        "new.toml",
        "name = \"New\"
extends = \"Vireo Dark\"
[syntax]
heading = { color = \"#00ff00\", bold = true }
link = \"#ff00ff\"
",
    );
    let mut registry = ThemeRegistry::with_builtins();
    assert!(registry.load_dir(dir.path()).is_empty());
    let dark = registry.get("Vireo Dark").expect("built-in");
    let new = registry.get("New").expect("loaded");

    let heading = new.syntax_style(&["heading", "keyword"]).expect("styled");
    assert_eq!(heading.color, Some(Color::rgb(0, 255, 0)));
    assert!(heading.bold && !heading.italic);
    // A link falls back to a plain color; the address takes it from the theme it extends.
    assert_eq!(
        new.syntax_style(&["link", "function"])
            .map(|style| style.color),
        Some(Some(Color::rgb(255, 0, 255)))
    );
    assert_eq!(new.syntax["link_url"], dark.syntax["link_url"]);
    assert_eq!(new.syntax["keyword"], dark.syntax["keyword"]);
}

/// `color` laid over `under`, as the editor paints a translucent tint.
fn over(color: Color, under: Color) -> Color {
    let alpha = f64::from(color.a) / 255.0;
    let mix = |top: u8, bottom: u8| {
        let value = f64::from(top) * alpha + f64::from(bottom) * (1.0 - alpha);
        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let channel = value.round() as u8;
        channel
    };
    Color::rgb(
        mix(color.r, under.r),
        mix(color.g, under.g),
        mix(color.b, under.b),
    )
}

#[test]
fn builtin_merge_tints_are_muted_and_keep_code_readable() {
    let registry = ThemeRegistry::with_builtins();
    for name in registry.names() {
        let theme = registry.get(name).expect("listed");
        let merge = theme.merge.expect("built-ins define the merge colors");
        let ground = theme.colors.editor_background;
        for (tint, what) in [
            (merge.current, "current"),
            (merge.current_header, "current header"),
            (merge.incoming, "incoming"),
            (merge.incoming_header, "incoming header"),
            (merge.ancestor, "ancestor"),
            (merge.ancestor_header, "ancestor header"),
        ] {
            assert!(tint.a < 0xa0, "{name}: the {what} tint is not muted");
            let ratio = contrast(theme.colors.editor_foreground, over(tint, ground));
            assert!(
                ratio >= 4.5,
                "{name}: text on the {what} tint is {ratio:.2}"
            );
        }
        // The marks on the scrollbar are opaque, and tell the sides apart.
        assert_eq!(merge.current_edge.a, 255);
        assert_eq!(merge.incoming_edge.a, 255);
        assert_ne!(merge.current_edge, merge.incoming_edge);
        for edge in [merge.current_edge, merge.incoming_edge] {
            assert!(
                contrast(edge, ground) >= 3.0,
                "{name}: {edge:?} is too faint"
            );
        }
    }
}

#[test]
fn a_theme_without_merge_colors_tints_its_own() {
    let text = DARK_SOURCE
        .split("[merge]")
        .next()
        .expect("the merge colors follow the other tables");
    let theme = Theme::from_toml(text).expect("a theme from before merge colors");
    assert!(theme.merge.is_none());
    let merge = theme.merge_colors();
    assert_eq!(merge.current_edge, theme.colors.success);
    assert_eq!(merge.incoming_edge, theme.colors.info);
    assert_eq!(merge.current.a, 0x1f);
    assert!(merge.current_header.a > merge.current.a);
    assert_eq!(
        (merge.current.r, merge.current.g, merge.current.b),
        (
            theme.colors.success.r,
            theme.colors.success.g,
            theme.colors.success.b
        )
    );
}

#[test]
fn extending_a_theme_overrides_single_merge_colors() {
    let dir = TempDir::new().expect("temp dir");
    write(
        &dir,
        "a.toml",
        "name = \"A\"
extends = \"Vireo Dark\"
[merge]
current = \"#ff000020\"
",
    );
    let mut registry = ThemeRegistry::with_builtins();
    assert!(registry.load_dir(dir.path()).is_empty());
    let dark = registry.get("Vireo Dark").expect("built-in").merge_colors();
    let a = registry.get("A").expect("loaded").merge_colors();
    assert_eq!(a.current, Color::rgba(255, 0, 0, 0x20));
    assert_eq!(a.incoming, dark.incoming);
}

#[test]
fn builtin_graph_lanes_are_distinct_and_readable() {
    let registry = ThemeRegistry::with_builtins();
    for name in registry.names() {
        let theme = registry.get(name).expect("listed");
        let graph = theme.graph.expect("built-ins define the graph colors");
        let lanes = graph.lanes();
        for (at, lane) in lanes.iter().enumerate() {
            assert_eq!(lane.a, 255, "{name}: lane {at} is not opaque");
            assert!(
                contrast(*lane, theme.colors.editor_background) >= 2.2,
                "{name}: lane {at} is too faint"
            );
            assert!(
                !lanes[..at].contains(lane),
                "{name}: lane {at} repeats an earlier one"
            );
        }
    }
}

#[test]
fn a_theme_without_graph_colors_borrows_the_icon_hues() {
    let text = DARK_SOURCE
        .split("[graph]")
        .next()
        .expect("the graph colors follow the other tables");
    let theme = Theme::from_toml(text).expect("a theme from before the graph");
    assert!(theme.graph.is_none());
    let lanes = theme.graph_colors().lanes();
    let icons = theme.file_icon_colors();
    assert_eq!(lanes[0], icons.blue);
    assert_eq!(lanes[1], icons.green);
}

#[test]
fn extending_a_theme_overrides_single_graph_lanes() {
    let dir = TempDir::new().expect("temp dir");
    write(
        &dir,
        "a.toml",
        "name = \"A\"
extends = \"Vireo Dark\"
[graph]
lane_1 = \"#ff0000\"
",
    );
    let mut registry = ThemeRegistry::with_builtins();
    assert!(registry.load_dir(dir.path()).is_empty());
    let dark = registry.get("Vireo Dark").expect("built-in").graph_colors();
    let a = registry.get("A").expect("loaded").graph_colors();
    assert_eq!(a.lane_1, Color::rgb(255, 0, 0));
    assert_eq!(a.lane_2, dark.lane_2);
}

#[test]
fn dark_theme_is_not_pure_black() {
    let registry = ThemeRegistry::with_builtins();
    let colors = &registry.default_for(Appearance::Dark).colors;
    assert_ne!(colors.background, Color::rgb(0, 0, 0));
    assert_ne!(colors.editor_background, Color::rgb(0, 0, 0));
}

#[test]
fn syntax_accepts_shorthand_and_table() {
    let registry = ThemeRegistry::with_builtins();
    let syntax = &registry.default_for(Appearance::Dark).syntax;
    assert_eq!(syntax["keyword"].color, Some(Color::rgb(0xc3, 0x9a, 0xf0)));
    assert!(!syntax["keyword"].italic);
    assert!(syntax["comment"].italic);
}

#[test]
fn extends_merges_nested_tables_over_parent() {
    let dir = TempDir::new().expect("temp dir");
    write(
        &dir,
        "a.toml",
        "name = \"A\"\nextends = \"Vireo Dark\"\n[colors]\naccent = \"#ff0000\"\n[syntax]\nkeyword = \"#00ff00\"\n",
    );
    write(
        &dir,
        "b.toml",
        "name = \"B\"\nextends = \"A\"\n[colors]\nerror = \"#0000ff\"\n[window]\nopacity = 0.5\n",
    );
    let mut registry = ThemeRegistry::with_builtins();
    assert!(registry.load_dir(dir.path()).is_empty());

    let dark = registry.get("Vireo Dark").expect("built-in");
    let b = registry.get("B").expect("loaded");
    assert_eq!(b.colors.accent, Color::rgb(255, 0, 0));
    assert_eq!(b.colors.error, Color::rgb(0, 0, 255));
    assert_eq!(b.colors.background, dark.colors.background);
    assert_eq!(b.syntax["keyword"].color, Some(Color::rgb(0, 255, 0)));
    assert_eq!(b.syntax["string"], dark.syntax["string"]);
    assert!((b.window.opacity - 0.5).abs() < f32::EPSILON);
    assert_eq!(b.window.backdrop, dark.window.backdrop);
}

#[test]
fn extends_cycle_is_an_error() {
    let dir = TempDir::new().expect("temp dir");
    write(&dir, "a.toml", "name = \"A\"\nextends = \"B\"\n");
    write(&dir, "b.toml", "name = \"B\"\nextends = \"A\"\n");
    let errors = ThemeRegistry::with_builtins().load_dir(dir.path());
    assert_eq!(errors.len(), 2);
    let message = errors[0].to_string();
    assert!(
        message.contains("cyclic `extends`: A -> B -> A"),
        "{message}"
    );
}

#[test]
fn unknown_parent_is_an_error() {
    let dir = TempDir::new().expect("temp dir");
    write(&dir, "a.toml", "name = \"A\"\nextends = \"Nope\"\n");
    let errors = ThemeRegistry::with_builtins().load_dir(dir.path());
    assert!(matches!(errors[0].source, ThemeError::UnknownParent { .. }));
}

#[test]
fn unknown_field_reports_name_and_line() {
    let dir = TempDir::new().expect("temp dir");
    let text = DARK_SOURCE
        .replace("name = \"Vireo Dark\"", "name = \"Typo\"")
        .replace("accent = ", "acent = ");
    write(&dir, "typo.toml", &text);
    let errors = ThemeRegistry::with_builtins().load_dir(dir.path());
    let message = errors[0].source.to_string();
    assert!(message.contains("unknown field `acent`"), "{message}");
    assert!(message.contains("line 15"), "{message}");
}

#[test]
fn invalid_opacity_is_rejected() {
    let text = DARK_SOURCE
        .lines()
        .map(|line| {
            if line.starts_with("opacity =") {
                "opacity = 1.5"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert_ne!(text, DARK_SOURCE.replace("\r\n", "\n").trim_end());
    assert!(matches!(
        Theme::from_toml(&text),
        Err(ThemeError::InvalidOpacity(_))
    ));
}

#[test]
fn sizes_and_radii_outside_their_ranges_are_rejected() {
    for (was, now) in [
        ("ui_size = 13.0", "ui_size = nan"),
        ("ui_size = 13.0", "ui_size = 4000.0"),
        ("editor_size = 14.0", "editor_size = 0.0"),
        ("editor_size = 14.0", "editor_size = inf"),
        ("editor_line_height = 1.5", "editor_line_height = -1.0"),
        ("small = 4.0", "small = -2.0"),
        ("large = 10.0", "large = 1e9"),
    ] {
        let text = DARK_SOURCE.replace(was, now);
        assert_ne!(text, DARK_SOURCE, "{was}");
        assert!(
            matches!(Theme::from_toml(&text), Err(ThemeError::OutOfRange { .. })),
            "{now}"
        );
    }
    assert!(Theme::from_toml(DARK_SOURCE).is_ok());
}

#[test]
fn invalid_color_message_is_clear() {
    let text = DARK_SOURCE.replace("#1c1e24", "blue");
    let message = Theme::from_toml(&text).expect_err("bad color").to_string();
    assert!(message.contains("invalid color \"blue\""), "{message}");
}

#[test]
fn bad_file_does_not_block_good_ones() {
    let dir = TempDir::new().expect("temp dir");
    write(&dir, "bad.toml", "name = [");
    write(&dir, "noname.toml", "appearance = \"dark\"\n");
    write(
        &dir,
        "good.toml",
        "name = \"Good\"\nextends = \"Vireo Light\"\n",
    );
    write(&dir, "notes.txt", "ignored");
    let mut registry = ThemeRegistry::with_builtins();
    let errors = registry.load_dir(dir.path());
    assert_eq!(errors.len(), 2);
    assert!(errors.iter().any(|e| e.path.ends_with("bad.toml")));
    assert!(registry.get("Good").is_some());
}

#[test]
fn builtin_name_cannot_be_redefined() {
    let dir = TempDir::new().expect("temp dir");
    write(&dir, "dup.toml", "name = \"Vireo Dark\"\n");
    let errors = ThemeRegistry::with_builtins().load_dir(dir.path());
    assert!(matches!(errors[0].source, ThemeError::DuplicateName(_)));
}

#[test]
fn reloading_a_dir_replaces_its_themes() {
    let dir = TempDir::new().expect("temp dir");
    write(&dir, "a.toml", "name = \"A\"\nextends = \"Vireo Dark\"\n");
    let mut registry = ThemeRegistry::with_builtins();
    let bundled = registry.names().count();
    assert!(registry.load_dir(dir.path()).is_empty());
    fs::remove_file(dir.path().join("a.toml")).expect("file exists");
    write(&dir, "c.toml", "name = \"C\"\nextends = \"Vireo Dark\"\n");
    assert!(registry.load_dir(dir.path()).is_empty());
    assert!(registry.get("A").is_none());
    assert!(registry.get("C").is_some());
    assert_eq!(registry.names().count(), bundled + 1);
}

#[test]
fn missing_dir_is_reported() {
    let dir = TempDir::new().expect("temp dir");
    let errors = ThemeRegistry::with_builtins().load_dir(&dir.path().join("nope"));
    assert_eq!(errors.len(), 1);
}

#[test]
fn finds_theme_by_source_file() {
    let dir = TempDir::new().expect("temp dir");
    write(
        &dir,
        "mine.toml",
        "name = \"Mine\"\nextends = \"Vireo Light\"\n",
    );
    let mut registry = ThemeRegistry::with_builtins();
    assert!(registry.load_dir(dir.path()).is_empty());
    assert_eq!(
        registry.name_of(&dir.path().join("mine.toml")),
        Some("Mine")
    );
    assert_eq!(registry.name_of(&dir.path().join("other.toml")), None);
}

#[test]
fn themes_of_a_folder_are_forgotten_with_it() {
    let dir = TempDir::new().expect("temp dir");
    write(
        &dir,
        "mine.toml",
        "name = \"Mine\"
extends = \"Vireo Light\"
",
    );
    let mut registry = ThemeRegistry::with_builtins();
    assert!(registry.load_dir(dir.path()).is_empty());
    registry.remove_dir(dir.path());
    assert!(registry.get("Mine").is_none());
    assert!(registry.get("Vireo Dark").is_some());
}

#[test]
fn example_extension_theme_loads() {
    let dir = PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"),
    )
    .join("../../examples/extensions/dusk-theme/themes");
    let mut registry = ThemeRegistry::with_builtins();
    let errors = registry.load_dir(&dir);
    assert!(errors.is_empty(), "{errors:?}");
    let dusk = registry.get("Dusk").expect("loaded");
    assert_eq!(dusk.appearance, Appearance::Dark);
}

#[test]
fn example_light_theme_loads() {
    let dir = PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"),
    )
    .join("../../examples/extensions/harbor-light/themes");
    let mut registry = ThemeRegistry::with_builtins();
    let errors = registry.load_dir(&dir);
    assert!(errors.is_empty(), "{errors:?}");
    let harbor = registry.get("Harbor").expect("loaded");
    assert_eq!(harbor.appearance, Appearance::Light);
}

#[test]
fn a_disabled_theme_leaves_the_list_and_comes_back() {
    let mut registry = ThemeRegistry::with_builtins();
    let bundled = registry.names().count();
    registry.set_disabled(&["GitHub Dark", "GitHub Light"]);
    assert_eq!(registry.names().count(), bundled - 2);
    assert!(registry.names().all(|name| !name.starts_with("GitHub")));
    assert!(registry.get("GitHub Dark").is_none());
    assert!(registry.get("Vireo Dark").is_some());
    registry.set_disabled(&[]);
    assert_eq!(registry.names().count(), bundled);
    assert!(registry.get("GitHub Dark").is_some());
}

#[test]
fn the_defaults_cannot_be_disabled() {
    let mut registry = ThemeRegistry::with_builtins();
    let bundled = registry.names().count();
    registry.set_disabled(&["Vireo Dark", "Vireo Light", "GitHub Light"]);
    assert_eq!(registry.names().count(), bundled - 1);
    assert!(registry.get("GitHub Light").is_none());
    assert!(registry.get("GitHub Dark").is_some());
    assert_eq!(registry.default_for(Appearance::Dark).name, "Vireo Dark");
    assert_eq!(registry.default_for(Appearance::Light).name, "Vireo Light");
    assert!(registry.get("Vireo Dark").is_some());
}

#[test]
fn a_theme_can_extend_one_that_is_disabled() {
    let dir = TempDir::new().expect("temp dir");
    write(
        &dir,
        "mine.toml",
        "name = \"Mine\"
extends = \"GitHub Dark\"
",
    );
    let mut registry = ThemeRegistry::with_builtins();
    registry.set_disabled(&["GitHub Dark"]);
    let errors = registry.load_dir(dir.path());
    assert!(errors.is_empty(), "{errors:?}");
    assert!(registry.get("Mine").is_some());
    assert!(registry.get("GitHub Dark").is_none());
}

#[test]
fn a_disabled_name_cannot_be_taken_by_a_theme_of_the_user() {
    let dir = TempDir::new().expect("temp dir");
    write(
        &dir,
        "copy.toml",
        &DARK_SOURCE.replace("name = \"Vireo Dark\"", "name = \"GitHub Dark\""),
    );
    let mut registry = ThemeRegistry::with_builtins();
    registry.set_disabled(&["GitHub Dark"]);
    let errors = registry.load_dir(dir.path());
    assert_eq!(errors.len(), 1);
    assert!(matches!(errors[0].source, ThemeError::DuplicateName(_)));
}

#[test]
fn a_theme_that_was_left_out_is_replaced_by_the_default_for_the_appearance() {
    let mut registry = ThemeRegistry::with_builtins();
    assert!(
        registry
            .replacement_for("GitHub Dark", Appearance::Dark)
            .is_none()
    );
    registry.set_disabled(&["GitHub Dark"]);
    assert_eq!(
        registry
            .replacement_for("GitHub Dark", Appearance::Dark)
            .map(|theme| theme.name.as_str()),
        Some("Vireo Dark")
    );
    assert_eq!(
        registry
            .replacement_for("GitHub Dark", Appearance::Light)
            .map(|theme| theme.name.as_str()),
        Some("Vireo Light")
    );
    // A theme that is not there at all is replaced as well.
    assert!(registry.replacement_for("Gone", Appearance::Dark).is_some());
    // What is still listed stays.
    assert!(
        registry
            .replacement_for("GitHub Light", Appearance::Dark)
            .is_none()
    );
}
