use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::cursor::SetCursorStyle;
use ratatui::crossterm::event::{self, Event, KeyEvent};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::{Frame, Terminal, TerminalOptions, Viewport};
use ratype::app::{App, Material};
use ratype::keys::{self, KeysApp};
use ratype::stats::{self, Stats, TestRecord, Weak};
use ratype::{code, source, ui, words};
use std::cell::RefCell;
use std::io::{self, stdout, IsTerminal, Read, Write};
use std::path::Path;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::{Duration, Instant};

const USAGE: &str = "\
ratype - a typing trainer that learns your weak keys

usage:
  ratype [-i] [FILE | - | --from PATH]
  ratype [-i] keys vim|emacs
  ratype stats

  FILE          practise on your own text or code, line by line
  -             practise on text piped in on stdin
  --from PATH   drills built from short pieces of the code in a folder or file,
                picked for your weak keys and symbols (git-ignored files are skipped)
  keys EDITOR   drill Neovim or Emacs bindings: you see what a binding does and
                press it; the ones you are slow or wrong on come back more often
  -i, --inline  run in five rows under the prompt, not fullscreen
  stats         print your speed, weakest keys and what is worth fixing first
  -h, --help    show this help
  -V, --version print the version

while typing: tab next text, ctrl+r restart, esc quit
in a key drill: ctrl+q quit (esc, tab and ctrl+c are bindings there)";

/// Longest line of own material before it is split; a passage is several such lines.
const MAX_LINE: usize = 60;

/// What a training session practises on.
enum Input {
    Words,
    File(String),
    Code(String),
}

enum Command {
    Train { inline: bool, input: Input },
    Keys { inline: bool, set: String },
    Stats,
    Help,
    Version,
}

