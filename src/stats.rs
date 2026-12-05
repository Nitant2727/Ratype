use crate::sample::KeySample;
use std::{
    collections::HashMap,
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

/// A key or pair needs at least this many attempts before it can be ranked as weak.
pub const MIN_ATTEMPTS: u32 = 8;
/// A key or pair needs at least this many clean timings before it can be ranked as weak.
pub const MIN_TIMED: u32 = 4;

/// Error rate is a running mean over at most this many recent attempts.
const ERROR_WINDOW: u32 = 50;
/// Mean time is a running mean over at most this many recent timings.
const TIME_WINDOW: u32 = 30;

/// One finished test, stored as one JSON line in the history file.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TestRecord {
    /// Unix seconds.
    pub ts: u64,
    /// "words", "bench" or "file".
    pub source: String,
    pub net_wpm: f64,
    pub raw_wpm: f64,
    pub accuracy: f64,
    pub elapsed_ms: u64,
    pub samples: Vec<KeySample>,
    /// The (trained key, control key) pairs of the current block so far.
    #[serde(default)]
    pub arms: Vec<(String, String)>,
}

/// Where the history file lives: `$RATYPE_DATA_DIR/history.jsonl` when that is set,
/// else `<data dir>/ratype/history.jsonl`.
pub fn history_path() -> Option<PathBuf> {
    match std::env::var_os("RATYPE_DATA_DIR") {
        Some(dir) if !dir.is_empty() => Some(PathBuf::from(dir).join("history.jsonl")),
        _ => dirs::data_dir().map(|d| d.join("ratype").join("history.jsonl")),
    }
}

/// Reads every record in the history file. A missing file is an empty history; blank
/// or unparsable lines (such as a line torn by a crash) are skipped.
pub fn load_history(path: &Path) -> io::Result<Vec<TestRecord>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    Ok(text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect())
}

/// Appends one record to the history file as a single JSON line. If the file ends in a
/// torn line (a crash mid-write), the record starts on a new line so it is not lost too.
pub fn append_record(path: &Path, record: &TestRecord) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let mut file = fs::OpenOptions::new().create(true).read(true).append(true).open(path)?;
    let mut line = String::new();
    if file.metadata()?.len() > 0 {
        let mut last = [0u8];
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
        if last[0] != b'\n' {
            line.push('\n');
        }
    }
    line.push_str(&serde_json::to_string(record).map_err(io::Error::other)?);
    line.push('\n');
    file.write_all(line.as_bytes())
}

/// The current numbers for one key or pair.
#[derive(Debug, Clone, PartialEq)]
pub struct Weak {
    /// 1 char for a key, 2 chars for a pair (prev then key).
    pub label: String,
    pub mean_ms: f64,
    /// 0.0..=1.0
    pub error_rate: f64,
    pub attempts: u32,
    pub timed: u32,
    pub score: f64,
}

#[derive(Debug, Clone, Copy, Default)]
struct Agg {
    attempts: u32,
    timed: u32,
    error_rate: f64,
    mean_ms: f64,
}

impl Agg {
    fn add(&mut self, sample: &KeySample) {
        self.attempts += 1;
        let e = if sample.correct { 0.0 } else { 1.0 };
        self.error_rate += (e - self.error_rate) / self.attempts.min(ERROR_WINDOW) as f64;
        if let Some(ms) = sample.ms {
            self.timed += 1;
            self.mean_ms += (ms as f64 - self.mean_ms) / self.timed.min(TIME_WINDOW) as f64;
        }
    }

    fn eligible(&self) -> bool {
        self.attempts >= MIN_ATTEMPTS && self.timed >= MIN_TIMED
    }

    fn weak(&self, label: String) -> Weak {
        Weak {
            label,
            mean_ms: self.mean_ms,
            error_rate: self.error_rate,
            attempts: self.attempts,
            timed: self.timed,
            score: self.mean_ms * (1.0 + 3.0 * self.error_rate),
        }
    }
}

