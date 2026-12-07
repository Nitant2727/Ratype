use crate::app::{App, Moved, Outcome};
use crate::art;
use crate::keys::{Chord, Key, KeysApp};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::Frame;
use std::ops::Range;

/// The whole interface is this many rows; fullscreen shows the same block centred.
pub const HEIGHT: u16 = 5;
const WIDTH: u16 = 64;
const TEXT_ROWS: usize = 3;

const ACCENT: Color = Color::Cyan;
const DIM: Color = Color::DarkGray;
const WRONG: Color = Color::Red;
const BETTER: Color = Color::Green;

/// Rows the meadow needs under the text, and the figure over the results, before either is drawn.
const MEADOW_ROWS: u16 = 4;
const FIGURE_ROWS: u16 = 8;

pub fn render(frame: &mut Frame, app: &App, now_ms: u64) {
    let area = frame.area();
    let session = app.session();
    match app.outcome() {
        Some(outcome) => {
            let (block, figure) = results_layout(area);
            let Some(rows) = rows(block) else { return };
            if let Some(figure) = figure {
                art::seal(frame.buffer_mut(), figure, &session.strokes(), now_ms);
            }
            results(frame, app, outcome, &rows);
        }
        None => {
            let block = block(area);
            let Some(rows) = rows(block) else { return };
            // Fullscreen only: inline is exactly the block.
            let top = block.bottom() + 1;
            if area.height > HEIGHT && area.bottom() >= top + MEADOW_ROWS {
                let below = Rect::new(area.x, top, area.width, area.bottom() - top);
                art::meadow(frame.buffer_mut(), below, session.target(), &session.strokes(), now_ms);
            }
            typing(frame, app, now_ms, &rows);
        }
    }
}

/// The key-binding drill: what a binding does, the keys pressed so far, and the answer after a miss.
pub fn render_keys(frame: &mut Frame, app: &KeysApp) {
    let Some(rows) = rows(block(frame.area())) else { return };
    let emacs = app.set() == "emacs";
    let (learned, total) = app.learned();
    let bold = Style::new().fg(ACCENT).add_modifier(Modifier::BOLD);
    let hint = |text: &'static str, row: Rect, frame: &mut Frame| frame.render_widget(Line::from(dim(text)), row);

    if let Some(summary) = app.summary() {
        let mut top = vec![
            Span::styled(format!("{} of {} right", summary.correct, summary.total), bold),
            Span::raw(format!("   {:.1}s per binding", summary.mean_ms / 1000.0)),
            dim(format!("   learned {learned} of {total}")),
        ];
        if summary.learned > summary.learned_before {
            top.push(Span::styled(format!(" ▲{}", summary.learned - summary.learned_before), Style::new().fg(BETTER)));
        }
        frame.render_widget(Line::from(top), rows[0]);

        let mut slowest = vec![dim("slowest   ")];
        for (keys, ms) in &summary.slowest {
            slowest.push(Span::styled(keys.clone(), Style::new().fg(ACCENT)));
            slowest.push(Span::raw(format!(" {:.1}s   ", *ms as f64 / 1000.0)));
        }
        frame.render_widget(Line::from(slowest), rows[1]);

        let mut missed = vec![dim("missed    ")];
        if summary.missed.is_empty() {
            missed.push(dim("none"));
        }
        for keys in &summary.missed {
            missed.push(Span::styled(format!("{keys}   "), Style::new().fg(WRONG)));
        }
        frame.render_widget(Line::from(missed), rows[2]);

        if let Some(err) = &summary.save_error {
            frame.render_widget(Line::from(Span::styled(format!("not saved: {err}"), Style::new().fg(WRONG))), rows[3]);
        }
        hint("enter next round   ctrl+q quit", rows[4], frame);
        return;
    }

    let (at, of) = app.position();
    let header = vec![
        Span::styled("ratype", bold),
        dim(format!("  {} keys   learned {learned} of {total}", app.set())),
    ];
    frame.render_widget(Line::from(header), rows[0]);
    frame.render_widget(Line::from(dim(format!("{at}/{of}"))).right_aligned(), rows[0]);

    frame.render_widget(Line::from(Span::raw(app.card().what.clone())), rows[2]);
    let pressed: String = app.typed().iter().map(|c| chord(c, emacs)).collect::<Vec<_>>().join(if emacs { " " } else { "" });
    let answer = if app.revealed() {
        // After a miss the answer stays up until it has been pressed correctly.
        let mut spans = vec![Span::styled(app.card().keys.clone(), Style::new().fg(WRONG)), dim("   press it to go on")];
        if !pressed.is_empty() {
            spans.push(Span::styled(format!("   {pressed}"), Style::new().fg(ACCENT)));
        }
        Line::from(spans)
    } else if app.is_new() {
        // A binding met for the first time is shown, not guessed.
        Line::from(vec![
            dim("new: "),
            Span::raw(app.card().keys.clone()),
            Span::styled(format!("   {pressed}"), Style::new().fg(ACCENT)),
        ])
    } else {
        Line::from(Span::styled(pressed, Style::new().fg(ACCENT)))
    };
    frame.render_widget(answer, rows[3]);
    hint("ctrl+q quit", rows[4], frame);
}

