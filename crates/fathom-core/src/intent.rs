//! Understanding what the user meant, before any rule or model sees the request:
//! changes of mind ("open notes... actually no, open the calculator"), negations
//! ("don't type it, instead write random numbers") and "random" (which means: you choose).
//! Pure text work, no model.

use std::time::{SystemTime, UNIX_EPOCH};

/// Words that cancel everything said before them. The text after the LAST one wins.
const CHANGE_OF_MIND: &[&str] = &[
    "actually no",
    "actually,",
    "actually ",
    "no wait",
    "wait no",
    "wait,",
    "scratch that",
    "never mind",
    "nevermind",
    "forget that",
    "forget it",
    "on second thought",
    "change of plan",
    "changed my mind",
    "i changed my mind",
    "i mean",
    "no no",
    "no, ",
    "sorry, ",
    "sorry ",
    "oops",
    "correction",
];

/// Phrases after which the real instruction follows ("don't X, instead Y").
const INSTEAD: &[&str] = &[
    "instead of that",
    "but instead",
    "and instead",
    "instead",
    "rather than that",
];

fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    hay.to_lowercase().find(needle)
}

fn last_marker(low: &str, markers: &[&str]) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    for m in markers {
        let mut from = 0;
        while let Some(i) = low[from..].find(m) {
            let at = from + i;
            // A marker must start a word.
            let ok = at == 0 || !low.as_bytes()[at - 1].is_ascii_alphanumeric();
            if ok && best.is_none_or(|(b, _)| at > b) {
                best = Some((at, m.len()));
            }
            from = at + m.len();
        }
    }
    best
}

fn clean_lead(s: &str) -> String {
    s.trim_matches(|c: char| c == ',' || c == '.' || c == ':' || c == ';' || c.is_whitespace())
        .to_string()
}

/// Reduce a request to what the user finally wants.
/// "open notes, actually no, open the calculator" -> "open the calculator"
/// "don't type it, instead write random numbers" -> "write random numbers"
pub fn normalize(input: &str) -> String {
    let mut s = input.trim().to_string();
    let low = s.to_lowercase();

    // 1. Change of mind: keep what follows the last marker (if something does).
    if let Some((at, len)) = last_marker(&low, CHANGE_OF_MIND) {
        let rest = clean_lead(&s[at + len..]);
        if rest.split_whitespace().count() >= 1 && !rest.eq_ignore_ascii_case("that") {
            s = rest;
        }
    }

    // 2. "don't/do not/never ... instead ..." keeps the part after "instead".
    let low = s.to_lowercase();
    let negated = ["don't", "dont", "do not", "never", "no need to", "stop"]
        .iter()
        .any(|n| find_ci(&low, n).is_some());
    if (negated || low.starts_with("instead"))
        && let Some((at, len)) = last_marker(&low, INSTEAD)
    {
        let rest = clean_lead(&s[at + len..]);
        // "instead of typing hello, write hi" -> the clause after the comma.
        let rest = if rest.to_lowercase().starts_with("of ") {
            match rest.split_once([',', ';']) {
                Some((_, after)) => clean_lead(after),
                None => rest,
            }
        } else {
            rest
        };
        if !rest.is_empty() {
            s = rest;
        }
    }
    s
}

/// Pseudo-random 64 bits (time + a counter through splitmix64). Not for security.
pub fn rand_u64() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1);
    let mut z = t ^ N.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Pick an index in `0..n` at random.
pub fn pick(n: usize) -> usize {
    if n == 0 {
        0
    } else {
        (rand_u64() % n as u64) as usize
    }
}

fn number_word(w: &str) -> Option<usize> {
    if let Ok(n) = w.parse::<usize>() {
        return Some(n);
    }
    Some(match w {
        "a" | "one" => 1,
        "two" => 2,
        "three" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        "seven" => 7,
        "eight" => 8,
        "nine" => 9,
        "ten" => 10,
        "twenty" => 20,
        _ => return None,
    })
}

/// "write random numbers", "type 5 random digits" -> the generated text to type.
/// `None` when the request is not a random-numbers request.
pub fn random_numbers(request: &str) -> Option<String> {
    let l = request.to_lowercase();
    if !l.contains("random") {
        return None;
    }
    let verbs = [
        "write", "type", "enter", "put", "insert", "generate", "give me", "make", "add",
    ];
    if !verbs.iter().any(|v| l.contains(v)) {
        return None;
    }
    let digits = l.contains("digit");
    if !digits && !l.contains("number") {
        return None;
    }
    let words: Vec<&str> = l.split_whitespace().collect();
    let count = words
        .iter()
        .enumerate()
        .filter(|(i, _)| words.get(i + 1).is_some_and(|n| n.starts_with("random")))
        .find_map(|(_, w)| number_word(w))
        .unwrap_or(8)
        .clamp(1, 50);
    let out: Vec<String> = (0..count)
        .map(|_| {
            if digits {
                (rand_u64() % 10).to_string()
            } else {
                (rand_u64() % 1000).to_string()
            }
        })
        .collect();
    Some(if digits { out.concat() } else { out.join(" ") })
}

