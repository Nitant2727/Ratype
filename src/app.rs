use crate::session::{Metrics, Session};
use crate::stats::{self, Stats, TestRecord, Weak};
use crate::words::{self, Drill};
use crate::source;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const WORD_COUNT: usize = 30;
const PASSAGE_CHARS: usize = 200;
const CODE_CHARS: usize = 160;
const SHOWN: usize = 4;
/// A benchmark is compared with the average of this many benchmarks before it.
const BENCH_COMPARED: usize = 5;

/// Where practice text comes from.
pub enum Material {
    Words,
    File { name: String, lines: Vec<String>, next: usize },
    /// Short tokens mined from the user's own code, drilled around weak keys and symbols.
    Code { name: String, tokens: Vec<String> },
}

/// A word test: a drill built around weak keys, or a plain benchmark that measures speed.
enum WordTest {
    Drill(Drill),
    Bench(String),
}

/// A weak key or pair after a test, with its speed before that test when there was enough data.
pub struct Moved {
    pub weak: Weak,
    pub before_ms: Option<f64>,
}

/// What the results screen shows.
pub struct Outcome {
    pub metrics: Metrics,
    /// Average of the benchmarks before this one; only set when this test was a benchmark.
    pub bench_avg: Option<f64>,
    /// Share of keys pressed before the previous key was released, when releases were seen.
    pub rollover: Option<f64>,
    pub keys: Vec<Moved>,
    pub pairs: Vec<Moved>,
    pub save_error: Option<String>,
}

pub struct App {
    material: Material,
    history: Vec<TestRecord>,
    stats: Stats,
    history_path: Option<PathBuf>,
    rng: fastrand::Rng,
    text: String,
    passage_start: usize,
    bench: bool,
    focus: Vec<String>,
    control: Vec<String>,
    arms: Vec<(String, String)>,
    upcoming: Option<WordTest>,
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
            history: history.to_vec(),
            stats: Stats::from_history(history),
            history_path,
            rng,
            text: String::new(),
            passage_start: 0,
            bench: false,
            focus: Vec::new(),
            control: Vec::new(),
            arms: Vec::new(),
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

    /// Whether the current test is a benchmark: plain words, the only tests speed is judged on.
    pub fn is_bench(&self) -> bool {
        self.bench
    }

    /// What the current drill trains; empty for file material, benchmarks or before there is data.
    pub fn focus(&self) -> &[String] {
        &self.focus
    }

    /// Weak keys the current drill holds back, so drilled keys have something to be compared with.
    pub fn control(&self) -> &[String] {
        &self.control
    }

    pub fn upcoming_is_bench(&self) -> bool {
        matches!(self.upcoming, Some(WordTest::Bench(_)))
    }

    /// What the next drill will train, known once a test has finished.
    pub fn upcoming_focus(&self) -> &[String] {
        match &self.upcoming {
            Some(WordTest::Drill(drill)) => &drill.focus,
            _ => &[],
        }
    }

    pub fn upcoming_control(&self) -> &[String] {
        match &self.upcoming {
            Some(WordTest::Drill(drill)) => &drill.control,
            _ => &[],
        }
    }

    /// Typing speed the next drill's focus would buy if it were as fast as your typical key.
    pub fn upcoming_worth_wpm(&self) -> f64 {
        match &self.upcoming {
            Some(WordTest::Drill(drill)) => drill.worth_wpm,
            _ => 0.0,
        }
    }

    /// For file material: name, first line of the current passage, first line of the next
    /// passage (both 1-based) and the line count.
    pub fn file_progress(&self) -> Option<(&str, usize, usize, usize)> {
        match &self.material {
            Material::File { name, lines, next } => Some((name, self.passage_start + 1, next + 1, lines.len())),
            _ => None,
        }
    }

    /// The folder or file the code drills are built from.
    pub fn code_name(&self) -> Option<&str> {
        match &self.material {
            Material::Code { name, .. } => Some(name),
            _ => None,
        }
    }

