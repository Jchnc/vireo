/// A key the shell understands. Printable input is [`Key::Char`]; the UI maps
/// its own key events onto this enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A printable character, already shifted (`A`, not `a` + shift).
    Char(char),
    /// Enter / Return.
    Enter,
    /// Backspace.
    Backspace,
    /// Tab.
    Tab,
    /// Escape.
    Escape,
    /// Cursor up.
    Up,
    /// Cursor down.
    Down,
    /// Cursor left.
    Left,
    /// Cursor right.
    Right,
    /// Home.
    Home,
    /// End.
    End,
    /// Page up.
    PageUp,
    /// Page down.
    PageDown,
    /// Insert.
    Insert,
    /// Delete.
    Delete,
    /// Function key `F1` to `F12`; other numbers encode to nothing.
    F(u8),
}

/// Modifier keys held with a [`Key`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    /// Control.
    pub ctrl: bool,
    /// Alt / Option.
    pub alt: bool,
    /// Shift.
    pub shift: bool,
}

/// The terminal modes that change how keys are encoded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyMode {
    /// Application cursor keys (DECCKM): unmodified arrows, Home and End send
    /// `ESC O x` instead of `ESC [ x`. Full-screen programs such as `vim` and
    /// `less` switch this on.
    pub application_cursor: bool,
}

const ESC: u8 = 0x1b;

/// Bytes to send to the shell for a key press, or `None` when the combination
/// has no encoding (the UI can then treat it as its own shortcut).
///
/// Follows xterm: Alt prefixes the sequence with ESC, Ctrl turns letters into
/// control codes, and modified cursor and function keys carry the xterm
/// modifier parameter (`ESC [ 1 ; 5 D` for Ctrl+Left).
pub fn encode_key(key: Key, mods: Modifiers, key_mode: KeyMode) -> Option<Vec<u8>> {
    match key {
        Key::Char(c) => encode_char(c, mods),
        Key::Enter => Some(alt_prefixed(mods, if mods.ctrl { b"\n" } else { b"\r" })),
        Key::Backspace => Some(alt_prefixed(
            mods,
            if mods.ctrl { &[0x08] } else { &[0x7f] },
        )),
        Key::Tab => encode_tab(mods),
        Key::Escape => Some(alt_prefixed(mods, &[ESC])),
        Key::Up => Some(cursor_key(b'A', mods, key_mode)),
        Key::Down => Some(cursor_key(b'B', mods, key_mode)),
        Key::Right => Some(cursor_key(b'C', mods, key_mode)),
        Key::Left => Some(cursor_key(b'D', mods, key_mode)),
        Key::Home => Some(cursor_key(b'H', mods, key_mode)),
        Key::End => Some(cursor_key(b'F', mods, key_mode)),
        Key::Insert => Some(tilde_key(2, mods)),
        Key::Delete => Some(tilde_key(3, mods)),
        Key::PageUp => Some(tilde_key(5, mods)),
        Key::PageDown => Some(tilde_key(6, mods)),
        Key::F(number) => function_key(number, mods),
    }
}

fn encode_char(c: char, mods: Modifiers) -> Option<Vec<u8>> {
    if mods.ctrl {
        return control_code(c).map(|code| alt_prefixed(mods, &[code]));
    }
    let mut buffer = [0; 4];
    Some(alt_prefixed(mods, c.encode_utf8(&mut buffer).as_bytes()))
}

/// The C0 code for Ctrl+`c`, following the classic terminal mapping.
fn control_code(c: char) -> Option<u8> {
    let byte = u8::try_from(c).ok()?;
    match byte {
        b'a'..=b'z' | b'A'..=b'Z' => Some(byte & 0x1f),
        b' ' | b'@' | b'2' => Some(0x00),
        b'[' => Some(ESC),
        b'\\' => Some(0x1c),
        b']' => Some(0x1d),
        b'^' => Some(0x1e),
        b'_' | b'/' => Some(0x1f),
        b'?' => Some(0x7f),
        _ => None,
    }
}

