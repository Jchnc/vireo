//! The accent of a window: one quiet color that tells a window from the others at a glance.
//!
//! A folder says which in its `.vireo/settings.json` as `workbench.accent_color`, so the color
//! is shared with the folder: a color written there, `auto`, which derives one from the
//! repository's remote or the folder's name, or nothing. Whatever is written, the color is
//! tuned to the theme it is drawn on: its hue is kept, and its saturation and lightness are
//! brought into the narrow band in which an accent reads well on that theme, so that a custom
//! color and the palette's sit together and none of them glares or fades away.

use std::path::Path;

use vireo_palette_tools::Rng;
use vireo_theme::Appearance;
use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::gpui::{App, Hsla, Rgba, hsla};

use crate::settings::layers::{self, Origin};

/// The saturation of the palette's colors and of the derived ones, in thousandths.
const SATURATION: u16 = 620;
/// The least and the most saturated a color written by hand is let to be, unless it is grey, in
/// thousandths.
const SATURATION_RANGE: (u16, u16) = (400, 800);
/// A color less saturated than this is a grey, which stays one.
const GREY: f32 = 0.08;
/// The hues there are, in tenths of a degree: a full turn of the color wheel.
const TURN: u16 = 3600;
/// How light the accent is drawn on a dark theme and on a light one.
const LIGHTNESS: (f32, f32) = (0.64, 0.46);
/// The setting's text for the color that follows the repository or the folder.
pub(crate) const AUTO: &str = "auto";
/// The key of the setting in the settings files.
pub(crate) const SETTING: &str = "workbench.accent_color";

/// Whether the theme in use is a dark one, which the accent is lighter on.
pub(crate) fn is_dark(cx: &App) -> bool {
    cx.vireo_theme().appearance == Appearance::Dark
}

/// A color of the palette: a name and a hue, at the saturation they all share.
pub(crate) struct Swatch {
    /// What the picker calls it.
    pub name: &'static str,
    /// Its place on the color wheel, in degrees.
    hue: u16,
}

/// The colors offered, around the wheel. They share their saturation and lightness, which is
/// what makes them sit together, and skip the hues that turn muddy at it.
pub(crate) const PALETTE: [Swatch; 10] = [
    Swatch {
        name: "Coral",
        hue: 8,
    },
    Swatch {
        name: "Amber",
        hue: 38,
    },
    Swatch {
        name: "Lime",
        hue: 84,
    },
    Swatch {
        name: "Green",
        hue: 142,
    },
    Swatch {
        name: "Teal",
        hue: 174,
    },
    Swatch {
        name: "Sky",
        hue: 200,
    },
    Swatch {
        name: "Blue",
        hue: 220,
    },
    Swatch {
        name: "Indigo",
        hue: 250,
    },
    Swatch {
        name: "Violet",
        hue: 276,
    },
    Swatch {
        name: "Pink",
        hue: 328,
    },
];

impl Swatch {
    /// The color of the swatch.
    pub fn accent(&self) -> Accent {
        Accent {
            hue: self.hue * 10,
            saturation: SATURATION,
        }
    }
}

/// A color of the accent, as a hue and how vivid it is. How light it is follows the theme.
///
/// Both are whole numbers, so that colors compare exactly and a color written down and read
/// back is the same one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Accent {
    /// Tenths of a degree on the color wheel, below [`TURN`].
    hue: u16,
    /// Thousandths: 0 is grey, 1000 is as vivid as a color gets.
    saturation: u16,
}

