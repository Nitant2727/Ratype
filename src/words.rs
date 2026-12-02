use crate::stats::{Stats, Weak};

/// Chance that a word slot is filled from a focus item rather than the whole list.
const FOCUS_SHARE: f64 = 0.6;
/// A key or pair is a focus only if its score is at least this many times the median.
const STANDOUT: f64 = 1.25;

/// Up to 3 labels of `len` lowercase letters whose score stands out from the median of
/// all eligible entries (`all` sorted by score descending) and pass `keep`. None with
/// fewer than 4.
fn standouts(all: Vec<Weak>, len: usize, keep: impl Fn(&Weak) -> bool) -> Vec<String> {
    if all.len() < 4 {
        return Vec::new();
    }
    let median = all[all.len() / 2].score;
    all.into_iter()
        .filter(|w| w.score >= STANDOUT * median)
        .filter(|w| keep(w))
        .map(|w| w.label)
        .filter(|l| l.chars().count() == len && l.chars().all(|c| c.is_ascii_lowercase()))
        .take(3)
        .collect()
}

/// The embedded word list.
pub fn list() -> Vec<&'static str> {
    include_str!("wordlist.txt")
        .lines()
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .collect()
}

/// One generated practice text and what it trains.
#[derive(Debug, Clone, PartialEq)]
pub struct Drill {
    /// Words joined by single spaces.
    pub text: String,
    /// What this drill trains, in order; empty when there is no data yet.
    pub focus: Vec<String>,
}

/// Builds `count` (>= 1) words of practice text weighted toward the user's weak
/// letters, weak letter pairs and least-practised letter.
pub fn generate(stats: &Stats, count: usize, rng: &mut fastrand::Rng) -> Drill {
    let words = list();

    let mut focus: Vec<String> = Vec::new();
    let keys = standouts(stats.weak_keys(usize::MAX), 1, |_| true);
    // A pair counts only if it is slower than its second key alone already explains.
    let pairs = standouts(stats.weak_pairs(usize::MAX), 2, |pair| {
        let key = pair.label.chars().nth(1).and_then(|c| stats.get(&c.to_string()));
        key.is_none_or(|key| pair.score >= STANDOUT * key.score)
    });
    let least = stats.least_seen_letter().map(|c| c.to_string());
    for label in keys.into_iter().chain(pairs).chain(least) {
        if !focus.contains(&label) {
            focus.push(label);
        }
    }
    focus.retain(|f| words.iter().any(|w| w.contains(f.as_str())));

    // Words containing each focus item, so a slot can pick from them directly.
    let pools: Vec<Vec<&str>> = focus
        .iter()
        .map(|f| words.iter().copied().filter(|w| w.contains(f.as_str())).collect())
        .collect();

    let mut out: Vec<&str> = Vec::with_capacity(count);
    for _ in 0..count {
        let pool: &[&str] = if !pools.is_empty() && rng.f64() < FOCUS_SHARE {
            &pools[rng.usize(..pools.len())]
        } else {
            &words
        };
        let last = out.last().copied();
        // A focus pool of one word equal to the previous word cannot give a different
        // word, so fall back to the whole list instead of looping forever.
        let pool = if pool.len() == 1 && last == Some(pool[0]) { &words[..] } else { pool };
        let word = loop {
            let w = pool[rng.usize(..pool.len())];
            if Some(w) != last {
                break w;
            }
        };
        out.push(word);
    }

    Drill { text: out.join(" "), focus }
}
