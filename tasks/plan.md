# Implementation Plan: Pixamp

Source spec: `GLOSSARY.md` (terms), `docs/adr/` (hard-to-reverse decisions) and the decisions below, settled in a design grill with the user on 2026-12-24.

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
| Setup | none: no udev rule, no compositor config; systemd user unit restarts on failure |
| CLI | `pixamp`, `--monitor`, `--config`, `--version`, `--help`; no socket |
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