/// Recency-weighted per-key and per-pair statistics.
#[derive(Debug, Clone, Default)]
pub struct Stats {
    keys: HashMap<char, Agg>,
    pairs: HashMap<(char, char), Agg>,
}

impl Stats {
    /// Aggregates every sample of every record, oldest first.
    pub fn from_history(history: &[TestRecord]) -> Stats {
        let mut stats = Stats::default();
        for record in history {
            stats.record(&record.samples);
        }
        stats
    }

    /// Adds samples, in order, to the key and pair aggregates.
    pub fn record(&mut self, samples: &[KeySample]) {
        for sample in samples {
            self.keys.entry(sample.key).or_default().add(sample);
            if let Some(prev) = sample.prev {
                self.pairs.entry((prev, sample.key)).or_default().add(sample);
            }
        }
    }

    /// The numbers for a key (1-char label) or pair (2-char label), eligible or not.
    pub fn get(&self, label: &str) -> Option<Weak> {
        let mut chars = label.chars();
        match (chars.next(), chars.next(), chars.next()) {
            (Some(k), None, None) => self.keys.get(&k).map(|a| a.weak(label.to_string())),
            (Some(p), Some(k), None) => self.pairs.get(&(p, k)).map(|a| a.weak(label.to_string())),
            _ => None,
        }
    }

    /// Eligible keys, weakest first, at most `n`.
    pub fn weak_keys(&self, n: usize) -> Vec<Weak> {
        rank(self.keys.iter().map(|(k, a)| (k.to_string(), a)), n)
    }

    /// Eligible pairs, weakest first, at most `n`.
    pub fn weak_pairs(&self, n: usize) -> Vec<Weak> {
        rank(self.pairs.iter().map(|((p, k), a)| (format!("{p}{k}"), a)), n)
    }

    /// The letter a-z with the fewest attempts, if it has fewer than `MIN_ATTEMPTS`.
    pub fn least_seen_letter(&self) -> Option<char> {
        let attempts = |c: char| self.keys.get(&c).map_or(0, |a| a.attempts);
        // min_by_key keeps the first of equal minimums, so ties go to the earlier letter.
        let letter = ('a'..='z').min_by_key(|&c| attempts(c))?;
        (attempts(letter) < MIN_ATTEMPTS).then_some(letter)
    }
}

fn rank<'a>(aggs: impl Iterator<Item = (String, &'a Agg)>, n: usize) -> Vec<Weak> {
    let mut weak: Vec<Weak> = aggs
        .filter(|(_, a)| a.eligible())
        .map(|(label, a)| a.weak(label))
        .collect();
    weak.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.label.cmp(&b.label)));
    weak.truncate(n);
    weak
}

/// How much the top weak keys (or pairs) agree between two halves of the history
/// (even-indexed and odd-indexed records): the share of the top `top` labels found in
/// both. None with fewer than 10 records or when either half has fewer than `top`.
pub fn stability(history: &[TestRecord], top: usize, pairs: bool) -> Option<f64> {
    if history.len() < 10 {
        return None;
    }
    let half = |parity: usize| -> Vec<String> {
        // Same as Stats::from_history on this half, without cloning the records.
        let mut stats = Stats::default();
        for record in history.iter().skip(parity).step_by(2) {
            stats.record(&record.samples);
        }
        let weak = if pairs { stats.weak_pairs(top) } else { stats.weak_keys(top) };
        weak.into_iter().map(|w| w.label).collect()
    };
    let (even, odd) = (half(0), half(1));
    if even.len() < top || odd.len() < top {
        return None;
    }
    let shared = even.iter().filter(|label| odd.contains(label)).count();
    Some(shared as f64 / top as f64)
}

/// Training tests per block of the drill experiment.
pub const BLOCK: usize = 40;
/// Training tests in each before/after window of the drill experiment.
pub const WINDOW: usize = 8;
/// A key needs at least this many timed samples in a window to be measured there.
pub const MIN_WINDOW_SAMPLES: usize = 8;

