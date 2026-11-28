//! How wide words are.
//!
//! The box of a text and the room a label has are as wide as the words in them, so a width is
//! asked for wherever a box is worked out: to pick, to put a handle on, to tie an arrow to. None
//! of that has a window to ask, so the font the interface is set in is installed once, with
//! [`use_font`], and words are measured by its advances, which are what their outlines are set by
//! as well. Until a font is installed, and for a letter it has no glyph for, a letter is taken to
//! be as wide as the interface's letters are on average.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use ttf_parser::Face;

/// How wide a letter the font has no glyph for is taken to be, in letter heights.
pub(super) const MISSING: f32 = 0.5;
/// How wide a letter is taken to be while there is no font to measure, in letter heights: a
/// little over half as wide as tall, as the letters of the interface's font are.
const ESTIMATE: f32 = 0.58;

/// The font words are measured by, and the advances of its letters so far, in letter heights.
struct Installed {
    file: Arc<[u8]>,
    advances: Mutex<HashMap<char, f32>>,
}

static FONT: RwLock<Option<Installed>> = RwLock::new(None);

/// Measures words by the font in `file`, a TrueType or OpenType file, from now on; by an estimate
/// when there is none or it cannot be read. Installing the font that is already installed costs
/// a look, so it may be done as often as it is handy.
pub fn use_font(file: Option<&Arc<[u8]>>) {
    let file = file.filter(|file| Face::parse(file, 0).is_ok());
    let same = |installed: &Option<Installed>| match (installed, file) {
        (Some(installed), Some(file)) => Arc::ptr_eq(&installed.file, file),
        (None, None) => true,
        _ => false,
    };
    if FONT.read().is_ok_and(|installed| same(&installed)) {
        return;
    }
    if let Ok(mut installed) = FONT.write() {
        *installed = file.map(|file| Installed {
            file: Arc::clone(file),
            advances: Mutex::default(),
        });
    }
}

impl Installed {
    /// How wide `words` are at `size`.
    fn width(&self, words: &str, size: f32) -> f32 {
        let Ok(mut advances) = self.advances.lock() else {
            return estimate(words, size);
        };
        // The file is read for a letter that has not been measured yet, and then only once.
        let mut face: Option<Option<Face<'_>>> = None;
        let mut reach = 0.0;
        for ch in words.chars() {
            reach += *advances.entry(ch).or_insert_with(|| {
                face.get_or_insert_with(|| Face::parse(&self.file, 0).ok())
                    .as_ref()
                    .map_or(MISSING, |face| advance(face, ch))
            });
        }
        reach * size
    }
}

/// How wide the letter `ch` is in `face`, in letter heights.
pub(super) fn advance(face: &Face<'_>, ch: char) -> f32 {
    face.glyph_index(ch)
        .and_then(|glyph| face.glyph_hor_advance(glyph))
        .map_or(MISSING, |units| {
            f32::from(units) / f32::from(face.units_per_em())
        })
}

fn estimate(words: &str, size: f32) -> f32 {
    #[allow(clippy::cast_precision_loss)]
    let letters = words.chars().count() as f32;
    letters * size * ESTIMATE
}

/// How wide `words` are when set in letters `size` high, by the font that is installed.
pub fn width_of(words: &str, size: f32) -> f32 {
    match FONT.read() {
        Ok(installed) => installed
            .as_ref()
            .map_or_else(|| estimate(words, size), |font| font.width(words, size)),
        Err(_) => estimate(words, size),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A font that is on the machine, when one is: the tests that need glyphs are skipped
    /// without it.
    pub(in crate::drawing) fn system_font() -> Option<Vec<u8>> {
        let windows = std::env::var_os("WINDIR").map(std::path::PathBuf::from);
        let places = windows
            .map(|dir| dir.join("Fonts/segoeui.ttf"))
            .into_iter()
            .chain([
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf".into(),
                "/System/Library/Fonts/Supplemental/Arial.ttf".into(),
            ]);
        places
            .into_iter()
            .find_map(|place| std::fs::read(place).ok())
    }

    #[test]
    fn words_are_measured_by_the_advances_of_their_letters() {
        let Some(bytes) = system_font() else {
            return;
        };
        let face = Face::parse(&bytes, 0).expect("a font");
        let file: Arc<[u8]> = Arc::from(bytes.as_slice());
        let installed = Installed {
            file,
            advances: Mutex::default(),
        };
        let wide = installed.width("WWWW", 20.0);
        let narrow = installed.width("iiii", 20.0);
        assert!(wide > narrow * 2.0, "{wide} {narrow}");
        let by_hand = 4.0 * advance(&face, 'W') * 20.0;
        assert!((wide - by_hand).abs() < 1e-3);
        // A second time is read from what was measured.
        assert!((installed.width("WWWW", 20.0) - wide).abs() < f32::EPSILON);
        assert!((installed.width("", 20.0)).abs() < f32::EPSILON);
    }

    #[test]
    fn without_a_font_a_letter_is_a_little_over_half_as_wide_as_it_is_tall() {
        assert!((estimate("abcd", 10.0) - 23.2).abs() < 1e-3);
        assert!(estimate("", 10.0).abs() < f32::EPSILON);
    }
}
