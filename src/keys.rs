//! Translating key presses into the bytes a terminal application expects.
//!
//! Kept free of any window or terminal state so it can be tested directly.

/// Modifiers held while a key or a mouse button was pressed.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Mods {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
    /// Command on a Mac, the Windows key elsewhere.
    pub command: bool,
}

/// A key press, whichever windowing layer it came from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key<'a> {
    Named(NamedKey),
    /// The text the key stands for, before Ctrl or Alt change it.
    Character(&'a str),
    /// Any other key that may still type something, such as a dead key.
    Other,
}

/// The keys that send something other than text.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[rustfmt::skip]
pub enum NamedKey {
    Enter, Backspace, Tab, Escape, Space,
    ArrowUp, ArrowDown, ArrowRight, ArrowLeft,
    Home, End, Insert, Delete, PageUp, PageDown,
    F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12,
    /// A key with no bytes of its own: Shift, a volume key.
    Silent,
}

#[cfg(feature = "app")]
impl From<winit::keyboard::ModifiersState> for Mods {
    fn from(m: winit::keyboard::ModifiersState) -> Self {
        Mods { shift: m.shift_key(), alt: m.alt_key(), ctrl: m.control_key(), command: m.super_key() }
    }
}

#[cfg(feature = "app")]
impl<'a> From<&'a winit::keyboard::Key> for Key<'a> {
    fn from(key: &'a winit::keyboard::Key) -> Self {
        use winit::keyboard::{Key as Pressed, NamedKey as Name};
        macro_rules! same {
            ($name:expr, $($key:ident)*) => {
                match $name { $(Name::$key => NamedKey::$key,)* _ => NamedKey::Silent }
            };
        }
        match key {
            Pressed::Named(name) => Key::Named(same!(name,
                Enter Backspace Tab Escape Space ArrowUp ArrowDown ArrowRight ArrowLeft
                Home End Insert Delete PageUp PageDown F1 F2 F3 F4 F5 F6 F7 F8 F9 F10 F11 F12)),
            Pressed::Character(text) => Key::Character(text),
            _ => Key::Other,
        }
    }
}

/// Terminal state that changes how a key is encoded.
#[derive(Clone, Copy, Default)]
pub struct KeyContext {
    /// DECCKM: arrows send SS3 (`ESC O A`) instead of CSI (`ESC [ A`).
    pub app_cursor: bool,
    /// Kitty keyboard protocol flags. Bit 0 ("disambiguate escape codes") is
    /// the one that changes encoding here.
    pub kitty_flags: u8,
}

/// Kitty's modifier bitmask: shift 1, alt 2, ctrl 4, super 8, reported as
/// `1 + mask` so an unmodified key is `1`.
fn kitty_mods(mods: Mods) -> u8 {
    1 + (mods.shift as u8)
        + 2 * (mods.alt as u8)
        + 4 * (mods.ctrl as u8)
        + 8 * (mods.command as u8)
}

/// `CSI <codepoint> [; <mods>] u`
fn csi_u(codepoint: u32, mods: Mods) -> Vec<u8> {
    match kitty_mods(mods) {
        1 => format!("\x1b[{codepoint}u").into_bytes(),
        m => format!("\x1b[{codepoint};{m}u").into_bytes(),
    }
}

