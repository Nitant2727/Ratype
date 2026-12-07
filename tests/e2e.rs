//! End-to-end acceptance tests: the `App` driven by key events and rendered to a test
//! screen, and the `ratype` binary for command-line errors.

use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::Position;
use ratatui::style::Color;
use ratatui::Terminal;
use ratype::app::{App, Material};
use ratype::keys::{self, Chord, Key, KeysApp, Notation};
use ratype::sample::KeySample;
use ratype::source::clean;
use ratype::stats::{append_record, load_history, Stats, TestRecord};
use ratype::{code, words};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A fresh directory under the system temp dir, removed when dropped (also on a failed assert).
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!("ratype-e2e-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn file(name: &str, lines: &[&str]) -> Material {
    Material::File {
        name: name.into(),
        lines: lines.iter().map(|l| l.to_string()).collect(),
        next: 0,
    }
}

fn press(app: &mut App, code: KeyCode, ms: u64) {
    app.on_key(KeyEvent::new(code, KeyModifiers::NONE), ms);
}

fn release(app: &mut App, code: KeyCode, ms: u64) {
    app.on_key(KeyEvent::new_with_kind(code, KeyModifiers::NONE, KeyEventKind::Release), ms);
}

/// Types `text` one key every `step` ms from `start`, '\n' as Enter. Returns the next free time.
fn type_text(app: &mut App, text: &[char], start: u64, step: u64) -> u64 {
    let mut ms = start;
    for &c in text {
        let code = if c == '\n' { KeyCode::Enter } else { KeyCode::Char(c) };
        press(app, code, ms);
        ms += step;
    }
    ms
}

fn draw(app: &App, width: u16, height: u16, now_ms: u64) -> (Buffer, Position) {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| ratype::ui::render(f, app, now_ms)).unwrap();
    let cursor = terminal.get_cursor_position().unwrap();
    (terminal.backend().buffer().clone(), cursor)
}

fn rows(buf: &Buffer) -> Vec<String> {
    (0..buf.area.height)
        .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect())
        .collect()
}

fn run(args: &[&str], data_dir: &Path) -> (i32, String, String) {
    let Output { status, stdout, stderr } = Command::new(env!("CARGO_BIN_EXE_ratype"))
        .args(args)
        .env("RATYPE_DATA_DIR", data_dir)
        .output()
        .unwrap();
    (
        status.code().unwrap(),
        String::from_utf8(stdout).unwrap(),
        String::from_utf8(stderr).unwrap(),
    )
}

#[test]
fn scoring_counts_real_typing() {
    let tmp = TempDir::new("scoring");
    let path = tmp.path().join("history.jsonl");
    let mut app = App::new(file("t.txt", &["the cat"]), &[], Some(path.clone()), fastrand::Rng::with_seed(1));

    // Key releases change nothing.
    release(&mut app, KeyCode::Enter, 0);
    assert!(app.session().typed().is_empty());
    assert!(!app.session().is_started());

    press(&mut app, KeyCode::Char('t'), 1000);
    press(&mut app, KeyCode::Char('h'), 1100);
    let (typed, log) = (app.session().typed().to_vec(), app.session().samples());
    release(&mut app, KeyCode::Char('t'), 1110);
    release(&mut app, KeyCode::Char('h'), 1120);
    release(&mut app, KeyCode::Backspace, 1130);
    release(&mut app, KeyCode::Enter, 1140);
    assert_eq!(app.session().typed(), &typed[..]);
    // Releases only record when a key came up.
    let unreleased = |s: Vec<KeySample>| s.into_iter().map(|k| KeySample { up: None, ..k }).collect::<Vec<_>>();
    assert_eq!(unreleased(app.session().samples()), unreleased(log));

    press(&mut app, KeyCode::Char('x'), 1200);
    press(&mut app, KeyCode::Backspace, 1300);
    for (c, ms) in [('e', 1400), (' ', 1500), ('c', 1600), ('a', 1700)] {
        press(&mut app, KeyCode::Char(c), ms);
    }
    release(&mut app, KeyCode::Char('a'), 1750);
    assert_eq!(app.session().typed().iter().collect::<String>(), "the ca");
    press(&mut app, KeyCode::Char('t'), 1800);

    assert!(app.session().is_finished());
    let m = app.outcome().expect("test finished").metrics;
    assert_eq!(m.elapsed_ms, 800);
    assert_eq!(m.net_wpm, 105.0);
    assert_eq!(m.raw_wpm, 105.0);
    assert_eq!(m.accuracy, 87.5);

    let history = load_history(&path).unwrap();
    assert_eq!(history.len(), 1);
    let rec = &history[0];
    assert_eq!(rec.source, "file");
    assert_eq!(rec.net_wpm, 105.0);
    assert_eq!(rec.accuracy, 87.5);
    assert_eq!(rec.samples.len(), 8);
    assert_eq!(
        rec.samples[1],
        KeySample { key: 'h', prev: Some('t'), ms: Some(100), correct: true, at: 100, up: Some(120) }
    );
    assert_eq!(
        rec.samples[2],
        KeySample { key: 'e', prev: Some('h'), ms: None, correct: false, at: 200, up: None }
    );

    // Garbage of the right length scores zero.
    let mut app = App::new(file("t.txt", &["ab"]), &[], Some(path.clone()), fastrand::Rng::with_seed(1));
    press(&mut app, KeyCode::Char('x'), 0);
    press(&mut app, KeyCode::Char('y'), 600);
    let m = app.outcome().expect("test finished").metrics;
    assert_eq!(m.net_wpm, 0.0);
    assert_eq!(m.raw_wpm, 40.0);
    assert_eq!(m.accuracy, 0.0);

    // A fresh test shows no NaN or infinity anywhere.
    let app = App::new(file("t.txt", &["the cat"]), &[], Some(path), fastrand::Rng::with_seed(1));
    let screen = rows(&draw(&app, 80, 24, 0).0).join("\n");
    assert!(!screen.contains("NaN") && !screen.contains("inf"), "{screen}");
}

