use serde::{Deserialize, Serialize};

/// One typed character from a test's keystroke log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeySample {
    /// The character that was expected at this position.
    pub key: char,
    /// The expected character at the previous position, if there is one.
    pub prev: Option<char>,
    /// Milliseconds since the previous keystroke. `None` when the interval is not a
    /// clean measurement (first key, after a mistake or a backspace, after a long pause).
    pub ms: Option<u32>,
    /// Whether the typed character matched `key`.
    pub correct: bool,
}
