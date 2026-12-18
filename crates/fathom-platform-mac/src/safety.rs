//! Risk checks that need no macOS API, so they run (and are tested) on any host.
//! Word lists and the prefix-match rule are ported from OpenDive's ActionRisk.swift
//! (MIT, commit e6b7153); see docs/REFERENCES.md.

const VERBS: &[&str] = &[
    "send",
    "delete",
    "erase",
    "empty trash",
    "pay",
    "buy",
    "purchase",
    "allow",
    "grant access",
    "authorize",
    "share",
    "post",
    "reply all",
    "subscribe",
    "place order",
    "publish",
    "submit",
    "move to trash",
    "transfer money",
    "install",
    "log in",
    "sign in",
];
const CJK: &[&str] = &[
    "允许",
    "授权",
    "共享",
    "订阅",
    "发送",
    "删除",
    "永久删除",
    "清空废纸篓",
    "付款",
    "支付",
    "购买",
    "提交",
    "发布",
    "确认下单",
    "转账",
];

/// True if a control's label starts with a risky verb ("Send", "Delete 3 items", "Pay now").
/// "Sender" or "Payment history" do not match: the verb must end at a word boundary.
pub fn risky_label(label: &str) -> bool {
    let t = label.trim().to_lowercase();
    VERBS.iter().any(|v| {
        t.strip_prefix(v)
            .is_some_and(|rest| rest.chars().next().is_none_or(|c| !c.is_alphanumeric()))
    }) || CJK.iter().any(|v| t.starts_with(v))
}

/// Return/Enter, or Cmd+Delete, can confirm or destroy: ask first.
pub fn risky_chord(chord: &[String]) -> bool {
    let n: Vec<String> = chord.iter().map(|s| s.to_lowercase()).collect();
    let has = |names: &[&str]| n.iter().any(|k| names.contains(&k.as_str()));
    has(&["return", "enter"])
        || (has(&["cmd", "command", "meta", "super"])
            && has(&["delete", "backspace", "forwarddelete"]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn labels() {
        assert!(risky_label("Send"));
        assert!(risky_label("  Delete 3 items"));
        assert!(risky_label("Pay"));
        assert!(risky_label("发送"));
        assert!(!risky_label("Sender"));
        assert!(!risky_label("Payment history"));
        assert!(!risky_label("Open"));
    }
    #[test]
    fn chords() {
        let c = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(risky_chord(&c(&["return"])));
        assert!(risky_chord(&c(&["cmd", "backspace"])));
        assert!(!risky_chord(&c(&["cmd", "c"])));
    }
}
