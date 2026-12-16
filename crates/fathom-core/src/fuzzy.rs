//! Fuzzy name matching for app names and UI element names.

fn norm(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// 0 = no match. Higher is better: exact 1000, prefix 800, word prefix 700,
/// substring 600, every query word present 400. Shorter candidates win ties.
pub fn fuzzy_score(query: &str, candidate: &str) -> u32 {
    let q = norm(query);
    let c = norm(candidate);
    if q.is_empty() || c.is_empty() {
        return 0;
    }
    let base = if q == c {
        return 1000;
    } else if c.starts_with(&q) {
        800
    } else if c.split(' ').any(|w| w.starts_with(&q)) {
        700
    } else if c.contains(&q) {
        600
    } else if q.split(' ').all(|w| c.contains(w)) {
        400
    } else {
        return 0;
    };
    base - (c.len().saturating_sub(q.len()) as u32).min(99)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranking() {
        let exact = fuzzy_score("notepad", "Notepad");
        let prefix = fuzzy_score("note", "Notepad++");
        let word = fuzzy_score("pad", "Note Pad");
        let sub = fuzzy_score("tepa", "Notepad");
        assert_eq!(exact, 1000);
        assert!(exact > prefix && prefix > word && word > sub && sub > 0);
    }

    #[test]
    fn misses_and_punctuation() {
        assert_eq!(fuzzy_score("calculator", "Notepad"), 0);
        assert_eq!(fuzzy_score("", "x"), 0);
        assert_eq!(fuzzy_score("word wrap", "Word-wrap"), 1000);
        assert!(fuzzy_score("wrap word", "Word wrap") >= 400);
    }

    #[test]
    fn shorter_wins_tie() {
        assert!(fuzzy_score("note", "Notepad") > fuzzy_score("note", "Notepad Plus Plus"));
    }
}
