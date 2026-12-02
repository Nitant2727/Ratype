# ratype

A typing trainer for the terminal. It records every keystroke, works out which keys and letter pairs you are weakest at, and builds the next test out of them.

Written in Rust with [ratatui](https://ratatui.rs).

## Install

Needs a Rust toolchain.

```
git clone https://github.com/Nitant2727/Ratype.git
cd Ratype
cargo install --path .
```

Or build it and run the binary from `target/release/`:

```
cargo build --release
```

## Use

```
ratype              word drill built around your weak keys
ratype notes.txt    practise on your own text or code
some-command | ratype -    practise on text piped in
ratype -i           run in five rows under the prompt, not fullscreen
ratype stats        print your speed, weakest keys and weakest pairs
```

`-i` works with a file or `-` as well.

| Key | While typing | On the results |
|---|---|---|
| `Tab` | next text | next text |
| `Ctrl+R` | restart this text | restart this text |
| `r` | | retry this text |
| `Enter` | | next text |
| `Esc`, `Ctrl+C` | quit | quit |

Only finished tests are saved. Leaving a test with `Tab` or `Esc` records nothing.

## What the numbers mean

- **wpm** is net speed: correct characters in the final text, divided by 5, per minute. Typing garbage of the right length scores 0.
- **raw** counts every character in the final text, right or wrong.
- **accuracy** counts every key you pressed. A mistake you went back and fixed still counts as a miss.

## How the training works

Each finished test adds its keystrokes to a history file. From that history ratype keeps, for every key and every pair of consecutive keys, how long you take to hit it and how often you miss it. Recent typing counts more than old typing, so improvement shows up.

- A key or pair is ranked once it has been tried 8 times.
- Its weakness is its time, raised by its miss rate.
- A word drill focuses on up to three keys and three pairs that are at least 25% worse than your typical key or pair. A pair is only picked when it is slower than its second key already explains, so `th` shows up when the combination is the problem, not just because `h` is slow.
- Until every letter has been tried 8 times, each drill also includes the letter you have typed least.
- About 60% of the words in a drill are picked because they contain a focus item. The rest are random common words.

The header shows what the current drill trains. The results show your weakest keys and pairs, how each moved since before the test, and what the next drill will train.

`ratype stats` also prints a repeatability figure once you have 10 tests: how many of your 5 weakest keys are the same in two halves of your history, next to what chance would give. If it stays near chance, the ranking is noise for you.

## Your own text

Lines are typed as lines: press `Enter` where the text shows `↵`. Indentation, blank lines and characters that are not plain ASCII are dropped, and long lines are split. A file is worked through in passages of about 200 characters, and `Tab` moves to the next one.

## Data

History is one JSON line per test in:

| System | Path |
|---|---|
| Windows | `%APPDATA%\ratype\history.jsonl` |
| Linux | `~/.local/share/ratype/history.jsonl` (or `$XDG_DATA_HOME`) |
| macOS | `~/Library/Application Support/ratype/history.jsonl` |

Set `RATYPE_DATA_DIR` to keep it somewhere else. Nothing leaves your machine.

## Status

Tested on Windows 11 in Windows Terminal. It uses no platform-specific code, but it has not been run on Linux or macOS yet.