/// Next key pressed more than this long after the previous one is a pause, not rollover.
const MAX_ROLLOVER_GAP_MS: u32 = 2000;
/// Rollover share is not shown with fewer pairs than this.
const MIN_ROLLOVER_PAIRS: u32 = 20;

/// How often the next key went down before the previous one came up.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rollover {
    pub overlapped: u32,
    pub pairs: u32,
}

impl Rollover {
    /// overlapped / pairs; None with fewer than 20 pairs.
    pub fn share(&self) -> Option<f64> {
        (self.pairs >= MIN_ROLLOVER_PAIRS).then(|| self.overlapped as f64 / self.pairs as f64)
    }
}

/// Consecutive samples (a, b) where a's release was seen and b came within the pause
/// limit, with whether b was pressed before a was released.
fn key_pairs(samples: &[KeySample]) -> impl Iterator<Item = (&KeySample, &KeySample, bool)> {
    samples.windows(2).filter_map(|w| {
        let (a, b) = (&w[0], &w[1]);
        let up = a.up?;
        (b.at.saturating_sub(a.at) <= MAX_ROLLOVER_GAP_MS).then_some((a, b, b.at < up))
    })
}

pub fn rollover(samples: &[KeySample]) -> Rollover {
    let mut r = Rollover::default();
    for (_, _, overlapped) in key_pairs(samples) {
        r.pairs += 1;
        r.overlapped += overlapped as u32;
    }
    r
}

/// Rollover over every record of any source; pairs never span records.
pub fn rollover_history(history: &[TestRecord]) -> Rollover {
    history.iter().fold(Rollover::default(), |acc, record| {
        let r = rollover(&record.samples);
        Rollover {
            overlapped: acc.overlapped + r.overlapped,
            pairs: acc.pairs + r.pairs,
        }
    })
}

/// A key pair (prev then next) and how often it was typed with overlap.
#[derive(Debug, Clone, PartialEq)]
pub struct Staccato {
    pub label: String,
    pub share: f64,
    pub count: u32,
}

/// Correctly typed key pairs seen at least `MIN_ATTEMPTS` times, least overlapped first, at most `n`.
pub fn staccato_pairs(history: &[TestRecord], n: usize) -> Vec<Staccato> {
    let mut agg: HashMap<String, (u32, u32)> = HashMap::new();
    for record in history {
        for (a, b, overlapped) in key_pairs(&record.samples) {
            if a.correct && b.correct {
                let e = agg.entry(format!("{}{}", a.key, b.key)).or_default();
                e.0 += 1;
                e.1 += overlapped as u32;
            }
        }
    }
    let mut out: Vec<Staccato> = agg
        .into_iter()
        .filter(|(_, (count, _))| *count >= MIN_ATTEMPTS)
        .map(|(label, (count, overlapped))| Staccato {
            label,
            share: overlapped as f64 / count as f64,
            count,
        })
        .collect();
    out.sort_by(|a, b| {
        a.share
            .total_cmp(&b.share)
            .then_with(|| b.count.cmp(&a.count))
            .then_with(|| a.label.cmp(&b.label))
    });
    out.truncate(n);
    out
}

/// Records with source "words" or "bench", in file order.
fn training(history: &[TestRecord]) -> Vec<&TestRecord> {
    history
        .iter()
        .filter(|r| r.source == "words" || r.source == "bench")
        .collect()
}

/// Benchmark tests come after every 3 word tests.
const BENCH_EVERY: usize = 3;

/// Whether the next training test should be a benchmark: there has been none yet, or at
/// least 3 word tests came after the last one.
pub fn bench_due(history: &[TestRecord]) -> bool {
    let tests = training(history);
    match tests.iter().rposition(|r| r.source == "bench") {
        None => true,
        Some(last) => tests[last + 1..].iter().filter(|r| r.source == "words").count() >= BENCH_EVERY,
    }
}

