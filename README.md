# Pixamp

A retro pixel-style controller and visualizer for the music playing on your
desktop. Pixamp is an ordinary Wayland window: move it, resize it, fullscreen
it on the monitor you want. It controls whatever MPRIS player is running
(Spotify in Chrome included), visualises the sound of your default output,
follows the Omarchy theme and language live, and answers to touch and mouse
alike.

![Pixamp on a 32:9 monitor](tests/golden/wide-playing.png)

## What it shows

- **Record**: a pixel vinyl whose label is the album cover, spinning while the
  Player plays.
- **Track info**: title, artists and album in Mali (Thai and Latin), with a
  marquee for long titles.
- **HP bar**: progress through the track; drag it to seek.
- **XP bar**: today's Listening Time; one Level per 30 minutes of playback.
- **Transport**: previous, play/pause, next, plus shuffle and repeat when the
  Player offers them.
- **Visualizer**: 48 log-spaced bars of the default output's sound, with
  falling peak caps.
- **Clock and Status**: local time and date (plus extra time zones if you
  configure them), battery, CPU, memory and temperature.

## Build, test, install

```sh
bin/build          # release build
bin/test           # cargo test, clippy -D warnings, fmt --check
bin/install        # ~/.local/bin/pixamp, launcher entry and icon
```

Needs a Wayland compositor with `xdg_shell`, `wp_viewporter` and (for
fractional scales) `wp_fractional_scale_v1`, PipeWire, and Rust 1.100 or newer.
No other setup: no udev rules, no compositor config.

To start it with your session:

```sh
install -Dm644 packaging/pixamp.service ~/.config/systemd/user/pixamp.service
systemctl --user enable --now pixamp.service
```

The unit restarts Pixamp if it crashes and stops with your session.

## Run

```sh
pixamp                          # window, default config
pixamp --monitor "XENEON EDGE"  # open fullscreen on that output, if present
pixamp --config other.toml
pixamp --version | --help
```

## Configuration

`~/.config/pixamp/config.toml`; every key has a default, so the file is
optional. An unreadable file is reported on the Canvas, not ignored.

```toml
monitor = "XENEON EDGE"          # output description substring for the fullscreen hint

[player]
priority = ["spotify", "spotifyd", "spotify_player", "ncspot", "chrom"]

[status]
battery = true
cpu = true
memory = true
temperature = true

[clock]
zones = ["Asia/Bangkok"]         # extra clocks, IANA names

[idle]
dim_minutes = 5                  # paused and untouched, the Canvas dims
```

State lives in `~/.local/state/pixamp/` (Listening Time per monitor) and
`~/.cache/pixamp/art/` (album covers).

## Behaviour worth knowing

- The Player is chosen from the MPRIS names on the session bus by `priority`;
  through Chrome, that is whatever tab Chrome considers its active media
  session.
- Chrome's MPRIS has no shuffle, repeat or volume, so those controls appear
  only with players that expose them. There is no volume control at all.
- Position is extrapolated between `Position` reads (after each command, on
  `Seeked`, every 30 s while playing, and after a gap longer than 2 s).
- The theme is re-read within about 100 ms of an Omarchy theme switch; the
  Palette is completed with synthesized steps so every theme stays legible.
- The window's buffer is always physical pixels, mapped 1:1 through the
  viewporter, so the pixel grid stays crisp at any monitor scale.

## Development

```sh
omarchy agent look app --theme catppuccin-latte -- ./target/debug/pixamp
PIXAMP_UPDATE_GOLDEN=1 cargo test --test golden   # after an intended visual change
cargo test
```

The look harness renders the Canvas offscreen to a PNG (fixtures, no
compositor, no audio); `tests/golden/` holds the reference images.

Design decisions live in `docs/adr/`, terms in `GLOSSARY.md`.

## License

MIT. Bundled font: Mali (Cadson Demak), SIL Open Font License 1.1.
