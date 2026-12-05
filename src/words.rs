use crate::stats::{Stats, Weak};
use std::collections::HashMap;

/// Chance that a word slot is filled from a focus item rather than the whole list.
const FOCUS_SHARE: f64 = 0.6;
/// A key or pair is a focus only if its score is at least this many times the median.
const STANDOUT: f64 = 1.25;
/// 60000 ms per minute over 5 chars per word.
const MS_PER_WORD_MINUTE: f64 = 12000.0;

/// Labels whose score stands out from the median of all eligible entries (`all` sorted
/// by score descending) and pass `keep`, in score order. None with fewer than 4.
fn stand_out(all: Vec<Weak>, keep: impl Fn(&Weak) -> bool) -> Vec<String> {
    if all.len() < 4 {
        return Vec::new();
    }
    let median = all[all.len() / 2].score;
    all.into_iter()
        .filter(|w| w.score >= STANDOUT * median)
        .filter(|w| keep(w))
        .map(|w| w.label)
        .collect()
}

/// The labels of `stand_out` made of `len` lowercase letters.
fn standouts(all: Vec<Weak>, len: usize, keep: impl Fn(&Weak) -> bool) -> Vec<String> {
    stand_out(all, keep)
        .into_iter()
        .filter(|l| l.chars().count() == len && l.chars().all(|c| c.is_ascii_lowercase()))
        .collect()
}

/// A pair counts only if it is slower than its second key alone already explains.
fn pair_beats_key(stats: &Stats, pair: &Weak) -> bool {
    let key = pair.label.chars().nth(1).and_then(|c| stats.get(&c.to_string()));
    key.is_none_or(|key| pair.score >= STANDOUT * key.score)
}

/// Key and pair counts of a practice stream where each item is followed by one space.
struct Model {
    keys: HashMap<char, usize>,
    pairs: HashMap<(char, char), usize>,
    total: usize,
}

fn model<'a>(items: impl IntoIterator<Item = &'a str>) -> Model {
    let mut m = Model { keys: HashMap::new(), pairs: HashMap::new(), total: 0 };
    for item in items {
        let mut prev = ' ';
        for c in item.chars().chain([' ']) {
            *m.keys.entry(c).or_default() += 1;
            *m.pairs.entry((prev, c)).or_default() += 1;
            m.total += 1;
            prev = c;
        }
    }
    m
}

impl Model {
    /// Share of all keystrokes that are this key (1 char) or pair (2 chars).
    fn freq(&self, label: &str) -> f64 {
        let mut chars = label.chars();
        let count = match (chars.next(), chars.next(), chars.next()) {
            (Some(k), None, None) => self.keys.get(&k).copied().unwrap_or(0),
            (Some(p), Some(k), None) => self.pairs.get(&(p, k)).copied().unwrap_or(0),
            _ => 0,
        };
        if self.total == 0 { 0.0 } else { count as f64 / self.total as f64 }
    }
}

/// How much typing speed making a key or pair as fast as typical would buy.
#[derive(Debug, Clone, PartialEq)]
pub struct Gain {
    pub label: String,
    pub wpm: f64,
}

/// Gains of `labels` (eligible keys and pairs) in the text `model`, sorted by wpm
/// descending then label ascending. None without eligible keys.
fn gains_in<'a>(stats: &Stats, model: &Model, labels: impl IntoIterator<Item = &'a String>) -> Vec<Gain> {
    let keys = stats.weak_keys(usize::MAX);
    if keys.is_empty() {
        return Vec::new();
    }
    let s = keys[keys.len() / 2].score;
    let mut means: Vec<f64> = keys.iter().map(|k| k.mean_ms).collect();
    means.sort_by(f64::total_cmp);
    let m = means[means.len() / 2];
    // Summed in char order so the same inputs always give the same float.
    let mut chars: Vec<char> = model.keys.keys().copied().collect();
    chars.sort_unstable();
    let t: f64 = chars
        .iter()
        .map(|c| {
            let ms = keys.iter().find(|k| k.label.chars().eq([*c])).map_or(m, |k| k.mean_ms);
            model.freq(&c.to_string()) * ms
        })
        .sum();
    let pairs = stats.weak_pairs(usize::MAX);
    let pair_median = pairs.get(pairs.len() / 2).map_or(0.0, |p| p.score);

    let mut out: Vec<Gain> = labels
        .into_iter()
        .filter_map(|label| {
            let w = stats.get(label)?;
            let excess = match label.chars().nth(1) {
                None => w.score - s,
                Some(c) => w.score - stats.get(&c.to_string()).map_or(pair_median, |k| k.score),
            }
            .max(0.0);
            let fixed = t - model.freq(label) * excess;
            (fixed > 0.0).then(|| Gain {
                label: label.clone(),
                wpm: MS_PER_WORD_MINUTE / fixed - MS_PER_WORD_MINUTE / t,
            })
        })
        .collect();
    out.sort_by(|a, b| b.wpm.total_cmp(&a.wpm).then_with(|| a.label.cmp(&b.label)));
    out
}