/// A pressed chord written the way its editor writes it.
fn chord(chord: &Chord, emacs: bool) -> String {
    let name = match (chord.key, emacs) {
        (Key::Char(' '), true) => "SPC".to_string(),
        (Key::Char(' '), false) => "Space".to_string(),
        (Key::Char(c), _) => c.to_string(),
        (Key::Esc, true) => "ESC".to_string(),
        (Key::Esc, false) => "Esc".to_string(),
        (Key::Enter, true) => "RET".to_string(),
        (Key::Enter, false) => "CR".to_string(),
        (Key::Tab, true) => "TAB".to_string(),
        (Key::Tab, false) => "Tab".to_string(),
        (Key::Backspace, true) => "DEL".to_string(),
        (Key::Backspace, false) => "BS".to_string(),
    };
    let mods = format!("{}{}", if chord.ctrl { "C-" } else { "" }, if chord.alt { "M-" } else { "" });
    match (emacs, mods.is_empty() && matches!(chord.key, Key::Char(c) if c != ' ')) {
        (true, _) => format!("{mods}{name}"),
        (false, true) => name,
        (false, false) => format!("<{mods}{name}>"),
    }
}

/// Where the results go. With room for the figure of the finished test, the block sits at the
/// bottom of the screen and the figure fills the space over it; otherwise the block stays where
/// the typing block was.
fn results_layout(area: Rect) -> (Rect, Option<Rect>) {
    let centred = block(area);
    let height = HEIGHT + 2;
    if area.height < height + 2 + FIGURE_ROWS {
        return (centred, None);
    }
    let y = area.bottom() - height - 1;
    (
        Rect::new(centred.x, y, centred.width, height),
        Some(Rect::new(area.x, area.y, area.width, y - area.y - 1)),
    )
}

/// The five rows of the interface inside its block, or None when it is too small.
fn rows(area: Rect) -> Option<Vec<Rect>> {
    if area.height < HEIGHT {
        return None;
    }
    // With room to spare, a blank row sets the text apart from the header and the key hints.
    let gap = (area.height - HEIGHT) / 2;
    Some(
        [0, 1 + gap, 2 + gap, 3 + gap, 4 + 2 * gap]
            .iter()
            .map(|y| Rect::new(area.x, area.y + y, area.width, 1))
            .collect(),
    )
}

/// Inline (a viewport exactly HEIGHT tall) hugs the left edge like shell output; fullscreen centres.
fn block(area: Rect) -> Rect {
    let width = area.width.saturating_sub(4).clamp(1, WIDTH).min(area.width);
    if area.height <= HEIGHT {
        Rect::new(area.x + 2.min(area.width - width), area.y, width, area.height)
    } else {
        let height = if area.height >= HEIGHT + 2 { HEIGHT + 2 } else { HEIGHT };
        Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        )
    }
}

