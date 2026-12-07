//! Generative visuals for fullscreen mode, drawn in braille dots from the keystrokes of the test
//! on screen: a meadow that grows while you type, and a six-fold figure of the finished test.
use crate::session::Stroke;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use std::f32::consts::TAU;
use std::sync::OnceLock;

/// Braille dot bits by row and column inside one cell.
const BITS: [[u8; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];
const FLOWER: [(f32, f32); 5] = [(0.0, 0.0), (1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)];

#[derive(Clone, Copy)]
enum Ink {
    Grass,
    Stem,
    Wilt,
    Petal(usize),
    Line,
    Miss,
}

impl Ink {
    fn rgb(self) -> [f32; 3] {
        match self {
            Ink::Grass => [60.0, 110.0, 72.0],
            Ink::Stem => [85.0, 160.0, 100.0],
            Ink::Wilt => [170.0, 90.0, 62.0],
            Ink::Petal(i) => [[230.0, 195.0, 95.0], [220.0, 125.0, 155.0], [150.0, 195.0, 235.0]][i % 3],
            Ink::Line => [95.0, 205.0, 220.0],
            Ink::Miss => [215.0, 80.0, 70.0],
        }
    }

    /// The nearest of the terminal's own sixteen colours, for terminals without 24-bit colour.
    fn ansi(self) -> Color {
        match self {
            Ink::Grass | Ink::Stem => Color::Green,
            Ink::Wilt | Ink::Miss => Color::Red,
            Ink::Petal(i) => [Color::Yellow, Color::Magenta, Color::LightBlue][i % 3],
            Ink::Line => Color::Cyan,
        }
    }
}

fn truecolor() -> bool {
    static YES: OnceLock<bool> = OnceLock::new();
    *YES.get_or_init(|| {
        std::env::var("COLORTERM").is_ok_and(|v| v == "truecolor" || v == "24bit")
            || std::env::var_os("WT_SESSION").is_some()
    })
}

/// A grid of braille dots over `area`, two across and four down per cell. Each dot has a
/// brightness and an ink; the brightest dot in a cell gives the cell its colour.
struct Dots {
    w: usize,
    h: usize,
    v: Vec<f32>,
    ink: Vec<Ink>,
}

impl Dots {
    fn new(area: Rect) -> Dots {
        let (w, h) = (area.width as usize * 2, area.height as usize * 4);
        Dots { w, h, v: vec![0.0; w * h], ink: vec![Ink::Grass; w * h] }
    }

    fn put(&mut self, x: f32, y: f32, ink: Ink, v: f32) {
        if x < 0.0 || y < 0.0 || x as usize >= self.w || y as usize >= self.h {
            return;
        }
        let i = y as usize * self.w + x as usize;
        if v >= self.v[i] {
            self.v[i] = v;
            self.ink[i] = ink;
        }
    }

    fn line(&mut self, a: (f32, f32), b: (f32, f32), ink: Ink, v: f32) {
        let n = (b.0 - a.0).abs().max((b.1 - a.1).abs()).ceil().max(1.0) as usize;
        for i in 0..=n {
            let k = i as f32 / n as f32;
            self.put(a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k, ink, v);
        }
    }

    fn render(&self, buf: &mut Buffer, area: Rect) {
        let rgb = truecolor();
        for cy in 0..area.height as usize {
            for cx in 0..area.width as usize {
                let mut bits = 0u8;
                let mut best = 0;
                for (dy, row) in BITS.iter().enumerate() {
                    for (dx, bit) in row.iter().enumerate() {
                        let i = (cy * 4 + dy) * self.w + cx * 2 + dx;
                        if self.v[i] > 0.0 {
                            bits |= bit;
                            if bits == *bit || self.v[i] > self.v[best] {
                                best = i;
                            }
                        }
                    }
                }
                if bits == 0 {
                    continue;
                }
                let Some(cell) = buf.cell_mut((area.x + cx as u16, area.y + cy as u16)) else { continue };
                cell.set_char(char::from_u32(0x2800 + bits as u32).unwrap_or(' '));
                cell.set_fg(if rgb {
                    let [r, g, b] = self.ink[best].rgb().map(|c| (c * self.v[best].min(1.0)) as u8);
                    Color::Rgb(r, g, b)
                } else {
                    self.ink[best].ansi()
                });
            }
        }
    }
}

/// Character ranges of the words in `target`.
fn words(target: &[char]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0;
    for i in 0..=target.len() {
        if i == target.len() || target[i].is_whitespace() {
            if i > start {
                out.push((start, i));
            }
            start = i + 1;
        }
    }
    out
}

/// Every finished word grows a stalk. Fast words grow tall, clean words flower, and a word with
/// a miss comes up short and bent. The word being typed is a seedling.
pub fn meadow(buf: &mut Buffer, area: Rect, target: &[char], strokes: &[Stroke], now_ms: u64) {
    if area.width < 20 || area.height < 2 {
        return;
    }
    let mut dots = Dots::new(area);
    let (w, ground) = (dots.w as f32, dots.h as f32 - 1.0);
    let tallest = (ground - 3.0).max(4.0);
    let t = now_ms as f32 / 1000.0;
    // Seeded by the text, so a test keeps its meadow from frame to frame.
    let seed = target.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &c| (h ^ c as u64).wrapping_mul(0x0100_0000_01b3));
    let mut rng = fastrand::Rng::with_seed(seed);

    for x in 0..dots.w {
        let (tuft, len) = (rng.f32(), rng.f32());
        if x % 2 == 0 {
            dots.put(x as f32, ground, Ink::Grass, 0.5);
        }
        if tuft < 0.22 {
            let blade = 1 + (len * 3.0) as usize;
            let sway = (t * 1.6 + x as f32 * 0.11).sin() * 0.8;
            for s in 0..blade {
                dots.put(x as f32 + sway * s as f32 / blade as f32, ground - 1.0 - s as f32, Ink::Grass, 0.55);
            }
        }
    }

    let words = words(target);
    let typed = strokes.len();
    for (j, &(a, b)) in words.iter().enumerate() {
        let (jitter, lean) = (rng.f32(), rng.f32() * 4.0 - 2.0);
        let x0 = 6.0 + (j as f32 + 0.2 + 0.6 * jitter) / words.len() as f32 * (w - 12.0);
        if typed < b {
            if typed > a {
                dots.put(x0, ground - 1.0, Ink::Stem, 0.9);
                dots.put(x0, ground - 2.0, Ink::Stem, 0.9);
            }
            continue;
        }
        let done = strokes[b - 1].at_ms;
        let grow = 1.0 - (1.0 - (now_ms.saturating_sub(done) as f32 / 900.0).min(1.0)).powi(3);
        // The first word has no key before it to time its first letter from.
        let began = strokes[a.saturating_sub(1)].at_ms;
        let keys = if a > 0 { b - a } else { (b - a).saturating_sub(1).max(1) };
        let wpm = keys as f32 * 12000.0 / done.saturating_sub(began).max(1) as f32;
        let bad = strokes[a..b].iter().any(|s| s.missed);
        let full = tallest * (0.35 + 0.65 * (wpm / 150.0).min(1.0)) * if bad { 0.55 } else { 1.0 };
        let height = (full * grow).max(1.0);
        let sway = (t * 1.3 + x0 * 0.045).sin() * 2.4 + lean;
        let ink = if bad { Ink::Wilt } else { Ink::Stem };
        let steps = height as usize;
        let mut tip = (x0, ground);
        for s in 0..=steps {
            let k = s as f32 / full.max(1.0);
            let mut x = x0 + sway * k * k;
            if bad && s as f32 > height * 0.7 {
                x += (s as f32 - height * 0.7) * 0.9;
            }
            let y = ground - 1.0 - s as f32;
            dots.put(x, y, ink, 0.9);
            tip = (x, y);
            if !bad && steps > 8 && (s == steps * 2 / 5 || s == steps * 2 / 3) {
                let side = if s == steps * 2 / 5 { 1.0 } else { -1.0 };
                for leaf in 1..=2 {
                    dots.put(x + side * leaf as f32, y - (leaf as f32 - 1.0), ink, 0.75);
                }
            }
        }
        if !bad && grow >= 1.0 {
            for (dx, dy) in FLOWER {
                dots.put(tip.0 + dx, tip.1 - 1.0 + dy, Ink::Petal(j), 1.3);
            }
        }
    }
    dots.render(buf, area);
}

