---
status: accepted
date: 2026-12-24
---

# The buffer is physical pixels, mapped through the fractional scale and the viewporter

A Fat Pixel must land on a whole number of panel pixels, but monitors run at fractional scales (the Xeneon Edge at 1.6). Pixamp therefore asks `wp_fractional_scale_v1` for the window's preferred scale, sizes its buffer in physical pixels (logical size times that scale), keeps `wl_surface` buffer scale at 1, and maps the buffer onto the window 1:1 with `wp_viewporter`. On compositors without the fractional-scale protocol it falls back to the integer `wl_surface` scale factor. The Canvas grid is then the buffer divided by the Fat Pixel size, which comes from the output's physical size in millimetres (about 0.47 mm per Fat Pixel).

## Considered options

- **Accepting the logical size** and letting the compositor resample. Rejected: a 1.6x resample smears the pixel grid that is the whole point.
- **Forcing the monitor's scale to 1.** Rejected: it would change every other window on that monitor.

## Consequences

- Resizing or moving the window between monitors of different scale only recomputes the buffer; the drawing code never sees a scale.
- The grid changes with the window size, so the layouts must fit any aspect ratio: wide, standard and narrow arrangements.
