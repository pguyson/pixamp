---
status: superseded by ADR-0003 and ADR-0004
date: 2026-12-24
---

# A layer-shell overlay rendered at physical pixels

Pixamp had to own one monitor without ever taking keyboard focus, and stay crisp on a monitor configured at a fractional scale (the Xeneon Edge runs at 1.6). It was a wlr-layer-shell surface on the overlay layer, anchored to the whole output with an exclusive zone covering it, bound to the Host Monitor by its description and created with `KeyboardInteractivity::None`. The Canvas was rendered at the output's physical mode and mapped 1:1 through `wp_viewporter`, so the compositor's scale never resampled a Fat Pixel.

## Considered options

- **A normal window with Hyprland window rules** for monitor, floating, size and pinning. Rejected at the time: it is focused on map, can be dragged by accident, and its rule syntax changes between Hyprland releases.
- **Accepting the logical surface size** (1600x450 on the Edge). Rejected: Hyprland resamples it 1.6x and the pixel grid smears.

## Consequences

- Bar, dock and notifications of the Omarchy shell on the Host Monitor were covered, and any window moved there was invisible under Pixamp.
- `winit`-based stacks were out: winit has no layer-shell support, so the compositor loop is `smithay-client-toolkit`.
- A fullscreen window on the Host Monitor stayed below Pixamp; only a session lock drew above it.

Superseded: Pixamp became an ordinary window the user moves, resizes and fullscreens (ADR-0003); only the physical-pixel buffer mapping survives, in ADR-0004.
