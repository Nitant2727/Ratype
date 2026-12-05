//! Keybinding drill: the app shows what a binding does, the user presses its keys, and
//! bindings the user is slow or wrong on come up more often.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::{
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Char(char),
    Esc,
    Enter,
    Tab,
    Backspace,
}

/// One key press as a chord: Ctrl and Alt matter, Shift does not (the character carries its case).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Chord {
    pub ctrl: bool,
    pub alt: bool,
    pub key: Key,
}

impl Chord {
    /// None for release events and for keys that are not a character, Esc, Enter, Tab or Backspace.
    pub fn from_event(event: &KeyEvent) -> Option<Chord> {
        if event.kind == KeyEventKind::Release {
            return None;
        }
        let ctrl = event.modifiers.contains(KeyModifiers::CONTROL);
        let alt = event.modifiers.contains(KeyModifiers::ALT);
        let key = match event.code {
            KeyCode::Char(c) if ctrl => Key::Char(c.to_ascii_lowercase()),
            KeyCode::Char(c) => Key::Char(c),
            KeyCode::Esc => Key::Esc,
            KeyCode::Enter => Key::Enter,
            KeyCode::Tab => Key::Tab,
            KeyCode::Backspace => Key::Backspace,
            _ => return None,
        };
        Some(Chord { ctrl, alt, key })
    }
}

fn plain(key: Key) -> Chord {
    Chord { ctrl: false, alt: false, key }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notation {
    Vim,
    Emacs,
}

/// Parses a key sequence written in Vim or Emacs notation.
pub fn parse(notation: Notation, text: &str) -> Result<Vec<Chord>, String> {
    match notation {
        Notation::Vim => parse_vim(text),
        Notation::Emacs => parse_emacs(text),
    }
}

/// The chord a `<...>` form at the start of `rest` stands for, and its length in chars.
fn vim_form(rest: &[char]) -> Option<(Chord, usize)> {
    let close = rest.iter().position(|&c| c == '>')?;
    let inner: String = rest[1..close].iter().collect();
    let named = match inner.to_ascii_lowercase().as_str() {
        "esc" => Some(Key::Esc),
        "cr" => Some(Key::Enter),
        "tab" => Some(Key::Tab),
        "bs" => Some(Key::Backspace),
        "space" => Some(Key::Char(' ')),
        _ => None,
    };
    if let Some(key) = named {
        return Some((plain(key), close + 1));
    }
    // <C-x>, <M-x>, <A-x>: exactly one character after the prefix.
    let inner: Vec<char> = inner.chars().collect();
    if inner.len() != 3 || inner[1] != '-' {
        return None;
    }
    let x = inner[2];
    let chord = match inner[0].to_ascii_lowercase() {
        'c' => Chord { ctrl: true, alt: false, key: Key::Char(x.to_ascii_lowercase()) },
        'm' | 'a' => Chord { ctrl: false, alt: true, key: Key::Char(x) },
        _ => return None,
    };
    Some((chord, close + 1))
}

fn parse_vim(text: &str) -> Result<Vec<Chord>, String> {
    if text.is_empty() {
        return Err("empty key sequence".into());
    }
    if text.contains(' ') {
        return Err(format!("\"{text}\" contains a space; write it as <Space>"));
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '<' {
            if let Some((chord, len)) = vim_form(&chars[i..]) {
                out.push(chord);
                i += len;
                continue;
            }
        }
        out.push(plain(Key::Char(chars[i])));
        i += 1;
    }
    Ok(out)
}

fn parse_emacs(text: &str) -> Result<Vec<Chord>, String> {
    if text.is_empty() {
        return Err("empty key sequence".into());
    }
    text.split(' ').map(parse_emacs_chord).collect()
}

fn parse_emacs_chord(chord: &str) -> Result<Chord, String> {
    let (mut ctrl, mut alt) = (false, false);
    let mut rest = chord;
    // A prefix is only a prefix when a key follows it, so "M--" is alt + '-'.
    loop {
        if rest.len() > 2 && rest.starts_with("C-") {
            ctrl = true;
            rest = &rest[2..];
        } else if rest.len() > 2 && rest.starts_with("M-") {
            alt = true;
            rest = &rest[2..];
        } else {
            break;
        }
    }
    let key = match rest {
        "SPC" => Key::Char(' '),
        "RET" => Key::Enter,
        "TAB" => Key::Tab,
        "DEL" => Key::Backspace,
        "ESC" => Key::Esc,
        _ => {
            let mut chars = rest.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if ctrl => Key::Char(c.to_ascii_lowercase()),
                (Some(c), None) => Key::Char(c),
                _ => return Err(format!("\"{chord}\" is not a key chord")),
            }
        }
    };
    Ok(Chord { ctrl, alt, key })
}

