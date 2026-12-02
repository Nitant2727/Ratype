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
    /// "words" or "file".
    pub source: String,
    pub net_wpm: f64,
    pub raw_wpm: f64,
    pub accuracy: f64,
    pub elapsed_ms: u64,
    pub samples: Vec<KeySample>,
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