/// The finished test as a six-fold figure. Time runs outward from the centre, the line swings
/// across a wedge as it goes, a slow key pushes it outward and dims it, and a miss leaves a mark.
/// It draws itself over a moment after the last key.
pub fn seal(buf: &mut Buffer, area: Rect, strokes: &[Stroke], now_ms: u64) {
    let n = strokes.len();
    if n < 3 || area.width < 20 || area.height < 4 {
        return;
    }
    let mut dots = Dots::new(area);
    let (cx, cy) = (dots.w as f32 / 2.0, dots.h as f32 / 2.0);
    let reach = cx.min(cy) - 1.0;
    let (start, end) = (strokes[0].at_ms, strokes[n - 1].at_ms);
    let total = end.saturating_sub(start).max(1) as f32;
    let mean = total / (n - 1) as f32;
    let shown = ((now_ms.saturating_sub(end) as f32 / 1500.0).min(1.0) * n as f32) as usize;
    let wedge = TAU / 12.0;
    let at = |r: f32, th: f32| (cx + r * th.cos(), cy + r * th.sin());

    let mut prev: Option<(f32, f32)> = None;
    for i in 1..shown.min(n) {
        let frac = strokes[i].at_ms.saturating_sub(start) as f32 / total;
        let gap = strokes[i].at_ms.saturating_sub(strokes[i - 1].at_ms) as f32;
        let slow = ((gap - mean) / mean).clamp(-1.0, 2.0);
        let swing = frac * 4.0;
        let th = (1.0 - (2.0 * swing.fract() - 1.0).abs()) * wedge;
        let r = reach * (0.10 + 0.86 * frac) + reach * 0.05 * slow;
        let bright = (1.0 - 0.3 * slow.max(0.0)).clamp(0.4, 1.0);
        for fold in 0..6 {
            let base = fold as f32 * TAU / 6.0 - TAU / 4.0;
            for mirror in [1.0f32, -1.0] {
                let here = at(r, base + mirror * th);
                if let Some((pr, pth)) = prev {
                    dots.line(at(pr, base + mirror * pth), here, Ink::Line, bright);
                }
                if strokes[i].missed {
                    dots.put(here.0, here.1, Ink::Miss, 1.2);
                }
            }
        }
        prev = Some((r, th));
    }
    dots.render(buf, area);
}
