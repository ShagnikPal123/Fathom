//! Key names -> macOS virtual key codes (ANSI layout; values are Apple's public kVK_* constants
//! from Carbon HIToolbox/Events.h). Pure data, so it is unit-tested on any host.
//! The idea of a name table follows OpenDive's KeyMap (MIT); the table is written fresh.

pub const MASK_SHIFT: u64 = 0x0002_0000;
pub const MASK_CONTROL: u64 = 0x0004_0000;
pub const MASK_ALT: u64 = 0x0008_0000;
pub const MASK_COMMAND: u64 = 0x0010_0000;
pub const MASK_FN: u64 = 0x0080_0000;

/// (virtual key code, CGEventFlags bit) for a modifier name.
pub fn modifier(name: &str) -> Option<(u16, u64)> {
    Some(match name.to_ascii_lowercase().as_str() {
        "cmd" | "command" | "meta" | "super" => (0x37, MASK_COMMAND),
        "shift" => (0x38, MASK_SHIFT),
        "alt" | "option" | "opt" => (0x3A, MASK_ALT),
        "ctrl" | "control" => (0x3B, MASK_CONTROL),
        "fn" => (0x3F, MASK_FN),
        _ => return None,
    })
}

pub fn key_code(name: &str) -> Option<u16> {
    let n = name.to_ascii_lowercase();
    Some(match n.as_str() {
        "a" => 0x00,
        "s" => 0x01,
        "d" => 0x02,
        "f" => 0x03,
        "h" => 0x04,
        "g" => 0x05,
        "z" => 0x06,
        "x" => 0x07,
        "c" => 0x08,
        "v" => 0x09,
        "b" => 0x0B,
        "q" => 0x0C,
        "w" => 0x0D,
        "e" => 0x0E,
        "r" => 0x0F,
        "y" => 0x10,
        "t" => 0x11,
        "1" => 0x12,
        "2" => 0x13,
        "3" => 0x14,
        "4" => 0x15,
        "6" => 0x16,
        "5" => 0x17,
        "=" => 0x18,
        "9" => 0x19,
        "7" => 0x1A,
        "-" => 0x1B,
        "8" => 0x1C,
        "0" => 0x1D,
        "]" => 0x1E,
        "o" => 0x1F,
        "u" => 0x20,
        "[" => 0x21,
        "i" => 0x22,
        "p" => 0x23,
        "l" => 0x25,
        "j" => 0x26,
        "'" => 0x27,
        "k" => 0x28,
        ";" => 0x29,
        "\\" => 0x2A,
        "," => 0x2B,
        "/" => 0x2C,
        "n" => 0x2D,
        "m" => 0x2E,
        "." => 0x2F,
        "`" => 0x32,
        "return" | "enter" => 0x24,
        "tab" => 0x30,
        "space" => 0x31,
        "delete" | "backspace" => 0x33,
        "escape" | "esc" => 0x35,
        "forwarddelete" => 0x75,
        "home" => 0x73,
        "end" => 0x77,
        "pageup" => 0x74,
        "pagedown" => 0x79,
        "left" | "arrowleft" => 0x7B,
        "right" | "arrowright" => 0x7C,
        "down" | "arrowdown" => 0x7D,
        "up" | "arrowup" => 0x7E,
        "f1" => 0x7A,
        "f2" => 0x78,
        "f3" => 0x63,
        "f4" => 0x76,
        "f5" => 0x60,
        "f6" => 0x61,
        "f7" => 0x62,
        "f8" => 0x64,
        "f9" => 0x65,
        "f10" => 0x6D,
        "f11" => 0x67,
        "f12" => 0x6F,
        _ => return None,
    })
}

/// Split a chord like ["cmd","shift","4"] into (modifier flags, modifier keys, main key).
pub fn parse_chord(chord: &[String]) -> Result<(u64, Vec<u16>, u16), String> {
    let mut flags = 0u64;
    let mut mods = Vec::new();
    let mut main = None;
    for part in chord {
        if let Some((code, flag)) = modifier(part) {
            flags |= flag;
            mods.push(code);
        } else if let Some(code) = key_code(part) {
            if main.replace(code).is_some() {
                return Err(format!("chord has more than one non-modifier key: {part}"));
            }
        } else {
            return Err(format!("unknown key name: {part}"));
        }
    }
    main.map(|m| (flags, mods, m))
        .ok_or_else(|| "chord has no main key".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn c(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }
    #[test]
    fn cmd_shift_4() {
        let (f, m, k) = parse_chord(&c(&["cmd", "shift", "4"])).unwrap();
        assert_eq!(f, MASK_COMMAND | MASK_SHIFT);
        assert_eq!(m, vec![0x37, 0x38]);
        assert_eq!(k, 0x15);
    }
    #[test]
    fn errors() {
        assert!(parse_chord(&c(&["cmd"])).is_err());
        assert!(parse_chord(&c(&["a", "b"])).is_err());
        assert!(parse_chord(&c(&["nope"])).is_err());
    }
}