/// One binding to drill.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    /// The first alternative, as written; identifies the card in history.
    pub keys: String,
    pub what: String,
    /// Every alternative, parsed.
    pub answers: Vec<Vec<Chord>>,
}

/// Parses a card list: one `keys :: what` per line, alternatives separated by ` | `.
pub fn cards(notation: Notation, text: &str) -> Result<Vec<Card>, String> {
    let mut out: Vec<Card> = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let n = n + 1;
        let line = line.trim();
        if line.is_empty() || (line.starts_with('#') && !line.contains(" :: ")) {
            continue;
        }
        let Some((keys, what)) = line.split_once(" :: ") else {
            return Err(format!("line {n}: expected \"keys :: what\""));
        };
        let what = what.trim();
        let alternatives: Vec<&str> = keys.split(" | ").collect();
        let answers = alternatives
            .iter()
            .map(|alt| parse(notation, alt))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("line {n}: {e}"))?;
        let first = alternatives[0];
        if out.iter().any(|c| c.keys == first) {
            return Err(format!("line {n}: \"{first}\" already has a card"));
        }
        out.push(Card { keys: first.to_string(), what: what.to_string(), answers });
    }
    Ok(out)
}

/// The built-in card list for "vim" or "emacs".
pub fn builtin(set: &str) -> Option<(Notation, &'static str)> {
    match set {
        "vim" => Some((Notation::Vim, include_str!("keys/vim.txt"))),
        "emacs" => Some((Notation::Emacs, include_str!("keys/emacs.txt"))),
        _ => None,
    }
}

/// The first outcome of one prompt.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Attempt {
    pub keys: String,
    pub ms: u32,
    pub correct: bool,
}

/// One finished round, stored as one JSON line in `keys.jsonl`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Round {
    /// Unix seconds.
    pub ts: u64,
    pub set: String,
    pub attempts: Vec<Attempt>,
}

/// `keys.jsonl` next to the typing history.
pub fn history_path() -> Option<PathBuf> {
    crate::stats::history_path().map(|p| p.with_file_name("keys.jsonl"))
}

/// Reads every round. A missing file is empty; blank or unparsable lines are skipped.
pub fn load(path: &Path) -> io::Result<Vec<Round>> {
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

/// Appends one round as a single JSON line, starting a new line after a torn one.
pub fn append(path: &Path, round: &Round) -> io::Result<()> {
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
    line.push_str(&serde_json::to_string(round).map_err(io::Error::other)?);
    line.push('\n');
    file.write_all(line.as_bytes())
}

/// Error rate is a running mean over at most this many recent attempts.
const ERROR_WINDOW: u32 = 20;
/// Mean time is a running mean over at most this many recent correct attempts.
const TIME_WINDOW: u32 = 10;
/// The fewest cards in play.
const MIN_ACTIVE: usize = 6;
/// Cards are added to play until this many in play are not learned.
const MIN_UNLEARNED: usize = 4;

/// How one card is going.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Progress {
    pub attempts: u32,
    pub timed: u32,
    pub streak: u32,
    pub mean_ms: f64,
    pub error_rate: f64,
}

/// The cards of one set and how each is going.
pub struct Deck {
    cards: Vec<Card>,
    progress: Vec<Progress>,
}

impl Deck {
    /// Replays every attempt of every round of `set`, in order.
    pub fn new(cards: Vec<Card>, set: &str, history: &[Round]) -> Deck {
        let progress = vec![Progress::default(); cards.len()];
        let mut deck = Deck { cards, progress };
        for round in history.iter().filter(|r| r.set == set) {
            for attempt in &round.attempts {
                deck.record(attempt);
            }
        }
        deck
    }

    pub fn cards(&self) -> &[Card] {
        &self.cards
    }