#[test]
fn trainer_drills_weak_keys() {
    let tmp = TempDir::new("trainer");
    let path = tmp.path().join("history.jsonl");

    let record = |ts: u64, source: &str| TestRecord {
        ts,
        source: source.into(),
        net_wpm: 60.0,
        raw_wpm: 62.0,
        accuracy: 97.0,
        elapsed_ms: 30000,
        samples: ('a'..='z')
            .flat_map(|key| {
                let ms = if key == 'q' { 400 } else { 100 };
                (0..10).map(move |_| KeySample { key, prev: Some('a'), ms: Some(ms), correct: true, at: 0, up: None })
            })
            .collect(),
        arms: Vec::new(),
    };
    // A benchmark and two drills: a drill is due next.
    let written: Vec<TestRecord> =
        [(1, "bench"), (2, "words"), (3, "words")].into_iter().map(|(ts, s)| record(ts, s)).collect();
    for r in &written {
        append_record(&path, r).unwrap();
    }
    let history = load_history(&path).unwrap();
    assert_eq!(history.len(), 3);
    assert_eq!(history, written);

    let mut app = App::new(Material::Words, &history, Some(path.clone()), fastrand::Rng::with_seed(1));
    assert!(app.focus().contains(&"q".to_string()), "focus {:?}", app.focus());
    let text: String = app.session().target().iter().collect();
    let words: Vec<&str> = text.split(' ').collect();
    assert_eq!(words.len(), 30);
    assert!(words.iter().filter(|w| w.contains('q')).count() >= 3, "{text}");

    // Abandoning a test shows a new text and saves nothing.
    let first = app.session().target().to_vec();
    let ms = type_text(&mut app, &first[..5], 0, 100);
    assert_eq!(app.session().typed(), &first[..5]);
    press(&mut app, KeyCode::Tab, ms);
    assert_ne!(app.session().target(), &first[..]);
    assert!(app.session().typed().is_empty());
    assert_eq!(load_history(&path).unwrap().len(), 3);

    let target = app.session().target().to_vec();
    let ms = type_text(&mut app, &target, 10_000, 100);
    assert_eq!(app.outcome().expect("test finished").metrics.accuracy, 100.0);
    let history = load_history(&path).unwrap();
    assert_eq!(history.len(), 4);
    assert_eq!(history[3].source, "words");
    // Three drills since the benchmark: the next test is a benchmark.
    assert!(app.upcoming_is_bench());

    let screen = rows(&draw(&app, 80, 24, ms).0).join("\n");
    assert!(screen.contains("weakest keys"), "{screen}");
    assert!(screen.contains("next") && screen.contains("benchmark"), "{screen}");

    press(&mut app, KeyCode::Tab, ms);
    assert!(app.outcome().is_none());
    assert!(app.is_bench());
    assert!(app.focus().is_empty(), "focus {:?}", app.focus());
}

#[test]
fn own_material_from_files() {
    assert_eq!(
        clean("\tfn main() {\r\n\r\n    let  x = \"héllo\";\r\n}\n", 60),
        ["fn main() {", "let x = \"hllo\";", "}"]
    );

    let tmp = TempDir::new("files");
    let path = tmp.path().join("history.jsonl");
    let lines: Vec<String> = (0..12).map(|i| format!("aaaaaaaaa bbbbbbbbb ccccccccc{}", i % 10)).collect();
    let code = |n: usize| Material::File { name: "code.rs".into(), lines: lines[..n].to_vec(), next: 0 };
    let target = |app: &App| app.session().target().iter().collect::<String>();

    // Six lines fit one passage (185 chars) and use up the file.
    let app = App::new(code(6), &[], Some(path.clone()), fastrand::Rng::with_seed(1));
    assert_eq!(target(&app), lines[..6].join("\n"));
    assert_eq!(app.file_progress(), Some(("code.rs", 1, 1, 6)));

    // Twelve lines take two passages.
    let mut app = App::new(code(12), &[], Some(path.clone()), fastrand::Rng::with_seed(1));
    assert_eq!(target(&app), lines[..6].join("\n"));
    assert_eq!(app.file_progress(), Some(("code.rs", 1, 7, 12)));
    let chars = app.session().target().to_vec();
    let ms = type_text(&mut app, &chars, 0, 100);
    assert_eq!(app.outcome().expect("test finished").metrics.accuracy, 100.0);
    press(&mut app, KeyCode::Tab, ms);
    assert_eq!(target(&app), lines[6..].join("\n"));
    assert_eq!(app.file_progress(), Some(("code.rs", 7, 1, 12)));

    // Tab mid-passage moves on and never types a tab.
    let chars = app.session().target().to_vec();
    let ms = type_text(&mut app, &chars[..3], ms + 1000, 100);
    press(&mut app, KeyCode::Tab, ms);
    assert!(app.session().typed().is_empty());
    assert_eq!(app.file_progress(), Some(("code.rs", 1, 7, 12)));
    press(&mut app, KeyCode::Char('a'), ms + 100);
    press(&mut app, KeyCode::Tab, ms + 200);
    assert!(!app.session().typed().contains(&'\t'));
    assert_eq!(app.file_progress(), Some(("code.rs", 7, 1, 12)));

    // The binary's command line.
    let data = tmp.path().join("data");
    fs::create_dir_all(&data).unwrap();

    let missing = tmp.path().join("missing.txt");
    let (code, _, err) = run(&[missing.to_str().unwrap()], &data);
    assert_eq!(code, 1, "{err}");
    assert!(err.starts_with("ratype: cannot read "), "{err}");
    assert!(err.contains("missing.txt"), "{err}");

    let binary = tmp.path().join("bad.bin");
    fs::write(&binary, [0xFF, 0xFE, 0x00, 0x01]).unwrap();
    let (code, _, err) = run(&[binary.to_str().unwrap()], &data);
    assert_eq!(code, 1, "{err}");
    assert_eq!(err.trim_end(), "ratype: bad.bin: not UTF-8 text");

    let blank = tmp.path().join("blank.txt");
    fs::write(&blank, " \t \n\t\n   \n").unwrap();
    let (code, _, err) = run(&[blank.to_str().unwrap()], &data);
    assert_eq!(code, 1, "{err}");
    assert_eq!(err.trim_end(), "ratype: blank.txt: no typeable text");

    let (code, _, err) = run(&["--bogus"], &data);
    assert_eq!(code, 2, "{err}");
    assert!(err.starts_with("ratype: unknown option --bogus"), "{err}");

    let (code, _, err) = run(&["a.txt", "b.txt"], &data);
    assert_eq!(code, 2, "{err}");
    assert!(err.starts_with("ratype: only one file can be given"), "{err}");

    let good = tmp.path().join("good.txt");
    fs::write(&good, "hello world\n").unwrap();
    let (code, _, err) = run(&[good.to_str().unwrap()], &data);
    assert_eq!(code, 1, "{err}");
    assert_eq!(err.trim_end(), "ratype: needs an interactive terminal (output is redirected)");

    let (code, out, err) = run(&["stats"], &data);
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with("No finished tests yet."), "{out}");

    let (code, out, err) = run(&["--help"], &data);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("ratype stats"), "{out}");
}

