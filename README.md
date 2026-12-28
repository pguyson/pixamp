# Pixamp

A retro pixel-style Spotify controller and visualizer. Pixamp is an ordinary
Wayland window: move it, resize it, fullscreen it on the monitor you want.
It controls Spotify playback through its own Spotify Connect device named
Pixamp, browses and edits your Spotify library, playlists and queue through
the Spotify Web API, visualises the sound of your default output, follows
the Omarchy theme and language live, and answers to touch and mouse alike.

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
- **Browse Screen**: Search, Library and Queue tabs with paged results, track,
  album, artist and playlist pages, Save/Remove library actions, playlist
  creation/editing/items, and Add to queue.
- **Spotify Attribution**: the official Spotify logo in a dedicated slot,
  with an OPEN SPOTIFY Link Back when Spotify is installed, or GET SPOTIFY FREE
  otherwise.
- **Visualizer**: 48 log-spaced bars of the default output's sound, with
  falling peak caps.
- **Clock and Status**: local time and date (plus extra time zones if you
  configure them), battery, CPU, memory and temperature.

## Quick start

### Prerequisites

- **Compositor**: Wayland with `xdg_shell`, `wp_viewporter` and (for fractional
  scales) `wp_fractional_scale_v1` (e.g. Hyprland on Omarchy). No udev rules or
  compositor config required.
