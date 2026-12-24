---
status: accepted
date: 2026-12-24
---

# Album Art keeps original colours and is uncropped while grooves spin

Pixamp renders Spotify Album Art in the cover's original colours without Bayer dithering or palette reduction, downsampling only to the Pixel Canvas grid, and shows it square and uncropped with a static label while vinyl grooves spin, because Spotify artwork rules forbid cropping, distorting, blurring, animating, overlaying or altering artwork.

## Considered options

- **Median-cut 16-colour Bayer-dithered Album Art.** Rejected: palette reduction changes the Spotify-provided artwork.
- **Clipping Album Art inside a circular vinyl label.** Rejected: circular masking crops the square cover's corners.

## Consequences

- Album Art is static and never rotated; only grooves or vinyl body spin to show playback state. Rounded corners are omitted in the Pixel Canvas.
- Album Art is never overlaid by logo, text, controls or rating badges; Spotify logo attribution occupies a dedicated slot outside Album Art and text.
- Cover selection prefers Soloist Entity `default` size at first, then Web API art, URL-appropriate fetch fallback across Soloist/Web API cover sizes, unauthenticated ureq HTTPS, placeholder for missing/broken covers, tolerance for missing decorations/unknown entity types, and a 30-day/100 MiB cache deleting oldest/stale files and clearing on logout.