#[test]
fn inline_and_fullscreen_layout() {
    let tmp = TempDir::new("layout");
    let path = tmp.path().join("history.jsonl");
    let mut app = App::new(file("t.txt", &["hello world"]), &[], Some(path.clone()), fastrand::Rng::with_seed(1));

    // Inline: five rows hugging the left edge.
    let (buf, cursor) = draw(&app, 80, 5, 0);
    let screen = rows(&buf);
    assert!(screen[0].starts_with("  ratype"), "{screen:?}");
    assert!(screen[1].starts_with("  hello world"), "{screen:?}");
    assert!(screen[4].starts_with("  tab next"), "{screen:?}");
    assert_eq!(cursor, Position::new(2, 1));

    let ms = type_text(&mut app, &['h', 'e', 'l'], 0, 100);
    assert_eq!(draw(&app, 80, 5, ms).1, Position::new(5, 1));

    // Fullscreen: the same block centred, with blank rows around the text.
    let (buf, cursor) = draw(&app, 80, 24, ms);
    let screen = rows(&buf);
    let at = |row: usize, text: &str| screen[row].starts_with(&format!("{}{text}", " ".repeat(8)));
    assert!(at(8, "ratype"), "{screen:?}");
    assert!(at(10, "hello world"), "{screen:?}");
    assert!(at(14, "tab next"), "{screen:?}");
    assert_eq!(cursor, Position::new(11, 10));

    // A wrong key shows the expected letter in red; untyped text is dim.
    press(&mut app, KeyCode::Char('x'), ms);
    let (buf, _) = draw(&app, 80, 5, ms);
    assert_eq!(buf[(5, 1)].symbol(), "l");
    assert_eq!(buf[(5, 1)].fg, Color::Red);
    assert_eq!(buf[(6, 1)].fg, Color::DarkGray);
    assert_ne!(buf[(2, 1)].fg, Color::Red);
    assert_ne!(buf[(2, 1)].fg, Color::DarkGray);

    // A long single line wraps into display lines of up to 64; the typed line stays in the middle.
    let words: Vec<String> = (0..40).map(|i| format!("word{i:02}")).collect();
    let line = words.join(" ");
    assert!(line.len() > 3 * 64);
    let mut app = App::new(file("t.txt", &[&line]), &[], Some(path), fastrand::Rng::with_seed(1));
    let screen = rows(&draw(&app, 80, 5, 0).0);
    assert!(screen[0].starts_with("  ratype"), "{screen:?}");
    assert!(screen[1].starts_with("  word00 "), "{screen:?}");
    assert!(screen[2].starts_with("  word09 "), "{screen:?}");
    assert!(screen[3].starts_with("  word18 "), "{screen:?}");
    assert!(screen[4].starts_with("  tab next"), "{screen:?}");
    assert!(!screen.join("\n").contains("word27"), "{screen:?}");

    // The first two display lines are nine words each, 63 chars with their trailing space.
    let chars: Vec<char> = line.chars().collect();
    let ms = type_text(&mut app, &chars[..126], 0, 100);
    let (buf, cursor) = draw(&app, 80, 5, ms);
    let screen = rows(&buf);
    assert!(screen[1].starts_with("  word09 "), "{screen:?}");
    assert!(screen[2].starts_with("  word18 "), "{screen:?}");
    assert!(screen[3].starts_with("  word27 "), "{screen:?}");
    assert!(screen[4].starts_with("  tab next"), "{screen:?}");
    assert_eq!(cursor, Position::new(2, 2));
}