fn encode_tab(mods: Modifiers) -> Option<Vec<u8>> {
    if mods.shift {
        return Some(alt_prefixed(mods, b"\x1b[Z"));
    }
    // Ctrl+Tab has no legacy encoding; leave it to the UI (tab switching).
    (!mods.ctrl).then(|| alt_prefixed(mods, b"\t"))
}

fn alt_prefixed(mods: Modifiers, bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 1);
    if mods.alt {
        out.push(ESC);
    }
    out.extend_from_slice(bytes);
    out
}

/// xterm's modifier parameter: 1 plus shift (1), alt (2) and ctrl (4).
fn modifier_param(mods: Modifiers) -> u8 {
    1 + u8::from(mods.shift) + 2 * u8::from(mods.alt) + 4 * u8::from(mods.ctrl)
}

fn is_modified(mods: Modifiers) -> bool {
    mods.ctrl || mods.alt || mods.shift
}

/// Arrows, Home and End: `ESC [ x`, `ESC O x` in application mode, or
/// `ESC [ 1 ; m x` with modifiers (which win over application mode, as in xterm).
fn cursor_key(final_byte: u8, mods: Modifiers, key_mode: KeyMode) -> Vec<u8> {
    if is_modified(mods) {
        format!("\x1b[1;{}{}", modifier_param(mods), char::from(final_byte)).into_bytes()
    } else if key_mode.application_cursor {
        vec![ESC, b'O', final_byte]
    } else {
        vec![ESC, b'[', final_byte]
    }
}

/// `Insert`, `Delete`, `PageUp`, `PageDown` and `F5` and up: `ESC [ n ~` with an
/// optional modifier parameter.
fn tilde_key(code: u8, mods: Modifiers) -> Vec<u8> {
    if is_modified(mods) {
        format!("\x1b[{code};{}~", modifier_param(mods)).into_bytes()
    } else {
        format!("\x1b[{code}~").into_bytes()
    }
}