impl Accent {
    /// The color at `hue` degrees and `saturation`, from 0 to 1.
    fn new(hue: f32, saturation: f32) -> Self {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "both are rounded within the ranges of their types"
        )]
        let (hue, saturation) = (
            (hue.rem_euclid(360.0) * 10.0).round() as u16 % TURN,
            (saturation.clamp(0.0, 1.0) * 1000.0).round() as u16,
        );
        Self { hue, saturation }
    }

    /// The color a hex code such as `#5b8def` names: `#rgb` and `#rrggbb`, with or without the
    /// `#`. Its saturation is held to what an accent can bear.
    pub fn from_hex(text: &str) -> Option<Self> {
        let digits = text.trim().trim_start_matches('#');
        if !digits.is_ascii() || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let channels: Vec<f32> = match digits.len() {
            3 => digits
                .chars()
                .map(|digit| u8::from_str_radix(&format!("{digit}{digit}"), 16))
                .map(|channel| channel.map(f32::from))
                .collect::<Result<_, _>>()
                .ok()?,
            6 => (0..3)
                .map(|at| u8::from_str_radix(&digits[at * 2..at * 2 + 2], 16).map(f32::from))
                .collect::<Result<_, _>>()
                .ok()?,
            _ => return None,
        };
        let color = Hsla::from(Rgba {
            r: channels[0] / 255.0,
            g: channels[1] / 255.0,
            b: channels[2] / 255.0,
            a: 1.0,
        });
        let color = Self::new(color.h * 360.0, color.s);
        let saturation = if f32::from(color.saturation) < GREY * 1000.0 {
            0
        } else {
            color
                .saturation
                .clamp(SATURATION_RANGE.0, SATURATION_RANGE.1)
        };
        Some(Self {
            saturation,
            ..color
        })
    }

    /// A color at `tenths` of a degree, as vivid as the palette's.
    fn of_tenths(tenths: u16) -> Self {
        Self {
            hue: tenths % TURN,
            saturation: SATURATION,
        }
    }

    /// The color a name stands for: the same for the same name, and spread over the whole
    /// wheel for different ones. Case does not matter.
    pub fn derived(name: &str) -> Self {
        // FNV-1a: small, and the same on every machine, which a color that is shared must be.
        let hash = name
            .to_lowercase()
            .bytes()
            .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
            });
        let tenths = u16::try_from(hash % u64::from(TURN)).unwrap_or_default();
        Self::of_tenths(tenths)
    }

    /// A color of the palette's saturation at a hue picked by chance.
    pub fn random(rng: &mut dyn Rng) -> Self {
        let mut bytes = [0; 2];
        rng.fill(&mut bytes);
        Self::of_tenths(u16::from_le_bytes(bytes) % TURN)
    }

    /// The color as it is drawn on a dark theme or on a light one.
    pub fn color(self, dark: bool) -> Hsla {
        let lightness = if dark { LIGHTNESS.0 } else { LIGHTNESS.1 };
        hsla(
            f32::from(self.hue) / f32::from(TURN),
            f32::from(self.saturation) / 1000.0,
            lightness,
            1.0,
        )
    }

    /// The hex code of the color as it is drawn on a dark theme, which is what the settings
    /// file keeps.
    pub fn hex(self) -> String {
        let [red, green, blue] = rgb8(self.color(true));
        format!("#{red:02x}{green:02x}{blue:02x}")
    }
}

/// The red, green and blue of `color` as bytes, which is how the system takes a color.
pub(crate) fn rgb8(color: Hsla) -> [u8; 3] {
    let color = Rgba::from(color);
    let channel = |value: f32| {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a channel is within 0 to 1, so the product is within 0 to 255"
        )]
        let byte = (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        byte
    };
    [channel(color.r), channel(color.g), channel(color.b)]
}

/// What `workbench.accent_color` says.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Setting {
    /// No accent: empty, or text that is no color.
    Off,
    /// A color derived from the repository's remote or the folder's name.
    Auto,
    /// This color.
    Fixed(Accent),
}

impl Setting {
    /// Reads the text of the setting.
    pub fn parse(text: &str) -> Self {
        let text = text.trim();
        if text.eq_ignore_ascii_case(AUTO) {
            Self::Auto
        } else {
            Accent::from_hex(text).map_or(Self::Off, Self::Fixed)
        }
    }

