# Pixamp

A retro pixel-style Spotify controller and visualizer. Pixamp is an ordinary
Wayland window: move it, resize it, fullscreen it on the monitor you want.
It controls Spotify playback through its own Spotify Connect device named
Pixamp, browses and edits your Spotify library, playlists and queue through
the Spotify Web API, visualises the sound of your default output, follows
the Omarchy theme and language live, and answers to touch and mouse alike.

![Pixamp on a 32:9 monitor](tests/golden/wide-playing.png)

## What it shows

- **Record**: a pixel vinyl whose label is square uncropped Album Art in its
  original colours, with grooves spinning while the Player plays and the
  artwork itself kept static.
- **Track info**: title, artists and album in Mali (Thai and Latin), with a
  marquee for long titles.
- **HP bar**: progress through the track; drag it to seek when the session
  advertises seek.
- **XP bar**: today's Listening Time; one Level per 30 minutes of playback.
- **Transport**: previous, play/pause, next, shuffle and repeat, shown only
  for actions the Spotify session advertises.
- **Browse Screen**: Search, Library and Queue tabs with paged results, track,
  album, artist and playlist pages, Save/Remove library actions, playlist
  creation/editing/items, and Add to queue.
- **Spotify attribution**: the official Spotify logo in a dedicated slot,
  with an OPEN SPOTIFY link-back when Spotify is installed, or GET SPOTIFY FREE
  otherwise.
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
fractional scales) `wp_fractional_scale_v1`, PipeWire, `wl-clipboard` for
Setup's PASTE and COPY (part of Omarchy), Rust 1.100 or newer, and Spotify
Soloist for Spotify playback. No udev rules or compositor config.

To start it with your session:

```sh
install -Dm644 packaging/pixamp.service ~/.config/systemd/user/pixamp.service
systemctl --user enable --now pixamp.service
```

The unit restarts Pixamp if it crashes and stops with your session.

## Spotify setup

Pixamp playback needs Spotify's official Soloist binary and a Spotify Premium
account. Pixamp uses `[spotify] soloist_bin` or `soloist` on `PATH` when present;
otherwise, with `[spotify] auto_download = true` (the default), it downloads the
official Soloist archive for the host operating system and architecture from
Spotify's CDN into Pixamp's owner-only state directory. Pixamp never bundles or
redistributes Soloist archives or binaries.

The first start walks through Setup on the Canvas, by touch:

1. **Spotify App**: open the Spotify Developer Dashboard, create a
   Personal-tier app for your own use, register the redirect URI Pixamp shows
   (`http://127.0.0.1:8000/pixamp/callback`; with PKCE, Spotify accepts any
   port on a loopback address) and copy the app's Client ID. No client secret
   is needed.
2. **Client ID**: paste the Client ID. PASTE reads the clipboard through
   `wl-paste` and COPY URI writes it through `wl-copy`; the touch keyboard
   types as well.
3. **Sign In**: Spotify opens in your browser.
4. **Soloist API Key**: with a Premium account, generate a key at
   `https://developer.spotify.com/dashboard/soloist` and paste it. SKIP keeps
   Browse, Library and Search working without playback.
5. **Pairing**: on a Spotify app on the same network, select Pixamp's Spotify
   app and pair Pixamp. The Spotify app reaches the Spotify Device over HTTP
   on Soloist's port, which is random on every start, so a firewall on the
   Pixamp host must pass inbound TCP from the LAN. Discovery alone is not
   enough: mDNS passes most default firewall rules while the connection to the
   device is dropped, and the device never appears. With ufw:

   ```sh
   sudo ufw allow in on <interface> proto tcp from <LAN subnet> to any port 32768:60999
   ```

   `32768:60999` is Linux's default ephemeral port range, where Soloist's port
   falls. Dropped connections show in the kernel log as `[UFW BLOCK]` lines
   with `DPT=` set to Soloist's port.

Setup asks only for what is missing. The Client ID lives in
`~/.local/state/pixamp/spotify/` beside the account token and outlives logout;
a non-empty `[spotify] client_id` overrides it and skips the first two steps.
Signing in to your Account and pairing the Spotify Device are separate, and
logout clears the Soloist API key with Soloist's data, so Setup runs again from
Sign In at the next sign-in.

Soloist dashboard and downloads:
`https://developer.spotify.com/dashboard/soloist` and
`https://developer.spotify.com/personal/documentation/soloist/reference/downloads-and-updates`.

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

State lives in `~/.local/state/pixamp/` (Listening Time per monitor, the Client
ID entered on the Canvas, and owner-only Spotify credentials/device identity)
and `~/.cache/pixamp/art/` (bounded album-art cache). Soloist's Pixamp-owned
data and cache live under `~/.local/state/pixamp/soloist/` and
`~/.cache/pixamp/soloist/`. Logout clears Pixamp's Spotify credentials,
Soloist's data and cache with the Soloist API key in it, Web API in-memory
caches and Album Art cache.

## Behaviour worth knowing

- Pixamp serves its own MPRIS service, `org.mpris.MediaPlayer2.pixamp`, when
  your Account is signed in and the Spotify session is paired (or idle and
  paired); Spotify apps can drive Pixamp's Spotify Device and Pixamp mirrors
  playback state and advertised actions. MPRIS is withdrawn on logout or when
  playback is unavailable.
- If playback is unavailable (not paired, Soloist exit/bind failure, expired
  build, owner conflict), a signed-in Account still keeps Browse/Library/Search
  through the Web API; the Canvas shows an Idle Screen Notice with PAIR and
  API KEY touch actions. API KEY opens the Soloist API Key step to replace
  the key. Soloist exit 10 shows the downloads link.
- Only one Playback Owner runs Soloist on a host. Other Pixamp instances on
  `[spotify] playback = false` stay on the Idle Screen without a second Connect
  session.
- Transport, seek, shuffle and repeat controls are shown only for actions the
  current Spotify session advertises. The HP bar seeks by absolute position.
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