/// The wpm gain of `label` in `gains`, 0.0 when it has none.
fn gain_of(gains: &[Gain], label: &str) -> f64 {
    gains.iter().find(|g| g.label == label).map_or(0.0, |g| g.wpm)
}

/// Sum of the wpm gains of `focus`; 0.0 (not -0.0) when there are none.
fn worth(gains: &[Gain], focus: &[String]) -> f64 {
    focus.iter().fold(0.0, |sum, f| sum + gain_of(gains, f))
}

/// Orders `labels` by wpm gain descending; equal gains keep their order.
fn by_gain(mut labels: Vec<String>, gains: &[Gain]) -> Vec<String> {
    labels.sort_by(|a, b| gain_of(gains, b).total_cmp(&gain_of(gains, a)));
    labels
}

/// Speed gain of every standout key and pair in the word list, largest first.
pub fn gains(stats: &Stats) -> Vec<Gain> {
    let keys = standouts(stats.weak_keys(usize::MAX), 1, |_| true);
    let pairs = standouts(stats.weak_pairs(usize::MAX), 2, |p| pair_beats_key(stats, p));
    gains_in(stats, &model(list()), keys.iter().chain(&pairs))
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
    /// Sum of the wpm gains of the focus keys and pairs.
    pub worth_wpm: f64,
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

    let key_candidates = standouts(stats.weak_keys(usize::MAX), 1, |_| true);
    let pair_candidates = standouts(stats.weak_pairs(usize::MAX), 2, |p| pair_beats_key(stats, p));
    let gains = gains_in(stats, &model(words.iter().copied()), key_candidates.iter().chain(&pair_candidates));

    let standout_keys: Vec<String> = by_gain(key_candidates, &gains).into_iter().take(6).collect();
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
    let pairs: Vec<String> = pair_candidates
        .into_iter()
        .filter(|pair| !pair.chars().any(|c| is_control(&c.to_string())))
        .collect();
    let pairs = by_gain(pairs, &gains).into_iter().take(3);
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
    // The least-seen letter is never eligible, so it has no gain.
    let worth_wpm = worth(&gains, &focus);
    Drill {
        text: out.join(" "),
        focus,
        control,
        arms: new_arms,
        worth_wpm,
    }
}

/// Builds practice text of at least `chars` (>= 1) chars from `tokens` (non-empty),
/// weighted toward the user's weak keys and pairs that occur in them, symbols included.
pub fn generate_code(stats: &Stats, tokens: &[String], chars: usize, rng: &mut fastrand::Rng) -> Drill {
    let all: Vec<&str> = tokens.iter().map(String::as_str).collect();
    let occurs = |label: &str| all.iter().any(|t| t.contains(label));
    let typed = |c: char| c != ' ' && c != '\n';

    let keys = stand_out(stats.weak_keys(usize::MAX), |w| {
        let mut chars = w.label.chars();
        matches!((chars.next(), chars.next()), (Some(c), None) if typed(c)) && occurs(&w.label)
    });
    let pairs = stand_out(stats.weak_pairs(usize::MAX), |p| {
        pair_beats_key(stats, p) && p.label.chars().all(typed) && occurs(&p.label)
    });
    let gains = gains_in(stats, &model(all.iter().copied()), keys.iter().chain(&pairs));
    let focus: Vec<String> = by_gain(keys, &gains)
        .into_iter()
        .take(4)
        .chain(by_gain(pairs, &gains).into_iter().take(3))
        .collect();

    let pools: Vec<Vec<&str>> = focus
        .iter()
        .map(|f| all.iter().copied().filter(|t| t.contains(f.as_str())).collect())
        .collect();

    let mut out: Vec<&str> = Vec::new();
    let mut len = 0;
    while len < chars {
        let pool: &[&str] = if !pools.is_empty() && rng.f64() < FOCUS_SHARE {
            &pools[rng.usize(..pools.len())]
        } else {
            &all
        };
        let last = out.last().copied();
        let differs = |pool: &[&str]| pool.iter().any(|t| Some(*t) != last);
        // A focus pool holding only the previous token falls back to the whole list; a
        // whole list holding only the previous token has to repeat it.
        let pool = if differs(pool) { pool } else { &all[..] };
        let token = loop {
            let t = pool[rng.usize(..pool.len())];
            if Some(t) != last || !differs(pool) {
                break t;
            }
        };
        len += token.chars().count() + usize::from(!out.is_empty());
        out.push(token);
    }

    let worth_wpm = worth(&gains, &focus);
    Drill {
        text: out.join(" "),
        focus,
        control: Vec::new(),
        arms: Vec::new(),
        worth_wpm,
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
