//! Basic risky-label check. Idea from zicojiao/opendive's `ActionRisk` (no code copied).
//! Full permission prompts arrive in M4; this only refuses by element name.

/// Words that mark an action as one the user should approve.
const RISKY_WORDS: &[&str] = &[
    "send",
    "delete",
    "remove",
    "erase",
    "buy",
    "purchase",
    "pay",
    "payment",
    "checkout",
    "order",
    "install",
    "uninstall",
    "submit",
    "publish",
    "transfer",
    "withdraw",
    "donate",
    "subscribe",
    "format",
];

/// The risky word found in a UI element's name, if any. Whole words only
/// ("Sender" and "Ordinary" are fine; "Delete all" and "Place order" are not).
pub fn risky_label(name: &str) -> Option<&'static str> {
    let lower = name.to_lowercase();
    let mut words = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty());
    words.find_map(|w| RISKY_WORDS.iter().find(|r| **r == w).copied())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_risky_words() {
        assert_eq!(risky_label("Delete"), Some("delete"));
        assert_eq!(risky_label("Place your order"), Some("order"));
        assert_eq!(risky_label("Send (Ctrl+Enter)"), Some("send"));
        assert_eq!(risky_label("INSTALL now"), Some("install"));
        assert_eq!(risky_label("Pay $5.00"), Some("pay"));
    }

    #[test]
    fn leaves_ordinary_labels() {
        assert_eq!(risky_label("Sender"), None);
        assert_eq!(risky_label("Ordinary"), None);
        assert_eq!(risky_label("Save"), None);
        assert_eq!(risky_label("Word wrap"), None);
        assert_eq!(risky_label(""), None);
    }
}