/// "click a random game", "open a random one" -> the noun to narrow candidates by
/// (`""` for no narrowing). `None` when the request is not a random pick.
pub fn random_pick(request: &str) -> Option<String> {
    let l = request.to_lowercase();
    let i = l.find("random")?;
    let verbs = [
        "click", "tap", "open", "select", "pick", "choose", "press", "play", "launch",
    ];
    let head = &l[..i];
    if !verbs
        .iter()
        .any(|v| head.split_whitespace().any(|w| w == *v))
    {
        return None;
    }
    let after: Vec<&str> = l[i + "random".len()..]
        .split_whitespace()
        .filter(|w| {
            ![
                "one", "thing", "item", "of", "the", "these", "them", "from", "here", "please",
            ]
            .contains(w)
        })
        .collect();
    Some(
        after
            .first()
            .map(|w| w.trim_end_matches('s').to_string())
            .unwrap_or_default(),
    )
}

/// True when the sentence still contains a word that means "you choose" (random, any, ...).
pub fn asks_for_a_choice(input: &str) -> bool {
    let l = input.to_ascii_lowercase();
    [
        "random",
        "any ",
        "whichever",
        "whatever",
        "surprise me",
        "you pick",
        "you choose",
    ]
    .iter()
    .any(|w| l.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (spoken request, what the rest of Fathom should see)
    const CASES: &[(&str, &str)] = &[
        ("open notes", "open notes"),
        (
            "don't type, instead write random numbers",
            "write random numbers",
        ),
        (
            "Don't type it. Instead write random numbers",
            "write random numbers",
        ),
        ("do not type hello, instead type goodbye", "type goodbye"),
        (
            "dont type anything instead open the calculator",
            "open the calculator",
        ),
        ("instead of typing hello, write hi", "write hi"),
        (
            "open notepad, actually no, open the calculator",
            "open the calculator",
        ),
        ("open notepad actually open calculator", "open calculator"),
        ("open the browser, wait no, open notes", "open notes"),
        ("scratch that, close this window", "close this window"),
        ("never mind, scroll down", "scroll down"),
        ("type hello. Actually, type goodbye", "type goodbye"),
        ("no wait, new tab", "new tab"),
        ("I mean open files", "open files"),
        ("on second thought, minimize this", "minimize this"),
        ("change of plan, open paint", "open paint"),
        (
            "open notes, sorry, open the calculator",
            "open the calculator",
        ),
        ("click save, oops, click cancel", "click cancel"),
        ("open a, no no, open notes", "open notes"),
        ("never type secrets", "never type secrets"),
        ("stop", "stop"),
        ("new tab", "new tab"),
        ("close tab", "close tab"),
        ("scroll down a lot", "scroll down a lot"),
        ("type the word actually", "type the word actually"),
    ];

    #[test]
    fn comprehension_suite() {
        let mut bad = Vec::new();
        for (input, want) in CASES {
            let got = normalize(input);
            if got != *want {
                bad.push(format!("{input:?}: wanted {want:?}, got {got:?}"));
            }
        }
        assert!(
            bad.is_empty(),
            "{}/{} failed:\n{}",
            bad.len(),
            CASES.len(),
            bad.join("\n")
        );
    }

    #[test]
    fn random_numbers_are_generated() {
        let t = random_numbers("write random numbers").unwrap();
        assert_eq!(t.split(' ').count(), 8);
        assert!(t.split(' ').all(|n| n.parse::<u32>().is_ok()));
        let t = random_numbers("type 5 random digits").unwrap();
        assert_eq!(t.len(), 5);
        assert!(t.chars().all(|c| c.is_ascii_digit()));
        assert!(random_numbers("open random.txt").is_none());
        assert!(random_numbers("type hello").is_none());
    }

    #[test]
    fn random_pick_finds_the_noun() {
        assert_eq!(random_pick("click a random game").as_deref(), Some("game"));
        assert_eq!(random_pick("pick a random one").as_deref(), Some(""));
        assert_eq!(random_pick("open a random games").as_deref(), Some("game"));
        assert!(random_pick("type hello").is_none());
        assert!(random_pick("write random numbers").is_none());
    }

    #[test]
    fn random_is_not_constant() {
        let a: std::collections::HashSet<usize> = (0..200).map(|_| pick(10)).collect();
        assert!(a.len() >= 7);
    }
}
