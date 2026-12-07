# ratype

A typing trainer for the terminal. It records every keystroke, works out which keys and letter pairs you are weakest at, and builds the next test out of them.

Written in Rust with [ratatui](https://ratatui.rs).

## Install

Linux, macOS and Git Bash on Windows:

```
curl -fsSL https://raw.githubusercontent.com/Nitant2727/Ratype/main/install.sh | sh
```

This installs `ratype` to `~/.local/bin` and tells you if that folder is not on your `PATH`.

PowerShell on Windows:

```
irm https://raw.githubusercontent.com/Nitant2727/Ratype/main/install.ps1 | iex
```

This installs `ratype.exe` to `%LOCALAPPDATA%\Programs\ratype` and adds that folder to your user `PATH`. Open a new terminal afterwards.

Both scripts download the binary for your system from the latest release, check its SHA-256 against the checksum published next to it, and install nothing if they differ. Two environment variables change what they do:

- `RATYPE_INSTALL_DIR` installs somewhere else. The PowerShell script then leaves your `PATH` alone.
- `RATYPE_BASE_URL` downloads from another place than the latest GitHub release.

To read the script before running it:

```
curl -fsSL https://raw.githubusercontent.com/Nitant2727/Ratype/main/install.sh -o install.sh
less install.sh
sh install.sh
```

```
irm https://raw.githubusercontent.com/Nitant2727/Ratype/main/install.ps1 -OutFile install.ps1
notepad install.ps1
powershell -ExecutionPolicy Bypass -File install.ps1
```

Prebuilt binaries exist for Linux (x86_64, arm64), macOS (Apple silicon, Intel) and Windows (x86_64).

### From source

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
ratype              word tests: drills built around your weak keys, and benchmarks
ratype notes.txt    practise on your own text or code, line by line
some-command | ratype -    practise on text piped in
ratype --from src   drills made of short pieces of your own code
ratype keys vim     drill Neovim key bindings
ratype keys emacs   drill Emacs key bindings
ratype -i           run in five rows under the prompt, not fullscreen
ratype stats        print your speed, weakest keys and what is worth fixing first
```

`-i` works with every mode.

| Key | While typing | On the results |
|---|---|---|
| `Tab` | next text | next text |
| `Ctrl+R` | restart this text | restart this text |
| `r` | | retry this text |
| `Enter` | | next text |
| `Esc`, `Ctrl+C` | quit | quit |

Only finished tests are saved. Leaving a test with `Tab` or `Esc` records nothing.

## Visuals

Fullscreen mode draws two things from your own keystrokes, in braille dots:

- **While you type**, every finished word grows a stalk under the text. Fast words grow tall, clean words flower, and a word with a miss comes up short and bent, even if you fixed it.
- **On the results**, the finished test is drawn as a six-fold figure above the numbers. Time runs outward from the centre, a slow key pushes the line outward and dims it, and misses are marked in red. No two tests give the same figure.

Both need room. The meadow shows when four rows are free under the text, and the figure when the terminal is at least 17 rows tall. `-i` shows neither. Colours are 24-bit in Windows Terminal and in terminals that set `COLORTERM`; elsewhere they fall back to the terminal's own sixteen colours.

## What the numbers mean

- **wpm** is net speed: correct characters in the final text, divided by 5, per minute. Typing garbage of the right length scores 0.
- **accuracy** counts every key you pressed. A mistake you went back and fixed still counts as a miss.
- **rollover** is the share of keys you pressed before the previous key was released. In a study of 168,000 typists the fastest did this on 40 to 70% of keystrokes. It needs a terminal that reports key releases: Windows terminals do; on Linux and macOS it is not switched on yet.

## Benchmarks

Drills are loaded with your weak keys, so your speed on them says little. Every fourth word test is a **benchmark** instead: plain random words, marked `benchmark` in the header. The first test you ever take is one. Only benchmarks are compared over time, on the results (`▲2` against your last five) and in `ratype stats`. Retrying a text never counts as a benchmark.

## How the training works

Each finished test adds its keystrokes to a history file. From that history ratype keeps, for every key and every pair of consecutive keys, how long you take to hit it and how often you miss it. Recent typing counts more than old typing, so improvement shows up.

- A key or pair is ranked once it has been tried 8 times.
- Its weakness is its time, raised by its miss rate.
- A word drill focuses on up to three keys and three pairs that are at least 25% worse than your typical key or pair. A pair is only picked when it is slower than its second key already explains, so `th` shows up when the combination is the problem, not just because `h` is slow.
- Among those, the ones that would buy the most speed come first: how slow a key is, times how often it comes up. A slightly slow `e` outranks a very slow `q`. The results show what the next drill is worth (`+3.1 wpm`), and `ratype stats` lists what is worth fixing first.
- Until every letter has been tried 8 times, each drill also includes the letter you have typed least.
- About 60% of the words in a drill are picked because they contain a focus item. The rest are random common words.

The header shows what the current drill trains. The results show your weakest keys and pairs, how each moved since before the test, and what the next drill will train.

`ratype stats` also prints a repeatability figure once you have 10 tests: how many of your 5 weakest keys are the same in two halves of your history, next to what chance would give. If it stays near chance, the ranking is noise for you.

## Does the training work?

A key picked for being slow tends to look faster the next time it is measured, drilled or not. So ratype tests itself. When two weak keys stand out, one is drilled and the other is held back as a **control** for a block of 40 word tests, chosen at random. The header shows both (`training e · a   control t · o`). After a block, `ratype stats` compares how much each side improved:

```
do drills work?
  yes: drilled keys got 100 ms faster, held-back keys got 20 ms faster, over 8 pairs (difference 81 ± 0 ms)
```

It says `too early`, `not enough pairs to say`, `no clear difference` or `no, they hurt` when that is what the numbers show. Held-back keys are released at the end of the block.

## Your own text

Lines are typed as lines: press `Enter` where the text shows `↵`. Indentation, blank lines and characters that are not plain ASCII are dropped, and long lines are split. A file is worked through in passages of about 200 characters, and `Tab` moves to the next one.

## Drills from your code

`ratype --from PATH` reads the code in a folder or file and builds drills from short pieces of it (`is_started(&self)`, `Vec<String>`, `=> {`), picked for your weak keys, symbols included. Inside a git repository only tracked files are read, so ignored files such as `.env` stay out. Elsewhere, hidden files and `target` and `node_modules` folders are skipped. Long runs of letters and digits that look like keys or hashes are never shown.

## Key bindings

`ratype keys vim` and `ratype keys emacs` drill editor bindings. You see what a binding does and press it:

```
ratype  vim keys   learned 12 of 90                          4/15

delete inner word
di
```

- A binding you have never met is shown the first time.
- A miss shows the answer, and it has to be pressed before the drill moves on.
- Bindings you are slow or wrong on come back more often. New ones are added as earlier ones are learned: right three times in a row, and fast enough.
- A round is 15 prompts. `Ctrl+Q` quits, because `Esc`, `Tab` and `Ctrl+C` are bindings here.
- The Neovim list (90 bindings) follows Neovim's own help index. The Emacs list (83) follows the GNU Emacs Reference Card.
- Your terminal keeps some chords for itself. Windows Terminal uses `Ctrl+V` and `Alt+Enter` by default, so cards with those time out unless you unbind them there.

## Data

History is one JSON line per test in:

| System | Path |
|---|---|
| Windows | `%APPDATA%\ratype\history.jsonl` |
| Linux | `~/.local/share/ratype/history.jsonl` (or `$XDG_DATA_HOME`) |
| macOS | `~/Library/Application Support/ratype/history.jsonl` |

Key-drill rounds are kept next to it in `keys.jsonl`. Set `RATYPE_DATA_DIR` to keep both somewhere else. Nothing leaves your machine.

## Status

Tested on Windows 11 in Windows Terminal. It uses no platform-specific code, but it has not been run on Linux or macOS yet. Rollover is measured on Windows only for now.
