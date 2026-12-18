//! "Hey Fathom" detection on transcripts, plus spoken control words.
//!
//! The wake phrase is found in the recogniser's text rather than by a separate
//! keyword-spotting model: it needs no training for the custom word "Fathom",
//! and the same transcript carries the command ("hey fathom open notepad").
//! Recognisers mishear a rare name, so matching is fuzzy and has an alias list.

/// Lower-case, strip punctuation, split into words.
pub fn words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric() || *c == '\'')
                .collect::<String>()
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect()
}

pub fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i];
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            cur.push((prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost));
        }
        prev = cur;
    }
    prev[b.len()]
}

const GREETINGS: &[&str] = &[
    "hey", "hay", "hi", "hello", "okay", "ok", "yo", "hei", "a", "he",
];
/// Common mishearings of "fathom" by small English models.
const NAME_ALIASES: &[&str] = &[
    "fathom", "fathoms", "fathem", "fathum", "fadham", "fathon", "phantom", "fathomed", "fathome",
    "fathem's",
];

const TWO_WORD_ALIASES: &[(&str, &str)] = &[
    ("father", "them"),
    ("fat", "home"),
    ("fat", "om"),
    ("fath", "om"),
    ("fat", "thumb"),
    ("father", "thumb"),
];

fn name_matches(word: &str, name: &str) -> bool {
    if word == name || NAME_ALIASES.contains(&word) {
        return true;
    }
    let tol = if name.len() >= 6 { 2 } else { 1 };
    word.len() + 2 >= name.len() && levenshtein(word, name) <= tol
}

/// Result of looking for the wake phrase at the start of a transcript.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct WakeMatch {
    /// Words after the wake phrase, as original text, may be empty.
    pub rest: String,
}

/// Find "hey fathom" (or just "fathom") at the start of `text`. The name is
/// configurable; the greeting is optional so "Fathom, open Notepad" works.
pub fn match_wake(text: &str, name: &str) -> Option<WakeMatch> {
    let name = name.to_lowercase();
    let raw: Vec<&str> = text.split_whitespace().collect();
    let norm = words(text);
    // `norm` can drop words that were pure punctuation; keep both aligned by position of non-empty ones.
    let aligned: Vec<&str> = raw
        .iter()
        .copied()
        .filter(|w| w.chars().any(|c| c.is_alphanumeric()))
        .collect();
    debug_assert_eq!(aligned.len(), norm.len());
    for take in 0..=2usize {
        // take = number of leading words that are greeting (0 or 1) before the name.
        if take > 1 || norm.len() <= take {
            break;
        }
        let greet_ok = take == 0 || GREETINGS.contains(&norm[0].as_str());
        if !greet_ok {
            continue;
        }
        // Two-word mishearings of the name ("father them", "fat home") are checked first,
        // because the first word alone ("father") can fuzzy-match the name.
        if name == "fathom" && norm.len() > take + 1 {
            let pair = (norm[take].as_str(), norm[take + 1].as_str());
            if TWO_WORD_ALIASES.contains(&pair) {
                return Some(WakeMatch {
                    rest: aligned[take + 2..].join(" "),
                });
            }
        }
        if name_matches(&norm[take], &name) {
            return Some(WakeMatch {
                rest: aligned[take + 1..].join(" "),
            });
        }
    }
    None
}

/// Spoken words that should abort whatever Fathom is doing.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Control {
    Stop,
}

/// "stop", "cancel", "never mind", "hold on" spoken alone (optionally after the wake word).
pub fn match_control(text: &str) -> Option<Control> {
    let w = words(text);
    let joined = w.join(" ");
    const STOPS: &[&str] = &[
        "stop",
        "cancel",
        "never mind",
        "nevermind",
        "abort",
        "stop it",
        "stop that",
        "hold on",
        "wait",
    ];
    STOPS.contains(&joined.as_str()).then_some(Control::Stop)
}

/// Drop recogniser artefacts: `[BLANK_AUDIO]`, `(music)`, lone punctuation, and
/// the stock phrases Whisper invents on near-silence.
pub fn clean_transcript(text: &str) -> String {
    let mut out = String::new();
    let mut depth = 0i32;
    for c in text.chars() {
        match c {
            '[' | '(' | '*' => depth += 1,
            ']' | ')' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let t = out.split_whitespace().collect::<Vec<_>>().join(" ");
    const HALLUCINATIONS: &[&str] = &[
        "thank you",
        "thanks for watching",
        "you",
        "bye",
        "thank you for watching",
        ".",
    ];
    let norm = words(&t).join(" ");
    if norm.is_empty() || HALLUCINATIONS.contains(&norm.as_str()) {
        String::new()
    } else {
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_wake_with_command() {
        let m = match_wake("Hey Fathom, open Notepad", "fathom").unwrap();
        assert_eq!(m.rest, "open Notepad");
    }

    #[test]
    fn wake_only() {
        assert_eq!(match_wake("Hey fathom.", "fathom").unwrap().rest, "");
    }

    #[test]
    fn name_without_greeting() {
        assert_eq!(
            match_wake("Fathom open the calculator", "fathom")
                .unwrap()
                .rest,
            "open the calculator"
        );
    }

    #[test]
    fn mishearings() {
        for t in [
            "hey phantom open notes",
            "Hay fathem open notes",
            "a fathom open notes",
            "hey father them open notes",
            "ok fathoms open notes",
        ] {
            let m = match_wake(t, "fathom").unwrap_or_else(|| panic!("no match: {t}"));
            assert_eq!(m.rest, "open notes", "{t}");
        }
    }

    #[test]
    fn rejects_other_speech() {
        for t in [
            "open notepad",
            "hey siri open notepad",
            "what a nice day",
            "the fat man said hello",
            "",
        ] {
            assert!(match_wake(t, "fathom").is_none(), "{t}");
        }
    }

    #[test]
    fn name_must_be_at_start() {
        assert!(match_wake("please tell fathom to open notepad", "fathom").is_none());
    }

    #[test]
    fn custom_name() {
        assert_eq!(
            match_wake("hey jarvis do it", "jarvis").unwrap().rest,
            "do it"
        );
    }

    #[test]
    fn control_words() {
        assert_eq!(match_control("Stop."), Some(Control::Stop));
        assert_eq!(match_control("never mind"), Some(Control::Stop));
        assert_eq!(match_control("stop the music player"), None);
    }

    #[test]
    fn cleans_artifacts() {
        assert_eq!(clean_transcript(" [BLANK_AUDIO] "), "");
        assert_eq!(clean_transcript("(music) Thank you."), "");
        assert_eq!(clean_transcript("open [noise] notepad"), "open notepad");
        assert_eq!(clean_transcript("Open Notepad."), "Open Notepad.");
    }
}