#[test]
fn benchmarks_measure_speed() {
    let tmp = TempDir::new("bench");
    let path = tmp.path().join("history.jsonl");
    let sources = || load_history(&path).unwrap().into_iter().map(|r| r.source).collect::<Vec<_>>();

    // With no history the first word test is a benchmark: plain words, nothing trained.
    let mut app = App::new(Material::Words, &[], Some(path.clone()), fastrand::Rng::with_seed(1));
    assert!(app.is_bench());
    assert!(app.focus().is_empty(), "focus {:?}", app.focus());
    let text: String = app.session().target().iter().collect();
    assert_eq!(text.split(' ').count(), 30, "{text}");
    let screen = rows(&draw(&app, 80, 24, 0).0);
    assert!(screen[8].contains("ratype") && screen[8].contains("benchmark"), "{screen:?}");

    let target = app.session().target().to_vec();
    let mut ms = type_text(&mut app, &target, 0, 100);
    assert_eq!(sources(), ["bench"]);
    let first_wpm = app.outcome().expect("test finished").metrics.net_wpm;
    assert_eq!(app.outcome().unwrap().bench_avg, None);
    assert!(!app.upcoming_is_bench());

    // Three drills, then a benchmark is due again.
    for _ in 0..3 {
        press(&mut app, KeyCode::Tab, ms);
        assert!(!app.is_bench());
        let target = app.session().target().to_vec();
        ms = type_text(&mut app, &target, ms + 1000, 100);
        assert!(app.outcome().is_some());
    }
    assert_eq!(sources(), ["bench", "words", "words", "words"]);
    assert!(app.upcoming_is_bench());

    // A slower benchmark is compared with the earlier one.
    press(&mut app, KeyCode::Tab, ms);
    assert!(app.is_bench());
    let target = app.session().target().to_vec();
    ms = type_text(&mut app, &target, ms + 1000, 200);
    assert_eq!(sources().last().unwrap(), "bench");
    assert_eq!(app.outcome().expect("test finished").bench_avg, Some(first_wpm));
    let screen = rows(&draw(&app, 80, 24, ms).0);
    assert!(screen[16].contains("benchmark") && screen[16].contains("▼"), "{screen:?}");

    // A retried text is never a benchmark.
    press(&mut app, KeyCode::Char('r'), ms);
    assert!(!app.is_bench());
    assert!(app.outcome().is_none());
    assert_eq!(app.session().target(), &target[..]);
    type_text(&mut app, &target, ms + 1000, 100);
    assert!(app.outcome().is_some());
    assert_eq!(sources().last().unwrap(), "words");

    // Own material is never a benchmark.
    let mut app = App::new(file("t.txt", &["hello world"]), &[], Some(path.clone()), fastrand::Rng::with_seed(1));
    assert!(!app.is_bench());
    let target = app.session().target().to_vec();
    type_text(&mut app, &target, 0, 100);
    assert!(app.outcome().is_some());
    assert_eq!(sources().last().unwrap(), "file");
}

#[test]
fn rollover_is_measured_from_key_releases() {
    let tmp = TempDir::new("rollover");
    let path = tmp.path().join("history.jsonl");
    let line = "abcdefghijklmnopqrstuvwxyzabcd";
    let chars: Vec<char> = line.chars().collect();
    assert_eq!(chars.len(), 30);

    // Key i goes down at i*100; even keys come up after the next key went down, odd keys before.
    let mut events: Vec<(u64, bool, char)> = Vec::new();
    for (i, &c) in chars.iter().enumerate() {
        let down = i as u64 * 100;
        events.push((down, true, c));
        events.push((down + if i % 2 == 0 { 150 } else { 50 }, false, c));
    }
    events.sort_by_key(|&(ms, _, _)| ms);

    let mut app = App::new(file("t.txt", &[line]), &[], Some(path.clone()), fastrand::Rng::with_seed(1));
    let last_press = (chars.len() as u64 - 1) * 100;
    for &(ms, down, c) in &events {
        if down {
            press(&mut app, KeyCode::Char(c), ms);
        } else {
            release(&mut app, KeyCode::Char(c), ms);
        }
        if down && ms == last_press {
            assert!(app.session().is_finished());
        }
    }
    let share = app.outcome().expect("test finished").rollover;
    assert!(share.is_some_and(|s| (0.45..=0.55).contains(&s)), "rollover {share:?}");
    let screen = rows(&draw(&app, 80, 24, last_press).0);
    assert!(screen[16].contains("rollover"), "{screen:?}");

    let history = load_history(&path).unwrap();
    let samples = &history[0].samples;
    assert_eq!((samples[0].at, samples[0].up), (0, Some(150)));
    assert_eq!((samples[1].at, samples[1].up), (100, Some(150)));

    // Without key releases (some terminals never send them) there is no rollover.
    let mut app = App::new(file("t.txt", &[line]), &[], Some(path), fastrand::Rng::with_seed(1));
    let ms = type_text(&mut app, &chars, 0, 100);
    assert_eq!(app.outcome().expect("test finished").rollover, None);
    let screen = rows(&draw(&app, 80, 24, ms).0).join("\n");
    assert!(!screen.contains("rollover"), "{screen}");
}

/// A training record with `per_key` timed samples of each key at its given ms.
fn training_record(source: &str, keys: &[(char, u32)], per_key: usize, arms: Vec<(String, String)>) -> TestRecord {
    TestRecord {
        ts: 0,
        source: source.into(),
        net_wpm: 60.0,
        raw_wpm: 60.0,
        accuracy: 100.0,
        elapsed_ms: 30000,
        samples: keys
            .iter()
            .flat_map(|&(key, ms)| {
                (0..per_key).map(move |_| KeySample { key, prev: Some('a'), ms: Some(ms), correct: true, at: 0, up: None })
            })
            .collect(),
        arms,
    }
}

