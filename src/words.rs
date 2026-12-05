use crate::stats::{Stats, Weak};

/// Chance that a word slot is filled from a focus item rather than the whole list.
const FOCUS_SHARE: f64 = 0.6;
/// A key or pair is a focus only if its score is at least this many times the median.
const STANDOUT: f64 = 1.25;

/// Up to `max` labels of `len` lowercase letters whose score stands out from the median of
/// all eligible entries (`all` sorted by score descending) and pass `keep`. None with
/// fewer than 4.
fn standouts(all: Vec<Weak>, len: usize, max: usize, keep: impl Fn(&Weak) -> bool) -> Vec<String> {
    if all.len() < 4 {
        return Vec::new();
    }
    let median = all[all.len() / 2].score;
    all.into_iter()
        .filter(|w| w.score >= STANDOUT * median)
        .filter(|w| keep(w))
        .map(|w| w.label)
        .filter(|l| l.chars().count() == len && l.chars().all(|c| c.is_ascii_lowercase()))
        .take(max)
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
    /// Standout keys held back as controls, in score order; never drilled.
    pub control: Vec<String>,
    /// The (trained key, control key) pairs of the current block, including new ones.
    pub arms: Vec<(String, String)>,
}

/// Builds `count` (>= 1) words of practice text weighted toward the user's weak
/// letters, weak letter pairs and least-practised letter. Standout keys not yet in
/// `arms` are paired up at random into a trained key and a control key; control keys
/// are left out of the focus.
pub fn generate(
    stats: &Stats,
    arms: &[(String, String)],
    count: usize,
    rng: &mut fastrand::Rng,
) -> Drill {
    let words = list();

    let standout_keys = standouts(stats.weak_keys(usize::MAX), 1, 6, |_| true);
    let mut new_arms = arms.to_vec();
    let mut unassigned: Vec<String> = standout_keys
        .iter()
        .filter(|k| !new_arms.iter().any(|(t, c)| t == *k || c == *k))
        .cloned()
        .collect();
    while unassigned.len() >= 2 {
        let (mut a, mut b) = (unassigned.remove(0), unassigned.remove(0));
        if rng.bool() {
            std::mem::swap(&mut a, &mut b);
        }
        new_arms.push((a, b));
    }
    let controls: Vec<&String> = new_arms.iter().map(|(_, c)| c).collect();
    let is_control = |label: &str| controls.iter().any(|c| c.as_str() == label);

    let mut focus: Vec<String> = Vec::new();
    let keys: Vec<String> = standout_keys.iter().filter(|k| !is_control(k)).take(3).cloned().collect();
    // A pair counts only if it is slower than its second key alone already explains.
    let pairs = standouts(stats.weak_pairs(usize::MAX), 2, 3, |pair| {
        let key = pair.label.chars().nth(1).and_then(|c| stats.get(&c.to_string()));
        key.is_none_or(|key| pair.score >= STANDOUT * key.score)
            && !pair.label.chars().any(|c| is_control(&c.to_string()))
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

    let control = standout_keys.iter().filter(|k| is_control(k)).cloned().collect();
    Drill {
        text: out.join(" "),
        focus,
        control,
        arms: new_arms,
    }
}

/// `count` words picked uniformly from the list, never the same word twice in a row,
/// joined by single spaces.
pub fn benchmark(count: usize, rng: &mut fastrand::Rng) -> String {
    let words = list();
    let mut out: Vec<&str> = Vec::with_capacity(count);
    for _ in 0..count {
        let last = out.last().copied();
        let word = loop {
            let w = words[rng.usize(..words.len())];
            if Some(w) != last {
                break w;
            }
        };
        out.push(word);
    }
    out.join(" ")
}
