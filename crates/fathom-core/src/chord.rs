//! Key chord parsing: "ctrl+shift+s", "enter", "alt+f4". No OS code.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// Lowercase key name: a letter, digit, "enter", "f5", ...
    pub key: String,
}

impl Chord {
    pub fn has_modifiers(&self) -> bool {
        self.ctrl || self.alt || self.shift || self.win
    }
}

pub fn parse_chord(s: &str) -> Result<Chord, String> {
    let mut c = Chord {
        ctrl: false,
        alt: false,
        shift: false,
        win: false,
        key: String::new(),
    };
    // "ctrl++" means ctrl and the plus key.
    let parts: Vec<String> = if let Some(head) = s.strip_suffix("++") {
        head.split('+')
            .map(str::to_string)
            .chain(["+".to_string()])
            .collect()
    } else {
        s.split('+').map(str::to_string).collect()
    };
    for part in parts {
        let p = part.trim().to_lowercase();
        match p.as_str() {
            "" => return Err(format!("empty key in chord '{s}'")),
            "ctrl" | "control" => c.ctrl = true,
            "alt" | "option" => c.alt = true,
            "shift" => c.shift = true,
            "win" | "windows" | "super" | "meta" | "cmd" => c.win = true,
            _ => {
                if !c.key.is_empty() {
                    return Err(format!("chord '{s}' has more than one non-modifier key"));
                }
                c.key = match p.as_str() {
                    "return" => "enter".into(),
                    "esc" => "escape".into(),
                    "del" => "delete".into(),
                    "pgup" => "pageup".into(),
                    "pgdn" => "pagedown".into(),
                    _ => p,
                };
            }
        }
    }
    if c.key.is_empty() {
        return Err(format!("chord '{s}' has no key (only modifiers)"));
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses() {
        let c = parse_chord("Ctrl+Shift+S").unwrap();
        assert!(c.ctrl && c.shift && !c.alt && !c.win);
        assert_eq!(c.key, "s");
        assert!(c.has_modifiers());
        let e = parse_chord("Return").unwrap();
        assert_eq!(e.key, "enter");
        assert!(!e.has_modifiers());
        assert_eq!(parse_chord("ctrl++").unwrap().key, "+");
        assert_eq!(parse_chord("win+d").unwrap().key, "d");
    }

    #[test]
    fn rejects() {
        assert!(parse_chord("ctrl+shift").is_err());
        assert!(parse_chord("a+b").is_err());
        assert!(parse_chord("").is_err());
        assert!(parse_chord("ctrl++x").is_err());
    }
}