#[test]
fn drills_are_compared_with_controls() {
    let tmp = TempDir::new("controls");
    let path = tmp.path().join("history.jsonl");
    let weak = ['e', 't', 'o', 'a'];
    let keys: Vec<(char, u32)> = ('a'..='z').map(|k| (k, if weak.contains(&k) { 300 } else { 100 })).collect();
    let history: Vec<TestRecord> =
        ["bench", "words"].iter().map(|s| training_record(s, &keys, 10, Vec::new())).collect();
    for r in &history {
        append_record(&path, r).unwrap();
    }

    // Four weak keys: two are drilled, two are held back.
    let mut app = App::new(Material::Words, &history, Some(path.clone()), fastrand::Rng::with_seed(1));
    assert!(!app.is_bench());
    let (focus, control) = (app.focus().to_vec(), app.control().to_vec());
    assert_eq!(control.len(), 2, "control {control:?}");
    let drilled: Vec<&String> = focus.iter().filter(|f| f.len() == 1 && weak.contains(&f.chars().next().unwrap())).collect();
    assert_eq!(drilled.len(), 2, "focus {focus:?}");
    let mut all: Vec<String> = drilled.iter().map(|s| s.to_string()).chain(control.iter().cloned()).collect();
    all.sort();
    assert_eq!(all, ["a", "e", "o", "t"]);
    assert!(focus.iter().all(|f| !control.iter().any(|c| f.contains(c.as_str()))), "focus {focus:?} control {control:?}");

    // The saved drill carries its (drilled, held-back) pairs.
    let target = app.session().target().to_vec();
    type_text(&mut app, &target, 0, 100);
    assert!(app.outcome().is_some());
    let saved = load_history(&path).unwrap();
    assert_eq!(saved.len(), 3);
    assert_eq!(saved[2].source, "words");
    let arms = &saved[2].arms;
    assert_eq!(arms.len(), 2, "arms {arms:?}");
    for (t, c) in arms {
        assert!(focus.contains(t) && control.contains(c), "arms {arms:?} focus {focus:?} control {control:?}");
    }

    // The pairing is kept for the block, not drawn again.
    let app = App::new(Material::Words, &saved, Some(path.clone()), fastrand::Rng::with_seed(2));
    let (mut before, mut after) = (control.clone(), app.control().to_vec());
    before.sort();
    after.sort();
    assert_eq!(after, before);

    // `ratype stats` on generated histories. Block b uses four letters: t1 c1 t2 c2.
    let letters: Vec<char> = ('a'..='z').collect();
    let block = |b: usize, n: usize, trained_end: u32| -> Vec<TestRecord> {
        let [t1, c1, t2, c2] = [letters[4 * b], letters[4 * b + 1], letters[4 * b + 2], letters[4 * b + 3]];
        (0..n)
            .map(|i| {
                let late = i >= 32;
                let (t_ms, c_ms) = if late { (trained_end, 280) } else { (300, 300) };
                let arms = if i < 8 {
                    Vec::new()
                } else {
                    vec![(t1.to_string(), c1.to_string()), (t2.to_string(), c2.to_string())]
                };
                let source = if i % 4 == 0 { "bench" } else { "words" };
                training_record(source, &[(t1, t_ms), (c1, c_ms), (t2, t_ms), (c2, c_ms)], 10, arms)
            })
            .collect()
    };
    let stats = |name: &str, records: Vec<TestRecord>| -> String {
        let data = tmp.path().join(name);
        for r in &records {
            append_record(&data.join("history.jsonl"), r).unwrap();
        }
        let (code, out, err) = run(&["stats"], &data);
        assert_eq!(code, 0, "{err}");
        assert!(out.lines().any(|l| l == "do drills work?"), "{out}");
        out
    };
    let has = |out: &str, start: &str| out.lines().any(|l| l.starts_with(start));

    let worked: Vec<TestRecord> = (0..4).flat_map(|b| block(b, 40, 200)).collect();
    let out = stats("worked", worked.clone());
    assert!(
        has(&out, "  yes: drilled keys got 100 ms faster, held-back keys got 20 ms faster, over 8 pairs"),
        "{out}"
    );
    let speed = out.lines().find(|l| l.starts_with("speed")).unwrap_or("");
    assert!(speed.contains("benchmarks"), "{out}");

    let out = stats("same", (0..4).flat_map(|b| block(b, 40, 280)).collect());
    assert!(has(&out, "  no clear difference:"), "{out}");

    let out = stats("early", worked[..39].to_vec());
    assert!(has(&out, "  too early:"), "{out}");

    let out = stats("one-block", worked[..40].to_vec());
    assert!(has(&out, "  not enough pairs to say:"), "{out}");
}

/// Every letter a-z at 100 ms except the given overrides, plus any extra keys.
fn letters_with(slow: &[(char, u32)]) -> Vec<(char, u32)> {
    let mut keys: Vec<(char, u32)> = ('a'..='z')
        .map(|k| (k, slow.iter().find(|s| s.0 == k).map_or(100, |s| s.1)))
        .collect();
    keys.extend(slow.iter().filter(|s| !s.0.is_ascii_lowercase()));
    keys
}

#[test]
fn drills_go_where_the_speed_is() {
    let tmp = TempDir::new("gains");
    let path = tmp.path().join("history.jsonl");
    let keys = letters_with(&[('q', 400), ('e', 130)]);
    let history: Vec<TestRecord> =
        ["bench", "words", "words"].iter().map(|s| training_record(s, &keys, 10, Vec::new())).collect();
    let stats = Stats::from_history(&history);

    // The weakness ranking puts the slow rare key first.
    let weak: Vec<String> = stats.weak_keys(2).into_iter().map(|w| w.label).collect();
    assert_eq!(weak, ["q", "e"]);

    // What fixing each would buy puts the common key first.
    let gains = words::gains(&stats);
    let wpm = |label: &str| gains.iter().find(|g| g.label == label).map(|g| g.wpm);
    let (e, q) = (wpm("e").expect("gain of e"), wpm("q").expect("gain of q"));
    assert!(e > q && q > 0.0, "gains {gains:?}");

    // A drill is worth the sum of the gains of what it trains.
    let mut app = App::new(Material::Words, &history, Some(path.clone()), fastrand::Rng::with_seed(1));
    assert!(!app.is_bench());
    let target = app.session().target().to_vec();
    type_text(&mut app, &target, 0, 100);
    assert!(app.outcome().is_some());
    assert!(app.upcoming_is_bench());
    assert_eq!(app.upcoming_worth_wpm(), 0.0);
    for seed in 0..10 {
        let drill = words::generate(&stats, &[], 30, &mut fastrand::Rng::with_seed(seed));
        let sum: f64 = drill.focus.iter().filter_map(|f| wpm(f)).sum();
        assert!(drill.worth_wpm > 0.0, "seed {seed}: {drill:?}");
        assert!((drill.worth_wpm - sum).abs() < 1e-9, "seed {seed}: {drill:?} sum {sum}");
    }

    // Nothing stands out: nothing is worth anything.
    let even: Vec<TestRecord> =
        ["bench", "words"].iter().map(|s| training_record(s, &letters_with(&[]), 10, Vec::new())).collect();
    let even = Stats::from_history(&even);
    assert!(words::gains(&even).is_empty());
    assert_eq!(words::generate(&even, &[], 30, &mut fastrand::Rng::with_seed(1)).worth_wpm, 0.0);

    // `ratype stats` lists what is worth fixing first, common key first.
    let data = tmp.path().join("data");
    for r in &history {
        append_record(&data.join("history.jsonl"), r).unwrap();
    }
    let (code, out, err) = run(&["stats"], &data);
    assert_eq!(code, 0, "{err}");
    let section: Vec<&str> =
        out.lines().skip_while(|l| *l != "worth fixing first").take_while(|l| !l.is_empty()).collect();
    assert!(!section.is_empty(), "{out}");
    let at = |label: &str| section.iter().position(|l| l.starts_with(&format!("  {label} ")));
    let (e_at, q_at) = (at("e").expect(&out), at("q").expect(&out));
    assert!(e_at < q_at, "{out}");

    // The results screen says what the next drill is worth.
    let path = tmp.path().join("next.jsonl");
    let history: Vec<TestRecord> =
        ["bench", "words"].iter().map(|s| training_record(s, &keys, 10, Vec::new())).collect();
    let mut app = App::new(Material::Words, &history, Some(path), fastrand::Rng::with_seed(1));
    assert!(!app.is_bench());
    // Typed at the user's measured pace (q and e still slow), so the drill does not erase the weakness.
    let mut ms = 0;
    for &c in app.session().target().to_vec().iter() {
        ms += keys.iter().find(|k| k.0 == c).map_or(100, |k| k.1 as u64);
        press(&mut app, KeyCode::Char(c), ms);
    }
    assert!(app.outcome().is_some());
    assert!(!app.upcoming_is_bench());
    let screen = rows(&draw(&app, 80, 24, ms).0);
    let next = screen.iter().find(|r| r.contains("next drill")).expect("next drill row");
    let plus = next.find('+').expect(next);
    assert!(next[plus + 1..].starts_with(|c: char| c.is_ascii_digit()), "{next}");
    assert!(next[plus..].contains(" wpm"), "{next}");
}