fn main() -> ExitCode {
    let command = match parse(std::env::args().skip(1)) {
        Ok(command) => command,
        Err(message) => {
            eprintln!("ratype: {message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let result = match command {
        Command::Help => {
            println!("{USAGE}");
            Ok(())
        }
        Command::Version => {
            println!("ratype {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Command::Stats => history().map(|(history, path)| print!("{}{}", report(&history, &path), key_report())),
        Command::Train { inline, input } => train(inline, input),
        Command::Keys { inline, set } => drill_keys(inline, &set),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("ratype: {message}");
            ExitCode::FAILURE
        }
    }
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<Command, String> {
    let (mut inline, mut file, mut from, mut stats, mut set) = (false, None, None, false, None);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "-V" | "--version" => return Ok(Command::Version),
            "-i" | "--inline" => inline = true,
            "--from" => from = Some(args.next().ok_or("--from needs a folder or file")?),
            "stats" if file.is_none() && !stats => stats = true,
            "keys" if file.is_none() && !stats && set.is_none() => {
                set = Some(args.next().ok_or("keys needs an editor: vim or emacs")?);
            }
            flag if flag.starts_with('-') && flag != "-" => return Err(format!("unknown option {flag}")),
            _ if stats => return Err("stats takes no other arguments".into()),
            _ if file.is_some() => return Err("only one file can be given".into()),
            _ => file = Some(arg),
        }
    }
    if let Some(set) = set {
        return match (file, from) {
            (None, None) => Ok(Command::Keys { inline, set }),
            _ => Err("keys takes only the editor name".into()),
        };
    }
    let input = match (file, from) {
        (Some(_), Some(_)) => return Err("give a file or --from, not both".into()),
        (Some(file), None) => Input::File(file),
        (None, Some(path)) => Input::Code(path),
        (None, None) => Input::Words,
    };
    Ok(if stats { Command::Stats } else { Command::Train { inline, input } })
}

fn history() -> Result<(Vec<TestRecord>, String), String> {
    let Some(path) = stats::history_path() else {
        return Ok((Vec::new(), "nowhere: this system has no data directory".into()));
    };
    let history = stats::load_history(&path)
        .map_err(|e| format!("cannot read history {}: {e}", path.display()))?;
    Ok((history, path.display().to_string()))
}

fn material(input: Input) -> Result<Material, String> {
    let base = |path: &str| Path::new(path).file_name().map_or(path.to_string(), |n| n.to_string_lossy().into_owned());
    let input = match input {
        Input::Words => return Ok(Material::Words),
        Input::Code(path) => {
            let tokens = code::mine(Path::new(&path)).map_err(|e| format!("cannot read {path}: {e}"))?;
            if tokens.is_empty() {
                return Err(format!("{path}: no code found to build drills from"));
            }
            return Ok(Material::Code { name: base(&path), tokens });
        }
        Input::File(file) => file,
    };
    let (name, bytes) = if input == "-" {
        let mut bytes = Vec::new();
        io::stdin().read_to_end(&mut bytes).map_err(|e| format!("cannot read stdin: {e}"))?;
        ("stdin".to_string(), bytes)
    } else {
        let bytes = std::fs::read(&input).map_err(|e| format!("cannot read {input}: {e}"))?;
        (base(&input), bytes)
    };
    let text = String::from_utf8(bytes).map_err(|_| format!("{name}: not UTF-8 text"))?;
    let lines = source::clean(&text, MAX_LINE);
    if lines.is_empty() {
        return Err(format!("{name}: no typeable text"));
    }
    Ok(Material::File { name, lines, next: 0 })
}

fn train(inline: bool, input: Input) -> Result<(), String> {
    let material = material(input)?;
    if !stdout().is_terminal() {
        return Err("needs an interactive terminal (output is redirected)".into());
    }
    let (history, _) = history()?;
    let mut app = App::new(material, &history, stats::history_path(), fastrand::Rng::new());
    show(inline, &mut app)
}

fn drill_keys(inline: bool, set: &str) -> Result<(), String> {
    let (notation, text) = keys::builtin(set).ok_or(format!("unknown editor {set}: use vim or emacs"))?;
    let cards = keys::cards(notation, text).map_err(|e| format!("{set} bindings: {e}"))?;
    if !stdout().is_terminal() {
        return Err("needs an interactive terminal (output is redirected)".into());
    }
    let path = keys::history_path();
    let history = match &path {
        Some(path) => keys::load(path).map_err(|e| format!("cannot read history {}: {e}", path.display()))?,
        None => Vec::new(),
    };
    let mut app = KeysApp::new(set, cards, &history, path, fastrand::Rng::new());
    show(inline, &mut app)
}

/// What the terminal loop needs from a typing test or a key drill.
trait Screen {
    fn draw(&self, frame: &mut Frame, now_ms: u64);
    fn key(&mut self, key: KeyEvent, now_ms: u64);
    fn tick(&mut self, _now_ms: u64) {}
    fn done(&self) -> bool;
}

impl Screen for App {
    fn draw(&self, frame: &mut Frame, now_ms: u64) {
        ui::render(frame, self, now_ms);
    }
    fn key(&mut self, key: KeyEvent, now_ms: u64) {
        self.on_key(key, now_ms);
    }
    fn done(&self) -> bool {
        self.should_quit()
    }
}

impl Screen for KeysApp {
    fn draw(&self, frame: &mut Frame, _now_ms: u64) {
        ui::render_keys(frame, self);
    }
    fn key(&mut self, key: KeyEvent, now_ms: u64) {
        self.on_key(key, now_ms);
    }
    fn tick(&mut self, now_ms: u64) {
        KeysApp::tick(self, now_ms);
    }
    fn done(&self) -> bool {
        self.should_quit()
    }
}

fn show(inline: bool, screen: &mut dyn Screen) -> Result<(), String> {
    let (mut terminal, frames) = init(inline).map_err(|e| {
        restore(inline);
        format!("needs an interactive terminal: {e}")
    })?;
    let result = run(&mut terminal, &frames, screen);
    if inline {
        // Leave the last frame in the scrollback and continue on the line below it.
        let bottom = terminal.get_frame().area().bottom().saturating_sub(1);
        let _ = terminal.set_cursor_position((0, bottom));
        let _ = frames.send();
    }
    restore(inline);
    if inline {
        println!();
    }
    result.map_err(|e| e.to_string())
}

/// Holds everything ratatui writes for a frame so it reaches the terminal in one write. ratatui
/// shows the cursor, flushes, and only then moves it to the caret; sent as it comes, the cursor
/// is seen for a moment wherever the last redrawn cell was.
#[derive(Clone, Default)]
struct FrameBuffer(Rc<RefCell<Vec<u8>>>);

impl Write for FrameBuffer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl FrameBuffer {
    fn send(&self) -> io::Result<()> {
        let mut out = stdout().lock();
        out.write_all(&self.0.borrow())?;
        out.flush()?;
        self.0.borrow_mut().clear();
        Ok(())
    }
}

type Tty = Terminal<CrosstermBackend<FrameBuffer>>;

fn run(terminal: &mut Tty, frames: &FrameBuffer, screen: &mut dyn Screen) -> io::Result<()> {
    let clock = Instant::now();
    let now = || clock.elapsed().as_millis() as u64;
    while !screen.done() {
        screen.tick(now());
        terminal.draw(|frame| screen.draw(frame, now()))?;
        frames.send()?;
        // Wait for a key, then take everything already queued so each gets its own timestamp
        // before the next redraw. The wait is short enough for the fullscreen visuals to move.
        let mut wait = Duration::from_millis(40);
        while event::poll(wait)? {
            if let Event::Key(key) = event::read()? {
                screen.key(key, now());
            }
            wait = Duration::ZERO;
        }
    }
    Ok(())
}

/// ratatui's own init/restore always leave the alternate screen, which homes the cursor when
/// the alternate screen was never entered. Inline mode must not do that, so both are done here.
fn init(inline: bool) -> io::Result<(Tty, FrameBuffer)> {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore(inline);
        hook(info);
    }));
    enable_raw_mode()?;
    if !inline {
        execute!(stdout(), EnterAlternateScreen)?;
    }
    execute!(stdout(), SetCursorStyle::SteadyBar)?;
    let viewport = if inline { Viewport::Inline(ui::HEIGHT) } else { Viewport::Fullscreen };
    let frames = FrameBuffer::default();
    let terminal = Terminal::with_options(CrosstermBackend::new(frames.clone()), TerminalOptions { viewport })?;
    frames.send()?;
    Ok((terminal, frames))
}

