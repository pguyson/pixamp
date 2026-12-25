# Tasks

Tracked here; design and rationale in `tasks/plan.md`.

## Phase 1: Foundation
- [ ] T1 Crate skeleton, contracts, fonts, `Cargo.lock`
- [ ] T2 `theme.rs`: parser, aliases, light rule, fallback, inotify watcher
- [ ] T3 `palette.rs`: Colour Roles, synthesis, contrast
- [ ] T4 `text.rs`, `canvas.rs`: shaping, FreeType monochrome raster, glyph cache, fallback fonts

## Checkpoint: Foundation
- [ ] `cargo test` green, `cargo clippy` clean

## Phase 2: Core features
- [ ] T5 `layout.rs`, `sprites.rs`
- [ ] T6 `model.rs` and Canvas drawing
- [ ] T7 `mpris.rs`
- [ ] T8 `audio.rs`
- [ ] T9 `status.rs`, `clock.rs`
- [ ] T10 `wayland.rs`, `render.rs`
- [ ] T11 `touch.rs`, `hypr.rs`

## Checkpoint: Core
- [x] Windowed run on the laptop panel shows the Canvas (Edge was unplugged)

## Phase 3: Polish
- [x] T12 `look.rs` and golden images
- [x] T13 Packaging, README
- [x] T14 Install; ADRs 0003/0004 supersede 0001/0002
- [ ] On-glass checks once the Xeneon Edge is plugged in again: fullscreen hint, touch, theme switch, unplug/replug

## Checkpoint: Complete
- [x] `bin/test` green, installed, windowed run verified

## Phase 4: Setup
- [x] T15 Client ID in state, `[spotify] client_id` override
- [x] T16 `model.rs`: Setup Steps, fields, NEXT gating, navigation
- [x] T17 `layout.rs`, `draw.rs`: Setup Screens, en/th copy, goldens
- [x] T18 Clipboard through `wl-paste` and `wl-copy`
- [x] T19 Soloist API Key step, Pairing chaining, `auth soloist-key` removed
- [x] T20 Cancel pending sign-in on BACK
- [ ] T21 README, `--help`, on-glass run (README and `--help` done; on-glass run pending)

## Checkpoint: Setup
- [ ] Fresh state directory: Setup completes by touch through Pairing and playback starts