#[test]
fn drills_come_from_your_own_code() {
    assert_eq!(
        code::tokens("fn main() {\n    let total: u32 = items.iter().map(|x| x.len() as u32).sum();\n}\n"),
        ["fn", "main()", "let", "total:", "u32", "items.iter().map(|x|", "x.len()", "as", "u32).sum();"]
    );
    assert_eq!(code::tokens("key = 0123456789abcdef0123\nshort_name ok\n"), ["key", "short_name", "ok"]);

    let tmp = TempDir::new("code");
    let folder = tmp.path().join("proj");
    fs::create_dir_all(folder.join("target")).unwrap();
    fs::write(folder.join("a.rs"), "foo(bar) foo(bar) baz_qux").unwrap();
    fs::write(folder.join(".env"), "SECRET=abc123 foo(bar)").unwrap();
    fs::write(folder.join("target").join("x.rs"), "zzz(yyy)").unwrap();
    let mined = code::mine(&folder).unwrap();
    assert_eq!(mined.first().map(String::as_str), Some("foo(bar)"), "{mined:?}");
    assert!(mined.contains(&"baz_qux".to_string()), "{mined:?}");
    assert!(!mined.iter().any(|t| t == "SECRET=abc123" || t == "zzz(yyy)"), "{mined:?}");
    assert_eq!(code::mine(&folder.join("a.rs")).unwrap(), ["foo(bar)", "baz_qux"]);
    assert!(code::mine(&tmp.path().join("missing")).is_err());
    let empty = tmp.path().join("empty");
    fs::create_dir_all(&empty).unwrap();
    assert!(code::mine(&empty).unwrap().is_empty());

    // A code drill trains the slow symbols found in the code.
    let path = tmp.path().join("history.jsonl");
    let keys = letters_with(&[('{', 400), ('_', 350)]);
    let history: Vec<TestRecord> =
        ["code", "code"].iter().map(|s| training_record(s, &keys, 10, Vec::new())).collect();
    let mut tokens = mined.clone();
    tokens.extend(["if{", "{x}", "main()", "a_b", "plain", "value"].map(String::from));
    let material = Material::Code { name: "proj".into(), tokens: tokens.clone() };
    let mut app = App::new(material, &history, Some(path.clone()), fastrand::Rng::with_seed(1));
    assert_eq!(app.code_name(), Some("proj"));
    assert!(!app.is_bench());
    assert!(app.focus().contains(&"{".to_string()) && app.focus().contains(&"_".to_string()), "focus {:?}", app.focus());
    assert!(app.control().is_empty(), "control {:?}", app.control());
    let target = app.session().target().to_vec();
    let text: String = target.iter().collect();
    assert!(target.len() >= 160, "{text}");
    assert!(text.split(' ').all(|t| tokens.iter().any(|k| k == t)), "{text}");
    let screen = rows(&draw(&app, 80, 24, 0).0);
    let header = screen.iter().find(|r| r.contains("ratype")).expect("header row");
    assert!(header.contains("proj") && header.contains("training"), "{screen:?}");

    let ms = type_text(&mut app, &target, 0, 100);
    assert!(app.outcome().is_some());
    let saved = load_history(&path).unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].source, "code");
    assert!(saved[0].arms.is_empty(), "arms {:?}", saved[0].arms);
    let screen = rows(&draw(&app, 80, 24, ms).0).join("\n");
    assert!(screen.contains("next drill"), "{screen}");

    // The binary's command line.
    let data = tmp.path().join("data");
    fs::create_dir_all(&data).unwrap();
    let (code, _, err) = run(&["--from", tmp.path().join("missing").to_str().unwrap()], &data);
    assert_eq!(code, 1, "{err}");
    assert!(err.starts_with("ratype: cannot read "), "{err}");

    let (code, _, err) = run(&["--from", empty.to_str().unwrap()], &data);
    assert_eq!(code, 1, "{err}");
    assert!(err.trim_end().ends_with("no code found to build drills from"), "{err}");

    let (code, _, err) = run(&["--from"], &data);
    assert_eq!(code, 2, "{err}");
    assert!(err.starts_with("ratype: --from needs a folder or file"), "{err}");

    let (code, _, err) = run(&["file.txt", "--from", "x"], &data);
    assert_eq!(code, 2, "{err}");
    assert!(err.starts_with("ratype: give a file or --from, not both"), "{err}");

    let (code, _, err) = run(&["--from", folder.to_str().unwrap()], &data);
    assert_eq!(code, 1, "{err}");
    assert_eq!(err.trim_end(), "ratype: needs an interactive terminal (output is redirected)");
}

