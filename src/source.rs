/// Turn raw file text into typeable lines: printable ASCII only, single spaces,
/// no blank lines, none longer than `max_line` chars. The caller guarantees `max_line >= 1`.
pub fn clean(raw: &str, max_line: usize) -> Vec<String> {
    let mut out = Vec::new();
    for line in raw.split('\n') {
        let mut chars: Vec<char> = Vec::new();
        for c in line.chars() {
            let c = if c == '\t' { ' ' } else { c };
            if !(' '..='~').contains(&c) {
                continue;
            }
            if c == ' ' && chars.last() == Some(&' ') {
                continue;
            }
            chars.push(c);
        }
        let line: String = chars.into_iter().collect();
        let mut rest: Vec<char> = line.trim().chars().collect();
        if rest.is_empty() {
            continue;
        }
        while rest.len() > max_line {
            // A space at index `max_line` still leaves a piece of exactly `max_line` chars.
            match rest[..=max_line].iter().rposition(|&c| c == ' ') {
                Some(i) => {
                    out.push(rest[..i].iter().collect());
                    rest.drain(..=i);
                }
                None => {
                    out.push(rest[..max_line].iter().collect());
                    rest.drain(..max_line);
                }
            }
        }
        out.push(rest.into_iter().collect());
    }
    out
}

/// Join `lines[start..]` with '\n' while the text stays within `max_chars` chars
/// (always at least one line). Returns the text and the next unused index, 0 at the end.
/// The caller guarantees `lines` is non-empty and `start < lines.len()`.
pub fn passage(lines: &[String], start: usize, max_chars: usize) -> (String, usize) {
    let mut text = lines[start].clone();
    let mut len = text.chars().count();
    let mut next = start + 1;
    while next < lines.len() {
        let add = 1 + lines[next].chars().count();
        if len + add > max_chars {
            break;
        }
        text.push('\n');
        text.push_str(&lines[next]);
        len += add;
        next += 1;
    }
    (text, if next == lines.len() { 0 } else { next })
}
