# Recorder

A keyboard-first audio recorder for Omarchy: one window, one job, in Rust and GTK4.

![Recorder](docs/screenshot.png)

It records from any input device to a mono 16-bit WAV under `~/Music/Recordings`,
plays the recordings back in the window, follows the Omarchy theme and language
live, and keeps working from the keyboard alone.

## Install

You need Rust, GTK4 and ALSA (all part of a normal Omarchy install):

```sh
make install          # binary, desktop entry and icon into ~/.local
```

Then launch **Recorder** from the app launcher (`Super + Space`), or run
`recorder` from a terminal.

To remove it again: `make uninstall`.

## Use

Press `Space` and talk. Press `Space` again to stop; the file is saved and shows
up in the list. `P` pauses and resumes while recording.

| Key      | Action                                  |
| -------- | --------------------------------------- |
| `Space`  | Start or stop recording                 |
| `P`      | Pause or resume recording               |
| `Enter`  | Play or stop the selected recording     |
| `Delete` | Delete the selected recording           |
| `O`      | Open the recordings folder              |
| `?`      | Show every shortcut                     |
| `Esc`    | Close the help or a dialog              |
| `Q`      | Quit                                    |

Quitting while recording stops and saves the recording first, so nothing is
lost.

## Where things go

- Recordings: `~/Music/Recordings` (the XDG music folder), one `.wav` per take.
- While recording, audio is streamed to `….wav.part`; it is renamed to `.wav`
  when the recording stops, so an interrupted take is never listed as complete.

## Commands

The GUI is the default. These work without a display, for agents and scripts:

```sh
recorder list --json   # every recording, with path, duration and size
recorder dir           # the recordings folder
recorder --help
```

## Development

```sh
bin/build   # cargo build
bin/test    # cargo test: parsing, WAV I/O, resampling, catalogs
```

The recording smoke test needs a microphone and is ignored by default:

```sh
cargo test records_from_the_microphone -- --ignored
```

For screenshots, `RECORDER_LOOK_KEYS` presses keys after the window opens, so
`omarchy agent look app -- env RECORDER_LOOK_KEYS=question ./target/debug/recorder`
captures the help sheet. It is a development aid only.

Translations live in `src/i18n/<code>.json`; English is the reference catalog.
The theme palette is read from `~/.local/state/omarchy/current/theme/colors.toml`,
the font size from `~/.config/omarchy/shell.toml`, and the language from
`~/.config/omarchy/language`, all watched live.

## License

MIT.
