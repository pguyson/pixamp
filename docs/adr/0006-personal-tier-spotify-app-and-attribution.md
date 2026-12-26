---
status: accepted
date: 2026-12-24
---

# Spotify Web API uses a per-user Personal-tier app and follows attribution policy

Pixamp's Web API access uses a per-user Spotify Developer Dashboard Personal-tier app: each Account supplies its own Client ID through Setup, kept in state with `[spotify] client_id` as a hand-set override (ADR-0008), signs in through OAuth PKCE with a loopback callback at `http://127.0.0.1:<port>/pixamp/callback` and no client secret, and requests only the seven music/library/playlist scopes it uses. Pixamp is personal and non-commercial, omits Business-tier endpoints and deployments, accepts Spotify Policy III.6's ambiguity for its synchronized visualizer pending legal review, and follows Spotify attribution rules for metadata, artwork, logo and link-back.

## Considered options

- **A Business-tier or commercial app with Spotify editorial Browse endpoints.** Rejected: the Personal tier is sufficient for personal/non-commercial use, although its editorial Browse endpoints are unavailable (replaced by Search `tag:new`/`tag:hipster` filters).
- **A client-secret flow.** Rejected: PKCE needs no distributable secret and matches Spotify's loopback authorization flow.

## Consequences

- The Account owner must be Premium and can share the app with up to five Spotify users; quotas are account-wide across apps. A quota `429` with `QUOTA_EXCEEDED` shows a Notice, pauses affected requests and honors `Retry-After`; rate-limit `429` retries are bounded to 3–5 attempts.
- Refresh tokens expire six months from a stored authorization timestamp, which refreshing access tokens does not reset; a `400 invalid_grant` clears credentials and returns to the Sign In Screen. Access tokens last one hour.
- Web API caches are bounded in memory (five-minute TTL, 256-entry LRU) and cleared on logout; no Spotify metadata is persisted outside strictly bounded cover-art caching cleared on logout.
- Attribution requires Spotify metadata and cover art with a link back to the applicable item, using `OPEN SPOTIFY` when Spotify is installed and `GET SPOTIFY FREE` otherwise. Official unmodified Spotify RGB PNG logo assets are rendered full-size (no smaller than 70 Canvas pixels), icon-only when no room (no smaller than 21 Canvas pixels), with the half-icon-height exclusion zone and luminance-based colorway rules, never over Album Art or text.
- Spotify Policy III.6 may constrain synchronized visual output; legal review is advised before public distribution.