fn chord(ctrl: bool, alt: bool, c: char) -> Chord {
    Chord { ctrl, alt, key: Key::Char(c) }
}

fn key(c: char, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), modifiers)
}

/// The key presses that answer one of the test decks' cards.
fn answer(keys: &str) -> Vec<KeyEvent> {
    match keys {
        "dd" => vec![key('d', KeyModifiers::NONE), key('d', KeyModifiers::NONE)],
        "<C-w>s" => vec![key('w', KeyModifiers::CONTROL), key('s', KeyModifiers::NONE)],
        "M-f" => vec![key('f', KeyModifiers::ALT)],
        "C-x C-s" => vec![key('x', KeyModifiers::CONTROL), key('s', KeyModifiers::CONTROL)],
        other => panic!("no answer for {other}"),
    }
}

fn keys_screen(app: &KeysApp) -> String {
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|f| ratype::ui::render_keys(f, app)).unwrap();
    rows(terminal.backend().buffer()).join("\n")
}

#[test]
fn key_bindings_are_drilled() {
    let (vim, emacs) = (keys::builtin("vim").unwrap(), keys::builtin("emacs").unwrap());
    assert!(keys::builtin("nano").is_none());
    let vim_cards = keys::cards(vim.0, vim.1).unwrap();
    let emacs_cards = keys::cards(emacs.0, emacs.1).unwrap();
    assert_eq!((vim_cards.len(), emacs_cards.len()), (90, 83));
    assert_eq!(vim_cards.iter().find(|c| c.keys == "ci(").unwrap().answers.len(), 3);
    assert_eq!(emacs_cards.iter().find(|c| c.keys == "C-/").unwrap().answers.len(), 3);

    assert_eq!(keys::parse(Notation::Vim, "<C-w>s").unwrap(), [chord(true, false, 'w'), chord(false, false, 's')]);
    assert_eq!(keys::parse(Notation::Emacs, "C-x C-s").unwrap(), [chord(true, false, 'x'), chord(true, false, 's')]);
    assert_eq!(keys::parse(Notation::Emacs, "M-<").unwrap(), [chord(false, true, '<')]);
    assert!(keys::parse(Notation::Vim, "d w").is_err());

    let tmp = TempDir::new("keys");
    let path = tmp.path().join("keys.jsonl");
    let deck = keys::cards(Notation::Vim, "dd :: delete the line\n<C-w>s :: split the window").unwrap();
    let mut app = KeysApp::new("vim", deck.clone(), &[], Some(path.clone()), fastrand::Rng::with_seed(1));
    app.tick(0);
    assert!(app.is_new());
    let screen = keys_screen(&app);
    assert!(screen.contains(&app.card().what) && screen.contains("new:"), "{screen}");

    // One round: a partial sequence, a wrong key, a timeout and a key release along the way.
    let (mut now, mut missed) = (0u64, Vec::<String>::new());
    let (mut split, mut wrong, mut timeout, mut released) = (false, false, false, false);
    for p in 0..15 {
        assert_eq!(app.position(), (p + 1, 15));
        let keys = app.card().keys.clone();
        let presses = answer(&keys);
        if keys == "<C-w>s" && !split {
            split = true;
            app.on_key(presses[0], now + 250);
            assert_eq!(app.typed().len(), 1);
            assert!(!app.revealed());
        } else if keys == "dd" && p >= 2 && !wrong {
            wrong = true;
            app.on_key(key('x', KeyModifiers::NONE), now + 200);
            assert!(app.revealed());
            assert!(app.typed().is_empty());
            let screen = keys_screen(&app);
            assert!(screen.contains("press it to go on"), "{screen}");
            // Esc and Ctrl+C are bindings here, not a way out.
            app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), now + 300);
            app.on_key(key('c', KeyModifiers::CONTROL), now + 350);
            assert!(!app.should_quit());
            assert!(app.revealed());
            missed.push(keys.clone());
        } else if keys == "<C-w>s" && p >= 6 && !timeout {
            timeout = true;
            app.tick(now + 8000);
            assert!(app.revealed());
            now += 8000;
            missed.push(keys.clone());
        } else if keys == "dd" && p >= 9 && !released {
            released = true;
            app.on_key(presses[0], now + 250);
            app.on_key(KeyEvent::new_with_kind(KeyCode::Char('d'), KeyModifiers::NONE, KeyEventKind::Release), now + 300);
            assert_eq!(app.typed().len(), 1);
            assert!(!app.revealed());
            assert_eq!(app.position(), (p + 1, 15));
        }
        for &press in &presses[app.typed().len()..] {
            app.on_key(press, now + 500);
        }
        now += 500;
        if p < 14 {
            assert_eq!(app.position(), (p + 2, 15), "prompt {p} ({keys}) did not advance");
        }
    }
    assert!(split && wrong && timeout && released);

    let summary = app.summary().expect("round finished").clone();
    assert_eq!((summary.total, summary.correct), (15, 13));
    assert_eq!(summary.missed, missed);
    let screen = keys_screen(&app);
    assert!(screen.contains("13 of 15 right"), "{screen}");
    let rounds = keys::load(&path).unwrap();
    assert_eq!(rounds.len(), 1);
    assert_eq!(rounds[0].set, "vim");
    assert_eq!(rounds[0].attempts.len(), 15);
    let learned = app.learned();

    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), now + 1000);
    assert!(app.summary().is_none());
    assert_eq!(app.position(), (1, 15));
    assert!(!app.is_new());
    assert!(!app.should_quit());
    app.on_key(key('q', KeyModifiers::CONTROL), now + 1500);
    assert!(app.should_quit());

    // Progress comes back from the saved rounds, and only for the same editor.
    let again = KeysApp::new("vim", deck, &rounds, Some(tmp.path().join("again.jsonl")), fastrand::Rng::with_seed(2));
    assert_eq!(again.learned(), learned);
    let emacs_deck = keys::cards(Notation::Emacs, "C-x C-s :: save the file\nM-f :: forward one word").unwrap();
    let mut app = KeysApp::new("emacs", emacs_deck, &rounds, Some(tmp.path().join("emacs.jsonl")), fastrand::Rng::with_seed(1));
    assert_eq!(app.learned().0, 0);
    app.tick(0);
    for p in 0..2 {
        let keys = app.card().keys.clone();
        for press in answer(&keys) {
            app.on_key(press, 500 * (p as u64 + 1));
        }
        assert_eq!(app.position(), (p + 2, 15), "{keys} did not advance");
    }

    // The binary's command line.
    let data = tmp.path().join("data");
    fs::create_dir_all(&data).unwrap();
    let (code, _, err) = run(&["keys"], &data);
    assert_eq!(code, 2, "{err}");
    assert!(err.starts_with("ratype: keys needs an editor"), "{err}");

    let (code, _, err) = run(&["keys", "nano"], &data);
    assert_eq!(code, 1, "{err}");
    assert!(err.starts_with("ratype: unknown editor nano"), "{err}");

    let (code, _, err) = run(&["keys", "vim", "extra.txt"], &data);
    assert_eq!(code, 2, "{err}");
    assert!(err.starts_with("ratype: keys takes only the editor name"), "{err}");

    let (code, _, err) = run(&["keys", "vim"], &data);
    assert_eq!(code, 1, "{err}");
    assert_eq!(err.trim_end(), "ratype: needs an interactive terminal (output is redirected)");

    let (code, out, err) = run(&["--help"], &data);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("keys vim|emacs"), "{out}");
}

