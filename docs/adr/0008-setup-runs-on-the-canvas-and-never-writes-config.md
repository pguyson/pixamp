---
status: accepted
date: 2026-12-25
---

# Setup runs on the Canvas and never writes the config file

Spotify setup used to leave Pixamp: the Client ID had to be hand-written into `[spotify] client_id` and the Soloist API key piped through `pixamp auth soloist-key`, which logout then cleared, so every sign-in began in a terminal. Setup now runs as five Setup Steps on the Canvas (Spotify App, Client ID, Sign In, Soloist API Key, Pairing), driven by touch: the Client ID entered there is stored beside the account token under Pixamp's state directory with `[spotify] client_id` as a hand-set override, the Soloist API key goes to `soloist setup-api-key` on the existing stdin pipe, and `pixamp auth soloist-key` is gone. `config.toml` stays a file only a person writes.

## Considered options

- **Letting Setup edit `[spotify] client_id` in `config.toml`.** Rejected: it needs a format-preserving writer, and an unreadable or read-only config file would then block sign-in.
- **Dropping `[spotify] client_id` and keeping the Client ID in state only.** Rejected: it breaks every existing config.
- **Keeping `pixamp auth soloist-key` beside Setup.** Rejected: two ways to do one thing drift apart.
- **Keeping the Soloist API key across logout in a Pixamp-owned copy.** Rejected: Pairing is needed again anyway because logout clears Soloist's session, and Spotify says the key belongs to the person who generated it and must stay private; the one copy in Soloist's data directory is enough.
- **Physical-keyboard (`wl_keyboard`) text entry, or the `wlr-data-control` protocol in-process.** Rejected: Pixamp has never taken keyboard input, and `wl-paste` and `wl-copy` are in Omarchy's base packages and run as child processes like `xdg-open`.

## Consequences

- ADR-0006's per-user Client ID now arrives through Setup; a non-empty `[spotify] client_id` still wins and hides the Spotify App and Client ID steps.
- Setup asks only for what is missing. With a Client ID known it starts at Sign In. With `[spotify] playback = false`, or when the instance cannot be the Playback Owner, it ends at the Idle Screen instead of asking for the Soloist API key.
- Logout keeps the Client ID and clears the Soloist API key, so Setup after logout is Sign In, Soloist API Key, Pairing. After a fresh sign-in the Soloist API Key step can be skipped, and Pairing starts by itself once a key is stored; a failed or cancelled Pairing lands on the Idle Screen, which offers API KEY beside PAIR so a wrong key can be replaced without logging out.
- The Spotify App step shows the registered redirect URI as the literal `http://127.0.0.1:8000/pixamp/callback`; Spotify accepts any port on a loopback address under PKCE, so the callback keeps binding an ephemeral port.
- BACK on the Sign In Screen cancels a pending sign-in instead of leaving it to time out.
- The Soloist API Key field is masked on the Canvas, but pasting leaves the key on the clipboard.
