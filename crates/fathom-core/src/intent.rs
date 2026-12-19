//! Understanding what the user actually meant before any rule or model sees it:
//! changes of mind ("open notes, no wait, open calculator") and "don't X, instead Y".
//!
//! Tier 0 used to read "don't type, instead write random numbers" as "type: ', instead
//! write random numbers'", i.e. it repeated what the user said. `normalize` keeps only the
//! last live instruction, so rules and the model both see "write random numbers".

/// Phrases that cancel what came before them. Matched as whole words, any case.
const RETRACT: &[&str] = &[
    "no wait",
    "wait no",
    "no no",
    "no actually",
    "actually no",
    "scratch that",
    "never mind",
    "nevermind",
    "forget that",
    "forget it",
    "on second thought",
    "change of plans",
    "i changed my mind",
    "changed my mind",
    "i mean",
    "i meant",
    "or rather",
    "correction",
    "actually",
];

const NEGATIONS: &[&str] = &[
    "don't",
    "dont",
    "do not",
    "never",
    "no need to",
    "not",
    "stop",
    "without",
];

/// Lowercase copy plus a parallel index map is overkill here: all patterns are ASCII, so
/// byte offsets in `to_ascii_lowercase()` match the original string.
fn find_word(hay_lower: &str, needle: &str, from: usize) -> Option<usize> {
    let mut start = from;
    while let Some(rel) = hay_lower[start..].find(needle) {
        let i = start + rel;
        let before_ok = i == 0 || !hay_lower.as_bytes()[i - 1].is_ascii_alphanumeric();
        let end = i + needle.len();
        let after_ok = end >= hay_lower.len() || !hay_lower.as_bytes()[end].is_ascii_alphanumeric();
        if before_ok && after_ok {
            return Some(i);
        }
        start = i + needle.len().max(1);
        if start >= hay_lower.len() {
            break;
        }
    }
    None
}

fn trim_joiners(s: &str) -> &str {
    let mut t = s.trim_matches(|c: char| c.is_whitespace() || ",.;:-".contains(c));
    for lead in ["and then ", "and ", "then ", "just ", "so ", "please "] {
        if let Some(r) = t.strip_prefix(lead) {
            t = r.trim_start();
        }
    }
    t
}

fn words(s: &str) -> usize {
    s.split_whitespace().count()
}

/// The user's final instruction. Returns the input unchanged when nothing was retracted.
pub fn normalize(input: &str) -> String {
    let orig = input.trim();
    let mut cur = orig.to_string();

    // 1. Changes of mind: keep what follows the LAST retraction marker, if it is a real
    //    instruction (two or more words). "scratch that" alone is left for the stop logic.
    loop {
        let low = cur.to_ascii_lowercase();
        let mut best: Option<(usize, usize)> = None; // (start, end) of the last marker
        for m in RETRACT {
            let mut from = 0;
            while let Some(i) = find_word(&low, m, from) {
                let e = i + m.len();
                if best.is_none_or(|(bs, _)| i >= bs) {
                    best = Some((i, e));
                }
                from = e;
            }
        }
        let Some((_, e)) = best else { break };
        let rest = trim_joiners(&cur[e..]).to_string();
        if words(&rest) >= 2 {
            cur = rest;
            continue;
        }
        break;
    }

    // 2. "don't X, instead Y" / "not X but Y" / "instead of X, Y": the live instruction is Y.
    let low = cur.to_ascii_lowercase();
    if let Some(i) =
        find_word(&low, "instead of", 0).filter(|i| *i == 0 || low[..*i].trim().is_empty())
    {
        // "instead of typing, write random numbers"
        if let Some(c) = low[i..].find(',') {
            let rest = trim_joiners(&cur[i + c + 1..]);
            if words(rest) >= 1 {
                return rest.to_string();
            }
        }
    }
    for marker in ["instead", "rather than that", "rather"] {
        if let Some(i) = find_word(&low, marker, 0) {
            let before = &low[..i];
            let negated = NEGATIONS.iter().any(|n| find_word(before, n, 0).is_some());
            let rest = trim_joiners(&cur[i + marker.len()..]);
            if negated && words(rest) >= 1 {
                return rest.to_string();
            }
        }
    }
    if let Some(i) = find_word(&low, "but", 0) {
        let before = &low[..i];
        if NEGATIONS.iter().any(|n| find_word(before, n, 0).is_some())
            && find_word(before, "not", 0).is_some()
        {
            let rest = trim_joiners(&cur[i + 3..]);
            if words(rest) >= 2 {
                return rest.to_string();
            }
        }
    }
    cur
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

    #[test]
    fn plain_text_is_untouched() {
        assert_eq!(normalize("open notepad"), "open notepad");
        assert_eq!(normalize("type hello world"), "type hello world");
        assert_eq!(
            normalize("close the actual window"),
            "close the actual window"
        );
    }

    #[test]
    fn changes_of_mind_keep_the_last_instruction() {
        assert_eq!(
            normalize("open notes, no wait, open calculator"),
            "open calculator"
        );
        assert_eq!(
            normalize("type hello. Actually, type goodbye"),
            "type goodbye"
        );
        assert_eq!(
            normalize("open chrome, never mind, open the calculator and type 5"),
            "open the calculator and type 5"
        );
        assert_eq!(
            normalize("open notes no wait open paint actually open calculator"),
            "open calculator"
        );
    }

    #[test]
    fn a_bare_retraction_is_left_alone() {
        assert_eq!(normalize("scratch that"), "scratch that");
        assert_eq!(normalize("open notes, no wait"), "open notes, no wait");
    }

    #[test]
    fn dont_do_x_instead_y() {
        assert_eq!(
            normalize("don't type, instead write random numbers"),
            "write random numbers"
        );
        assert_eq!(
            normalize("Do not type anything. Instead, write random numbers in notepad"),
            "write random numbers in notepad"
        );
        assert_eq!(
            normalize("instead of typing, write random numbers"),
            "write random numbers"
        );
        assert_eq!(
            normalize("not notepad but open the calculator"),
            "open the calculator"
        );
    }

    #[test]
    fn instead_without_a_negation_stays() {
        assert_eq!(normalize("open edge instead"), "open edge instead");
    }

    #[test]
    fn choice_words() {
        assert!(asks_for_a_choice("click on a random game"));
        assert!(asks_for_a_choice("open any app"));
        assert!(!asks_for_a_choice("open notepad"));
    }
}
