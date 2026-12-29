# Pixamp

[![Test](https://github.com/pguyson/pixamp/actions/workflows/test.yml/badge.svg)](https://github.com/pguyson/pixamp/actions/workflows/test.yml)

A retro pixel-style Spotify controller and visualizer. Pixamp is an ordinary
Wayland window: move it, resize it, fullscreen it on the monitor you want.
It receives Spotify Connect playback through its own Spotify Connect device
named **Pixamp** (powered by Spotify Soloist), visualises the sound of your
default output, follows the Omarchy theme and language live, and answers to
touch and mouse alike.

Use your Spotify app or the Spotify Web Player (`open.spotify.com` — including
on `aarch64`) to search, browse your library, and manage your queue, then
select **Pixamp** as the playback device.

![Pixamp on a 32:9 monitor](tests/golden/wide-playing.png)

## What it shows

- **Record**: a pixel vinyl (plus tape, LaserDisc and CD styles) whose label is
  square uncropped Album Art in its original colours, with grooves spinning
  while the Player plays and the artwork itself kept static.
- **Track info**: title, artists and album in Mali (Thai and Latin), with a
  marquee for long titles.
- **HP Bar**: progress through the track; drag it to seek when the session
  advertises seek.
- **XP Bar**: today's Listening Time; one Level per 30 minutes of playback.
- **Transport**: previous, play/pause, next, shuffle and repeat, shown only
  for actions the Spotify session advertises.
- **Spotify Attribution**: the official Spotify logo in a dedicated tray,
  with `RESET` and an `OPEN SPOTIFY` Link Back when Spotify is installed (or
  `GET SPOTIFY FREE` otherwise).
- **Visualizer**: 48 log-spaced bars of the default output's sound, with
  falling peak caps and mirror reflection.
- **Clock and Status**: local time and date (plus extra time zones if you
  configure them), battery, CPU, memory and temperature.

## Quick start

### Prerequisites

- **Compositor**: Wayland with `xdg_shell`, `wp_viewporter` and (for fractional
  scales) `wp_fractional_scale_v1` (e.g. Hyprland on Omarchy). No udev rules or
  compositor config required.
- **Runtime**: PipeWire, `wl-clipboard` (for Setup's `PASTE`), `xdg-utils`
  (`xdg-open`, to open links during Setup or Link Back), and a Vulkan or OpenGL
  ES graphics driver. All of these ship with Omarchy.
- **Build**: Rust `1.100` or newer (run `rustup update stable` if needed),
  `clang` (needed by `pipewire-sys` / `bindgen`), `pkgconf`, `libpipewire` and
  `freetype2`.

On Arch / Omarchy:

```sh
sudo pacman -S --needed clang pkgconf libpipewire freetype2 wl-clipboard xdg-utils
```

### Install and launch

> On Omarchy, install the package from the Omarchy package repository instead:
>
> ```sh
> omarchy-pkg-add pixamp
> ```
>
> It installs the binary, launcher entry, icon and the `pixamp.service` systemd user unit. To build from source:

```sh
git clone https://github.com/pguyson/pixamp.git
cd pixamp
bin/install        # builds release binary; installs ~/.local/bin/pixamp, launcher entry and icon
```

Ensure `~/.local/bin` is on your `PATH` (in both your shell and graphical
session) so `pixamp` and the desktop launcher entry can start it. You can also
pass a custom prefix, e.g. `bin/install "$HOME/.local"`.

Launch Pixamp from your app launcher or terminal:

```sh
pixamp
```

### Start automatically with your session (optional)

A package install already ships the unit, so enabling it is enough:

```sh
systemctl --user enable --now pixamp.service
```

A source install copies the unit first:

```sh
install -Dm644 packaging/pixamp.service ~/.config/systemd/user/pixamp.service
systemctl --user enable --now pixamp.service
```

The unit restarts Pixamp if it crashes and stops with your session. If you
installed to a custom prefix, update `ExecStart` in
`~/.config/systemd/user/pixamp.service` to match.

## Spotify Setup

**Before you start** (takes about 2 minutes):

- A **Spotify Premium** account (required for Soloist playback).
- A Spotify app on another device (or this host) or the Spotify Web Player
  (`open.spotify.com`) on the **same LAN** for Pairing.

Pixamp playback uses Spotify's official Soloist binary. Pixamp uses
`[spotify] soloist_bin` or `soloist` on `PATH` when present; otherwise, with
`[spotify] auto_download = true` (the default), it downloads the official
Soloist archive for your OS and architecture (including `linux/aarch64` and
`linux/x86_64`) from Spotify's CDN into Pixamp's owner-only state directory.
Pixamp never bundles or redistributes Soloist archives or binaries.

> **Input note:** Pixamp is touch- and pointer-driven and does not read
> physical keyboard input. On the Setup Screen, use `PASTE` or the on-screen
> keyboard.

The first start walks through two Setup Steps on the Canvas:

1. **Soloist API Key**: tap `OPEN DASHBOARD` to open
   `https://developer.spotify.com/dashboard/soloist`, generate a key, return to
   Pixamp, tap `PASTE` and tap `NEXT`. Tapping `SKIP` goes to the Idle Screen.
2. **Pairing**: open the Spotify app (or `open.spotify.com`) on a phone or
   computer on the same LAN, open the **Devices** (Spotify Connect) picker, and
   select **Pixamp** to pair the Spotify Device.

   **Firewall note (if Pixamp never appears in Devices):** the Spotify app
   connects to the Spotify Device over HTTP on Soloist's port, which is random
   on every start. mDNS discovery usually passes default firewalls while the
   connection itself is dropped, so the device never appears. Allow inbound LAN
   TCP to Linux's default ephemeral port range (`32768:60999`).

   Find your network interface and LAN subnet:

   ```sh
   ip -br -4 addr
   ```

   Then add the `ufw` rule (replace `wlan0` and `192.168.1.0/24` with your
   interface and subnet):

   ```sh
   sudo ufw allow in on wlan0 proto tcp from 192.168.1.0/24 to any port 32768:60999
   ```

   Dropped connections show in the kernel log (`journalctl -k | grep "UFW BLOCK"`)
   with `DPT=` set to Soloist's port.

No Spotify Developer Dashboard app, Client ID, or browser OAuth login is needed.

Soloist dashboard and downloads:
`https://developer.spotify.com/dashboard/soloist` and
`https://developer.spotify.com/personal/documentation/soloist/reference/downloads-and-updates`.

## Run

### Command line

```sh
pixamp                          # window (or fullscreen on configured Host Monitor)
pixamp --monitor "XENEON EDGE"  # open fullscreen on that output, if present
pixamp --config other.toml
pixamp --version | --help
```

### Choosing your Host Monitor

By default Pixamp looks for a monitor whose description contains `XENEON EDGE`
and asks to open fullscreen on it; if no monitor matches, it opens as an
ordinary window.

To target a different monitor on Hyprland, inspect your monitor descriptions:

```sh
hyprctl monitors | grep -E "^Monitor|description:"
```

Pick a unique substring from `description:` and pass it with `--monitor` or set
`monitor = "..."` in `~/.config/pixamp/config.toml`.

### Controls on the Canvas

- **Playback**: tap `Transport` controls, drag the `HP Bar` to seek, and tap
  `VNL` / `TAPE` / `LD` / `CD` (or the Record) to switch media visuals.
- **Attribution tray**: tap `RESET` to stop Soloist, clear Soloist data/cache
  (including the saved API key) and the Album Art cache, and return to Setup;
  tap `OPEN SPOTIFY` / `GET SPOTIFY FREE` to open the current track in Spotify.
- **Idle Screen**: when playback is unpaired or unavailable, tap `PAIR DEVICE`
  to retry Pairing or `API KEY` to replace the Soloist API key (`DOWNLOADS`
  opens the Soloist downloads page if a custom binary has expired).
- **Dimmed**: after `idle.dim_minutes` paused and untouched, the Canvas dims to
  20% brightness; any touch, command or track change wakes it.

## Configuration

`~/.config/pixamp/config.toml`; every key has a default, so the file is
optional. An unreadable file is reported on the Canvas, not ignored. Legacy
keys such as `[spotify] client_id` are safely ignored.

```toml
monitor = "XENEON EDGE"          # output description substring for the fullscreen hint

[spotify]
playback = true                  # false keeps Pixamp on the Idle Screen
bitrate = "high"                 # high or normal
# soloist_bin = "soloist"        # optional override; otherwise PATH then downloaded Soloist
auto_download = true            # download official Soloist if configured/PATH binary is absent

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

State lives in `~/.local/state/pixamp/` (Listening Time per Host Monitor,
device identity, owner lock, and the saved-key marker) and
`~/.cache/pixamp/art/` (bounded Album Art cache). Soloist's Pixamp-owned data
and cache live under `~/.local/state/pixamp/soloist/` and
`~/.cache/pixamp/soloist/`.

## Troubleshooting

- **Build fails on `pipewire-sys` or `freetype-sys`**: install `clang`,
  `pkgconf`, `libpipewire` and `freetype2`, and check `rustc --version` is
  `1.100` or newer.
- **App launcher does nothing or `pixamp: command not found`**: make sure
  `~/.local/bin` is in `PATH` for both your shell and desktop session.
- **`PASTE` does not work**: verify `wl-clipboard` (`wl-paste`) is installed
  and that plain text is on the clipboard.
- **`OPEN DASHBOARD` or `GET SPOTIFY FREE` does not open a browser**: verify
  `xdg-utils` (`xdg-open`) is installed and a default web browser is configured.
- **Physical keyboard does not type in Setup**: expected — Pixamp uses
  touch/pointer input only; use `PASTE` or the on-screen keyboard.
- **Pixamp never shows up in Spotify's Devices picker**: confirm both devices
  are on the same LAN, your account is Spotify Premium, and your firewall
  allows inbound LAN TCP on ports `32768:60999` (check
  `journalctl -k | grep "UFW BLOCK"`).

## Update and uninstall

The Omarchy package updates with the system (`pacman -Syu`) and is removed
with `omarchy-pkg-remove pixamp`.

To update from a checkout:

```sh
git pull
bin/install
systemctl --user restart pixamp.service   # if using the systemd user unit
```

To uninstall:

```sh
systemctl --user disable --now pixamp.service 2>/dev/null || true
rm -f ~/.config/systemd/user/pixamp.service \
      ~/.local/bin/pixamp \
      ~/.local/share/applications/pixamp.desktop \
      ~/.local/share/icons/hicolor/scalable/apps/pixamp.svg
```

To also remove saved configuration, Spotify state, downloaded Soloist and
caches:

```sh
rm -rf ~/.config/pixamp ~/.local/state/pixamp ~/.cache/pixamp
```

## Behaviour worth knowing

- Pixamp serves its own MPRIS service, `org.mpris.MediaPlayer2.pixamp`, while
  Spotify Soloist has a paired session; remote Spotify apps and the Spotify Web
  Player can drive Pixamp's Spotify Device and Pixamp mirrors playback state
  and advertised actions. MPRIS is withdrawn on reset or when playback is
  unavailable.
- Only one Playback Owner runs Soloist on a host. Other Pixamp instances on
  `[spotify] playback = false` stay on the Idle Screen without a second Connect
  session.
- Transport, seek, shuffle and repeat controls are shown only for actions the
  current Spotify session advertises. The HP Bar seeks by absolute position.
- Album Art is square and uncropped, keeps its original colours with only
  pixel-grid downsampling, and is never clipped into a circular label,
  rotated or overlaid; vinyl grooves spin. Logo attribution uses official RGB
  Spotify assets, full-size or icon-only by available room, with its exclusion
  zone clear of artwork, text and controls.
- The Theme is re-read within about 100 ms of an Omarchy theme switch; the
  Palette is completed with synthesized steps so every Theme stays legible.
- The window's buffer is always physical pixels, mapped 1:1 through the
  viewporter, so the pixel grid stays crisp at any monitor scale.

## Development

```sh
bin/build          # release build
bin/test           # cargo test, clippy -D warnings, fmt --check
omarchy agent look app --theme catppuccin-latte -- ./target/debug/pixamp
PIXAMP_UPDATE_GOLDEN=1 cargo test --test golden   # after an intended visual change
cargo test
```

The look harness renders the Canvas offscreen to a PNG (fixtures, no
compositor, no audio); `tests/golden/` holds the reference images.

Design decisions live in `docs/adr/`, terms in `GLOSSARY.md`.

CI runs `bin/test` in an Arch container on every push to `main` and every
pull request (`.github/workflows/test.yml`); pushing a `v<version>` tag matching
`Cargo.toml` tests again and publishes a GitHub release
(`.github/workflows/release.yml`); the `pixamp` recipe in `omacom/omarchy-pkgs`
watches those releases and updates the Omarchy package automatically.

## License

MIT. Bundled font: Mali (Cadson Demak), SIL Open Font License 1.1.
