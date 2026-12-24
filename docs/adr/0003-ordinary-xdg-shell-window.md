---
status: accepted
date: 2026-12-24
---

# Pixamp is an ordinary xdg-shell window

Pixamp is a normal Wayland window (`xdg_shell` toplevel through `smithay-client-toolkit`) that the user can move, resize, maximize and fullscreen on any display, and that takes keyboard focus when interacted with, like every other window. The `monitor` setting (and `--monitor`) is only a startup hint: when an output whose description matches exists, the window asks to open fullscreen on it; otherwise it opens as a plain window and asks again if that output appears later.

## Considered options

- **A wlr-layer-shell overlay owning one output** (ADR-0002). Rejected on review: it needs per-compositor assumptions, hides the desktop shell on that output, and cannot be moved or resized by the user.
- **Reading the touchscreen through evdev** (ADR-0001). Rejected with it: it needs a udev rule and edits to the user's Hyprland config, and it made touch work only for Pixamp.

## Consequences

- Touch and pointer arrive through the compositor (`wl_touch`, `wl_pointer`), so they work on any touchscreen the compositor maps, with no privileged setup.
- The window competes for space like any other: the Omarchy bar and dock stay visible around it, and the user decides where it lives.
- Focus behaviour is the compositor's normal behaviour; "never steal focus" is no longer a goal.
