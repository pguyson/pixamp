---
status: accepted
date: 2026-12-28
---

# Pixamp uses Soloist only, without Browse, Web API, or OAuth PKCE

Pixamp removes its Library, Queue, Search, Browse screens, playlist editor, Spotify Web API client, and OAuth PKCE flow (`SpotifyApp`, `ClientId`, and `SignIn` Setup Steps). Users search, browse their library, and manage queues directly in Spotify — including the Spotify Web Player (`open.spotify.com`) on `aarch64`, which targets Pixamp as a Spotify Connect device via Spotify Soloist's official `linux/aarch64` build.

This supersedes the Web API / PKCE / Client ID portions of ADR-0006 and reduces ADR-0008's five-step Setup to two steps: **Soloist API Key** and **Pairing**.

## Considered options

- **Keeping OAuth Sign In and the Client ID step without any Web API calls.** Rejected: the seven requested scopes (`user-library-*`, `user-follow-*`, `playlist-*`) exist solely for Library, Search, and playlist mutations; Soloist itself does not use OAuth PKCE or `client_id`.
- **Replacing Soloist with external MPRIS watching for browsers.** Rejected: Soloist already ships an official `linux/aarch64` archive, gives Pixamp its own Spotify Connect receiver (`Pixamp`), and keeps a single consistent playback path across `x86_64` and `aarch64`.

## Consequences

- Setup consists solely of **Soloist API Key** (`OPEN DASHBOARD`, `PASTE`, `SKIP`, `NEXT`, masked field, touch keyboard) followed by **Pairing** (`soloist --pair --device-name Pixamp`).
- The top HUD bar contains no navigation buttons — only Level/XP, Status, Clock, Date, and extra Zones.
- `RESET` sits in the Spotify Attribution tray beside `OPEN SPOTIFY` / `GET SPOTIFY FREE`. Pressing it stops Soloist, clears Soloist data/cache (including the saved API key marker) and the Album Art cache, and returns to the Soloist API Key Setup Screen.
- `[spotify] client_id` is removed from `config::Spotify`; unknown TOML keys remain ignored so existing config files continue to load cleanly.
- ADR-0006's Spotify Attribution rules (official unmodified RGB logo, exclusion zone, luminance colourway rules, and `OPEN SPOTIFY` / `GET SPOTIFY FREE` Link Back) and ADR-0007's original-colour Album Art rules remain in effect.