    pub fn should_quit(&self) -> bool {
        self.quit
    }

    pub fn on_key(&mut self, key: KeyEvent, now_ms: u64) {
        if key.kind == KeyEventKind::Release {
            match key.code {
                KeyCode::Char(ch) => self.session.release(ch, now_ms),
                KeyCode::Enter => self.session.release('\n', now_ms),
                _ => {}
            }
            return;
        }
        // AltGr arrives as Ctrl+Alt on Windows and types a character, so only a bare Ctrl is a command.
        let command = key.modifiers.contains(KeyModifiers::CONTROL)
            && !key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Esc => self.quit = true,
            KeyCode::Char('c') if command => self.quit = true,
            KeyCode::Tab => self.next(),
            KeyCode::Char('r') if command => self.again(),
            _ if self.outcome.is_some() => match key.code {
                KeyCode::Enter => self.next(),
                KeyCode::Char('r') => self.again(),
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

    /// The first word test and every fourth one is a benchmark; the rest are drills.
    /// Code material is always a drill.
    fn word_test(&mut self) -> WordTest {
        if let Material::Code { tokens, .. } = &self.material {
            WordTest::Drill(words::generate_code(&self.stats, tokens, CODE_CHARS, &mut self.rng))
        } else if stats::bench_due(&self.history) {
            WordTest::Bench(words::benchmark(WORD_COUNT, &mut self.rng))
        } else {
            let arms = stats::current_arms(&self.history);
            WordTest::Drill(words::generate(&self.stats, &arms, WORD_COUNT, &mut self.rng))
        }
    }

    fn next(&mut self) {
        if let Material::File { lines, next, .. } = &mut self.material {
            self.passage_start = *next;
            let (text, after) = source::passage(lines, *next, PASSAGE_CHARS);
            self.text = text;
            *next = after;
        } else {
            let test = match self.upcoming.take() {
                Some(test) => test,
                None => self.word_test(),
            };
            self.bench = matches!(test, WordTest::Bench(_));
            let drill = match test {
                WordTest::Drill(drill) => drill,
                // A benchmark trains nothing but carries the block's key pairs forward.
                WordTest::Bench(text) => Drill {
                    text,
                    focus: Vec::new(),
                    control: Vec::new(),
                    arms: stats::current_arms(&self.history),
                    worth_wpm: 0.0,
                },
            };
            self.text = drill.text;
            self.focus = drill.focus;
            self.control = drill.control;
            self.arms = drill.arms;
        }
        self.retry();
    }

    /// Typing a text you have already seen is practice, never a benchmark.
    fn again(&mut self) {
        self.bench = false;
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

        let words = matches!(self.material, Material::Words);
        let bench_avg = if self.bench { stats::bench_average(&self.history, BENCH_COMPARED) } else { None };
        let rollover = stats::rollover(&samples).share();
        let record = TestRecord {
            ts: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
            source: match (&self.material, self.bench) {
                (Material::File { .. }, _) => "file".into(),
                (Material::Code { .. }, _) => "code".into(),
                (Material::Words, true) => "bench".into(),
                (Material::Words, false) => "words".into(),
            },
            net_wpm: metrics.net_wpm,
            raw_wpm: metrics.raw_wpm,
            accuracy: metrics.accuracy,
            elapsed_ms: metrics.elapsed_ms,
            samples,
            arms: if words { self.arms.clone() } else { Vec::new() },
        };
        let save_error = match &self.history_path {
            Some(path) => stats::append_record(path, &record).err().map(|e| e.to_string()),
            None => Some("no data directory on this system".into()),
        };
        self.history.push(record);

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
            bench_avg,
            rollover,
            keys: moved(self.stats.weak_keys(SHOWN)),
            pairs: moved(self.stats.weak_pairs(SHOWN)),
            save_error,
        });
        if !matches!(self.material, Material::File { .. }) {
            self.upcoming = Some(self.word_test());
        }
    }
}
