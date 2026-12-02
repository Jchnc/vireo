//! The keys a page may not keep from the interface, named as the keymap names them.
//!
//! A web view that takes the keyboard sees every key first, so it hands the system's idea of a key
//! to these functions, and a chord that the interface binds is sent to it instead of the page.
//! Each system has its own numbers for keys; the names they come out as are the same.

use super::Chord;

/// The name of a function key, `f1` to `f24`, from its place in the series.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn function(number: u32) -> Option<String> {
    (1..=24).contains(&number).then(|| format!("f{number}"))
}

/// The key a symbol typed with Shift stands for on the keyboard it is the shifted form of, so that
/// Ctrl+Shift+= is the chord of `=` whatever the layout makes of it. The pairs are those of the US
/// layout, which is the one the keymap is written for.
#[cfg(any(target_os = "linux", test))]
fn unshifted(symbol: char) -> Option<char> {
    Some(match symbol {
        '!' => '1',
        '@' => '2',
        '#' => '3',
        '$' => '4',
        '%' => '5',
        '^' => '6',
        '&' => '7',
        '*' => '8',
        '(' => '9',
        ')' => '0',
        '_' => '-',
        '+' => '=',
        '{' => '[',
        '}' => ']',
        '|' => '\\',
        ':' => ';',
        '"' => '\'',
        '<' => ',',
        '>' => '.',
        '?' => '/',
        '~' => '`',
        _ => return None,
    })
}

/// The chord of a key press under GTK: `keyval` is the symbol the key made, `state` the modifiers
/// held, as GDK has them (Shift is 1, Control 4, Alt 8). `None` for keys that are only modifiers or
/// have no name in the keymap.
#[cfg(any(target_os = "linux", test))]
pub(super) fn chord_of_keyval(keyval: u32, state: u32) -> Option<Chord> {
    const SHIFT: u32 = 1;
    const CONTROL: u32 = 1 << 2;
    const ALT: u32 = 1 << 3;
    let shift = state & SHIFT != 0;
    let key = match keyval {
        0xff08 => "backspace".to_owned(),
        // Shift+Tab is a key of its own to GDK.
        0xff09 | 0xfe20 => "tab".to_owned(),
        0xff0d | 0xff8d => "enter".to_owned(),
        0xff1b => "escape".to_owned(),
        0x20 => "space".to_owned(),
        0xff55 => "pageup".to_owned(),
        0xff56 => "pagedown".to_owned(),
        0xff57 => "end".to_owned(),
        0xff50 => "home".to_owned(),
        0xff51 => "left".to_owned(),
        0xff52 => "up".to_owned(),
        0xff53 => "right".to_owned(),
        0xff54 => "down".to_owned(),
        0xff63 => "insert".to_owned(),
        0xffff => "delete".to_owned(),
        0xffbe..=0xffd5 => function(keyval - 0xffbd)?,
        symbol => {
            let character = char::from_u32(symbol)?;
            let character = if shift {
                unshifted(character).unwrap_or(character)
            } else {
                character
            };
            match character {
                '0'..='9' | ';' | '=' | ',' | '-' | '.' | '/' | '`' | '[' | '\\' | ']' | '\'' => {
                    character.to_string()
                }
                'a'..='z' => character.to_string(),
                'A'..='Z' => character.to_ascii_lowercase().to_string(),
                _ => return None,
            }
        }
    };
    Some(Chord {
        key,
        ctrl: state & CONTROL != 0,
        alt: state & ALT != 0,
        shift,
    })
}

/// The chord of a key press on a Mac: `code` is the key's own number, which does not change with
/// the layout or the modifiers, and `flags` the modifiers, as `NSEventModifierFlags` has them.
/// `None` for keys that are only modifiers or have no name in the keymap.
#[cfg(any(target_os = "macos", test))]
pub(super) fn chord_of_mac_key(code: u16, flags: usize) -> Option<Chord> {
    let key = match code {
        0x00 => "a",
        0x01 => "s",
        0x02 => "d",
        0x03 => "f",
        0x04 => "h",
        0x05 => "g",
        0x06 => "z",
        0x07 => "x",
        0x08 => "c",
        0x09 => "v",
        0x0b => "b",
        0x0c => "q",
        0x0d => "w",
        0x0e => "e",
        0x0f => "r",
        0x10 => "y",
        0x11 => "t",
        0x12 => "1",
        0x13 => "2",
        0x14 => "3",
        0x15 => "4",
        0x16 => "6",
        0x17 => "5",
        0x18 => "=",
        0x19 => "9",
        0x1a => "7",
        0x1b => "-",
        0x1c => "8",
        0x1d => "0",
        0x1e => "]",
        0x1f => "o",
        0x20 => "u",
        0x21 => "[",
        0x22 => "i",
        0x23 => "p",
        0x24 | 0x4c => "enter",
        0x25 => "l",
        0x26 => "j",
        0x27 => "'",
        0x28 => "k",
        0x29 => ";",
        0x2a => "\\",
        0x2b => ",",
        0x2c => "/",
        0x2d => "n",
        0x2e => "m",
        0x2f => ".",
        0x30 => "tab",
        0x31 => "space",
        0x32 => "`",
        0x33 => "backspace",
        0x35 => "escape",
        0x72 => "insert",
        0x73 => "home",
        0x74 => "pageup",
        0x75 => "delete",
        0x77 => "end",
        0x79 => "pagedown",
        0x7b => "left",
        0x7c => "right",
        0x7d => "down",
        0x7e => "up",
        _ => return mac_function_key(code).map(|key| chord_with(key, flags)),
    };
    Some(chord_with(key.to_owned(), flags))
}

