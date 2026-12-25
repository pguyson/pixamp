# Implementation Plan: Pixamp

Source spec: `GLOSSARY.md` (terms), `docs/adr/` (hard-to-reverse decisions) and the decisions below, settled in design grills with the user on 2026-12-24 (Phases 1–3) and 2026-12-25 (Phase 4).

## Overview

Pixamp is a Rust program that draws a retro pixel-style music controller and visualizer on one monitor of an Omarchy desktop (Arch + Hyprland, Wayland). It controls the desktop's MPRIS player (in practice Spotify playing in Chrome), visualises the sound of the default sink, follows the Omarchy theme and language, and is driven by the monitor's own touchscreen.

## Architecture

```
compositor thread (main)            player thread              audio thread(s)
  sctk/calloop event loop             zbus on async-io           PipeWire main loop + stream
  wgpu blit of the Canvas             name registry, MPRIS       FFT worker -> triple buffer
  evdev fd, inotify fd, timer fd      commands <- channel        spectrum -> triple buffer
  CPU Canvas raster (Fat Pixels)      events   -> channel
  text engine (harfrust + FreeType)
status thread (1 Hz) -> triple buffer
```

Every frame is drawn on the CPU into an RGBA8 Canvas at Fat Pixel resolution (0.47 mm units) and uploaded to a single wgpu texture that is blitted to the swapchain with a nearest sampler. Palette changes therefore cost nothing on the GPU side, and tests can render without a GPU.

## Decisions

| Area | Decision |
|---|---|
| Name | `pixamp` is binary, package, `.desktop`, icon and layer namespace |
| Surface | ordinary `xdg_shell` toplevel window; movable, resizable, fullscreenable (ADR-0003, supersedes ADR-0002) |
| Host Monitor | config `monitor` (description substring) is a startup fullscreen hint only; `--monitor` overrides it |
| Pixels | buffer in physical pixels via `wp_fractional_scale_v1` + `wp_viewporter`, mapped 1:1 (ADR-0004); Fat Pixel ≈ 0.47 mm from `wl_output` physical size |
| Layouts | Wide (≥ 2.4:1): three zones; Standard (1.1:1–2.4:1): album+info left, visualizer right, transport bottom; Narrow (taller): one column |
| Rendering | `smithay-client-toolkit` + `wgpu` (Vulkan, GL fallback); GPU init failure exits non-zero |
| Pacing | frame-callback driven, ≤ 60 fps animating, ≤ 1 fps idle, nothing while DPMS-off or unplugged |
| Touch | compositor-routed `wl_touch` plus `wl_pointer`; no privileged setup (ADR-0003, supersedes ADR-0001) |
| Input rules | transport fires on touch-down; HP bar seeks on release; extra fingers ignored |
| Player | ordered bus-name patterns: spotify, spotifyd, spotify_player, ncspot, chrom* |
| Controls | previous / play-pause / next + HP bar (seek); shuffle and repeat only when exposed; no volume |
| Position | extrapolated from a `Position` snapshot × `Rate`; re-read after commands, on `Seeked`, every 30 s, after a > 2 s frame gap |
| Album art | `file://` read, `https://` fetched (ureq) and cached; own 16-colour palette + 4x4 Bayer dithering |
| Visualizer | default-sink monitor ports, 48 log bands 35 Hz–16 kHz, follows default-sink changes |
| Theme | inotify on `~/.local/state/omarchy/current`; lenient parser with Omarchy's aliases and light rule; Colour Roles with synthesis |
| Fonts | Mali (OFL) only, monochrome, harfrust shaping, FreeType raster, Noto fallback for other scripts |
| Language | follows `~/.config/omarchy/language`; English and Thai; English fallback |
| Idle | dim to 20% after 5 min paused and untouched |
| State | per instance under `~/.local/state/pixamp/`, caches under `~/.cache/pixamp/` |
| Lifecycle | systemd user unit bound to `graphical-session.target`, `Restart=on-failure`; `bin/install` into `~/.local` |
| Installation | none: no udev rule, no compositor config; systemd user unit restarts on failure |
| CLI | `pixamp`, `--monitor`, `--config`, `--version`, `--help`; no socket, no subcommands (ADR-0008) |
| Setup | Five Setup Steps on the Canvas, asking only for what is missing: Spotify App, Client ID, Sign In, Soloist API Key, Pairing; never writes `config.toml` (ADR-0008) |
| Client ID | entered on the Canvas and stored in state beside `account.json`; a non-empty `[spotify] client_id` overrides it and hides the Spotify App and Client ID steps |
| Text entry | PASTE and COPY through `wl-paste` and `wl-copy` child processes, the existing touch keyboard for typing; no `wl_keyboard` |
| Redirect URI | registered as the literal `http://127.0.0.1:8000/pixamp/callback`; the callback keeps an ephemeral port |
| Soloist API key | piped to `soloist setup-api-key` from its step; logout clears it |
| Threads | no tokio |