fn restore(inline: bool) {
    let _ = disable_raw_mode();
    let _ = execute!(stdout(), SetCursorStyle::DefaultUserShape, ratatui::crossterm::cursor::Show);
    if !inline {
        let _ = execute!(stdout(), LeaveAlternateScreen);
    }
}

/// How many bindings of each editor are learned, for the editors that have been drilled.
fn key_report() -> String {
    let rounds = match keys::history_path().map(|path| keys::load(&path)) {
        Some(Ok(rounds)) => rounds,
        Some(Err(e)) => return format!("key drills\n  cannot read the key-drill history: {e}\n"),
        None => return String::new(),
    };
    let mut out = String::new();
    for set in ["vim", "emacs"] {
        let played = rounds.iter().filter(|r| r.set == set).count();
        let cards = keys::builtin(set).and_then(|(notation, text)| keys::cards(notation, text).ok());
        if let (true, Some(cards)) = (played > 0, cards) {
            let deck = keys::Deck::new(cards, set, &rounds);
            out += &format!("  {set:<6} learned {} of {} bindings over {played} rounds\n", deck.learned(), deck.cards().len());
        }
    }
    if out.is_empty() { out } else { format!("\nkey drills\n{out}") }
}

/// Compares keys that were drilled with keys that were randomly held back for the same block.
fn verdict(history: &[TestRecord]) -> String {
    let Some(proof) = stats::proof(history) else {
        let done = history.iter().filter(|r| r.source != "file").count();
        return format!(
            "too early: a comparison needs a finished block of {} word tests with at least two weak keys ({done} so far)",
            stats::BLOCK
        );
    };
    let pace = |gain: f64| match gain.round() as i64 {
        0 => "did not change".to_string(),
        ms if ms > 0 => format!("got {ms} ms faster"),
        ms => format!("got {} ms slower", -ms),
    };
    let summary = format!(
        "drilled keys {}, held-back keys {}, over {} pairs",
        pace(proof.trained_ms),
        pace(proof.control_ms),
        proof.pairs
    );
    // Adding 0.0 turns a rounded "-0" into "0".
    let gap = |se: f64| format!("(difference {:.0} ± {se:.0} ms)", proof.diff_ms.round() + 0.0);
    match proof.se_ms {
        Some(se) if proof.pairs >= 8 && proof.diff_ms > 2.0 * se => format!("yes: {summary} {}", gap(se)),
        Some(se) if proof.pairs >= 8 && proof.diff_ms < -2.0 * se => format!("no, they hurt: {summary} {}", gap(se)),
        Some(se) if proof.pairs >= 8 => format!("no clear difference: {summary} {}", gap(se)),
        _ => format!("not enough pairs to say: {summary}"),
    }
}