fn typing(frame: &mut Frame, app: &App, now_ms: u64, rows: &[Rect]) {
    let session = app.session();
    let (target, typed) = (session.target(), session.typed());

    let mut header = vec![Span::styled("ratype", Style::new().fg(ACCENT).add_modifier(Modifier::BOLD))];
    if let Some((name, line, _, total)) = app.file_progress() {
        header.push(dim(format!("  {name}  line {line} of {total}")));
    } else if app.is_bench() {
        header.push(dim("  benchmark"));
    } else {
        if let Some(name) = app.code_name() {
            header.push(dim(format!("  {name}")));
        }
        if !app.focus().is_empty() {
            header.push(dim("  training "));
            header.extend(chips(app.focus()));
        }
        // Keys held back from drills so their progress can be compared with the trained ones.
        if !app.control().is_empty() {
            header.push(dim(format!("   control {}", app.control().join(" · "))));
        }
    }
    let header = Line::from(header);
    let header_width = header.width();
    frame.render_widget(header, rows[0]);
    if session.is_started() {
        let m = session.metrics(now_ms);
        let live = format!("{:.0} wpm  {:.0}%", m.net_wpm, m.accuracy);
        // In a narrow pane the live numbers give way to what the drill trains.
        if header_width + 2 + live.len() <= rows[0].width as usize {
            frame.render_widget(Line::from(dim(live)).right_aligned(), rows[0]);
        }
    }

    let lines = wrap(target, rows[1].width as usize);
    let cursor = typed.len();
    let cursor_line = lines.iter().position(|r| r.contains(&cursor)).unwrap_or(0);
    let first = cursor_line
        .saturating_sub(1)
        .min(lines.len().saturating_sub(TEXT_ROWS));
    for (row, range) in rows[1..=TEXT_ROWS].iter().zip(lines.iter().skip(first)) {
        let spans: Vec<Span> = range
            .clone()
            .map(|i| {
                let expected = if target[i] == '\n' { '↵' } else { target[i] };
                match typed.get(i) {
                    None => Span::styled(expected.to_string(), Style::new().fg(DIM)),
                    Some(&t) if t == target[i] => Span::raw(expected.to_string()),
                    // A wrong key on a space would be invisible, so show what was typed there.
                    Some(&t) => Span::styled(
                        if expected == ' ' { glyph(t) } else { expected }.to_string(),
                        Style::new().fg(WRONG).add_modifier(Modifier::UNDERLINED),
                    ),
                }
            })
            .collect();
        frame.render_widget(Line::from(spans), *row);
        if range.contains(&cursor) {
            frame.set_cursor_position(Position::new(row.x + (cursor - range.start) as u16, row.y));
        }
    }

    frame.render_widget(Line::from(dim("tab next   ctrl+r restart   esc quit")), rows[4]);
}

fn results(frame: &mut Frame, app: &App, outcome: &Outcome, rows: &[Rect]) {
    let m = outcome.metrics;
    let speed = Style::new().fg(ACCENT).add_modifier(Modifier::BOLD);
    let mut top = Vec::new();
    if app.is_bench() {
        top.push(dim("benchmark "));
    }
    top.push(Span::styled(format!("{:.0} wpm", m.net_wpm), speed));
    // Only benchmarks are compared over time: drills are loaded with weak keys, so their speed is not.
    if let Some(avg) = outcome.bench_avg {
        let diff = m.net_wpm - avg;
        let (arrow, color) = if diff >= 0.0 { ('▲', BETTER) } else { ('▼', WRONG) };
        top.push(Span::styled(format!(" {arrow}{:.0}", diff.abs()), Style::new().fg(color)));
    }
    top.push(Span::raw(format!("   {:.0}% accuracy", m.accuracy)));
    top.push(dim(format!("   {:.1}s", m.elapsed_ms as f64 / 1000.0)));
    if let Some(share) = outcome.rollover {
        top.push(dim(format!("   rollover {:.0}%", share * 100.0)));
    }
    frame.render_widget(Line::from(top), rows[0]);

    let width = rows[1].width;
    frame.render_widget(weak_row("weakest keys   ", &outcome.keys, "appear after a few more keys", width), rows[1]);
    frame.render_widget(weak_row("weakest pairs  ", &outcome.pairs, "unlock after a few more tests", width), rows[2]);

    let next = if let Some(err) = &outcome.save_error {
        Line::from(Span::styled(format!("not saved: {err}"), Style::new().fg(WRONG)))
    } else if let Some((name, _, line, total)) = app.file_progress() {
        Line::from(vec![dim("next           "), Span::raw(format!("{name} line {line} of {total}"))])
    } else if app.upcoming_is_bench() {
        Line::from(vec![dim("next           "), Span::raw("benchmark")])
    } else if app.upcoming_focus().is_empty() {
        Line::from(vec![dim("next drill     "), dim(if app.code_name().is_some() { "random code" } else { "random words" })])
    } else {
        let mut spans = vec![dim("next drill     ")];
        spans.extend(chips(app.upcoming_focus()));
        if !app.upcoming_control().is_empty() {
            spans.push(dim(format!("   control {}", app.upcoming_control().join(" · "))));
        }
        // What the drill's focus costs you today, so a common key outranks a rare one.
        if app.upcoming_worth_wpm() >= 0.05 {
            spans.push(Span::styled(format!("   +{:.1} wpm", app.upcoming_worth_wpm()), Style::new().fg(BETTER)));
        }
        Line::from(spans)
    };
    frame.render_widget(next, rows[3]);

    frame.render_widget(Line::from(dim("tab next   r retry   esc quit")), rows[4]);
}