## Task List

### Phase 1: Foundation
- [ ] T1 Crate skeleton, contracts, fonts, `Cargo.lock`: `cargo build` succeeds with stubs.
- [ ] T2 Theme parsing and watch (`theme.rs`): parser, aliases, light rule, fallback, inotify watcher; unit tests.
- [ ] T3 Palette (`palette.rs`): Colour Roles, synthesis, contrast; unit tests.
- [ ] T4 Text engine (`text.rs`, `canvas.rs`): Fat Pixel canvas, harfrust shaping, FreeType monochrome raster, glyph cache, fallback fonts; golden-free unit tests on widths.

### Checkpoint: Foundation
- [ ] `cargo test` green; `cargo clippy` clean.

### Phase 2: Core features
- [ ] T5 Layouts and sprites (`layout.rs`, `sprites.rs`): Wide and Standard layouts, hit rects, pixel sprites; non-overlap tests.
- [ ] T6 Canvas content (`model.rs` + drawing): Player snapshot model, position extrapolation, Listening Time and Levels, Canvas states (Idle, Dimmed, Locked), Record, bars, Visualizer, clock, Status; unit tests.
- [ ] T7 Player thread (`mpris.rs`): registry, selection, subscription, commands, position re-reads, reconnects; fake player on a private bus.
- [ ] T8 Audio (`audio.rs`): PipeWire capture of the default sink monitor, FFT, 48 bands; band-mapping unit test.
- [ ] T9 Status and clock (`status.rs`, `clock.rs`): 1 Hz readouts, en/th date names, extra zones.
- [ ] T10 Compositor loop and GPU (`wayland.rs`, `render.rs`): layer surface, Host Monitor lookup, viewporter, frame callbacks, pointer, wgpu blit, hot-plug.
- [ ] T11 Touch and Hyprland (`touch.rs`, `hypr.rs`): evdev discovery and decoding, multitouch, coordinate mapping, DPMS wake, lock marker; decoding tests.

### Checkpoint: Core
- [ ] Runs on the Edge: screenshot via `grim -o DP-13` shows the Canvas.

### Phase 3: Polish
- [ ] T12 Look harness and goldens (`look.rs`, `tests/`): `OMARCHY_LOOK_*`, reference PNGs for both layouts and fixture states.
- [ ] T13 Packaging: `bin/build`, `bin/test`, `bin/install`, `packaging/` (unit, desktop, icon, udev rule, Hyprland snippet), README with setup and on-glass checks.
- [ ] T14 Install and on-glass verification; update ADR 0002 wording (exclusive zone -1).

### Checkpoint: Complete
- [ ] `bin/test` green, installed, screenshot verified, user ran the two setup steps.

### Phase 4: Setup
Settled in a design grill on 2026-12-25; the hard-to-reverse parts are in ADR-0008.

