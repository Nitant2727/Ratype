use crate::sample::KeySample;

/// Gaps longer than this between two correct keys are pauses, not typing speed.
const MAX_GAP_MS: u64 = 2000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    pub net_wpm: f64,
    pub raw_wpm: f64,
    /// Percent, 0.0..=100.0.
    pub accuracy: f64,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Copy)]
enum Event {
    /// `up_ms` is the release time, once one is seen.
    Typed { pos: usize, ch: char, at_ms: u64, up_ms: Option<u64> },
    Backspace { at_ms: u64 },
}

impl Event {
    fn at_ms(&self) -> u64 {
        match *self {
            Event::Typed { at_ms, .. } | Event::Backspace { at_ms } => at_ms,
        }
    }
}

/// One position of the text typed so far: when its current character went down, on the
/// caller's clock, and whether any key pressed at that position was wrong.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stroke {
    pub at_ms: u64,
    pub missed: bool,
}

/// One typing test: the target text, the current buffer and every keystroke that took effect.
#[derive(Debug, Clone)]
pub struct Session {
    target: Vec<char>,
    typed: Vec<char>,
    log: Vec<Event>,
}

impl Session {
    /// The caller guarantees `target` is non-empty.
    pub fn new(target: &str) -> Session {
        Session {
            target: target.chars().collect(),
            typed: Vec::new(),
            log: Vec::new(),
        }
    }

    pub fn target(&self) -> &[char] {
        &self.target
    }

    pub fn typed(&self) -> &[char] {
        &self.typed
    }

    pub fn type_char(&mut self, ch: char, at_ms: u64) {
        if self.is_finished() {
            return;
        }
        self.log.push(Event::Typed {
            pos: self.typed.len(),
            ch,
            at_ms,
            up_ms: None,
        });
        self.typed.push(ch);
    }

    /// Records that `ch` was released at `at_ms`: the release time goes to the most recent
    /// keystroke that typed `ch` (ignoring ASCII case) and has none yet. Works after the
    /// test has finished; never starts the test or changes the buffer.
    pub fn release(&mut self, ch: char, at_ms: u64) {
        for ev in self.log.iter_mut().rev() {
            if let Event::Typed { ch: c, up_ms, .. } = ev {
                if up_ms.is_none() && c.eq_ignore_ascii_case(&ch) {
                    *up_ms = Some(at_ms);
                    return;
                }
            }
        }
    }

    pub fn backspace(&mut self, at_ms: u64) {
        if self.is_finished() || self.typed.is_empty() {
            return;
        }
        self.typed.pop();
        self.log.push(Event::Backspace { at_ms });
    }

    pub fn is_started(&self) -> bool {
        !self.log.is_empty()
    }

    pub fn is_finished(&self) -> bool {
        self.typed.len() == self.target.len()
    }

    pub fn metrics(&self, now_ms: u64) -> Metrics {
        let elapsed_ms = match (self.log.first(), self.log.last()) {
            (Some(first), Some(last)) => {
                let end = if self.is_finished() { last.at_ms() } else { now_ms };
                end.saturating_sub(first.at_ms())
            }
            _ => 0,
        };

        let (net_wpm, raw_wpm) = if elapsed_ms == 0 {
            (0.0, 0.0)
        } else {
            // chars / 5 / (ms / 60000), written as one division to avoid rounding drift.
            let wpm = |chars: usize| chars as f64 * 12000.0 / elapsed_ms as f64;
            let correct = self
                .typed
                .iter()
                .zip(&self.target)
                .filter(|(t, e)| t == e)
                .count();
            (wpm(correct), wpm(self.typed.len()))
        };

        let (mut hits, mut total) = (0usize, 0usize);
        for ev in &self.log {
            if let Event::Typed { pos, ch, .. } = *ev {
                total += 1;
                if self.target[pos] == ch {
                    hits += 1;
                }
            }
        }
        let accuracy = if total == 0 {
            100.0
        } else {
            100.0 * hits as f64 / total as f64
        };

        Metrics {
            net_wpm,
            raw_wpm,
            accuracy,
            elapsed_ms,
        }
    }

    /// The buffer position by position. A miss stays on its position after it is corrected.
    pub fn strokes(&self) -> Vec<Stroke> {
        let mut missed = vec![false; self.target.len()];
        let mut out = Vec::new();
        for ev in &self.log {
            match *ev {
                Event::Typed { pos, ch, at_ms, .. } => {
                    missed[pos] |= ch != self.target[pos];
                    out.push(Stroke { at_ms, missed: missed[pos] });
                }
                Event::Backspace { .. } => {
                    out.pop();
                }
            }
        }
        out
    }

    pub fn samples(&self) -> Vec<KeySample> {
        let mut out = Vec::new();
        let start = self.log.first().map_or(0, Event::at_ms);
        let since_start = |t: u64| u32::try_from(t.saturating_sub(start)).unwrap_or(u32::MAX);
        let mut prev_event: Option<Event> = None;
        for ev in &self.log {
            if let Event::Typed { pos, ch, at_ms, up_ms } = *ev {
                let key = self.target[pos];
                let correct = ch == key;
                let ms = match prev_event {
                    Some(Event::Typed {
                        pos: p,
                        ch: c,
                        at_ms: t,
                        ..
                    }) if correct && c == self.target[p] => {
                        let dt = at_ms.saturating_sub(t);
                        if dt <= MAX_GAP_MS {
                            Some(dt as u32)
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                out.push(KeySample {
                    key,
                    prev: if pos == 0 { None } else { Some(self.target[pos - 1]) },
                    ms,
                    correct,
                    at: since_start(at_ms),
                    up: up_ms.map(since_start),
                });
            }
            prev_event = Some(*ev);
        }
        out
    }
}