- **Runtime**: PipeWire, `wl-clipboard` (for Setup's `PASTE` and `COPY URI`),
  `xdg-utils` (`xdg-open`, to open your browser during Setup), and a Vulkan or
  OpenGL ES graphics driver. All of these ship with Omarchy.
- **Build**: Rust `1.100` or newer (run `rustup update stable` if needed),
  `clang` (needed by `pipewire-sys` / `bindgen`), `pkgconf`, `libpipewire` and
  `freetype2`.

On Arch / Omarchy:

```sh
sudo pacman -S --needed clang pkgconf libpipewire freetype2 wl-clipboard xdg-utils
```

### Install and launch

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

```sh
install -Dm644 packaging/pixamp.service ~/.config/systemd/user/pixamp.service
systemctl --user enable --now pixamp.service
```

The unit restarts Pixamp if it crashes and stops with your session. If you
installed to a custom prefix, update `ExecStart` in
`~/.config/systemd/user/pixamp.service` to match.

## Spotify Setup

**Before you start** (takes about 5 minutes):

- A **Spotify Premium** Account (required for Spotify Personal-tier apps and
  Soloist playback).
- A web browser on this machine (for Spotify Developer Dashboard and OAuth).
- A Spotify app on another device (or this host) on the **same LAN** for
  Pairing.

Pixamp playback uses Spotify's official Soloist binary. Pixamp uses
`[spotify] soloist_bin` or `soloist` on `PATH` when present; otherwise, with
`[spotify] auto_download = true` (the default), it downloads the official
Soloist archive for your OS and architecture from Spotify's CDN into Pixamp's
owner-only state directory. Pixamp never bundles or redistributes Soloist
archives or binaries.

> **Input note:** Pixamp is touch- and pointer-driven and does not read
> physical keyboard input. On Setup Screens and Search, use the on-screen
> keyboard or the `PASTE` / `COPY URI` buttons.

The first start walks through Setup on the Canvas:

1. **Spotify App**: tap `OPEN DASHBOARD` (or open the Spotify Developer
   Dashboard), create a Personal-tier app for your own use, register the
   redirect URI Pixamp shows (`http://127.0.0.1:8000/pixamp/callback` — tap
   `COPY URI`; with PKCE, Spotify accepts any port on a loopback address), save
   the app, and copy its 32-character Client ID. No client secret is needed.
   Tap `NEXT`.
2. **Client ID**: tap `PASTE` (reads the clipboard through `wl-paste`) or type
   it on the on-screen keyboard, then tap `NEXT`.
3. **Sign In**: tap `SIGN IN`. Spotify opens in your browser to authorize your
   Account and redirects back to Pixamp automatically.
4. **Soloist API Key**: tap `OPEN DASHBOARD` to open
   `https://developer.spotify.com/dashboard/soloist`, generate a key, return to
   Pixamp, tap `PASTE` and tap `NEXT`. Tapping `SKIP` skips playback while
   keeping Search, Library and Browse working.
5. **Pairing**: open the Spotify app on a phone or computer on the same LAN,
   open the **Devices** (Spotify Connect) picker, and select **Pixamp** to pair
   the Spotify Device.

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

Setup asks only for what is missing. The Client ID lives in
`~/.local/state/pixamp/spotify/` beside the Account token and outlives logout;
a non-empty `[spotify] client_id` overrides it and skips the first two Setup
Steps. Signing in to your Account and Pairing the Spotify Device are separate,
and logout clears the Soloist API key with Soloist's data, so Setup runs again
from Sign In at the next sign-in.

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

- **Top bar**: tap `SEARCH`, `LIBRARY` or `QUEUE` to open the Browse Screen;
  tap `LOGOUT` to sign out of your Account.
- **Playback**: tap `Transport` controls, drag the `HP Bar` to seek, and tap
  `VNL` / `TAPE` / `LD` / `CD` (or the Record) to switch media visuals.
- **Idle Screen**: when playback is unpaired or unavailable, tap `PAIR` to
  retry Pairing or `API KEY` to replace the Soloist API key (`DOWNLOADS` opens
  the Soloist downloads page if a custom binary has expired).
- **Dimmed**: after `idle.dim_minutes` paused and untouched, the Canvas dims to
  20% brightness; any touch, command or track change wakes it.

## Configuration

`~/.config/pixamp/config.toml`; every key has a default, so the file is
optional. An unreadable file is reported on the Canvas, not ignored.

```toml
monitor = "XENEON EDGE"          # output description substring for the fullscreen hint

[spotify]
playback = true                  # false keeps Pixamp on the Idle Screen
bitrate = "high"                 # high or normal
# client_id = "your-client-id"  # optional: overrides the Client ID entered on the Canvas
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

State lives in `~/.local/state/pixamp/` (Listening Time per Host Monitor, the
Client ID entered on the Canvas, and owner-only Spotify credentials/device
identity) and `~/.cache/pixamp/art/` (bounded Album Art cache). Soloist's
Pixamp-owned data and cache live under `~/.local/state/pixamp/soloist/` and
`~/.cache/pixamp/soloist/`. Logout clears Pixamp's Spotify credentials,
Soloist's data and cache with the Soloist API key in it, Web API in-memory
caches and Album Art cache.

## Troubleshooting

- **Build fails on `pipewire-sys` or `freetype-sys`**: install `clang`,
  `pkgconf`, `libpipewire` and `freetype2`, and check `rustc --version` is
  `1.100` or newer.
- **App launcher does nothing or `pixamp: command not found`**: make sure
  `~/.local/bin` is in `PATH` for both your shell and desktop session.
- **`PASTE` or `COPY URI` does not work**: verify `wl-clipboard` (`wl-paste`
  and `wl-copy`) is installed and that plain text is on the clipboard.
- **`OPEN DASHBOARD` or `SIGN IN` does not open a browser**: verify `xdg-utils`
  (`xdg-open`) is installed and a default web browser is configured.
- **Physical keyboard does not type in Setup or Search**: expected — Pixamp
  uses touch/pointer input only; use `PASTE` or the on-screen keyboard.
- **Pixamp never shows up in Spotify's Devices picker**: confirm both devices
  are on the same LAN, your Account is Spotify Premium, and your firewall
  allows inbound LAN TCP on ports `32768:60999` (check
  `journalctl -k | grep "UFW BLOCK"`).

## Update and uninstall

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

To also remove saved configuration, Spotify credentials, downloaded Soloist and
caches:

```sh
rm -rf ~/.config/pixamp ~/.local/state/pixamp ~/.cache/pixamp
```

## Behaviour worth knowing

- Pixamp serves its own MPRIS service, `org.mpris.MediaPlayer2.pixamp`, when
  your Account is signed in and the Spotify session is paired (or idle and
  paired); Spotify apps can drive Pixamp's Spotify Device and Pixamp mirrors
  playback state and advertised actions. MPRIS is withdrawn on logout or when
  playback is unavailable.
- If playback is unavailable (not paired, Soloist exit/bind failure, expired
  build, owner conflict), a signed-in Account still keeps Browse/Library/Search
  through the Web API; the Canvas shows an Idle Screen notice with `PAIR` and
  `API KEY` touch actions. `API KEY` opens the Soloist API Key step to replace
  the key. Soloist exit 10 shows the downloads link.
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
- Browse mutations confirm destructive playlist/library removals, unfollows,
  deletes and clears. Queue is the Spotify Connect queue, paged read-only, and
  offers Add to queue for tracks without local remove/reorder/clear edits.
- Logout stops Soloist, clears Pixamp-owned Soloist data and cache, Spotify
  credentials, and Web/Album Art caches.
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

## License

MIT. Bundled font: Mali (Cadson Demak), SIL Open Font License 1.1.