- [x] T15 Client ID storage (`config.rs`, `spotify/auth.rs`, `spotify/service.rs`): the Client ID entered on the Canvas is stored beside `account.json`; the effective Client ID is a non-empty `[spotify] client_id`, else the stored one; logout keeps it; the "Client ID is missing" notice goes; unit tests for precedence, trimming and persistence.
- [x] T16 Setup Steps (`model.rs`): `Screen::Setup` with Spotify App, Client ID and Soloist API Key; text fields, PASTE, NEXT gating (32 hex characters, non-empty key), BACK, SKIP and a cancelled sign-in; startup and sign-in events pick the first missing step; unit tests for gating and navigation.
- [x] T17 Setup Screens (`layout.rs`, `draw.rs`): the three screens in Wide, Standard and Narrow with Spotify Attribution and Link Back, with the copy below in English and Thai; BACK replaces CLIENT ID in the Sign In Screen's button row; API KEY beside PAIR on the Idle Screen; goldens.
- [x] T18 Clipboard (`spotify/service.rs`): PASTE through `wl-paste --no-newline` and COPY URI through `wl-copy`, run as child processes; failures as Notices.
- [x] T19 Soloist API Key and Pairing (`spotify/soloist.rs`, `spotify/service.rs`): the key is piped to `soloist setup-api-key` from its step; a stored key is remembered and forgotten wherever Soloist's data is cleared; Pairing starts once the key is saved; API KEY reopens the step; `pixamp auth soloist-key`, `read_hidden_key` and the `stty` handling leave `main.rs` and `soloist.rs`.
- [x] T20 Sign-in cancel (`spotify/auth.rs`, `spotify/service.rs`): BACK on the Sign In Screen cancels a pending sign-in in the callback poll loop.
- [ ] T21 Docs and verification: README Spotify setup, config table and `pixamp --help`; on-glass run of the whole Setup on the Xeneon Edge.

Setup copy (English; Thai follows the Omarchy language):

| Setup Screen | Header | Text | Buttons |
|---|---|---|---|
| Spotify App | SPOTIFY APP | 1 Create an app, 2 Add the redirect URI, 3 Save, 4 Copy the Client ID, then `http://127.0.0.1:8000/pixamp/callback` | OPEN DASHBOARD (`dashboard/create`), COPY URI, NEXT |
| Client ID | CLIENT ID | Paste the Client ID from your Spotify app's page | PASTE, BACK, NEXT, touch keyboard |
| Sign In | SPOTIFY ACCOUNT | Sign in to Spotify with Pixamp's Spotify app | SIGN IN, BACK |
| Soloist API Key | SOLOIST API KEY | Generate a key on the Soloist API Key page and paste it | OPEN DASHBOARD (`dashboard/soloist`), PASTE, SKIP, NEXT, touch keyboard; field masked |
| Pairing | SPOTIFY DEVICE PAIRING | unchanged | CANCEL PAIR |
| Idle Screen | | | API KEY beside PAIR; the footer strip cannot fit SOLOIST KEY |

### Checkpoint: Setup
- [ ] `bin/test` green.
- [ ] On a fresh state directory, Setup completes by touch from Spotify App through Pairing and playback starts.

## Risks

| Risk | Impact | Mitigation |
|---|---|---|
| Crate APIs differ from memory (sctk, wgpu, zbus, pipewire, harfrust) | High | Read the fetched crate sources and examples before writing each module; compile early |
| Only the NVIDIA Vulkan ICD exists | Medium | GL backend fallback; clear error on failure |
| Lock marker semantics unverified | Low | On-glass check; marker existence is the only signal |
| evdev device needs a udev rule | Medium | Documented manual step; Canvas notice when unavailable; decoding unit-tested |

## Open questions to settle by experiment

- When `$XDG_RUNTIME_DIR/omarchy-screensaver.lock` exists.
- Exact Lua keys for disabling the two `wch.cn-touchscreen*` devices.
- That the digitizer streams usable multitouch events.
- Whether notifications stack above or below Pixamp.