/// Braille cells (the visuals) in the given rows of a drawn screen.
fn braille(screen: &[String], rows: std::ops::RangeInclusive<usize>) -> usize {
    screen[rows].iter().flat_map(|r| r.chars()).filter(|c| ('\u{2800}'..='\u{28FF}').contains(c)).count()
}

#[test]
fn visuals_are_drawn_from_keystrokes() {
    let tmp = TempDir::new("visuals");
    let path = tmp.path().join("history.jsonl");
    let new_app = || App::new(file("t.txt", &["hello world"]), &[], Some(path.clone()), fastrand::Rng::with_seed(1));
    let screen = |app: &App, width: u16, height: u16, ms: u64| rows(&draw(app, width, height, ms).0);

    // Before any key: the block is where it was, and the meadow has its ground on the last row.
    let mut clean = new_app();
    let before = screen(&clean, 80, 24, 0);
    assert!(before[10].starts_with(&format!("{}hello world", " ".repeat(8))), "{before:?}");
    assert!(braille(&before, 23..=23) > 0, "{before:?}");
    assert_eq!(braille(&before, 0..=15), 0, "{before:?}");

    // "hello " typed cleanly: once grown, the first word's stalk rises into the rows over the ground.
    let word = [('h', 0), ('e', 100), ('l', 200), ('l', 300), ('o', 400), (' ', 500)];
    for (c, ms) in word {
        press(&mut clean, KeyCode::Char(c), ms);
    }
    let grown = 400 + 900 + 100;
    let after = screen(&clean, 80, 24, grown);
    let (before_cells, clean_cells) = (braille(&before, 16..=22), braille(&after, 16..=22));
    assert!(clean_cells > before_cells, "{before_cells} then {clean_cells}: {after:?}");

    // The same keys with a corrected miss in the word: every kept key lands at the same time, the
    // stalk comes up shorter.
    let mut missed = new_app();
    press(&mut missed, KeyCode::Char('h'), 0);
    press(&mut missed, KeyCode::Char('x'), 50);
    press(&mut missed, KeyCode::Backspace, 75);
    for (c, ms) in &word[1..] {
        press(&mut missed, KeyCode::Char(*c), *ms);
    }
    assert_eq!(missed.session().typed(), clean.session().typed());
    let missed_screen = screen(&missed, 80, 24, grown);
    let missed_cells = braille(&missed_screen, 16..=22);
    assert!(missed_cells < clean_cells, "missed {missed_cells}, clean {clean_cells}: {missed_screen:?}");

    // Inline, and fullscreen without room under the block, draw nothing while typing.
    assert_eq!(braille(&screen(&clean, 80, 5, grown), 0..=4), 0);
    assert_eq!(braille(&screen(&clean, 80, 12, grown), 0..=11), 0);

    // Finish the test: the results sit at the bottom and the figure draws itself over them.
    let last = type_text(&mut clean, &['w', 'o', 'r', 'l', 'd'], 600, 100) - 100;
    assert!(clean.outcome().is_some());
    let done = screen(&clean, 80, 24, last);
    assert!(done[16].contains("wpm"), "{done:?}");
    assert!(done[22].contains("tab next"), "{done:?}");
    assert_eq!(braille(&done, 0..=23), 0, "{done:?}");
    let drawn = screen(&clean, 80, 24, last + 1500);
    assert!(braille(&drawn, 0..=14) > 0, "{drawn:?}");
    assert_eq!(braille(&drawn, 15..=23), 0, "{drawn:?}");
    assert!(drawn[16].contains("wpm"), "{drawn:?}");
    assert!(drawn[22].contains("tab next"), "{drawn:?}");

    // Too short for the figure: the results stay centred. Inline never draws it.
    let short = screen(&clean, 80, 16, last + 1500);
    assert_eq!(braille(&short, 0..=15), 0, "{short:?}");
    assert!(short[4].contains("wpm"), "{short:?}");
    assert_eq!(braille(&screen(&clean, 80, 5, last + 1500), 0..=4), 0);
}
