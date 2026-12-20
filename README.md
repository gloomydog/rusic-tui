# rusic-tui

A small, keyboard-driven MP3 player for the terminal, written in Rust.

![rusic-tui playing a track](docs/screenshot.png)

## Features

- Scans a folder recursively for `.mp3` files
- Incremental search by file name and artist
- Shuffle and repeat (off / all / one)
- Edit the ID3 artist tag, rename files, and move files to the trash without leaving the player
- Handles Japanese and other full-width text in the list and input fields
- Remembers the last folder you opened
- Low memory use: cover art is skipped while scanning, and only visible rows are rendered

## Requirements

- Linux (the only platform it is developed on)
- A recent stable Rust toolchain
- ALSA development files and `pkg-config` to build:
  - Arch: `alsa-lib pkgconf`
  - Debian / Ubuntu: `libasound2-dev pkg-config`
  - Fedora: `alsa-lib-devel pkgconf-pkg-config`

## Installation

```sh
cargo install --locked --git https://github.com/gloomydog/rusic-tui
```

Or from a local clone:

```sh
git clone https://github.com/gloomydog/rusic-tui
cd rusic-tui
cargo install --locked --path .
```

## Usage

```sh
rusic-tui [OPTIONS] [FOLDER]
```

| Option | Description |
| --- | --- |
| `-v`, `--volume <0-100>` | Initial volume (default: 70) |
| `-h`, `--help` | Show help |

Without `FOLDER`, it opens the folder last chosen with the `o` key, then `~/Musics`, then `~/Music`.

## Keys

### Playback

| Key | Action |
| --- | --- |
| `Enter` | Play the selected track |
| `Space` | Pause / resume |
| `n` / `p` | Next / previous track |
| `←` / `→` or `h` / `l` | Seek 5 seconds |
| `H` / `L` | Seek 30 seconds |
| `+` / `-` | Volume up / down |
| `s` | Toggle shuffle |
| `r` | Cycle repeat mode |

### Navigation

| Key | Action |
| --- | --- |
| `↑` / `↓` or `k` / `j` | Move up / down |
| `PageUp` / `PageDown` or `Ctrl+u` / `Ctrl+d` | Move 10 rows |
| `g` / `G` or `Home` / `End` | Jump to the top / bottom |
| `c` | Jump to the current track |
| `/` | Search; space-separated words must all match |
| `Esc` | Clear the search |
| `o` | Open another folder |
| `q` or `Ctrl+c` | Quit |

While searching, `Enter` plays the selected match.

### Files

| Key | Action |
| --- | --- |
| `a` | Set the artist tag (leave empty to remove it) |
| `e` | Rename the file |
| `d` / `Delete` | Move the file to the trash (asks first) |

In the text prompts, `Enter` confirms and `Esc` cancels.
To confirm a deletion, press `y`; any other key cancels.

## Configuration

There is no configuration file. The last opened folder is stored in
`$XDG_CONFIG_HOME/rusic-tui/folder` (usually `~/.config/rusic-tui/folder`).

## Development

```sh
cargo run --release -- ~/Music
cargo test
```

## License

[MIT](LICENSE)
