//! Tier 0: plain phrases that need no model. "open notes", "scroll down", "move this to my
//! second screen", "hey fathom could you press enter". Pure string work, microseconds.
//!
//! A phrase either parses to exactly one `Action` or returns `None` and goes to the
//! habit store / the model. Window targets that mean "the window I am looking at" use the
//! `THIS` sentinel; the runner swaps it for the foreground window before acting.

use crate::{Action, Direction, Side, WindowOp};

/// "The foreground window" in an action's window title.
pub const THIS: &str = "@this";
/// "The monitor the window is already on" in a `WindowMove`.
pub const CURRENT_MONITOR: &str = "@current";

#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    pub action: Action,
    /// Which rule matched, for logs and the feature table.
    pub rule: &'static str,
}

const LEAD: &[&str] = &[
    "hey fathom",
    "hi fathom",
    "ok fathom",
    "okay fathom",
    "yo fathom",
    "fathom",
    "hey",
    "please",
    "kindly",
    "could you",
    "can you",
    "would you",
    "will you",
    "could u",
    "can u",
    "i want you to",
    "i need you to",
    "i would like you to",
    "i'd like you to",
    "go ahead and",
    "just",
    "lets",
    "let's",
    "now",
    "then",
    "and",
    "to",
];
const TRAIL: &[&str] = &[
    "please",
    "for me",
    "now",
    "thanks",
    "thank you",
    "right now",
    "real quick",
    "quickly",
];

/// Drop greetings, politeness and trailing filler: "Hey Fathom, could you open notes please"
/// becomes "open notes". Keeps the user's capitalisation.
pub fn strip_polite(input: &str) -> String {
    strip_inner(input, true)
}

/// `trailing` false keeps the end of the text exactly (for "type ...").
fn strip_inner(input: &str, trailing: bool) -> String {
    let mut s = if trailing {
        input
            .trim()
            .trim_end_matches(['.', '!', '?', ' '])
            .to_string()
    } else {
        input.trim().to_string()
    };
    loop {
        let mut changed = false;
        let low = s.to_ascii_lowercase();
        for p in LEAD {
            if let Some(rest) = low.strip_prefix(p)
                && (rest.is_empty() || rest.starts_with([' ', ',', ':']))
            {
                s = s[p.len()..].trim_start_matches([' ', ',', ':']).to_string();
                changed = true;
                break;
            }
        }
        let low = s.to_ascii_lowercase();
        for t in TRAIL.iter().filter(|_| trailing) {
            if let Some(head) = low.strip_suffix(t)
                && (head.is_empty() || head.ends_with([' ', ',']))
            {
                s = s[..head.len()].trim_end_matches([' ', ',']).to_string();
                changed = true;
                break;
            }
        }
        if !changed {
            return s;
        }
    }
}

/// Everyday names for apps; the app matcher resolves the result.
pub fn builtin_alias(name: &str) -> Option<&'static str> {
    Some(match name.to_ascii_lowercase().trim() {
        "notes" | "note" | "text editor" | "a text editor" | "notepad" => "Notepad",
        "calc" | "calculator" => "Calculator",
        "files" | "file explorer" | "explorer" | "my files" | "file manager" => "File Explorer",
        "snip" | "snipping" | "snipping tool" | "screenshot tool" | "screen snip" => {
            "Snipping Tool"
        }
        "paint" => "Paint",
        _ => return None,
    })
}

fn word_after<'a>(low: &'a str, orig: &'a str, verbs: &[&str]) -> Option<&'a str> {
    for v in verbs {
        if let Some(rest) = low.strip_prefix(v)
            && rest.starts_with(' ')
        {
            let r = orig[v.len()..].trim();
            if !r.is_empty() {
                return Some(r);
            }
        }
    }
    None
}

fn is_this(s: &str) -> bool {
    matches!(
        s.trim(),
        "this"
            | "it"
            | "this window"
            | "the window"
            | "window"
            | "that"
            | "that window"
            | "the current window"
            | "current window"
            | "this app"
            | "the app"
    )
}