/// Mean net WPM of the most recent `last` benchmarks; None without any.
pub fn bench_average(history: &[TestRecord], last: usize) -> Option<f64> {
    let wpm: Vec<f64> = history
        .iter()
        .rev()
        .filter(|r| r.source == "bench")
        .take(last)
        .map(|r| r.net_wpm)
        .collect();
    (!wpm.is_empty()).then(|| wpm.iter().sum::<f64>() / wpm.len() as f64)
}

/// The (trained, control) pairs of the current block; empty when a new block starts.
pub fn current_arms(history: &[TestRecord]) -> Vec<(String, String)> {
    let tests = training(history);
    if tests.len() % BLOCK == 0 {
        return Vec::new();
    }
    tests.last().map_or_else(Vec::new, |r| r.arms.clone())
}

/// What drilling did to trained keys compared with their randomly chosen control keys.
#[derive(Debug, Clone, PartialEq)]
pub struct Proof {
    /// How many (trained, control) pairs were measured.
    pub pairs: u32,
    /// Mean speed gain of the trained keys, ms per key (positive = faster).
    pub trained_ms: f64,
    /// Mean speed gain of the control keys.
    pub control_ms: f64,
    /// Mean of (trained gain - control gain).
    pub diff_ms: f64,
    /// Standard error of `diff_ms`; None with one pair.
    pub se_ms: Option<f64>,
}

/// Mean timed ms of `key` over `tests`; None with fewer than `MIN_WINDOW_SAMPLES` timings.
fn window_speed(key: char, tests: &[&TestRecord]) -> Option<f64> {
    let ms: Vec<u32> = tests
        .iter()
        .flat_map(|r| &r.samples)
        .filter(|s| s.key == key)
        .filter_map(|s| s.ms)
        .collect();
    (ms.len() >= MIN_WINDOW_SAMPLES).then(|| ms.iter().map(|&m| m as f64).sum::<f64>() / ms.len() as f64)
}

/// Compares trained and control keys over every completed block; None when no pair could be measured.
pub fn proof(history: &[TestRecord]) -> Option<Proof> {
    let tests = training(history);
    let single = |label: &str| {
        let mut chars = label.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) => Some(c),
            _ => None,
        }
    };
    let mut gains: Vec<(f64, f64)> = Vec::new();
    for b in 0..tests.len() / BLOCK {
        let (start, end) = (b * BLOCK, (b + 1) * BLOCK);
        let after = &tests[end - WINDOW..end];
        for pair in &tests[end - 1].arms {
            let (Some(t), Some(c)) = (single(&pair.0), single(&pair.1)) else {
                continue;
            };
            let Some(assigned) = (start..end).find(|&i| tests[i].arms.contains(pair)) else {
                continue;
            };
            if assigned > end - 2 * WINDOW {
                continue;
            }
            let before = &tests[assigned.saturating_sub(WINDOW)..assigned];
            if before.is_empty() {
                continue;
            }
            let gain = |key| Some(window_speed(key, before)? - window_speed(key, after)?);
            if let (Some(gt), Some(gc)) = (gain(t), gain(c)) {
                gains.push((gt, gc));
            }
        }
    }
    if gains.is_empty() {
        return None;
    }
    let n = gains.len() as f64;
    let mean = |v: &mut dyn Iterator<Item = f64>| v.sum::<f64>() / n;
    let diff_ms = mean(&mut gains.iter().map(|g| g.0 - g.1));
    let se_ms = (gains.len() >= 2).then(|| {
        let var = gains.iter().map(|g| (g.0 - g.1 - diff_ms).powi(2)).sum::<f64>() / (n - 1.0);
        var.sqrt() / n.sqrt()
    });
    Some(Proof {
        pairs: gains.len() as u32,
        trained_ms: mean(&mut gains.iter().map(|g| g.0)),
        control_ms: mean(&mut gains.iter().map(|g| g.1)),
        diff_ms,
        se_ms,
    })
}