fn report(history: &[TestRecord], path: &str) -> String {
    if history.is_empty() {
        return format!("No finished tests yet. Run `ratype` and finish one.\nHistory is kept in {path}\n");
    }
    let stats = Stats::from_history(history);
    let mean = |xs: &[f64]| xs.iter().sum::<f64>() / xs.len() as f64;
    // Speed is judged on benchmarks only: drills are loaded with weak keys and files vary.
    let bench: Vec<f64> = history.iter().filter(|r| r.source == "bench").map(|r| r.net_wpm).collect();
    let acc: Vec<f64> = history.iter().map(|r| r.accuracy).collect();
    let recent = acc.len().saturating_sub(10);
    let list = |items: Vec<Weak>, empty: &str| {
        if items.is_empty() {
            return format!("  {empty}\n");
        }
        items
            .iter()
            .map(|w| {
                let label: String = w.label.chars().map(|c| match c { ' ' => '␣', '\n' => '↵', c => c }).collect();
                format!("  {label:<3} {:>4.0} ms   {:>3.0}% missed   {} tries\n", w.mean_ms, w.error_rate * 100.0, w.attempts)
            })
            .collect()
    };
    let stable = |pairs: bool| match stats::stability(history, 5, pairs) {
        Some(share) => {
            // Two random picks of 5 out of n share 5/n of their entries on average.
            let n = if pairs { stats.weak_pairs(usize::MAX).len() } else { stats.weak_keys(usize::MAX).len() };
            format!("{:.0}% (chance {:.0}%)", share * 100.0, 500.0 / n as f64)
        }
        None if history.len() == 9 => "after 1 more test".into(),
        None if history.len() < 10 => format!("after {} more tests", 10 - history.len()),
        None => "not enough data yet".into(),
    };

    let mut out = format!("{} tests   history: {path}\n\n", history.len());
    out += &match bench.len() {
        0 => "speed     no benchmark yet: the next word test is one\n".to_string(),
        n => {
            let last = &bench[n.saturating_sub(5)..];
            format!(
                "speed     {:.0} wpm over the last {} benchmarks   best {:.0}   first {:.0}\n",
                mean(last),
                last.len(),
                bench.iter().cloned().fold(0.0, f64::max),
                bench[0]
            )
        }
    };
    out += &format!("accuracy  {:.0}% over the last {} tests\n", mean(&acc[recent..]), acc.len() - recent);
    out += &match stats::rollover_history(history).share() {
        Some(share) => {
            let never: Vec<String> = stats::staccato_pairs(history, 5)
                .iter()
                // The same key twice in a row can never overlap itself.
                .filter(|s| s.share < 0.1 && s.label.chars().nth(0) != s.label.chars().nth(1))
                .map(|s| s.label.chars().map(|c| match c { ' ' => '␣', '\n' => '↵', c => c }).collect())
                .collect();
            format!(
                "rollover  {:.0}% of keys pressed before the last one was released (fast typists: 40 to 70%)\n{}",
                share * 100.0,
                if never.is_empty() { String::new() } else { format!("          never overlapped: {}\n", never.join("  ")) }
            )
        }
        None => "rollover  not enough key releases seen yet (some terminals do not report them)\n".to_string(),
    };
    out += &format!("\ndo drills work?\n  {}\n", verdict(history));
    // Ranked by what fixing each would buy: how slow it is times how often it comes up.
    let gains = words::gains(&stats);
    if !gains.is_empty() {
        out += "\nworth fixing first\n";
        for gain in gains.iter().take(6) {
            let label: String = gain.label.chars().map(|c| if c == ' ' { '␣' } else { c }).collect();
            out += &format!("  {label:<3} +{:.1} wpm\n", gain.wpm);
        }
    }
    out += "\n";
    out += "weakest keys\n";
    out += &list(stats.weak_keys(8), "none yet: a key needs 8 tries first");
    out += "\nweakest pairs\n";
    out += &list(stats.weak_pairs(8), "none yet: a pair needs 8 tries first");
    out += &format!(
        "\nrepeatability   keys {}   pairs {}\n  Share of your 5 weakest that are the same in two halves of your history.\n  Well above chance means the list is real; near chance means it is noise.\n",
        stable(false),
        stable(true)
    );
    out
}