fn key(chord: &str, rule: &'static str) -> Option<Parsed> {
    Some(Parsed {
        action: Action::Key {
            chord: chord.into(),
            window: None,
        },
        rule,
    })
}

/// "control shift s" -> "ctrl+shift+s"
fn spoken_chord(s: &str) -> Option<String> {
    let words: Vec<String> = s
        .to_lowercase()
        .replace('+', " ")
        .split_whitespace()
        .filter(|w| !matches!(*w, "key" | "the" | "button" | "and" | "plus"))
        .map(|w| match w {
            "control" => "ctrl".to_string(),
            "escape" => "esc".to_string(),
            "return" => "enter".to_string(),
            "windows" => "win".to_string(),
            "page" => "page".to_string(),
            o => o.to_string(),
        })
        .collect();
    if words.is_empty() {
        return None;
    }
    // "page down" -> pagedown
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        if words[i] == "page" && i + 1 < words.len() {
            out.push(format!("page{}", words[i + 1]));
            i += 2;
        } else {
            out.push(words[i].clone());
            i += 1;
        }
    }
    let chord = out.join("+");
    crate::parse_chord(&chord).ok().map(|_| chord)
}

fn parse_move(rest: &str) -> Option<Parsed> {
    // rest = text after "move <this> to" / "snap <this> to"
    let low = rest.to_lowercase();
    let has_half = ["half", "side", "snap", "corner"]
        .iter()
        .any(|w| low.contains(w));
    let screen_noun = ["screen", "monitor", "display"]
        .iter()
        .any(|w| low.contains(w));
    let side = if has_half || !screen_noun {
        if low.contains("left") {
            Side::Left
        } else if low.contains("right") {
            Side::Right
        } else {
            Side::Full
        }
    } else {
        Side::Full
    };
    let monitor = if screen_noun {
        let drop: &[&str] = if has_half {
            &[
                "half", "side", "of", "my", "the", "on", "left", "right", "snap",
            ]
        } else {
            &["half", "side", "of", "my", "the", "on", "to"]
        };
        let kept: Vec<&str> = low
            .split_whitespace()
            .filter(|w| !drop.contains(w))
            .collect();
        if kept.is_empty() {
            CURRENT_MONITOR.to_string()
        } else {
            kept.join(" ")
        }
    } else if has_half || low.contains("left") || low.contains("right") {
        CURRENT_MONITOR.to_string()
    } else if low.contains("primary")
        || low.contains("main")
        || low.contains("other")
        || low.contains("second")
    {
        low.split_whitespace()
            .filter(|w| !["my", "the", "one", "monitor", "screen"].contains(w))
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        return None;
    };
    Some(Parsed {
        action: Action::WindowMove {
            title: THIS.into(),
            monitor,
            side,
        },
        rule: "window.move",
    })
}