/// A function key of a Mac, by the number of the key.
#[cfg(any(target_os = "macos", test))]
fn mac_function_key(code: u16) -> Option<String> {
    function(match code {
        0x7a => 1,
        0x78 => 2,
        0x63 => 3,
        0x76 => 4,
        0x60 => 5,
        0x61 => 6,
        0x62 => 7,
        0x64 => 8,
        0x65 => 9,
        0x6d => 10,
        0x67 => 11,
        0x6f => 12,
        0x69 => 13,
        0x6b => 14,
        0x71 => 15,
        0x6a => 16,
        0x40 => 17,
        0x4f => 18,
        0x50 => 19,
        0x5a => 20,
        _ => return None,
    })
}

#[cfg(any(target_os = "macos", test))]
fn chord_with(key: String, flags: usize) -> Chord {
    const SHIFT: usize = 1 << 17;
    const CONTROL: usize = 1 << 18;
    const OPTION: usize = 1 << 19;
    Chord {
        key,
        ctrl: flags & CONTROL != 0,
        alt: flags & OPTION != 0,
        shift: flags & SHIFT != 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIFT: u32 = 1;
    const CONTROL: u32 = 4;
    const ALT: u32 = 8;

    #[test]
    fn gtk_keys_are_named_as_the_keymap_names_them() {
        let chord = |keyval, state| chord_of_keyval(keyval, state).expect("a named key");
        assert_eq!(chord(u32::from('l'), CONTROL).key, "l");
        assert!(chord(u32::from('l'), CONTROL).ctrl);
        // With Shift held GTK reports the capital.
        assert_eq!(chord(u32::from('P'), CONTROL | SHIFT).key, "p");
        assert!(chord(u32::from('P'), CONTROL | SHIFT).shift);
        assert_eq!(chord(0xffbe, 0).key, "f1");
        assert_eq!(chord(0xffc2, 0).key, "f5");
        assert_eq!(chord(0xffd5, 0).key, "f24");
        assert_eq!(chord(u32::from('5'), CONTROL).key, "5");
        assert_eq!(chord(u32::from('`'), CONTROL).key, "`");
        assert_eq!(chord(0xff09, CONTROL).key, "tab");
        let back = chord(0xfe20, CONTROL | SHIFT);
        assert_eq!((back.key.as_str(), back.shift), ("tab", true));
        assert!(chord(0xff1b, ALT).alt);
        // The symbol Shift makes is the key it is made on.
        assert_eq!(chord(u32::from('+'), CONTROL | SHIFT).key, "=");
        assert_eq!(chord(u32::from('_'), CONTROL | SHIFT).key, "-");
    }

    #[test]
    fn gtk_keys_that_are_not_in_the_keymap_are_not_chords() {
        // Control_L, Shift_R, a letter of another alphabet, and a dead key.
        for keyval in [0xffe3, 0xffe2, 0x6e5, 0xfe50, 0xffd6] {
            assert_eq!(chord_of_keyval(keyval, CONTROL), None, "{keyval:#x}");
        }
        assert_eq!(chord_of_keyval(0x0011_0000, 0), None);
    }

    #[test]
    fn mac_keys_are_named_as_the_keymap_names_them() {
        let control = 1 << 18;
        let option = 1 << 19;
        let shift = 1 << 17;
        let chord = |code, flags| chord_of_mac_key(code, flags).expect("a named key");
        assert_eq!(chord(0x25, control).key, "l");
        assert!(chord(0x25, control).ctrl);
        assert_eq!(chord(0x0d, control).key, "w");
        assert_eq!(chord(0x60, 0).key, "f5");
        assert_eq!(chord(0x7a, 0).key, "f1");
        assert_eq!(chord(0x6f, 0).key, "f12");
        assert_eq!(chord(0x17, control).key, "5");
        assert_eq!(chord(0x32, control).key, "`");
        let back = chord(0x30, control | shift);
        assert_eq!(
            (back.key.as_str(), back.ctrl, back.shift),
            ("tab", true, true)
        );
        assert!(chord(0x7b, option).alt);
        assert_eq!(chord(0x33, 0).key, "backspace");
        // Shift on its own, and a key the keymap has no name for.
        assert_eq!(chord_of_mac_key(0x38, shift), None);
        assert_eq!(chord_of_mac_key(0x3b, control), None);
    }

    #[test]
    fn every_letter_and_digit_of_a_mac_keyboard_is_a_key() {
        let names: std::collections::HashSet<String> = (0..=0x7f_u16)
            .filter_map(|code| chord_of_mac_key(code, 0))
            .map(|chord| chord.key)
            .collect();
        for key in "abcdefghijklmnopqrstuvwxyz0123456789".chars() {
            assert!(names.contains(&key.to_string()), "{key}");
        }
    }
}
