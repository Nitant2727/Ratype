use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

/// Files larger than this are skipped.
const MAX_FILE_BYTES: u64 = 256 * 1024;
/// Mining stops after this many files have been read.
const MAX_FILES: usize = 2000;
/// At most this many distinct tokens are returned.
const MAX_TOKENS: usize = 3000;

/// Space-separated tokens of 2 to 24 chars from the cleaned lines of `text`, in order,
/// without long all-alphanumeric runs (likely keys or hashes).
pub fn tokens(text: &str) -> Vec<String> {
    crate::source::clean(text, usize::MAX)
        .iter()
        .flat_map(|line| line.split(' '))
        .filter(|t| {
            let n = t.chars().count();
            (2..=24).contains(&n) && !(n >= 16 && t.chars().all(|c| c.is_ascii_alphanumeric()))
        })
        .map(str::to_string)
        .collect()
}

/// Every file under `dir`, skipping hidden entries, `target` and `node_modules`.
fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        match entry.file_type() {
            Ok(t) if t.is_dir() => {
                if name != "target" && name != "node_modules" {
                    walk(&path, out);
                }
            }
            Ok(t) if t.is_file() => out.push(path),
            _ => {}
        }
    }
}

/// The files to mine under `root`: git's tracked files when `root` is in a git work
/// tree, else a walk of the directory.
fn files(root: &Path) -> Vec<PathBuf> {
    let git = Command::new("git").arg("-C").arg(root).args(["ls-files", "-z"]).output();
    if let Ok(git) = git {
        if git.status.success() {
            return String::from_utf8_lossy(&git.stdout)
                .split('\0')
                .filter(|p| !p.is_empty())
                .map(|p| root.join(p))
                .collect();
        }
    }
    let mut out = Vec::new();
    walk(root, &mut out);
    out
}

/// Tokens from the user's code at `root` (a file or a directory), most frequent first,
/// ties by token, at most 3000.
pub fn mine(root: &Path) -> io::Result<Vec<String>> {
    let paths = if fs::metadata(root)?.is_dir() {
        fs::read_dir(root)?;
        files(root)
    } else {
        fs::read(root)?;
        vec![root.to_path_buf()]
    };

    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut read = 0;
    for path in paths {
        if read == MAX_FILES {
            break;
        }
        let Ok(meta) = fs::metadata(&path) else { continue };
        if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else { continue };
        read += 1;
        let Ok(text) = String::from_utf8(bytes) else { continue };
        for token in tokens(&text) {
            *counts.entry(token).or_default() += 1;
        }
    }

    let mut out: Vec<(String, usize)> = counts.into_iter().collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out.truncate(MAX_TOKENS);
    Ok(out.into_iter().map(|(t, _)| t).collect())
}