/// Encode a key press. `text` is the text the OS keyboard layout produced,
/// which is what carries Arabic (and every other non-ASCII layout) through.
pub fn encode<'a>(
    key: impl Into<Key<'a>>,
    text: Option<&str>,
    mods: impl Into<Mods>,
    ctx: KeyContext,
) -> Option<Vec<u8>> {
    let (key, mods) = (key.into(), mods.into());
    let Mods { shift, alt, ctrl, command } = mods;

    // Kitty keyboard, "disambiguate escape codes". Without it a terminal cannot
    // tell Esc from Alt+something, or Ctrl+I from Tab, because both collapse to
    // the same byte. Editors ask for this so those keys can be bound apart.
    if ctx.kitty_flags & 1 != 0 {
        match key {
            Key::Named(NamedKey::Escape) => return Some(csi_u(27, mods)),
            Key::Named(NamedKey::Enter) if mods != Mods::default() => {
                return Some(csi_u(13, mods))
            }
            Key::Named(NamedKey::Tab) if ctrl || alt || command => {
                return Some(csi_u(9, mods))
            }
            Key::Named(NamedKey::Backspace) if mods != Mods::default() => {
                return Some(csi_u(127, mods))
            }
            Key::Character(sc) => {
                // Ctrl+letter and any super-modified key are ambiguous or
                // unrepresentable in the legacy encoding.
                if ctrl || command {
                    if let Some(c) = sc.chars().next() {
                        // Report the base (unshifted) key, lowercased, as kitty
                        // specifies; the shift state travels in the modifiers.
                        let base = c.to_lowercase().next().unwrap_or(c);
                        return Some(csi_u(base as u32, mods));
                    }
                }
            }
            _ => {}
        }
    }

    // xterm's modifier parameter: 1 + shift + 2*alt + 4*ctrl.
    let modifier = 1 + (shift as u8) + 2 * (alt as u8) + 4 * (ctrl as u8);
    // F1..F4 are SS3-introduced regardless of cursor-key mode, unlike the
    // arrows and Home/End, which switch between CSI and SS3 with DECCKM.
    let ss3 = |last: char| -> Vec<u8> {
        match modifier {
            1 => format!("\x1bO{last}").into_bytes(),
            m => format!("\x1b[1;{m}{last}").into_bytes(),
        }
    };
    let csi = |last: char, num: Option<u8>| -> Vec<u8> {
        match (num, modifier) {
            (Some(n), 1) => format!("\x1b[{n}~").into_bytes(),
            (Some(n), m) => format!("\x1b[{n};{m}~").into_bytes(),
            (None, 1) => {
                let intro = if ctx.app_cursor { 'O' } else { '[' };
                format!("\x1b{intro}{last}").into_bytes()
            }
            (None, m) => format!("\x1b[1;{m}{last}").into_bytes(),
        }
    };

    let out = match key {
        Key::Named(n) => match n {
            NamedKey::Enter => b"\r".to_vec(),
            NamedKey::Backspace => {
                if ctrl {
                    b"\x08".to_vec()
                } else {
                    b"\x7f".to_vec()
                }
            }
            NamedKey::Tab => {
                if shift {
                    b"\x1b[Z".to_vec()
                } else {
                    b"\t".to_vec()
                }
            }
            NamedKey::Escape => b"\x1b".to_vec(),
            NamedKey::Space => if ctrl { vec![0] } else { b" ".to_vec() },
            NamedKey::ArrowUp => csi('A', None),
            NamedKey::ArrowDown => csi('B', None),
            NamedKey::ArrowRight => csi('C', None),
            NamedKey::ArrowLeft => csi('D', None),
            NamedKey::Home => csi('H', None),
            NamedKey::End => csi('F', None),
            NamedKey::Insert => csi(' ', Some(2)),
            NamedKey::Delete => csi(' ', Some(3)),
            NamedKey::PageUp => csi(' ', Some(5)),
            NamedKey::PageDown => csi(' ', Some(6)),
            NamedKey::F1 => ss3('P'),
            NamedKey::F2 => ss3('Q'),
            NamedKey::F3 => ss3('R'),
            NamedKey::F4 => ss3('S'),
            NamedKey::F5 => csi(' ', Some(15)),
            NamedKey::F6 => csi(' ', Some(17)),
            NamedKey::F7 => csi(' ', Some(18)),
            NamedKey::F8 => csi(' ', Some(19)),
            NamedKey::F9 => csi(' ', Some(20)),
            NamedKey::F10 => csi(' ', Some(21)),
            NamedKey::F11 => csi(' ', Some(23)),
            NamedKey::F12 => csi(' ', Some(24)),
            NamedKey::Silent => return None,
        },
        Key::Character(s) => {
            if ctrl {
                // Ctrl + letter collapses to the matching C0 control code.
                let c = s.chars().next()?;
                let b = match c {
                    'a'..='z' => (c as u8) - b'a' + 1,
                    'A'..='Z' => (c as u8) - b'A' + 1,
                    // The rest as xterm has them, with the digits VT220s used
                    // for the ones a keyboard may not reach.
                    ' ' | '@' | '2' => 0,
                    '[' | '3' => 27,
                    '\\' | '4' => 28,
                    ']' | '5' => 29,
                    '^' | '6' => 30,
                    '_' | '/' | '7' => 31,
                    '?' | '8' => 127,
                    _ => return None,
                };
                vec![b]
            } else {
                // The ordinary path: send whatever the keyboard layout produced
                // as UTF-8. Arabic needs no special case — it arrives here like
                // any other text.
                text.unwrap_or(s).as_bytes().to_vec()
            }
        }
        Key::Other => match text {
            Some(t) if !t.is_empty() => t.as_bytes().to_vec(),
            _ => return None,
        },
    };

    // Alt acts as Meta: prefix with ESC. Named keys already carry the modifier
    // in their CSI parameter, so they are left alone.
    if alt && (!matches!(key, Key::Named(_))
        || matches!(key, Key::Named(NamedKey::Backspace | NamedKey::Enter | NamedKey::Space))) {
        let mut v = Vec::with_capacity(out.len() + 1);
        v.push(0x1b);
        v.extend_from_slice(&out);
        return Some(v);
    }
    Some(out)
}
