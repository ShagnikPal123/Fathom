//! Live dictation: type the words you speak while you are still speaking.
//!
//! The speech engine emits a growing "stable" transcript (words two recognitions in a row
//! agree on). [`Dictation::update`] turns each new transcript into the smallest edit that makes
//! the focused field match it: type the new words, or backspace over a changed tail and retype
//! it. The finished transcript is applied the same way, so the field ends up exactly as
//! recognised. Command-like speech ("open notepad", "new tab") is not typed: it is left for the
//! rule matcher.

/// One change to the focused field.
#[derive(Debug, PartialEq, Eq)]
pub struct Edit {
    pub backspaces: usize,
    pub text: String,
}

impl Edit {
    pub fn is_empty(&self) -> bool {
        self.backspaces == 0 && self.text.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Undecided,
    Dictating,
    Command,
}

#[derive(Debug)]
pub struct Dictation {
    typed: String,
    mode: Mode,
}

/// First words that mean "do something" rather than "write this down".
const COMMAND_VERBS: &[&str] = &[
    "open", "launch", "start", "close", "new", "switch", "go", "scroll", "minimize", "minimise",
    "maximize", "maximise", "snap", "press", "click", "stop", "cancel", "undo", "redo", "save",
    "copy", "paste", "cut", "select", "focus", "move", "restore", "quit", "run", "show", "don't",
    "dont", "do", "never", "instead", "actually", "write", "generate", "make", "create", "give",
    "tell", "find", "search", "play", "add", "remind", "read", "take", "type", "what", "how",
    "why", "wait", "no", "hold", "turn", "change", "delete", "remove", "send", "download",
    "install",
];

impl Default for Dictation {
    fn default() -> Self {
        Self::new()
    }
}

impl Dictation {
    pub fn new() -> Self {
        Dictation {
            typed: String::new(),
            mode: Mode::Undecided,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// True once the speech was judged to be dictation (so the finished command must be
    /// applied as text, not run).
    pub fn is_dictating(&self) -> bool {
        self.mode == Mode::Dictating
    }

    #[cfg(test)]
    pub fn typed(&self) -> &str {
        &self.typed
    }

    /// A growing stable transcript arrived. Returns the edit to apply, if any.
    pub fn update(&mut self, stable: &str, is_command: bool) -> Edit {
        let words: Vec<&str> = stable.split_whitespace().collect();
        // "don't type, instead ..." / "random numbers" are instructions, never text: if it shows
        // up after typing started, erase what was typed and leave the request to the brain.
        let low = stable.to_lowercase();
        let meta = [
            "don't type",
            "dont type",
            "do not type",
            "instead",
            "no wait",
            "never mind",
            "scratch that",
            "random number",
            "random digit",
        ]
        .iter()
        .any(|m| low.contains(m));
        if meta && self.mode != Mode::Command {
            let was = self.mode == Mode::Dictating;
            self.mode = Mode::Command;
            if was {
                let backspaces = self.typed.chars().count();
                self.typed.clear();
                return Edit {
                    backspaces,
                    text: String::new(),
                };
            }
        }
        if self.mode == Mode::Undecided {
            let first = words.first().map(|w| {
                w.trim_matches(|c: char| !c.is_alphanumeric())
                    .to_lowercase()
            });
            if is_command || first.as_deref().is_some_and(|f| COMMAND_VERBS.contains(&f)) {
                self.mode = Mode::Command;
            } else if words.len() >= 2 {
                self.mode = Mode::Dictating;
            }
        }
        if self.mode != Mode::Dictating {
            return Edit {
                backspaces: 0,
                text: String::new(),
            };
        }
        // Each stable word is followed by a space, so the next word can start at once.
        let mut target = words.join(" ");
        if !target.is_empty() {
            target.push(' ');
        }
        self.apply(&target)
    }

    /// The finished transcript: make the field match it exactly (no trailing space added).
    pub fn finish(&mut self, text: &str) -> Edit {
        if self.mode != Mode::Dictating {
            return Edit {
                backspaces: 0,
                text: String::new(),
            };
        }
        let t = text.split_whitespace().collect::<Vec<_>>().join(" ");
        self.apply(&t)
    }

    fn apply(&mut self, target: &str) -> Edit {
        let cp = self
            .typed
            .chars()
            .zip(target.chars())
            .take_while(|(a, b)| a == b)
            .count();
        let backspaces = self.typed.chars().count() - cp;
        let text: String = target.chars().skip(cp).collect();
        self.typed = target.to_string();
        Edit { backspaces, text }
    }
}

/// Type an edit into whatever has keyboard focus (one batched SendInput call). Refuses while
/// the kill switch is set, when Fathom's own window is in front, or in a classic password box.
/// Elevated windows ignore injected input (Windows blocks it), so nothing reaches them.
#[cfg(windows)]
pub fn inject(e: &Edit) -> bool {
    use std::mem::{size_of, zeroed};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_KEYBOARD, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, SendInput, VK_BACK,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GUITHREADINFO, GWL_STYLE, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo,
        GetWindowLongW, GetWindowThreadProcessId,
    };
    if e.is_empty() || fathom_core::is_killed() {
        return false;
    }
    // SAFETY: plain window queries on handles returned by the system; buffers are sized.
    unsafe {
        let fg = GetForegroundWindow();
        let mut pid = 0u32;
        let tid = GetWindowThreadProcessId(fg, &mut pid);
        if fg.is_null() || pid == std::process::id() {
            return false;
        }
        let mut gi: GUITHREADINFO = zeroed();
        gi.cbSize = size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(tid, &mut gi) != 0 && !gi.hwndFocus.is_null() {
            let mut cls = [0u16; 32];
            let n = GetClassNameW(gi.hwndFocus, cls.as_mut_ptr(), cls.len() as i32);
            let cls = String::from_utf16_lossy(&cls[..n.max(0) as usize]);
            const ES_PASSWORD: u32 = 0x20;
            if cls.eq_ignore_ascii_case("Edit")
                && GetWindowLongW(gi.hwndFocus, GWL_STYLE) as u32 & ES_PASSWORD != 0
            {
                return false;
            }
        }
    }
    let key = |vk: u16, scan: u16, flags: u32| {
        // SAFETY: INPUT is plain data; zeroed then the keyboard variant is filled in.
        let mut i: INPUT = unsafe { zeroed() };
        i.r#type = INPUT_KEYBOARD;
        i.Anonymous.ki.wVk = vk;
        i.Anonymous.ki.wScan = scan;
        i.Anonymous.ki.dwFlags = flags;
        i.Anonymous.ki.dwExtraInfo = 0x4654_484D;
        i
    };
    let mut v: Vec<INPUT> = Vec::new();
    for _ in 0..e.backspaces {
        v.push(key(VK_BACK, 0, 0));
        v.push(key(VK_BACK, 0, KEYEVENTF_KEYUP));
    }
    for u in e.text.encode_utf16() {
        v.push(key(0, u, KEYEVENTF_UNICODE));
        v.push(key(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
    }
    // SAFETY: the pointer and count describe the live vector; the size is that of one INPUT.
    let sent = unsafe { SendInput(v.len() as u32, v.as_ptr(), size_of::<INPUT>() as i32) };
    sent as usize == v.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_words_as_they_become_stable() {
        let mut d = Dictation::new();
        assert!(d.update("hello", false).is_empty()); // one word: not decided yet
        let e = d.update("hello world", false);
        assert_eq!(e.text, "hello world ");
        let e = d.update("hello world this", false);
        assert_eq!(e.text, "this ");
        assert_eq!(e.backspaces, 0);
    }

    #[test]
    fn fixes_only_the_changed_tail() {
        let mut d = Dictation::new();
        d.update("check the whether", false);
        let e = d.update("check the weather report", false);
        // "whether " and "weather " share the leading "w": only the rest is replaced.
        assert_eq!(e.backspaces, "hether ".len());
        assert_eq!(e.text, "eather report ");
    }

    #[test]
    fn final_pass_replaces_trailing_space() {
        let mut d = Dictation::new();
        d.update("meet me at noon", false);
        let e = d.finish("Meet me at noon.");
        assert_eq!(d.typed(), "Meet me at noon.");
        assert_eq!(e.backspaces, "meet me at noon ".len());
        assert_eq!(e.text, "Meet me at noon.");
    }

    #[test]
    fn commands_are_never_typed() {
        let mut d = Dictation::new();
        assert!(d.update("open notepad", false).is_empty());
        assert!(!d.is_dictating());
        assert!(d.finish("open notepad").is_empty());
        let mut d = Dictation::new();
        assert!(d.update("remind me tomorrow", true).is_empty());
    }

    #[test]
    fn instructions_are_not_typed_and_typed_text_is_erased() {
        let mut d = Dictation::new();
        assert!(d.update("don't type", false).is_empty());
        assert!(!d.is_dictating());
        let mut d = Dictation::new();
        let e = d.update("the meeting is at noon", false);
        assert!(!e.text.is_empty());
        let e = d.update("the meeting is at noon no wait", false);
        assert_eq!(e.backspaces, "the meeting is at noon ".len());
        assert!(e.text.is_empty());
        assert!(!d.is_dictating());
    }
}