    /// The accent it comes to, for a folder that `seed` tells the seed of when it is asked for:
    /// only `auto` does, so a folder's remote is not read for nothing.
    pub fn resolve(self, seed: impl FnOnce() -> Option<String>) -> Option<Accent> {
        match self {
            Self::Off => None,
            Self::Auto => seed().map(|seed| Accent::derived(&seed)),
            Self::Fixed(accent) => Some(accent),
        }
    }
}

/// What a folder's derived color follows: the repository's remote when it has one, so that every
/// clone of a repository wears the same color, else the folder's name. The remote is boiled down
/// to `host/owner/name`, so that `https://` and `git@` addresses of one repository agree.
pub(crate) fn seed_of(remote: Option<&str>, folder_name: &str) -> String {
    let Some(remote) = remote.map(str::trim).filter(|remote| !remote.is_empty()) else {
        return folder_name.to_owned();
    };
    // `scheme://host/path` ends its host at a slash, `user@host:path` at a colon.
    let (address, split): (_, &[char]) = match remote.split_once("://") {
        Some((_, rest)) => (rest, &['/']),
        None => (remote, &[':', '/']),
    };
    let (authority, path) = address
        .split_once(split)
        .map_or((address, ""), |(authority, path)| (authority, path));
    // Credentials and the port are no part of which repository it is.
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = host.split(':').next().unwrap_or(host);
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    format!("{host}/{path}").to_lowercase()
}