    /// Adds an attempt to its card; attempts at unknown keys are ignored.
    pub fn record(&mut self, attempt: &Attempt) {
        let Some(i) = self.cards.iter().position(|c| c.keys == attempt.keys) else {
            return;
        };
        let p = &mut self.progress[i];
        p.attempts += 1;
        let e = if attempt.correct { 0.0 } else { 1.0 };
        p.error_rate += (e - p.error_rate) / p.attempts.min(ERROR_WINDOW) as f64;
        if attempt.correct {
            p.streak += 1;
            p.timed += 1;
            p.mean_ms += (attempt.ms as f64 - p.mean_ms) / p.timed.min(TIME_WINDOW) as f64;
        } else {
            p.streak = 0;
        }
    }

    pub fn progress(&self, index: usize) -> Progress {
        self.progress[index]
    }

    /// 1500 ms for one chord, 500 ms more for each further chord of the first answer.
    pub fn limit_ms(&self, index: usize) -> f64 {
        1500.0 + 500.0 * (self.cards[index].answers[0].len() as f64 - 1.0)
    }

    pub fn is_learned(&self, index: usize) -> bool {
        let p = &self.progress[index];
        p.attempts >= 4 && p.streak >= 3 && p.mean_ms <= self.limit_ms(index)
    }

    pub fn learned(&self) -> usize {
        (0..self.cards.len()).filter(|&i| self.is_learned(i)).count()
    }

    /// How many cards, from the start of the list, are in play.
    pub fn active(&self) -> usize {
        let mut unlearned = 0;
        for i in 0..self.cards.len() {
            if !self.is_learned(i) {
                unlearned += 1;
            }
            if i + 1 >= MIN_ACTIVE && unlearned >= MIN_UNLEARNED {
                return i + 1;
            }
        }
        self.cards.len()
    }

    /// A weighted random card in play, not `last` when more than one card is in play.
    pub fn pick(&self, last: Option<usize>, rng: &mut fastrand::Rng) -> usize {
        let active = self.active();
        let candidates: Vec<(usize, f64)> = (0..active)
            .filter(|&i| active <= 1 || Some(i) != last)
            .map(|i| {
                let weight = if self.is_learned(i) {
                    1.0 + 2.0 * self.progress[i].error_rate
                } else {
                    5.0
                };
                (i, weight)
            })
            .collect();
        let total: f64 = candidates.iter().map(|c| c.1).sum();
        let mut at = rng.f64() * total;
        for &(i, weight) in &candidates {
            if at < weight {
                return i;
            }
            at -= weight;
        }
        candidates.last().map_or(0, |c| c.0)
    }
}

/// Prompts per round.
pub const ROUND: usize = 15;
/// A prompt not answered within this long shows its answer and counts as a miss.
pub const REVEAL_MS: u64 = 8000;

/// Shown at the end of a round.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub correct: usize,
    pub total: usize,
    /// Mean ms of the correct attempts; 0.0 when none.
    pub mean_ms: f64,
    /// Up to 3 cards answered correctly, slowest first, with their slowest time.
    pub slowest: Vec<(String, u32)>,
    /// Keys of the cards missed, each once, in order.
    pub missed: Vec<String>,
    pub learned: usize,
    pub learned_before: usize,
    pub save_error: Option<String>,
}

/// The keybinding drill.
pub struct KeysApp {
    set: String,
    deck: Deck,
    path: Option<PathBuf>,
    rng: fastrand::Rng,
    current: usize,
    /// None until the first tick or key of the prompt.
    start: Option<u64>,
    typed: Vec<Chord>,
    revealed: bool,
    /// 0-based prompt number within the round.
    prompt: usize,
    attempts: Vec<Attempt>,
    learned_before: usize,
    summary: Option<Summary>,
    quit: bool,
    /// The current card had no attempts when its prompt started.
    new: bool,
}

impl KeysApp {
    pub fn new(set: &str, cards: Vec<Card>, history: &[Round], path: Option<PathBuf>, mut rng: fastrand::Rng) -> KeysApp {
        let deck = Deck::new(cards, set, history);
        let current = deck.pick(None, &mut rng);
        let learned_before = deck.learned();
        let new = deck.progress(current).attempts == 0;
        KeysApp {
            set: set.to_string(),
            deck,
            path,
            rng,
            current,
            start: None,
            typed: Vec::new(),
            revealed: false,
            prompt: 0,
            attempts: Vec::new(),
            learned_before,
            summary: None,
            quit: false,
            new,
        }
    }

