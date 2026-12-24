---
status: superseded by ADR-0003
date: 2026-12-24
---

# Touch comes from evdev, with the digitizer disabled in Hyprland

Pixamp must be tappable without ever moving focus away from the user's main monitor. Hyprland 0.57.2 cannot promise that through Wayland: an unbound touch device is mapped to the focused monitor, and every touch-down on another monitor calls `rawMonitorFocus` on it, so new windows and workspace keybinds start targeting the Xeneon Edge. No config option or layer rule changes this.

Pixamp therefore read the Edge's digitizer (USB `27c0:0859`, `wch.cn-touchscreen-1`) directly through evdev. The digitizer and its pointer twin were disabled in Hyprland, and a udev `uaccess` rule granted the seated user read access to the device node.

## Considered options

- **Wayland touch, device bound to the output.** Rejected: the focused monitor still flips on every tap.
- **A Hyprland plugin cancelling focus on touch-down.** Rejected: a C++ plugin for one panel is too much surface for the problem.

## Consequences

- The Edge's touchscreen drove Pixamp and nothing else; regular windows there could not be touched.
- Touches reached Pixamp regardless of compositor state, including while the session is locked and while the monitor is DPMS-off.
- If the Host Monitor is ever rotated, Pixamp has to transform touch coordinates itself.

Superseded: Pixamp became an ordinary windowed application, where taking focus on interaction is intended and the compositor routes touch (ADR-0003).