/// What the derived color of the folder `root` follows, see [`seed_of`]: its remote, read from
/// the repository's configuration, else its name.
pub(crate) fn folder_seed(root: &Path) -> String {
    let name = root.file_name().map_or_else(
        || root.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    seed_of(vireo_git::remote_url(root).as_deref(), &name)
}

/// The accent the folder `root` has: what its own settings file says, else `fallback`, which is
/// what the user's settings say. For lists of folders that are not open, such as the recent ones.
pub(crate) fn of_folder(root: &Path, fallback: &str) -> Option<Accent> {
    let own = std::fs::read_to_string(layers::folder_settings_path(root))
        .ok()
        .and_then(|text| {
            let analysis = layers::analyze(&text, Origin::Folder);
            let value = analysis.layer.get(SETTING)?;
            value.as_str().map(str::to_owned)
        });
    Setting::parse(own.as_deref().unwrap_or(fallback)).resolve(|| Some(folder_seed(root)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A source of bytes that counts up, for a color that is not left to chance.
    struct Counting(u8);

    impl Rng for Counting {
        fn fill(&mut self, bytes: &mut [u8]) {
            for byte in bytes {
                *byte = self.0;
                self.0 = self.0.wrapping_add(37);
            }
        }
    }

    /// The hue of `accent` in degrees.
    fn hue_of(accent: Accent) -> f32 {
        f32::from(accent.hue) / 10.0
    }

    #[test]
    fn a_hex_code_is_read_with_or_without_its_hash() {
        let blue = Accent::from_hex("#3b82f6").expect("a color");
        assert_eq!(Accent::from_hex("3B82F6"), Some(blue));
        assert_eq!(Accent::from_hex("  #3b82f6 "), Some(blue));
        assert!((hue_of(blue) - 217.0).abs() < 1.0, "{}", hue_of(blue));
    }

    #[test]
    fn a_short_code_stands_for_its_long_one() {
        assert_eq!(Accent::from_hex("#f60"), Accent::from_hex("#ff6600"));
    }

    #[test]
    fn what_is_no_color_is_not_read() {
        for text in [
            "",
            "#",
            "#12",
            "#12345",
            "#1234567",
            "#gg0000",
            "blue",
            "#é1é1é1",
        ] {
            assert_eq!(Accent::from_hex(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_color_written_by_hand_is_held_to_what_an_accent_can_bear() {
        // Fully saturated and dull colors come into the band, with their hue.
        let loud = Accent::from_hex("#ff0000").expect("a color");
        assert_eq!(loud.saturation, SATURATION_RANGE.1);
        let dull = Accent::from_hex("#7a5f5f").expect("a color");
        assert_eq!(dull.saturation, SATURATION_RANGE.0);
        // A grey stays one instead of turning red.
        let grey = Accent::from_hex("#888888").expect("a color");
        assert_eq!(grey.saturation, 0);
    }

    #[test]
    fn the_color_is_lighter_on_a_dark_theme_than_on_a_light_one() {
        for swatch in &PALETTE {
            let accent = swatch.accent();
            let (dark, light) = (accent.color(true), accent.color(false));
            assert!(dark.l > light.l, "{}", swatch.name);
            assert!((dark.h - light.h).abs() < 1e-6, "{}", swatch.name);
            assert!((dark.l - LIGHTNESS.0).abs() < 1e-6);
            assert!((light.l - LIGHTNESS.1).abs() < 1e-6);
        }
    }

    #[test]
    fn the_palette_has_ten_distinct_named_colors_around_the_wheel() {
        let names: std::collections::BTreeSet<_> =
            PALETTE.iter().map(|swatch| swatch.name).collect();
        assert_eq!(names.len(), 10);
        let hexes: std::collections::BTreeSet<_> =
            PALETTE.iter().map(|swatch| swatch.accent().hex()).collect();
        assert_eq!(hexes.len(), 10);
        // No two hues are close enough to be mistaken for one another.
        for pair in PALETTE.windows(2) {
            assert!(pair[1].hue - pair[0].hue >= 20, "{}", pair[1].name);
        }
    }

    #[test]
    fn a_hex_code_written_down_is_read_back_as_the_same_color() {
        for swatch in &PALETTE {
            let written = swatch.accent().hex();
            let read = Accent::from_hex(&written).expect("a color");
            assert!(
                (hue_of(read) - f32::from(swatch.hue)).abs() < 1.0,
                "{}",
                swatch.name
            );
            assert!(read.saturation.abs_diff(SATURATION) < 20, "{}", swatch.name);
            assert_eq!(read.hex(), written, "{}", swatch.name);
        }
    }

    #[test]
    fn a_name_always_derives_the_same_color_whatever_its_case() {
        assert_eq!(Accent::derived("Vireo"), Accent::derived("vireo"));
        assert_ne!(Accent::derived("vireo"), Accent::derived("other"));
        let hue = hue_of(Accent::derived("vireo"));
        assert!((0.0..360.0).contains(&hue));
    }

    #[test]
    fn derived_colors_spread_over_the_wheel() {
        let hues: Vec<f32> = (0..40)
            .map(|n| hue_of(Accent::derived(&format!("project-{n}"))))
            .collect();
        for quarter in 0..4_i16 {
            let low = f32::from(quarter) * 90.0;
            assert!(
                hues.iter().any(|hue| (low..low + 90.0).contains(hue)),
                "nothing in {low}..{}",
                low + 90.0
            );
        }
    }

    #[test]
    fn a_random_color_has_the_palettes_saturation_and_follows_the_source() {
        let first = Accent::random(&mut Counting(3));
        let second = Accent::random(&mut Counting(3));
        assert_eq!(first, second);
        assert_ne!(first, Accent::random(&mut Counting(4)));
        assert_eq!(first.saturation, SATURATION);
        assert!(first.hue < TURN);
        assert!(Accent::from_hex(&first.hex()).is_some());
    }

    #[test]
    fn the_setting_is_a_color_auto_or_nothing() {
        assert_eq!(Setting::parse(""), Setting::Off);
        assert_eq!(Setting::parse("  "), Setting::Off);
        assert_eq!(Setting::parse("sky"), Setting::Off);
        assert_eq!(Setting::parse("auto"), Setting::Auto);
        assert_eq!(Setting::parse(" Auto "), Setting::Auto);
        assert_eq!(
            Setting::parse("#3b82f6"),
            Setting::Fixed(Accent::from_hex("#3b82f6").expect("a color"))
        );
    }

    #[test]
    fn the_setting_resolves_by_what_it_says() {
        let seed = || Some("vireo".to_owned());
        assert_eq!(Setting::Off.resolve(seed), None);
        assert_eq!(Setting::Auto.resolve(seed), Some(Accent::derived("vireo")));
        assert_eq!(Setting::Auto.resolve(|| None), None);
        let fixed = Accent::from_hex("#3b82f6").expect("a color");
        assert_eq!(Setting::Fixed(fixed).resolve(seed), Some(fixed));
        // Only `auto` asks for the seed.
        assert_eq!(
            Setting::Fixed(fixed).resolve(|| unreachable!("not asked")),
            Some(fixed)
        );
    }

    #[test]
    fn clones_of_a_repository_agree_on_the_seed_whichever_address_they_use() {
        let seeds = [
            "https://github.com/Team/App.git",
            "https://user:token@github.com/team/app",
            "git@github.com:team/app.git",
            "ssh://git@github.com:22/team/app.git/",
            "GitHub.com/team/app",
        ]
        .map(|remote| seed_of(Some(remote), "elsewhere"));
        for seed in &seeds {
            assert_eq!(seed, "github.com/team/app");
        }
    }

    #[test]
    fn without_a_remote_the_folders_name_is_the_seed() {
        assert_eq!(seed_of(None, "vireo"), "vireo");
        assert_eq!(seed_of(Some("  "), "vireo"), "vireo");
    }

    #[test]
    fn a_folder_has_the_color_its_own_settings_file_gives_it() {
        let root = tempfile::tempdir().expect("a directory");
        let folder = root.path().join("shop");
        std::fs::create_dir_all(folder.join(".vireo")).expect("created");
        // No file: the user's setting is what there is.
        assert_eq!(of_folder(&folder, ""), None);
        assert_eq!(of_folder(&folder, "#3b82f6"), Accent::from_hex("#3b82f6"));
        // The folder's own, written nested or dotted, wins over it.
        let file = layers::folder_settings_path(&folder);
        std::fs::write(
            &file,
            "{ \"workbench\": { \"accent_color\": \"#ff6600\" } }",
        )
        .expect("written");
        assert_eq!(of_folder(&folder, "#3b82f6"), Accent::from_hex("#ff6600"));
        std::fs::write(
            &file,
            "// mine
{ \"workbench.accent_color\": \"#ff6600\", }",
        )
        .expect("written");
        assert_eq!(of_folder(&folder, ""), Accent::from_hex("#ff6600"));
        // A file that says nothing of it leaves the user's setting.
        std::fs::write(&file, "{ \"editor\": { \"tab_size\": 2 } }").expect("written");
        assert_eq!(of_folder(&folder, "#3b82f6"), Accent::from_hex("#3b82f6"));
    }

    #[test]
    fn auto_follows_the_remote_of_a_clone_and_else_the_folders_name() {
        let root = tempfile::tempdir().expect("a directory");
        let (first, second) = (root.path().join("first"), root.path().join("second"));
        for folder in [&first, &second] {
            std::fs::create_dir_all(folder.join(".git")).expect("created");
        }
        assert_eq!(folder_seed(&first), "first");
        let config = |url: &str| {
            format!(
                "[remote \"origin\"]
	url = {url}
"
            )
        };
        std::fs::write(
            first.join(".git/config"),
            config("https://github.com/Team/App.git"),
        )
        .expect("written");
        std::fs::write(
            second.join(".git/config"),
            config("git@github.com:team/app"),
        )
        .expect("written");
        assert_eq!(folder_seed(&first), "github.com/team/app");
        assert_eq!(of_folder(&first, "auto"), of_folder(&second, "auto"));
        assert!(of_folder(&first, "auto").is_some());
    }
}
