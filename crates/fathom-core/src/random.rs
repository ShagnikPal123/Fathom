//! Tiny random helpers for "write random numbers" style requests. Not for security: the
//! values only need to look arbitrary. Std only (no `rand` dependency): xorshift64* seeded
//! from the clock and a stack address.

use std::cell::Cell;
use std::time::{SystemTime, UNIX_EPOCH};

thread_local! {
    static STATE: Cell<u64> = const { Cell::new(0) };
}

fn next_u64() -> u64 {
    STATE.with(|s| {
        let mut x = s.get();
        if x == 0 {
            let t = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0x9E37_79B9_7F4A_7C15);
            let addr = std::ptr::from_ref(&x) as usize as u64;
            x = (t ^ addr.rotate_left(32)) | 1;
        }
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        s.set(x);
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    })
}

/// A number in `lo..=hi` (swapped if given backwards).
pub fn range(lo: i64, hi: i64) -> i64 {
    let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
    let span = (hi - lo) as u64 + 1;
    lo + (next_u64() % span) as i64
}

const WORDS: &[&str] = &[
    "river", "lantern", "maple", "orbit", "copper", "meadow", "falcon", "pixel", "harbor",
    "velvet", "ember", "quartz", "willow", "comet", "anchor", "breeze", "cobalt", "dune", "fable",
    "glacier", "juniper", "kettle", "marble", "nimbus", "otter", "prism", "ripple", "saffron",
    "thistle", "umber",
];

/// `count` numbers between `lo` and `hi`, separated by spaces.
pub fn numbers(count: usize, lo: i64, hi: i64) -> String {
    (0..count.max(1))
        .map(|_| range(lo, hi).to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

/// `count` digits with no separators.
pub fn digits(count: usize) -> String {
    (0..count.max(1))
        .map(|_| char::from(b'0' + range(0, 9) as u8))
        .collect()
}

/// `count` lowercase letters with no separators.
pub fn letters(count: usize) -> String {
    (0..count.max(1))
        .map(|_| char::from(b'a' + range(0, 25) as u8))
        .collect()
}

/// `count` words from a small list, separated by spaces.
pub fn words(count: usize) -> String {
    (0..count.max(1))
        .map(|_| WORDS[range(0, WORDS.len() as i64 - 1) as usize])
        .collect::<Vec<_>>()
        .join(" ")
}

/// What was asked for in a phrase like "write 8 random numbers between 1 and 50":
/// the text to type, or `None` if the phrase is not a request for random values.
/// `l` is the lowercased phrase.
pub fn generate_for(l: &str) -> Option<String> {
    if !l.contains("random") {
        return None;
    }
    let has = |w: &str| l.split(|c: char| !c.is_alphanumeric()).any(|t| t == w);
    // Only phrases that clearly ask for text to be written.
    let writes = [
        "write", "type", "enter", "input", "put", "say", "insert", "add",
    ]
    .iter()
    .any(|v| has(v));
    if !writes {
        return None;
    }
    let toks: Vec<&str> = l
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .filter(|t| !t.is_empty())
        .collect();
    let nums: Vec<i64> = toks.iter().filter_map(|t| t.parse().ok()).collect();
    let (lo, hi, count) = if let Some(i) = toks.iter().position(|t| *t == "between") {
        let r: Vec<i64> = toks[i..].iter().filter_map(|t| t.parse().ok()).collect();
        if r.len() >= 2 {
            let before: Vec<i64> = toks[..i].iter().filter_map(|t| t.parse().ok()).collect();
            (r[0], r[1], before.first().copied())
        } else {
            (1, 100, nums.first().copied())
        }
    } else {
        (1, 100, nums.first().copied())
    };
    let n = |default: usize| -> usize { count.map_or(default, |c| c.clamp(1, 200) as usize) };
    if has("digits") || has("digit") {
        Some(digits(n(8)))
    } else if has("letters") || has("letter") {
        Some(letters(n(8)))
    } else if has("words") || has("word") {
        Some(words(n(3)))
    } else if has("numbers") {
        Some(numbers(n(5), lo, hi))
    } else if has("number") {
        Some(numbers(n(1), lo, hi))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_stays_inside() {
        for _ in 0..500 {
            let v = range(3, 7);
            assert!((3..=7).contains(&v));
        }
        assert_eq!(range(5, 5), 5);
    }

    #[test]
    fn numbers_have_the_requested_count() {
        let s = numbers(6, 1, 9);
        assert_eq!(s.split(' ').count(), 6);
        assert!(
            s.split(' ')
                .all(|t| (1..=9).contains(&t.parse::<i64>().unwrap()))
        );
    }

    #[test]
    fn two_runs_are_not_always_identical() {
        let a: Vec<String> = (0..8).map(|_| digits(12)).collect();
        assert!(a.iter().any(|x| x != &a[0]));
    }

    #[test]
    fn phrases() {
        let n = generate_for("write random numbers").unwrap();
        assert_eq!(n.split(' ').count(), 5);
        let d = generate_for("type 10 random digits").unwrap();
        assert_eq!(d.len(), 10);
        assert!(d.chars().all(|c| c.is_ascii_digit()));
        let b = generate_for("write 4 random numbers between 10 and 20").unwrap();
        let v: Vec<i64> = b.split(' ').map(|t| t.parse().unwrap()).collect();
        assert_eq!(v.len(), 4);
        assert!(v.iter().all(|x| (10..=20).contains(x)));
        assert_eq!(
            generate_for("write 3 random words")
                .unwrap()
                .split(' ')
                .count(),
            3
        );
        assert!(generate_for("click a random game").is_none());
        assert!(generate_for("write a poem").is_none());
    }
}
