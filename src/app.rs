use crate::session::{Metrics, Session};
use crate::stats::{self, Stats, TestRecord, Weak};
use crate::words::{self, Drill};
use crate::source;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const WORD_COUNT: usize = 30;
const PASSAGE_CHARS: usize = 200;
const SHOWN: usize = 4;

/// Where practice text comes from.
pub enum Material {
    Words,
    File { name: String, lines: Vec<String>, next: usize },
}

/// A weak key or pair after a test, with its speed before that test when there was enough data.
pub struct Moved {
    pub weak: Weak,
    pub before_ms: Option<f64>,
}

/// What the results screen shows.
pub struct Outcome {
    pub metrics: Metrics,
    pub avg_wpm: Option<f64>,
    pub keys: Vec<Moved>,
    pub pairs: Vec<Moved>,
    pub save_error: Option<String>,
}

pub struct App {
    material: Material,
    stats: Stats,
    history_path: Option<PathBuf>,
    past_wpm: Vec<f64>,
    rng: fastrand::Rng,
    text: String,
    passage_start: usize,
    focus: Vec<String>,
    upcoming: Option<Drill>,
    session: Session,
    outcome: Option<Outcome>,
    quit: bool,
}

impl App {
    pub fn new(
        material: Material,
        history: &[TestRecord],
        history_path: Option<PathBuf>,
        rng: fastrand::Rng,
    ) -> App {
        let mut app = App {
            material,
            stats: Stats::from_history(history),
            history_path,
            past_wpm: history.iter().map(|r| r.net_wpm).collect(),
            rng,
            text: String::new(),
            passage_start: 0,
            focus: Vec::new(),
            upcoming: None,
            session: Session::new(" "),
            outcome: None,
            quit: false,
        };
        app.next();
        app
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn outcome(&self) -> Option<&Outcome> {
        self.outcome.as_ref()
    }

    /// What the current drill trains; empty for file material or before there is data.
    pub fn focus(&self) -> &[String] {
        &self.focus
    }

    /// What the next drill will train, known once a test has finished.
    pub fn upcoming_focus(&self) -> &[String] {
        self.upcoming.as_ref().map_or(&[], |d| &d.focus)
    }

    /// For file material: name, first line of the current passage, first line of the next
    /// passage (both 1-based) and the line count.
    pub fn file_progress(&self) -> Option<(&str, usize, usize, usize)> {
        match &self.material {
            Material::File { name, lines, next } => Some((name, self.passage_start + 1, next + 1, lines.len())),
            Material::Words => None,
        }
    }

    pub fn should_quit(&self) -> bool {
        self.quit
    }

    pub fn on_key(&mut self, key: KeyEvent, now_ms: u64) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        // AltGr arrives as Ctrl+Alt on Windows and types a character, so only a bare Ctrl is a command.
        let command = key.modifiers.contains(KeyModifiers::CONTROL)
            && !key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Esc => self.quit = true,
            KeyCode::Char('c') if command => self.quit = true,
            KeyCode::Tab => self.next(),
            KeyCode::Char('r') if command => self.retry(),
            _ if self.outcome.is_some() => match key.code {
                KeyCode::Enter => self.next(),
                KeyCode::Char('r') => self.retry(),
                KeyCode::Char('q') => self.quit = true,
                _ => {}
            },
            KeyCode::Char(ch) if !command => self.type_char(ch, now_ms),
            KeyCode::Enter => self.type_char('\n', now_ms),
            KeyCode::Backspace => self.session.backspace(now_ms),
            _ => {}
        }
    }

    fn type_char(&mut self, ch: char, now_ms: u64) {
        self.session.type_char(ch, now_ms);
        if self.session.is_finished() {
            self.finish(now_ms);
        }
    }

    fn next(&mut self) {
        match &mut self.material {
            Material::Words => {
                let drill = self
                    .upcoming
                    .take()
                    .unwrap_or_else(|| words::generate(&self.stats, &[], WORD_COUNT, &mut self.rng));
                self.text = drill.text;
                self.focus = drill.focus;
            }
            Material::File { lines, next, .. } => {
                self.passage_start = *next;
                let (text, after) = source::passage(lines, *next, PASSAGE_CHARS);
                self.text = text;
                *next = after;
            }
        }
        self.retry();
    }

    fn retry(&mut self) {
        self.session = Session::new(&self.text);
        self.outcome = None;
    }

    fn finish(&mut self, now_ms: u64) {
        let metrics = self.session.metrics(now_ms);
        let samples = self.session.samples();
        let before = self.stats.clone();
        self.stats.record(&samples);

        let record = TestRecord {
            ts: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
            source: match self.material {
                Material::Words => "words".into(),
                Material::File { .. } => "file".into(),
            },
            net_wpm: metrics.net_wpm,
            raw_wpm: metrics.raw_wpm,
            accuracy: metrics.accuracy,
            elapsed_ms: metrics.elapsed_ms,
            samples,
            arms: Vec::new(),
        };
        let save_error = match &self.history_path {
            Some(path) => stats::append_record(path, &record).err().map(|e| e.to_string()),
            None => Some("no data directory on this system".into()),
        };

        let avg_wpm = (!self.past_wpm.is_empty())
            .then(|| self.past_wpm.iter().sum::<f64>() / self.past_wpm.len() as f64);
        self.past_wpm.push(metrics.net_wpm);

        let moved = |weak: Vec<Weak>| -> Vec<Moved> {
            weak.into_iter()
                .map(|weak| Moved {
                    before_ms: before
                        .get(&weak.label)
                        .filter(|b| b.timed >= stats::MIN_TIMED)
                        .map(|b| b.mean_ms),
                    weak,
                })
                .collect()
        };
        self.outcome = Some(Outcome {
            metrics,
            avg_wpm,
            keys: moved(self.stats.weak_keys(SHOWN)),
            pairs: moved(self.stats.weak_pairs(SHOWN)),
            save_error,
        });
        if matches!(self.material, Material::Words) {
            self.upcoming = Some(words::generate(&self.stats, &[], WORD_COUNT, &mut self.rng));
        }
    }
}
