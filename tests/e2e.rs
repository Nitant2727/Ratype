//! End-to-end acceptance tests: the `App` driven by key events and rendered to a test
//! screen, and the `ratype` binary for command-line errors.

use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::Position;
use ratatui::style::Color;
use ratatui::Terminal;
use ratype::app::{App, Material};
use ratype::sample::KeySample;
use ratype::source::clean;
use ratype::stats::{append_record, load_history, TestRecord};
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
    assert_eq!(app.session().samples(), log);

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
    assert_eq!(rec.samples[1], KeySample { key: 'h', prev: Some('t'), ms: Some(100), correct: true });
    assert_eq!(rec.samples[2], KeySample { key: 'e', prev: Some('h'), ms: None, correct: false });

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

    let record = |ts: u64| TestRecord {
        ts,
        source: "words".into(),
        net_wpm: 60.0,
        raw_wpm: 62.0,
        accuracy: 97.0,
        elapsed_ms: 30000,
        samples: ('a'..='z')
            .flat_map(|key| {
                let ms = if key == 'q' { 400 } else { 100 };
                (0..10).map(move |_| KeySample { key, prev: Some('a'), ms: Some(ms), correct: true })
            })
            .collect(),
    };
    let written: Vec<TestRecord> = (1..=3).map(record).collect();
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
    let upcoming = app.upcoming_focus().to_vec();
    assert!(upcoming.contains(&"q".to_string()), "upcoming {upcoming:?}");

    let screen = rows(&draw(&app, 80, 24, ms).0).join("\n");
    assert!(screen.contains("weakest keys"), "{screen}");
    assert!(screen.contains("next drill"), "{screen}");

    press(&mut app, KeyCode::Tab, ms);
    assert!(app.outcome().is_none());
    assert_eq!(app.focus(), &upcoming[..]);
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
