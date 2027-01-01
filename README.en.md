# gg

[English](README.en.md) | [简体中文](README.md)

> Let your man pages grow with you

`gg` is a personal command-notes lookup tool, like `man`.

Store your Linux command notes as Markdown files in a local directory and render
them right in the terminal with `gg <command>`. When a note is missing, you can
have an AI generate one and save it for you.

![gg demo](docs/assets/demo.gif)

## Features

| Feature | Description |
|---|---|
| **Lookup** | `gg <command>` reads and renders the matching note |
| **List / Search** | `gg list` lists all notes; `gg search <word>` searches by filename, `-c` by content |
| **Terminal rendering** | Built-in renderer: headings, lists, tables, syntax highlighting, CJK-aware line wrapping — no external programs |
| **Browser rendering** | `-b` opens a styled page: manual-style layout, syntax highlighting, light/dark adaptive |
| **Edit / Remove** | `-e` opens the note in your editor; `gg rm <command>` deletes (with confirmation) |
| **AI generation** | Generates notes on miss; supports claude / codex / gemini or a custom command, and can be disabled |
| **Similar suggestions** | Suggests similarly spelled command names on miss |
| **Bilingual UI** | `--lang zh\|en` localizes help text and all messages |

More documentation (in Chinese):

- [Configuration & AI fallback](docs/configuration.md)
- [CLI reference](docs/cli.md) (options, exit codes, caveats)
- [Release process](docs/release.md)

## Installation

### From crates.io (recommended)

```bash
cargo install gg-note
```

The package is `gg-note`; the installed binary is `gg`.

### From source

```bash
# Install to your system (recommended)
cargo install --path . --force

# Or just build the release binary
cargo build --release      # target/release/gg
```

## Quick start

```bash
# 1) Create the notes directory
mkdir -p ~/.config/gg/notes

# 2) Write a note: the filename is the command name
cat > ~/.config/gg/notes/ls.md <<'EOF'
`ls`: list directory contents and file attributes.

- `-a`, `--all`: show all files, including hidden ones
- `-l`: use a long listing format
EOF

# 3) Look it up
gg ls
```

`ls.md` in the notes directory corresponds to `gg ls`.

## Common commands

```bash
gg ls                    # Look up the note for ls
gg list                  # List all notes (multi-column in a terminal)
gg search grep           # Search by filename
gg search -c recursive   # Search by content, output as `file:line: content`
gg -b ls                 # Open in the browser
gg -e ls                 # Open in your editor
gg rm ls                 # Remove (defaults to no; Enter = keep)
gg rm ls grep            # Remove multiple at once
gg show rm               # Explicit lookup (for names taken by subcommands)
```

## License

MIT, see [LICENSE](LICENSE).