/// Parse one request. `None` means "not a Tier-0 phrase".
pub fn parse(input: &str) -> Option<Parsed> {
    // Changes of mind and "don't X, instead Y" first: only the final intent is parsed.
    let normalized = crate::intent::normalize(input);
    let input = normalized.as_str();
    if let Some(text) = crate::intent::random_numbers(&strip_polite(input)) {
        return Some(Parsed {
            action: Action::Type { text, target: None },
            rule: "type.random",
        });
    }
    let s = strip_polite(input);
    if s.is_empty() {
        return None;
    }
    let l = s.to_ascii_lowercase();
    let l = l.trim();

    // --- bare phrases ---
    match l {
        "new tab" | "open a new tab" | "open new tab" | "open a tab" | "add a tab" => {
            return key("ctrl+t", "tab.new");
        }
        "new window" | "open a new window" | "open new window" => {
            return key("ctrl+n", "window.new");
        }
        "close tab" | "close the tab" | "close this tab" | "close current tab" => {
            return key("ctrl+w", "tab.close");
        }
        "save" | "save it" | "save this" | "save the file" => return key("ctrl+s", "edit.save"),
        "undo" | "undo that" => return key("ctrl+z", "edit.undo"),
        "redo" | "redo that" => return key("ctrl+y", "edit.redo"),
        "copy" | "copy that" | "copy this" => return key("ctrl+c", "edit.copy"),
        "cut" | "cut that" => return key("ctrl+x", "edit.cut"),
        "paste" | "paste it" | "paste that" => return key("ctrl+v", "edit.paste"),
        "select all" => return key("ctrl+a", "edit.select_all"),
        "refresh" | "reload" | "refresh the page" | "reload the page" => {
            return key("f5", "page.refresh");
        }
        "go back" | "back" => return key("alt+left", "nav.back"),
        "go forward" | "forward" => return key("alt+right", "nav.forward"),
        "page down" => return key("pagedown", "key.pagedown"),
        "page up" => return key("pageup", "key.pageup"),
        _ => {}
    }

    // --- window operations on "this" ---
    for (verb, op, rule) in [
        ("close", WindowOp::Close, "window.close"),
        ("minimize", WindowOp::Minimize, "window.minimize"),
        ("maximize", WindowOp::Maximize, "window.maximize"),
        ("restore", WindowOp::Restore, "window.restore"),
    ] {
        if let Some(rest) = l.strip_prefix(verb)
            && rest.starts_with(' ')
            && is_this(rest.trim())
        {
            return Some(Parsed {
                action: Action::WindowOp {
                    title: THIS.into(),
                    op,
                },
                rule,
            });
        }
    }
    // "close calculator", "quit the notepad window", "minimize files": a named app window.
    for (verb, op, rule) in [
        ("close", WindowOp::Close, "window.close"),
        ("quit", WindowOp::Close, "window.close"),
        ("exit", WindowOp::Close, "window.close"),
        ("minimize", WindowOp::Minimize, "window.minimize"),
        ("maximize", WindowOp::Maximize, "window.maximize"),
        ("restore", WindowOp::Restore, "window.restore"),
    ] {
        if let Some(rest) = l.strip_prefix(verb)
            && rest.starts_with(' ')
            && !is_this(rest.trim())
        {
            let orig = s[verb.len()..].trim();
            let name = clean_target(orig);
            let tl = format!(" {} ", name.to_lowercase());
            let compound = [" and ", " then ", " & ", ", "]
                .iter()
                .any(|c| tl.contains(c));
            let generic = ["tab", "tabs", "all", "everything", "window", "windows"]
                .contains(&name.to_lowercase().as_str());
            if !name.is_empty() && !compound && !generic {
                let title = builtin_alias(&name).map(str::to_string).unwrap_or(name);
                return Some(Parsed {
                    action: Action::WindowOp { title, op },
                    rule,
                });
            }
        }
    }
    if matches!(
        l,
        "full screen" | "go full screen" | "make it full screen" | "make this full screen"
    ) {
        return Some(Parsed {
            action: Action::WindowOp {
                title: THIS.into(),
                op: WindowOp::Maximize,
            },
            rule: "window.maximize",
        });
    }

    // --- move / snap ---
    for verb in ["move", "put", "send", "snap"] {
        if let Some(rest) = l.strip_prefix(verb).filter(|r| r.starts_with(' ')) {
            let rest = rest.trim();
            for who in ["this window", "the window", "this", "it", "that", "window"] {
                if let Some(after) = rest.strip_prefix(who) {
                    let after = after.trim();
                    let tail = after
                        .strip_prefix("to ")
                        .or_else(|| after.strip_prefix("onto "))
                        .unwrap_or(after);
                    if !tail.is_empty()
                        && let Some(p) = parse_move(tail)
                    {
                        return Some(p);
                    }
                }
            }
        }
    }

    // --- scrolling ---
    if let Some(rest) = l.strip_prefix("scroll ") {
        let dir = ["down", "up", "left", "right"]
            .iter()
            .find(|d| rest.starts_with(**d))
            .copied();
        if let Some(d) = dir {
            let tail = &rest[d.len()..];
            let digits: String = tail
                .chars()
                .skip_while(|c| !c.is_ascii_digit())
                .take_while(|c| c.is_ascii_digit())
                .collect();
            let pages = if let Ok(n) = digits.parse::<f64>() {
                n
            } else if tail.contains("a lot") || tail.contains("far") {
                3.0
            } else if tail.contains("bit") || tail.contains("little") {
                0.5
            } else {
                1.0
            };
            let direction = match d {
                "up" => Direction::Up,
                "left" => Direction::Left,
                "right" => Direction::Right,
                _ => Direction::Down,
            };
            return Some(Parsed {
                action: Action::Scroll {
                    target: None,
                    direction,
                    pages,
                },
                rule: "scroll",
            });
        }
    }

    // --- type (keeps the user's capitalisation) ---
    let raw = strip_inner(input, false);
    let raw_low = raw.to_ascii_lowercase();
    if let Some(t) = word_after(&raw_low, &raw, &["type"]) {
        let quoted = t.starts_with(['"', '\u{201c}']);
        let t = t.trim_matches(|c| c == '"' || c == '\'' || c == '\u{201c}' || c == '\u{201d}');
        if !t.is_empty() && (quoted || !looks_like_instruction(t)) {
            return Some(Parsed {
                action: Action::Type {
                    text: t.to_string(),
                    target: None,
                },
                rule: "type",
            });
        }
    }

    // --- press ---
    if let Some(k) = word_after(l, &s, &["press", "hit", "push"])
        && let Some(chord) = spoken_chord(k)
    {
        return key(&chord, "key.press");
    }

    // --- focus ---
    if let Some(t) = word_after(
        l,
        &s,
        &["switch to", "focus on", "focus", "bring up", "go to"],
    ) {
        let t = clean_target(t);
        if !t.is_empty() {
            return Some(Parsed {
                action: Action::FocusWindow { title: t },
                rule: "window.focus",
            });
        }
    }

    // --- open / launch ---
    if let Some(t) = word_after(
        l,
        &s,
        &[
            "open", "launch", "start", "run", "fire up", "boot up", "load",
        ],
    ) {
        let t = clean_target(t);
        // "open notepad and type hello" is two steps: leave it to the model loop.
        let tl = format!(" {} ", t.to_lowercase());
        let compound = [" and ", " then ", " & ", ", "]
            .iter()
            .any(|c| tl.contains(c));
        if !t.is_empty() && !compound {
            let name = builtin_alias(&t).map(str::to_string).unwrap_or(t);
            return Some(Parsed {
                action: Action::LaunchApp {
                    name,
                    wait_ms: None,
                },
                rule: "app.open",
            });
        }
    }
    None
}