fn function_key(number: u8, mods: Modifiers) -> Option<Vec<u8>> {
    match number {
        1..=4 => {
            let final_byte = b"PQRS"[usize::from(number - 1)];
            Some(if is_modified(mods) {
                format!("\x1b[1;{}{}", modifier_param(mods), char::from(final_byte)).into_bytes()
            } else {
                vec![ESC, b'O', final_byte]
            })
        }
        5..=12 => {
            const CODES: [u8; 8] = [15, 17, 18, 19, 20, 21, 23, 24];
            Some(tilde_key(CODES[usize::from(number - 5)], mods))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers {
        ctrl: false,
        alt: false,
        shift: false,
    };
    const CTRL: Modifiers = Modifiers { ctrl: true, ..NONE };
    const ALT: Modifiers = Modifiers { alt: true, ..NONE };
    const SHIFT: Modifiers = Modifiers {
        shift: true,
        ..NONE
    };
    const CTRL_SHIFT: Modifiers = Modifiers {
        ctrl: true,
        shift: true,
        ..NONE
    };
    const CTRL_ALT: Modifiers = Modifiers {
        ctrl: true,
        alt: true,
        ..NONE
    };
    const ALL: Modifiers = Modifiers {
        ctrl: true,
        alt: true,
        shift: true,
    };
    const NORMAL: KeyMode = KeyMode {
        application_cursor: false,
    };
    const APP: KeyMode = KeyMode {
        application_cursor: true,
    };

    fn encode(key: Key, mods: Modifiers) -> Option<Vec<u8>> {
        encode_key(key, mods, NORMAL)
    }

    fn assert_encodes(key: Key, mods: Modifiers, expected: &[u8]) {
        assert_eq!(
            encode(key, mods).as_deref(),
            Some(expected),
            "{key:?} with {mods:?} should encode as {expected:?}"
        );
    }

    #[test]
    fn printable_characters_are_utf8() {
        assert_encodes(Key::Char('a'), NONE, b"a");
        assert_encodes(Key::Char('A'), SHIFT, b"A");
        assert_encodes(Key::Char('é'), NONE, "é".as_bytes());
        assert_encodes(Key::Char('日'), NONE, "日".as_bytes());
    }

    #[test]
    fn alt_prefixes_characters_with_escape() {
        assert_encodes(Key::Char('b'), ALT, b"\x1bb");
        assert_encodes(Key::Char('é'), ALT, "\u{1b}é".as_bytes());
    }

    #[test]
    fn ctrl_letters_become_control_codes() {
        assert_encodes(Key::Char('a'), CTRL, &[0x01]);
        assert_encodes(Key::Char('c'), CTRL, &[0x03]);
        assert_encodes(Key::Char('d'), CTRL, &[0x04]);
        assert_encodes(Key::Char('z'), CTRL, &[0x1a]);
        assert_encodes(Key::Char('C'), CTRL_SHIFT, &[0x03]);
    }

    #[test]
    fn ctrl_punctuation_follows_the_classic_table() {
        assert_encodes(Key::Char(' '), CTRL, &[0x00]);
        assert_encodes(Key::Char('@'), CTRL, &[0x00]);
        assert_encodes(Key::Char('['), CTRL, &[0x1b]);
        assert_encodes(Key::Char('\\'), CTRL, &[0x1c]);
        assert_encodes(Key::Char(']'), CTRL, &[0x1d]);
        assert_encodes(Key::Char('^'), CTRL, &[0x1e]);
        assert_encodes(Key::Char('_'), CTRL, &[0x1f]);
        assert_encodes(Key::Char('/'), CTRL, &[0x1f]);
        assert_encodes(Key::Char('?'), CTRL, &[0x7f]);
    }

    #[test]
    fn ctrl_with_unmapped_characters_has_no_encoding() {
        assert_eq!(encode(Key::Char('1'), CTRL), None);
        assert_eq!(encode(Key::Char(','), CTRL), None);
        assert_eq!(encode(Key::Char('日'), CTRL), None);
    }

    #[test]
    fn ctrl_alt_letter_is_escape_then_control_code() {
        assert_encodes(Key::Char('a'), CTRL_ALT, &[0x1b, 0x01]);
    }

    #[test]
    fn enter_backspace_tab_escape() {
        assert_encodes(Key::Enter, NONE, b"\r");
        assert_encodes(Key::Enter, SHIFT, b"\r");
        assert_encodes(Key::Enter, ALT, b"\x1b\r");
        assert_encodes(Key::Enter, CTRL, b"\n");
        assert_encodes(Key::Backspace, NONE, &[0x7f]);
        assert_encodes(Key::Backspace, CTRL, &[0x08]);
        assert_encodes(Key::Backspace, ALT, &[0x1b, 0x7f]);
        assert_encodes(Key::Tab, NONE, b"\t");
        assert_encodes(Key::Tab, ALT, b"\x1b\t");
        assert_encodes(Key::Escape, NONE, &[0x1b]);
        assert_encodes(Key::Escape, ALT, &[0x1b, 0x1b]);
    }

    #[test]
    fn shift_tab_is_csi_z() {
        assert_encodes(Key::Tab, SHIFT, b"\x1b[Z");
        assert_encodes(
            Key::Tab,
            Modifiers {
                alt: true,
                shift: true,
                ctrl: false,
            },
            b"\x1b\x1b[Z",
        );
    }

    #[test]
    fn ctrl_tab_is_left_to_the_ui() {
        assert_eq!(encode(Key::Tab, CTRL), None);
        assert_eq!(encode(Key::Tab, CTRL_SHIFT), Some(b"\x1b[Z".to_vec()));
    }

    #[test]
    fn plain_cursor_keys() {
        assert_encodes(Key::Up, NONE, b"\x1b[A");
        assert_encodes(Key::Down, NONE, b"\x1b[B");
        assert_encodes(Key::Right, NONE, b"\x1b[C");
        assert_encodes(Key::Left, NONE, b"\x1b[D");
        assert_encodes(Key::Home, NONE, b"\x1b[H");
        assert_encodes(Key::End, NONE, b"\x1b[F");
    }

    #[test]
    fn application_cursor_mode_uses_ss3() {
        let app = |key| encode_key(key, NONE, APP);
        assert_eq!(app(Key::Up), Some(b"\x1bOA".to_vec()));
        assert_eq!(app(Key::Down), Some(b"\x1bOB".to_vec()));
        assert_eq!(app(Key::Right), Some(b"\x1bOC".to_vec()));
        assert_eq!(app(Key::Left), Some(b"\x1bOD".to_vec()));
        assert_eq!(app(Key::Home), Some(b"\x1bOH".to_vec()));
        assert_eq!(app(Key::End), Some(b"\x1bOF".to_vec()));
        // Editing keys and function keys ignore the mode.
        assert_eq!(app(Key::Delete), Some(b"\x1b[3~".to_vec()));
        assert_eq!(app(Key::F(5)), Some(b"\x1b[15~".to_vec()));
    }

    #[test]
    fn modified_cursor_keys_carry_the_xterm_parameter() {
        assert_encodes(Key::Left, CTRL, b"\x1b[1;5D");
        assert_encodes(Key::Right, CTRL, b"\x1b[1;5C");
        assert_encodes(Key::Up, SHIFT, b"\x1b[1;2A");
        assert_encodes(Key::Down, ALT, b"\x1b[1;3B");
        assert_encodes(Key::Left, CTRL_SHIFT, b"\x1b[1;6D");
        assert_encodes(Key::Left, CTRL_ALT, b"\x1b[1;7D");
        assert_encodes(Key::Left, ALL, b"\x1b[1;8D");
        assert_encodes(Key::Home, CTRL, b"\x1b[1;5H");
        assert_encodes(Key::End, SHIFT, b"\x1b[1;2F");
    }

    #[test]
    fn modifiers_win_over_application_cursor_mode() {
        assert_eq!(
            encode_key(Key::Left, CTRL, APP),
            Some(b"\x1b[1;5D".to_vec())
        );
    }

    #[test]
    fn editing_keys() {
        assert_encodes(Key::Insert, NONE, b"\x1b[2~");
        assert_encodes(Key::Delete, NONE, b"\x1b[3~");
        assert_encodes(Key::PageUp, NONE, b"\x1b[5~");
        assert_encodes(Key::PageDown, NONE, b"\x1b[6~");
        assert_encodes(Key::Delete, CTRL, b"\x1b[3;5~");
        assert_encodes(Key::PageUp, SHIFT, b"\x1b[5;2~");
        assert_encodes(Key::PageDown, ALT, b"\x1b[6;3~");
    }

    #[test]
    fn function_keys() {
        let expected: [(&[u8], u8); 12] = [
            (b"\x1bOP", 1),
            (b"\x1bOQ", 2),
            (b"\x1bOR", 3),
            (b"\x1bOS", 4),
            (b"\x1b[15~", 5),
            (b"\x1b[17~", 6),
            (b"\x1b[18~", 7),
            (b"\x1b[19~", 8),
            (b"\x1b[20~", 9),
            (b"\x1b[21~", 10),
            (b"\x1b[23~", 11),
            (b"\x1b[24~", 12),
        ];
        for (bytes, number) in expected {
            assert_encodes(Key::F(number), NONE, bytes);
        }
    }

    #[test]
    fn modified_function_keys() {
        assert_encodes(Key::F(1), CTRL, b"\x1b[1;5P");
        assert_encodes(Key::F(4), SHIFT, b"\x1b[1;2S");
        assert_encodes(Key::F(5), CTRL, b"\x1b[15;5~");
        assert_encodes(Key::F(12), ALT, b"\x1b[24;3~");
        assert_encodes(Key::F(9), ALL, b"\x1b[20;8~");
    }

    #[test]
    fn function_keys_out_of_range_have_no_encoding() {
        assert_eq!(encode(Key::F(0), NONE), None);
        assert_eq!(encode(Key::F(13), NONE), None);
    }
}