    pub fn on_key(&mut self, event: KeyEvent, now_ms: u64) {
        if event.kind == KeyEventKind::Release {
            return;
        }
        let start = *self.start.get_or_insert(now_ms);
        let Some(chord) = Chord::from_event(&event) else {
            return;
        };
        if chord == (Chord { ctrl: true, alt: false, key: Key::Char('q') }) {
            self.quit = true;
            return;
        }
        if self.summary.is_some() {
            if chord == plain(Key::Enter) {
                self.summary = None;
                self.attempts.clear();
                self.prompt = 0;
                self.learned_before = self.deck.learned();
                self.next_card(now_ms);
            }
            return;
        }
        self.typed.push(chord);
        let answers = &self.deck.cards[self.current].answers;
        let ms = now_ms.saturating_sub(start).min(u32::MAX as u64) as u32;
        if answers.iter().any(|a| *a == self.typed) {
            if !self.revealed {
                self.record(ms, true);
            }
            if self.prompt + 1 >= ROUND {
                self.finish();
            } else {
                self.prompt += 1;
                self.next_card(now_ms);
            }
        } else if answers.iter().any(|a| a.len() > self.typed.len() && a.starts_with(&self.typed)) {
            // Wait for the rest of the sequence.
        } else {
            if !self.revealed {
                self.record(ms, false);
                self.revealed = true;
            }
            self.typed.clear();
        }
    }

    pub fn tick(&mut self, now_ms: u64) {
        let start = *self.start.get_or_insert(now_ms);
        if self.summary.is_none() && !self.revealed && now_ms.saturating_sub(start) >= REVEAL_MS {
            self.record(REVEAL_MS as u32, false);
            self.revealed = true;
            self.typed.clear();
        }
    }

    pub fn should_quit(&self) -> bool {
        self.quit
    }

    pub fn set(&self) -> &str {
        &self.set
    }

    pub fn card(&self) -> &Card {
        &self.deck.cards[self.current]
    }

    pub fn typed(&self) -> &[Chord] {
        &self.typed
    }

    pub fn revealed(&self) -> bool {
        self.revealed
    }

    /// The current card had never been attempted when this prompt started; false while a summary shows.
    pub fn is_new(&self) -> bool {
        self.new && self.summary.is_none()
    }

    /// (1-based number of the current prompt, ROUND).
    pub fn position(&self) -> (usize, usize) {
        (self.prompt + 1, ROUND)
    }

    /// (learned cards, total cards).
    pub fn learned(&self) -> (usize, usize) {
        (self.deck.learned(), self.deck.cards.len())
    }

    pub fn summary(&self) -> Option<&Summary> {
        self.summary.as_ref()
    }

    fn record(&mut self, ms: u32, correct: bool) {
        let attempt = Attempt { keys: self.card().keys.clone(), ms, correct };
        self.deck.record(&attempt);
        self.attempts.push(attempt);
    }

    fn next_card(&mut self, now_ms: u64) {
        self.current = self.deck.pick(Some(self.current), &mut self.rng);
        self.new = self.deck.progress(self.current).attempts == 0;
        self.start = Some(now_ms);
        self.typed.clear();
        self.revealed = false;
    }

    fn finish(&mut self) {
        self.typed.clear();
        self.revealed = false;
        let round = Round {
            ts: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
            set: self.set.clone(),
            attempts: std::mem::take(&mut self.attempts),
        };
        let save_error = match &self.path {
            Some(path) => append(path, &round).err().map(|e| e.to_string()),
            None => Some("no data directory on this system".into()),
        };
        let hits: Vec<&Attempt> = round.attempts.iter().filter(|a| a.correct).collect();
        let mean_ms = if hits.is_empty() {
            0.0
        } else {
            hits.iter().map(|a| a.ms as f64).sum::<f64>() / hits.len() as f64
        };
        let mut slowest: Vec<(String, u32)> = Vec::new();
        for a in &hits {
            match slowest.iter_mut().find(|s| s.0 == a.keys) {
                Some(s) => s.1 = s.1.max(a.ms),
                None => slowest.push((a.keys.clone(), a.ms)),
            }
        }
        slowest.sort_by(|a, b| b.1.cmp(&a.1));
        slowest.truncate(3);
        let mut missed: Vec<String> = Vec::new();
        for a in round.attempts.iter().filter(|a| !a.correct) {
            if !missed.contains(&a.keys) {
                missed.push(a.keys.clone());
            }
        }
        self.summary = Some(Summary {
            correct: hits.len(),
            total: round.attempts.len(),
            mean_ms,
            slowest,
            missed,
            learned: self.deck.learned(),
            learned_before: self.learned_before,
            save_error,
        });
    }
}
