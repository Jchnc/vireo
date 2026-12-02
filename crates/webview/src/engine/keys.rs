//! Keys, named as the keymap names them and as the systems number them.
//!
//! A web view that takes the keyboard sees every key first, so on the systems where it is a window
//! it hands the system's idea of a key to these functions, and a chord that the interface binds is
//! sent to the interface instead of the page. Each system has its own numbers for keys; the names
//! they come out as are the same. Where the page is drawn by the interface, as it is under GTK, the
//! way goes the other way: the keymap's name for a key becomes what GTK calls it.

#[cfg(any(target_os = "macos", test))]
use super::Chord;

/// The name of a function key, `f1` to `f24`, from its place in the series.
#[cfg(any(target_os = "macos", test))]
fn function(number: u32) -> Option<String> {
    (1..=24).contains(&number).then(|| format!("f{number}"))
}

/// The symbol that GDK calls a key by, from the name the keymap has for it and the text it types,
/// which is what a page is handed when the key is pressed. `None` for a key that has neither a
/// name nor a character, such as a dead key.
#[cfg(any(target_os = "linux", test))]
pub(super) fn keyval_of(key: &str, text: Option<&str>, shift: bool) -> Option<u32> {
    let named = match key {
        "backspace" => Some(0xff08),
        "tab" if shift => Some(0xfe20),
        "tab" => Some(0xff09),
        "enter" => Some(0xff0d),
        "escape" => Some(0xff1b),
        "space" => Some(0x20),
        "pageup" => Some(0xff55),
        "pagedown" => Some(0xff56),
        "end" => Some(0xff57),
        "home" => Some(0xff50),
        "left" => Some(0xff51),
        "up" => Some(0xff52),
        "right" => Some(0xff53),
        "down" => Some(0xff54),
        "insert" => Some(0xff63),
        "delete" => Some(0xffff),
        _ => None,
    };
    if let Some(named) = named {
        return Some(named);
    }
    if let Some(number) = key
        .strip_prefix('f')
        .and_then(|digits| digits.parse::<u32>().ok())
        && (1..=24).contains(&number)
    {
        return Some(0xffbd + number);
    }
    // What the key types is what GDK calls it; the key's own name stands for it when it types
    // nothing, as it does with Ctrl held.
    let typed = text.filter(|text| !text.is_empty()).unwrap_or(key);
    let mut characters = typed.chars();
    let character = characters.next().filter(|_| characters.next().is_none())?;
    let character = if shift {
        character.to_ascii_uppercase()
    } else {
        character
    };
    character_keyval(character)
}

/// The symbol of a character: Latin-1 keeps its own numbers, and the rest of Unicode has numbers
/// that start at `0x0100_0000`. Control characters are no symbols.
#[cfg(any(target_os = "linux", test))]
pub(super) fn character_keyval(character: char) -> Option<u32> {
    match u32::from(character) {
        code @ (0x20..=0x7e | 0xa0..=0xff) => Some(code),
        code if code >= 0x100 => Some(0x0100_0000 + code),
        _ => None,
    }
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

    #[test]
    fn named_keys_are_the_symbols_gtk_calls_them() {
        let symbol = |key, text| keyval_of(key, text, false);
        assert_eq!(symbol("enter", Some("\n")), Some(0xff0d));
        assert_eq!(symbol("backspace", None), Some(0xff08));
        assert_eq!(symbol("space", Some(" ")), Some(0x20));
        assert_eq!(symbol("pagedown", None), Some(0xff56));
        assert_eq!(symbol("f1", None), Some(0xffbe));
        assert_eq!(symbol("f12", None), Some(0xffc9));
        assert_eq!(symbol("f24", None), Some(0xffd5));
        assert_eq!(symbol("f25", None), None);
        // Shift+Tab is a key of its own to GDK.
        assert_eq!(keyval_of("tab", None, true), Some(0xfe20));
        assert_eq!(keyval_of("tab", None, false), Some(0xff09));
    }

    #[test]
    fn what_a_key_types_is_what_gtk_calls_it() {
        assert_eq!(keyval_of("a", Some("a"), false), Some(u32::from('a')));
        assert_eq!(keyval_of("a", Some("A"), true), Some(u32::from('A')));
        // With Ctrl held the key types nothing, and its own name stands for it.
        assert_eq!(keyval_of("c", None, false), Some(u32::from('c')));
        assert_eq!(keyval_of("c", None, true), Some(u32::from('C')));
        assert_eq!(keyval_of("1", Some("!"), true), Some(u32::from('!')));
        assert_eq!(keyval_of("e", Some("é"), false), Some(0xe9));
        assert_eq!(keyval_of("a", Some("你"), false), Some(0x0100_4f60));
        assert_eq!(keyval_of("a", Some("🙂"), false), Some(0x0101_f642));
    }

    #[test]
    fn keys_that_type_nothing_and_have_no_name_have_no_symbol() {
        assert_eq!(keyval_of("shift", None, false), None);
        assert_eq!(keyval_of("capslock", None, false), None);
        assert_eq!(keyval_of("a", Some("ab"), false), None);
        assert_eq!(keyval_of("a", Some("\u{7}"), false), None);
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
