---
status: accepted
date: 2026-12-24
---

# Playback goes through Spotify Soloist under one Playback Owner per host

Pixamp obtains Spotify Connect playback from Spotify Soloist instead of embedding librespot: Spotify accounts created after its DRM change require eSDK-v1 playback and librespot fails audio-key requests, whereas Soloist is Spotify's official headless Connect receiver controlled over a loopback WebSocket. A single Playback Owner per host spawns the user-installed Soloist child with Pixamp-owned private data and cache directories, controls the Spotify Device named Pixamp, and exposes `org.mpris.MediaPlayer2.pixamp` backed by the same controller.

## Considered options

- **Embedding librespot** in Pixamp. Rejected: new Spotify accounts fail with `audio key error 0 1`, it brings tokio in conflict with Pixamp's blocking/no-tokio structure, and it has no PipeWire backend.
- **Driving an existing Spotify client through MPRIS** as Pixamp does today. Rejected: it cannot give Pixamp its own Spotify Connect playback, library mutations and ncspot-parity behavior.

## Consequences

- The user installs the official Soloist binary (`[spotify] soloist_bin` or `soloist` on `PATH`); Pixamp never bundles, downloads or auto-updates it. Builds expire after 90 days and exit `10`, which shows a downloads-link Notice and stops supervision.
- Soloist requires a Premium account API key set through `pixamp auth soloist-key` and Spotify Connect pairing through `soloist --pair --device-name Pixamp`; logout stops the child and clears Pixamp-owned Soloist data and cache.
- Only the Playback Owner drives the Spotify Device; other Pixamp instances stay on the Idle Screen. A second owner lock conflict shows a Notice and opens no second Connect session.
- The loopback WebSocket binds `127.0.0.1:0`, discovers `ws.addr`/`ws.port` runtime files, has no client authentication or TLS, and is trusted as same-user local-process access. Commands use the exact documented fields and repeat sequences; state advances only from events.
- Pixamp runs Soloist with `--initial-volume 100` and no `--volume-passthrough`, leaving sink volume and mute to Omarchy; Spotify-app remote volume can still attenuate Soloist software volume and requires runtime testing.
- Album/playlist URI replacement, artist URI support, queue limits, undocumented `options_changed` fields, restore-failure exit mapping and sink capture require runtime verification.