/// "type the word X into the editor" is a request for the model, not text to type verbatim.
fn looks_like_instruction(t: &str) -> bool {
    let l = t.to_lowercase();
    [
        "the word ",
        "the text ",
        "the letter ",
        "a message",
        "something",
        "out ",
        "up ",
        "in the ",
        "in notepad",
        " into ",
        " then ",
        " and save",
        " and press",
        " in a new ",
        " for me",
    ]
    .iter()
    .any(|m| l.starts_with(m) || l.contains(m))
}

/// "the notepad window" -> "notepad": strips articles and trailing app/window words, quotes.
fn clean_target(t: &str) -> String {
    let t = t
        .trim()
        .trim_matches(|c| c == '"' || c == '\'' || c == '\u{201c}' || c == '\u{201d}');
    // Paths and URLs stay exactly as written.
    if t.contains(['\\', '/', ':']) || t.contains('.') && !t.contains(' ') {
        return t.to_string();
    }
    let mut words: Vec<&str> = t.split_whitespace().collect();
    while words
        .first()
        .is_some_and(|w| ["the", "a", "an", "my"].contains(&w.to_ascii_lowercase().as_str()))
        && words.len() > 1
    {
        words.remove(0);
    }
    while words.last().is_some_and(|w| {
        ["window", "app", "application"].contains(&w.to_ascii_lowercase().as_str())
    }) && words.len() > 1
    {
        words.pop();
    }
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> Action {
        parse(s).unwrap_or_else(|| panic!("no parse: {s}")).action
    }

    fn launch(n: &str) -> Action {
        Action::LaunchApp {
            name: n.into(),
            wait_ms: None,
        }
    }

    #[test]
    fn open_variants() {
        assert_eq!(a("open notes"), launch("Notepad"));
        assert_eq!(a("Open Notepad"), launch("Notepad"));
        assert_eq!(a("could you open the calculator app"), launch("Calculator"));
        assert_eq!(a("hey fathom open crate"), launch("crate"));
        assert_eq!(
            a("Hey Fathom, could you please launch Argus for me"),
            launch("Argus")
        );
        assert_eq!(a("fire up snipping tool"), launch("Snipping Tool"));
        assert_eq!(a("open https://example.com"), launch("https://example.com"));
        assert_eq!(a("open my music app"), launch("music"));
    }

    #[test]
    fn type_keeps_case() {
        assert_eq!(
            a("Type Hello, World!"),
            Action::Type {
                text: "Hello, World!".into(),
                target: None
            }
        );
        assert_eq!(
            a("please type \"Dear Sam\""),
            Action::Type {
                text: "Dear Sam".into(),
                target: None
            }
        );
    }

    #[test]
    fn scroll_press_focus() {
        assert!(
            matches!(a("scroll down"), Action::Scroll { direction: Direction::Down, pages, .. } if pages == 1.0)
        );
        assert!(
            matches!(a("scroll up 3 pages"), Action::Scroll { direction: Direction::Up, pages, .. } if pages == 3.0)
        );
        assert!(matches!(a("scroll down a bit"), Action::Scroll { pages, .. } if pages == 0.5));
        assert_eq!(
            a("press enter"),
            Action::Key {
                chord: "enter".into(),
                window: None
            }
        );
        assert_eq!(
            a("press control shift s"),
            Action::Key {
                chord: "ctrl+shift+s".into(),
                window: None
            }
        );
        assert_eq!(
            a("hit escape"),
            Action::Key {
                chord: "esc".into(),
                window: None
            }
        );
        assert_eq!(
            a("switch to calculator"),
            Action::FocusWindow {
                title: "calculator".into()
            }
        );
        assert_eq!(
            a("focus the chrome window"),
            Action::FocusWindow {
                title: "chrome".into()
            }
        );
    }

    #[test]
    fn windows_and_tabs() {
        assert_eq!(
            a("new tab"),
            Action::Key {
                chord: "ctrl+t".into(),
                window: None
            }
        );
        assert_eq!(
            a("open a new tab"),
            Action::Key {
                chord: "ctrl+t".into(),
                window: None
            }
        );
        assert_eq!(
            a("close this"),
            Action::WindowOp {
                title: THIS.into(),
                op: WindowOp::Close
            }
        );
        assert_eq!(
            a("minimize it"),
            Action::WindowOp {
                title: THIS.into(),
                op: WindowOp::Minimize
            }
        );
        assert_eq!(
            a("move this to my second screen"),
            Action::WindowMove {
                title: THIS.into(),
                monitor: "second screen".into(),
                side: Side::Full
            }
        );
        assert_eq!(
            a("move this to the left half"),
            Action::WindowMove {
                title: THIS.into(),
                monitor: CURRENT_MONITOR.into(),
                side: Side::Left
            }
        );
        assert_eq!(
            a("move this to the left half of my second screen"),
            Action::WindowMove {
                title: THIS.into(),
                monitor: "second screen".into(),
                side: Side::Left
            }
        );
        assert_eq!(
            a("snap this right"),
            Action::WindowMove {
                title: THIS.into(),
                monitor: CURRENT_MONITOR.into(),
                side: Side::Right
            }
        );
        assert_eq!(
            a("move this to the left monitor"),
            Action::WindowMove {
                title: THIS.into(),
                monitor: "left monitor".into(),
                side: Side::Full
            }
        );
    }

    #[test]
    fn not_tier0() {
        assert!(parse("write me a poem about autumn and email it").is_none());
        assert!(parse("what is the weather like").is_none());
        assert!(parse("type the word Fathom into the text editor").is_none());
        assert!(parse("type hello and then save it").is_none());
        assert!(
            parse("type \"the word\"").is_some(),
            "quoted text is always literal"
        );
        assert!(parse("compare the prices in my open tabs").is_none());
        assert!(parse("").is_none());
    }
}