/// One results row: as many weak keys or pairs as fit whole in `width`, weakest first.
fn weak_row<'a>(label: &'a str, items: &[Moved], empty: &'a str, width: u16) -> Line<'a> {
    let mut spans = vec![dim(label)];
    if items.is_empty() {
        spans.push(dim(empty));
    }
    let mut used = label.chars().count();
    for item in items {
        let mut entry = vec![
            Span::raw(if used > label.chars().count() { "   " } else { "" }),
            Span::styled(show(&item.weak.label), Style::new().fg(ACCENT)),
            Span::raw(format!(" {:.0}ms", item.weak.mean_ms)),
        ];
        // The ranking counts misses as well as speed, so show them when they matter.
        if item.weak.error_rate >= 0.05 {
            entry.push(Span::styled(
                format!(" {:.0}% missed", item.weak.error_rate * 100.0),
                Style::new().fg(WRONG),
            ));
        }
        // Lower is faster, so a drop is the good direction.
        match item.before_ms.map(|before| item.weak.mean_ms - before) {
            Some(d) if d <= -0.5 => entry.push(Span::styled(format!(" ▼{:.0}", -d), Style::new().fg(BETTER))),
            Some(d) if d >= 0.5 => entry.push(Span::styled(format!(" ▲{d:.0}"), Style::new().fg(WRONG))),
            _ => {}
        }
        let len: usize = entry.iter().map(|s| s.content.chars().count()).sum();
        if used + len > width as usize {
            break;
        }
        used += len;
        spans.extend(entry);
    }
    Line::from(spans)
}

fn chips(labels: &[String]) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    for (i, label) in labels.iter().enumerate() {
        if i > 0 {
            spans.push(dim(" · "));
        }
        spans.push(Span::styled(show(label), Style::new().fg(ACCENT)));
    }
    spans
}

fn dim<'a>(text: impl Into<std::borrow::Cow<'a, str>>) -> Span<'a> {
    Span::styled(text, Style::new().fg(DIM))
}

fn show(label: &str) -> String {
    label.chars().map(glyph).collect()
}

fn glyph(ch: char) -> char {
    match ch {
        ' ' => '␣',
        '\n' => '↵',
        other => other,
    }
}

/// Breaks the text into display lines of at most `width` characters, at spaces where it can
/// and always after a newline. Returned ranges are character indexes and cover the whole text.
pub fn wrap(target: &[char], width: usize) -> Vec<Range<usize>> {
    let width = width.max(1);
    let mut lines = Vec::new();
    let (mut start, mut last_space, mut i) = (0, None, 0);
    while i < target.len() {
        if i - start == width {
            let end = last_space.map_or(i, |s| s + 1);
            lines.push(start..end);
            start = end;
            last_space = None;
            continue;
        }
        if target[i] == ' ' {
            last_space = Some(i);
        }
        i += 1;
        if target[i - 1] == '\n' {
            lines.push(start..i);
            start = i;
            last_space = None;
        }
    }
    if start < target.len() {
        lines.push(start..target.len());
    }
    lines
}
