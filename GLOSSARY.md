# Pixamp

Pixamp is a retro pixel-style controller and visualizer for the music playing on the desktop, shown as an ordinary window on an Omarchy (Arch + Hyprland) desktop. This glossary fixes the words used in its design and code.

## Language

**Pixamp**:
The application itself: a touch-driven, retro pixel-style controller and visualizer for the **Player**.
_Avoid_: omadeck (a different, installed Stream Deck tool), deck, the visualizer

**Host Monitor**:
The monitor Pixamp's window is on. The `monitor` setting names the output the window asks to open fullscreen on; without it, or without that output, the window is placed like any other.
_Avoid_: target output, secondary display

**Canvas**:
The picture Pixamp draws inside its window, sized to the window's buffer in physical pixels so that one canvas pixel is exactly one panel pixel.
_Avoid_: framebuffer, screen, surface

**Fat Pixel**:
The smallest square of the retro grid the **Canvas** is drawn on. It is about 0.47 mm on every **Host Monitor**, whatever the monitor's resolution or scale.
_Avoid_: virtual pixel, logical pixel, grid unit

**Wide Layout**:
The **Canvas** arrangement for a window at least 2.4:1: three zones side by side.

**Standard Layout**:
The **Canvas** arrangement for a window between about 1.1:1 and 2.4:1: album and track info on the left, **Visualizer** on the right, **Transport** along the bottom.

**Narrow Layout**:
The **Canvas** arrangement for a window taller than about 1.1:1: one column, top to bottom.

**Account**:
The Spotify subscription identity Pixamp is signed into.
_Avoid_: user, profile, login

**Spotify Device**:
The Spotify Connect device Pixamp registers for its **Account**, named Pixamp, so Spotify apps can target Pixamp for playback.
_Avoid_: speaker, endpoint, Connect speaker

**Pairing**:
Approving Pixamp's **Spotify Device** in a Spotify app so it can play for the **Account**.

**Playback Owner**:
The one Pixamp instance on a host that drives the **Spotify Device** and **Player**; other Pixamp instances stay idle.
_Avoid_: leader, primary, master

**Player**:
The Spotify playback Pixamp is showing and controlling for its **Account**.
_Avoid_: Spotify (when meaning the Player), source, client, MPRIS player

**Library**:
The **Account**'s Spotify playlists, albums, artists and tracks, which Pixamp browses and can modify.
_Avoid_: catalog, collection

**Queue**:
The Spotify Connect queue of tracks lined up to play on the **Player**.
_Avoid_: playlist (when meaning the queue), local queue

**Search**:
A Spotify query and its results, used to choose music for the **Queue** or save to the **Library**.
_Avoid_: query, lookup

**Setup**:
The five steps a person completes so Pixamp can play for an **Account**: Spotify App, Client ID, Sign In, Soloist API Key and **Pairing**.
_Avoid_: wizard, onboarding, first-run setup, login

**Setup Step**:
One of the five parts of **Setup**, each shown on its own screen.

**Setup Screen**:
The **Canvas** screen for one **Setup Step**. It shows no **Transport**.
_Avoid_: wizard page

**Sign In Screen**:
The **Setup Screen** for the Sign In step, which signs Pixamp into an **Account** through the browser.
_Avoid_: login screen, auth screen

**Browse Screen**:
The **Canvas** screen that replaces playback with browsable lists for **Search**, **Library** and **Queue**.
_Avoid_: overlay, panel

**Idle Screen**:
What the **Canvas** shows while the **Player** is not playing: signed-in idle, stopped, or playback unavailable.
_Avoid_: home screen

**Dimmed**:
The **Canvas** state after five minutes paused without a touch: faded to 20% brightness until a touch, command or track change.

## Theming

**Theme**:
The Omarchy theme currently applied on the desktop. It is external to Pixamp and can change at any moment.
_Avoid_: skin, colour scheme

**Palette**:
The set of colours Pixamp draws with, derived from the current **Theme** and completed so that every **Colour Role** is filled and legible.
_Avoid_: theme colours, skin

**Colour Role**:
One fixed slot in the **Palette** that drawing code asks for by name instead of by theme key: a background step, an ink step, the accent, or a status colour.
_Avoid_: colour key, theme colour

**Ramp**:
Four **Colour Roles** in order of distance from the **Canvas** background: for backgrounds, from the background to the most raised surface; for ink, from the faintest to the strongest.

## Canvas content

**Album Art**:
The cover of the track the **Player** is playing, drawn as a small pixel image in the cover's own colours.

**Spotify Attribution**:
The official Spotify logo and the link back to the applicable Spotify item shown with Spotify content.
_Avoid_: branding, credit, watermark

**Link Back**:
The touch action that opens the applicable Spotify item in Spotify: OPEN SPOTIFY when Spotify is installed, GET SPOTIFY FREE otherwise.
_Avoid_: attribution link, Spotify link

**Record**:
The pixel vinyl on the **Canvas** carrying the **Album Art**. Its grooves spin while the **Player** is playing; the Album Art itself stays static and uncropped.
_Avoid_: vinyl sprite, album art (when meaning the record)

**Transport**:
The playback controls on the **Canvas**: previous, play/pause, next, shuffle, repeat and the **HP Bar**.

**HP Bar**:
The bar showing the **Player**'s progress through the current track. It is the seek bar of the **Transport**.
_Avoid_: progress bar, seek bar

**Listening Time**:
How long the **Player** has played today, counted only while it is playing.

**Level**:
One step of the **XP Bar**: thirty minutes of **Listening Time**.

**XP Bar**:
The bar filling with today's **Listening Time** towards the next **Level**.

**Visualizer**:
The bars showing the sound currently playing on the desktop's default output.
_Avoid_: spectrum, FFT, bars

**Status**:
The system readouts on the **Canvas**: battery, CPU load, memory and temperature.
