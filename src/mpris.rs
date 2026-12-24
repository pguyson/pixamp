//! The **Player** thread: finding, watching and driving the desktop's MPRIS players.
//!
//! One thread owns the session bus connection (zbus on async-io, no tokio). It
//! keeps the registry of `org.mpris.MediaPlayer2.*` names, picks the Player by
//! the configured priority order, subscribes to it, runs commands, and reports
//! everything upstream as [`Event`]s. The compositor thread never talks to D-Bus.

use std::{
    collections::HashMap,
    pin::{Pin, pin},
    thread,
    time::{Duration, Instant},
};

use async_io::Timer;
use crossbeam_channel::{Receiver, Sender};
use futures_util::{FutureExt, StreamExt, select};
use zbus::{
    Connection, OwnedVariant, Proxy,
    connection::Builder as ConnectionBuilder,
    fdo::{DBusProxy, PropertiesChangedStream, PropertiesProxy},
    proxy::{Builder as ProxyBuilder, CacheProperties, SignalStream},
};

/// Something for the Player to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Previous,
    PlayPause,
    Next,
    /// Jump to a position in microseconds.
    SeekTo(i64),
}

/// The track the Player has loaded.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Track {
    pub title: Option<String>,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub length_us: Option<i64>,
    /// The MPRIS `mpris:artUrl`: `file://…` from Chrome, `https://…` from native clients.
    pub art_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Status {
    #[default]
    Stopped,
    Paused,
    Playing,
}

/// What the Player can do right now. Ads and idle sessions turn these off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Caps {
    pub can_go_next: bool,
    pub can_previous: bool,
    pub can_play: bool,
    pub can_pause: bool,
    pub can_seek: bool,
}

/// Everything known about the Player at one moment.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    /// The D-Bus name, for example `org.mpris.MediaPlayer2.chromium.instance40893`.
    pub name: String,
    /// The MPRIS `Identity`, or the short name when the player gives none.
    pub identity: String,
    pub track: Track,
    pub status: Status,
    /// MPRIS `Rate`; 1.0 unless the user changed playback speed.
    pub rate: f64,
    pub caps: Caps,
    /// `None` when the player has no `Shuffle` property (Chrome).
    pub shuffle: Option<bool>,
    /// `None`, `Track` or `Playlist`; `None` when the player has no `LoopStatus`.
    pub loop_status: Option<String>,
    /// MPRIS `Position` in microseconds, as read at [`Snapshot::position_at`].
    pub position_us: i64,
    /// Taken right after `Position` was read; the Canvas extrapolates from it.
    pub position_at: Instant,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The Player's state changed; carries the whole snapshot.
    Player(Snapshot),
    /// A fresher `Position` reading.
    Position(i64, Instant),
    /// The Player's name vanished from the bus.
    Vanished,
    /// Something went wrong that the Canvas should tell the user.
    Notice(String),
}

/// The default priority order of bus names after `org.mpris.MediaPlayer2.`.
pub const DEFAULT_PRIORITY: &[&str] = &["spotify", "spotifyd", "spotify_player", "ncspot", "chrom"];

/// Start the Player thread ("pixamp-player") and return its handle.
///
/// Behaviour:
/// - Names are listed at start and re-listed on every `NameOwnerChanged` for a
///   name under `org.mpris.MediaPlayer2.` (Chrome's name carries its PID, so every
///   Chrome restart produces a new one).
/// - The Player is [`select_name`] over the live names; an empty `priority` means
///   [`DEFAULT_PRIORITY`]. Patterns match case-insensitively as substrings.
/// - The chosen player is read into a `Snapshot` whenever `PropertiesChanged`
///   arrives or a command was sent; `Seeked` triggers a fresh `Position`.
/// - `Position` is re-read every 30 s while playing, and reported as
///   [`Event::Position`]. It is read after the other properties.
/// - When the Player's name loses its owner, [`Event::Vanished`] is sent and a
///   new Player is selected (which may send [`Event::Player`] right after).
/// - A lost bus connection is reported as a `Notice` and retried with backoff
///   from 0.5 s up to 5 s.
/// - A command that fails is reported once as a `Notice`; commands are never retried.
pub fn spawn(
    priority: Vec<String>,
    events: Sender<Event>,
    commands: Receiver<Command>,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    spawn_on(None, priority, events, commands)
}

/// Pick the bus name of the Player among `live_names` (short names, without the
/// `org.mpris.MediaPlayer2.` prefix): the first pattern in `priority` that has a
/// live name wins; among the names matching that pattern, a playing one beats a
/// paused one beats a stopped one (`status_of` tells), and ties go to the
/// alphabetically first name. An empty `priority` means [`DEFAULT_PRIORITY`].
pub fn select_name(
    live_names: &[String],
    priority: &[String],
    status_of: impl Fn(&str) -> Status,
) -> Option<String> {
    let default: Vec<String>;
    let priority = if priority.is_empty() {
        default = DEFAULT_PRIORITY.iter().map(|p| (*p).to_owned()).collect();
        &default
    } else {
        priority
    };

    for pattern in priority {
        let mut candidates: Vec<&str> = live_names
            .iter()
            .map(String::as_str)
            .filter(|name| {
                name.to_ascii_lowercase()
                    .contains(&pattern.to_ascii_lowercase())
            })
            .collect();
        if candidates.is_empty() {
            continue;
        }
        // Alphabetical order first; the stable rank sort below keeps ties in it.
        candidates.sort_unstable();
        candidates.sort_by_key(|name| match status_of(name) {
            Status::Playing => 0,
            Status::Paused => 1,
            Status::Stopped => 2,
        });
        return Some(candidates.remove(0).to_owned());
    }
    None
}

/// The bus name prefix every MPRIS player sits under.
const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2.";
const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER_INTERFACE: &str = "org.mpris.MediaPlayer2.Player";
const ROOT_INTERFACE: &str = "org.mpris.MediaPlayer2";
/// Stand-in destination for the player streams while no player is selected: a
/// name no real player uses, so the streams stay silent until the next selection
/// rebinds them.
const NO_PLAYER: &str = "org.mpris.MediaPlayer2.none";
/// The track id `SetPosition` gets when the current track id cannot be had.
const NO_TRACK: &str = "/org/mpris/MediaPlayer2/TrackList/NoTrack";
/// How often `Position` is re-read while the Player is playing.
const POSITION_PERIOD: Duration = Duration::from_secs(30);
const RECONNECT_START: Duration = Duration::from_millis(500);
const RECONNECT_CAP: Duration = Duration::from_secs(5);
/// How long a player may take to answer `PlaybackStatus` during a re-selection.
const STATUS_TIMEOUT: Duration = Duration::from_secs(2);

type PropertyChanges = Pin<Box<PropertiesChangedStream>>;
type SeekedSignals = Pin<Box<SignalStream<'static>>>;

/// [`spawn`] pointed at an explicit bus address instead of the session bus, so a
/// test can hold the Player thread against a private bus.
fn spawn_on(
    address: Option<String>,
    priority: Vec<String>,
    events: Sender<Event>,
    commands: Receiver<Command>,
) -> std::io::Result<thread::JoinHandle<()>> {
    thread::Builder::new()
        .name("pixamp-player".to_owned())
        .spawn(move || zbus::block_on(player_main(address, priority, events, commands)))
}

async fn player_main(
    address: Option<String>,
    priority: Vec<String>,
    events: Sender<Event>,
    commands: Receiver<Command>,
) {
    // The crossbeam commands come from the plain compositor thread; a small
    // forwarder thread moves them onto an async channel the select loop can wait
    // on. Unbounded: the compositor must never block on a slow player.
    let (cmd_tx, cmd_rx) = async_channel::unbounded::<Command>();
    let _ = thread::Builder::new()
        .name("pixamp-player-commands".to_owned())
        .spawn(move || {
            while let Ok(command) = commands.recv() {
                if cmd_tx.send_blocking(command).is_err() {
                    break;
                }
            }
        });

    let mut backoff = RECONNECT_START;
    loop {
        let builder = match &address {
            Some(address) => ConnectionBuilder::address(address.as_str()),
            None => ConnectionBuilder::session(),
        };
        let started = Instant::now();
        let conn = match builder.build().await {
            Ok(conn) => conn,
            Err(e) => {
                notice(&events, format!("cannot connect to D-Bus: {e}"));
                thread::sleep(backoff);
                backoff = (backoff * 2).min(RECONNECT_CAP);
                continue;
            }
        };
        match run_session(&conn, &priority, &events, &cmd_rx).await {
            Session::Exit => return,
            Session::Lost => {
                notice(&events, "D-Bus connection lost; reconnecting");
                // A connection that lived a while resets the backoff; one that
                // dies at once doubles it, so a broken bus cannot spin the loop.
                if started.elapsed() >= RECONNECT_CAP {
                    backoff = RECONNECT_START;
                }
                thread::sleep(backoff);
                backoff = (backoff * 2).min(RECONNECT_CAP);
            }
        }
    }
}

enum Session {
    /// The command channel closed: the application is going away.
    Exit,
    /// The bus connection broke: reconnect with backoff.
    Lost,
}

async fn run_session(
    conn: &Connection,
    priority: &[String],
    events: &Sender<Event>,
    commands: &async_channel::Receiver<Command>,
) -> Session {
    let Ok(dbus) = DBusProxy::new(conn).await else {
        return Session::Lost;
    };
    let Ok(name_owner) = dbus.receive_name_owner_changed().await else {
        return Session::Lost;
    };
    let mut name_owner = pin!(name_owner);

    let Ok(mut live) = list_players(&dbus).await else {
        return Session::Lost;
    };
    let mut statuses = read_statuses(conn, &live).await;
    let mut current = selected(&live, priority, &statuses);
    let mut status = Status::Stopped;
    let (mut changes, mut seeked) = match bind_player(conn, current.as_deref()).await {
        Ok(streams) => streams,
        Err(_) => return Session::Lost,
    };
    let mut position_timer = pin!(Timer::after(POSITION_PERIOD));

    if let Some(name) = &current
        && !send_snapshot(conn, name, &mut status, events).await
    {
        return Session::Exit;
    }

    loop {
        // The branch futures are bound here so their pinned streams outlive the
        // `select!` expansion's own temporaries.
        let mut changes_pin = changes.as_mut();
        let mut changes_next = changes_pin.next().fuse();
        let mut name_owner_pin = name_owner.as_mut();
        let mut name_owner_next = name_owner_pin.next().fuse();
        let mut seeked_pin = seeked.as_mut();
        let mut seeked_next = seeked_pin.next().fuse();
        let command_recv = pin!(commands.recv());
        let mut command_next = FutureExt::fuse(command_recv);
        let mut timer_next = FutureExt::fuse(&mut position_timer);

        select! {
            signal = changes_next => match signal {
                // The streams end only when the connection's reader is gone.
                None => return Session::Lost,
                Some(signal) => {
                    let for_player = signal.args().is_ok_and(|args| {
                        args.interface_name().as_str() == PLAYER_INTERFACE
                    });
                    if for_player
                        && let Some(name) = &current
                        && !send_snapshot(conn, name, &mut status, events).await
                    {
                        return Session::Exit;
                    }
                }
            },
            signal = name_owner_next => match signal {
                None => return Session::Lost,
                Some(signal) => {
                    let Ok(args) = signal.args() else { continue };
                    let Some(short) = args.name().as_str().strip_prefix(MPRIS_PREFIX) else {
                        continue;
                    };

                    if current.as_deref() == Some(short) && args.new_owner().is_none() {
                        let _ = events.send(Event::Vanished);
                    }

                    // Chrome's name carries its PID, so any change under the
                    // prefix means the registry itself has moved: re-list and
                    // re-select.
                    live = match list_players(&dbus).await {
                        Ok(live) => live,
                        Err(_) => return Session::Lost,
                    };
                    statuses = read_statuses(conn, &live).await;
                    let selected = selected(&live, priority, &statuses);
                    if selected != current
                        && let Ok(streams) = bind_player(conn, selected.as_deref()).await
                    {
                        (changes, seeked) = streams;
                    }
                    current = selected;
                    if let Some(name) = &current
                        && !send_snapshot(conn, name, &mut status, events).await
                    {
                        return Session::Exit;
                    }
                }
            },
            message = seeked_next => match message {
                None => return Session::Lost,
                Some(_message) => {
                    if let Some(name) = &current {
                        send_position(conn, name, events).await;
                    }
                }
            },
            command = command_next => match command {
                // All command senders are gone: the application is going away.
                Err(_) => return Session::Exit,
                Ok(command) => {
                    let Some(name) = &current else {
                        notice(events, format!("no player to {command:?}"));
                        continue;
                    };
                    run_command(conn, name, command, events).await;
                    if !send_snapshot(conn, name, &mut status, events).await {
                        return Session::Exit;
                    }
                }
            },
            _ = timer_next => {
                if status == Status::Playing
                    && let Some(name) = &current
                {
                    send_position(conn, name, events).await;
                }
                position_timer.as_mut().set(Timer::after(POSITION_PERIOD));
            },
        }
    }
}

fn selected(
    live: &[String],
    priority: &[String],
    statuses: &HashMap<String, Status>,
) -> Option<String> {
    select_name(live, priority, |name| {
        statuses.get(name).copied().unwrap_or(Status::Stopped)
    })
}

/// Bind the `PropertiesChanged` and `Seeked` streams to `player` (short name).
async fn bind_player(
    conn: &Connection,
    player: Option<&str>,
) -> zbus::Result<(PropertyChanges, SeekedSignals)> {
    let destination = player
        .map(full_name)
        .unwrap_or_else(|| NO_PLAYER.to_owned());
    let properties = PropertiesProxy::builder(conn)
        .destination(destination.clone())
        .path(MPRIS_PATH)
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    let changes = properties.receive_properties_changed().await?;
    let player = player_proxy(conn, &destination).await?;
    let seeked: SignalStream<'static> = player.receive_signal("Seeked").await?;
    Ok((Box::pin(changes), Box::pin(seeked)))
}

/// The full bus name of a player, from its short name.
fn full_name(short: &str) -> String {
    format!("{MPRIS_PREFIX}{short}")
}

async fn player_proxy(conn: &Connection, short: &str) -> zbus::Result<Proxy<'static>> {
    ProxyBuilder::<Proxy<'static>>::new(conn)
        .destination(full_name(short))
        .path(MPRIS_PATH)
        .interface(PLAYER_INTERFACE)
        // No cache: a read must return what the player says now, not what some
        // racing `PropertiesChanged` has not yet overwritten.
        .cache_properties(CacheProperties::No)
        .build()
        .await
}

async fn root_proxy(conn: &Connection, short: &str) -> zbus::Result<Proxy<'static>> {
    ProxyBuilder::<Proxy<'static>>::new(conn)
        .destination(full_name(short))
        .path(MPRIS_PATH)
        .interface(ROOT_INTERFACE)
        .cache_properties(CacheProperties::No)
        .build()
        .await
}

/// The short names of every live MPRIS player on the bus.
async fn list_players(dbus: &DBusProxy<'_>) -> zbus::Result<Vec<String>> {
    let mut players = Vec::new();
    for name in dbus.list_names().await? {
        if let Some(short) = name.as_str().strip_prefix(MPRIS_PREFIX) {
            players.push(short.to_owned());
        }
    }
    Ok(players)
}

/// `PlaybackStatus` of every live player, so selection can prefer a playing one.
/// A name that does not answer in time counts as stopped.
async fn read_statuses(conn: &Connection, live: &[String]) -> HashMap<String, Status> {
    let mut statuses = HashMap::new();
    for name in live {
        let Ok(player) = player_proxy(conn, name).await else {
            continue;
        };
        let get = pin!(player.get_property::<String>("PlaybackStatus"));
        if let futures_util::future::Either::Left((Ok(value), _)) =
            futures_util::future::select(get, Timer::after(STATUS_TIMEOUT)).await
        {
            statuses.insert(name.clone(), status_from_str(&value));
        }
    }
    statuses
}

async fn read_snapshot(conn: &Connection, short: &str) -> zbus::Result<Snapshot> {
    let full = full_name(short);
    let player = player_proxy(conn, short).await?;
    let playback_status = player.get_property::<String>("PlaybackStatus").await?;
    let metadata: HashMap<String, OwnedVariant> =
        player.get_property("Metadata").await.unwrap_or_default();
    let rate = player.get_property::<f64>("Rate").await.unwrap_or(1.0);
    let caps = Caps {
        can_go_next: bool_prop(&player, "CanGoNext").await,
        can_previous: bool_prop(&player, "CanGoPrevious").await,
        can_play: bool_prop(&player, "CanPlay").await,
        can_pause: bool_prop(&player, "CanPause").await,
        can_seek: bool_prop(&player, "CanSeek").await,
    };
    let identity = match root_proxy(conn, short).await {
        Ok(root) => root
            .get_property::<String>("Identity")
            .await
            .unwrap_or_else(|_| short.to_owned()),
        Err(_) => short.to_owned(),
    };
    // `Position` does not announce itself; read it last so `position_at` is the
    // freshest mark the Canvas can extrapolate from.
    let position_us = player.get_property::<i64>("Position").await.unwrap_or(0);
    let position_at = Instant::now();

    Ok(Snapshot {
        name: full,
        identity,
        track: track_from_metadata(&metadata),
        status: status_from_str(&playback_status),
        rate,
        caps,
        // Chrome carries neither; a missing property or a type mismatch is `None`.
        shuffle: player.get_property::<bool>("Shuffle").await.ok(),
        loop_status: player.get_property::<String>("LoopStatus").await.ok(),
        position_us,
        position_at,
    })
}

async fn bool_prop(player: &Proxy<'_>, name: &str) -> bool {
    player.get_property::<bool>(name).await.unwrap_or(false)
}

/// Read the chosen player into a fresh [`Snapshot`] and send it upstream. `false`
/// when the receiver is gone and the thread should end.
async fn send_snapshot(
    conn: &Connection,
    short: &str,
    status: &mut Status,
    events: &Sender<Event>,
) -> bool {
    match read_snapshot(conn, short).await {
        Ok(snapshot) => {
            *status = snapshot.status;
            events.send(Event::Player(snapshot)).is_ok()
        }
        // Usually the player vanished mid-read; the next `NameOwnerChanged`
        // fixes the selection. A Notice per beat would only spam the Canvas.
        Err(e) => {
            tracing::warn!("reading {short} failed: {e}");
            true
        }
    }
}

/// Re-read `Position` and report it upstream.
async fn send_position(conn: &Connection, short: &str, events: &Sender<Event>) {
    if let Ok(player) = player_proxy(conn, short).await
        && let Ok(position_us) = player.get_property::<i64>("Position").await
    {
        let _ = events.send(Event::Position(position_us, Instant::now()));
    }
}

async fn run_command(conn: &Connection, short: &str, command: Command, events: &Sender<Event>) {
    let Ok(player) = player_proxy(conn, short).await else {
        notice(events, format!("{command:?}: no player at {short}"));
        return;
    };
    let result = match command {
        Command::Previous => player.call_method("Previous", &()).await,
        Command::PlayPause => player.call_method("PlayPause", &()).await,
        Command::Next => player.call_method("Next", &()).await,
        Command::SeekTo(position_us) => {
            match player
                .call_method("SetPosition", &(NO_TRACK, position_us))
                .await
            {
                Ok(reply) => Ok(reply),
                // Players without `SetPosition` still take a relative `Seek`.
                Err(_) => match player.get_property::<i64>("Position").await {
                    Ok(current_us) => {
                        player
                            .call_method("Seek", &(position_us - current_us))
                            .await
                    }
                    Err(e) => Err(e),
                },
            }
        }
    };
    // One Notice, then drop it: commands are never retried.
    if let Err(e) = result {
        notice(events, format!("{command:?} failed: {e}"));
    }
}

fn notice(events: &Sender<Event>, message: impl std::fmt::Display) {
    // A closed receiver means the application is going away; keep quiet.
    let _ = events.send(Event::Notice(message.to_string()));
}

fn status_from_str(playback_status: &str) -> Status {
    match playback_status {
        "Playing" => Status::Playing,
        "Paused" => Status::Paused,
        _ => Status::Stopped,
    }
}

fn track_from_metadata(metadata: &HashMap<String, OwnedVariant>) -> Track {
    Track {
        title: string_field(metadata, "xesam:title"),
        artists: metadata
            .get("xesam:artist")
            .and_then(|value| {
                Vec::<String>::try_from(value.clone())
                    .ok()
                    // Some players send a plain string instead of an array.
                    .or_else(|| String::try_from(value.clone()).ok().map(|a| vec![a]))
            })
            .unwrap_or_default(),
        album: string_field(metadata, "xesam:album"),
        length_us: metadata
            .get("mpris:length")
            .and_then(|value| i64::try_from(value.clone()).ok()),
        art_url: string_field(metadata, "mpris:artUrl"),
    }
}

fn string_field(metadata: &HashMap<String, OwnedVariant>, key: &str) -> Option<String> {
    metadata
        .get(key)
        .and_then(|value| String::try_from(value.clone()).ok())
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader},
        process::{Command as DaemonCommand, Stdio},
        sync::atomic::{AtomicBool, Ordering},
        sync::mpsc,
    };

    use zbus::{ObjectPath, Variant, interface, object_server::InterfaceRef};

    use super::*;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| (*n).to_owned()).collect()
    }

    fn priority(patterns: &[&str]) -> Vec<String> {
        patterns.iter().map(|p| (*p).to_owned()).collect()
    }

    #[test]
    fn priority_beats_status() {
        let live = names(&["chromium.1", "spotifyd"]);
        assert_eq!(
            select_name(&live, &priority(&["spotifyd", "chrom"]), |_| {
                Status::Playing
            }),
            Some("spotifyd".to_owned())
        );
    }

    #[test]
    fn playing_beats_paused_beats_stopped() {
        let live = names(&["chromium.a", "chromium.b", "chromium.c"]);
        let status = |name: &str| match name {
            "chromium.a" => Status::Playing,
            "chromium.b" => Status::Paused,
            _ => Status::Stopped,
        };
        assert_eq!(
            select_name(&live, &priority(&["chrom"]), status),
            Some("chromium.a".to_owned())
        );
        let status = |name: &str| match name {
            "chromium.b" => Status::Paused,
            _ => Status::Stopped,
        };
        assert_eq!(
            select_name(&live, &priority(&["chrom"]), status),
            Some("chromium.b".to_owned())
        );
    }

    #[test]
    fn ties_go_to_the_alphabetical_first() {
        let live = names(&["chromium.z", "chromium.a", "chromium.m"]);
        assert_eq!(
            select_name(&live, &priority(&["chrom"]), |_| Status::Playing),
            Some("chromium.a".to_owned())
        );
    }

    #[test]
    fn empty_priority_means_default() {
        let live = names(&["chromium.1", "ncspot"]);
        assert_eq!(
            select_name(&live, &[], |_| Status::Playing),
            Some("ncspot".to_owned())
        );
        let live = names(&["chromium.1"]);
        assert_eq!(
            select_name(&live, &[], |_| Status::Playing),
            Some("chromium.1".to_owned())
        );
    }

    #[test]
    fn no_live_name_gives_none() {
        assert_eq!(
            select_name(&[], &priority(&["spotify"]), |_| Status::Playing),
            None
        );
        assert_eq!(
            select_name(&names(&["vlc"]), &priority(&["spotify", "chrom"]), |_| {
                Status::Playing
            }),
            None
        );
    }

    #[test]
    fn patterns_match_case_insensitive_substrings() {
        let live = names(&["OrgName", "Spotify.x"]);
        assert_eq!(
            select_name(&live, &priority(&["SPOT"]), |_| Status::Stopped),
            Some("Spotify.x".to_owned())
        );
    }

    // A fake `org.mpris.MediaPlayer2` player, served on a private session bus the
    // test starts itself, watched by a real Player thread.
    struct FakeRoot;

    #[interface(name = "org.mpris.MediaPlayer2")]
    impl FakeRoot {
        #[zbus(property)]
        fn identity(&self) -> String {
            "FakePlayer".to_owned()
        }
    }

    struct FakePlayer {
        paused: AtomicBool,
    }

    #[interface(name = "org.mpris.MediaPlayer2.Player")]
    impl FakePlayer {
        #[zbus(property)]
        fn playback_status(&self) -> String {
            if self.paused.load(Ordering::Relaxed) {
                "Paused".to_owned()
            } else {
                "Playing".to_owned()
            }
        }

        #[zbus(property)]
        fn metadata(&self) -> HashMap<String, Variant<'static>> {
            HashMap::from([
                ("xesam:title".to_owned(), Variant::from("Fake Title")),
                (
                    "xesam:artist".to_owned(),
                    Variant::from(vec!["One".to_owned(), "Two".to_owned()]),
                ),
                ("xesam:album".to_owned(), Variant::from("Fake Album")),
                ("mpris:length".to_owned(), Variant::from(200_000_000_i64)),
            ])
        }

        #[zbus(property)]
        fn rate(&self) -> f64 {
            1.0
        }

        #[zbus(property)]
        fn can_go_next(&self) -> bool {
            true
        }

        #[zbus(property)]
        fn can_previous(&self) -> bool {
            false
        }

        #[zbus(property)]
        fn can_play(&self) -> bool {
            true
        }

        #[zbus(property)]
        fn can_pause(&self) -> bool {
            true
        }

        #[zbus(property)]
        fn can_seek(&self) -> bool {
            false
        }

        #[zbus(property)]
        fn position(&self) -> i64 {
            42_000_000
        }

        fn next(&self) {}

        fn previous(&self) {}

        fn play_pause(&self) {
            self.paused.fetch_xor(true, Ordering::Relaxed);
        }

        fn seek(&self, _offset_us: i64) {}

        fn set_position(&self, _track_id: ObjectPath<'_>, _position_us: i64) {}
    }

    enum FakeAction {
        TogglePause,
        EmitStatusChanged,
    }

    fn expect_player(events: &Receiver<Event>, status: Status) -> Snapshot {
        match events.recv_timeout(Duration::from_secs(10)) {
            Ok(Event::Player(snapshot)) => {
                assert_eq!(snapshot.status, status, "wrong status in {snapshot:?}");
                snapshot
            }
            other => panic!("expected a Player({status:?}) event, got {other:?}"),
        }
    }

    #[test]
    fn player_thread_watches_a_fake_player_on_a_private_bus() {
        let Ok(dir) = tempfile::tempdir() else {
            panic!("tempdir failed");
        };
        let address = format!("unix:path={}", dir.path().join("bus").display());
        let Ok(mut daemon) = DaemonCommand::new("dbus-daemon")
            .arg("--session")
            .arg("--nofork")
            .arg("--nopidfile")
            .arg(format!("--address={address}"))
            .arg("--print-address=1")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            eprintln!("skipping: no dbus-daemon on PATH");
            return;
        };
        let mut printed = String::new();
        let read = BufRead::read_line(
            &mut BufReader::new(daemon.stdout.take().expect("piped stdout")),
            &mut printed,
        )
        .expect("read the bus address");
        assert!(read > 0, "dbus-daemon exited before printing its address");
        let address = printed.trim().to_owned();

        // Serve the fake player on the private bus from a thread of its own.
        let (actions_tx, actions_rx) = async_channel::unbounded::<FakeAction>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        let server_address = address.clone();
        std::thread::Builder::new()
            .name("fake-player".to_owned())
            .spawn(move || {
                zbus::block_on(async move {
                    let conn = match ConnectionBuilder::address(server_address.as_str())
                        .name("org.mpris.MediaPlayer2.fake")
                        .serve_at(
                            MPRIS_PATH,
                            FakePlayer {
                                paused: AtomicBool::new(false),
                            },
                        )
                        .serve_at(MPRIS_PATH, FakeRoot)
                        .build()
                        .await
                    {
                        Ok(conn) => conn,
                        Err(e) => {
                            let _ = ready_tx.send(Err(e.to_string()));
                            return;
                        }
                    };
                    let iface: InterfaceRef<FakePlayer> = match conn
                        .object_server()
                        .interface::<_, FakePlayer>(MPRIS_PATH)
                        .await
                    {
                        Ok(iface) => iface,
                        Err(e) => {
                            let _ = ready_tx.send(Err(e.to_string()));
                            return;
                        }
                    };
                    let _ = ready_tx.send(Ok(()));
                    while let Ok(action) = actions_rx.recv().await {
                        match action {
                            FakeAction::TogglePause => {
                                iface.get().await.paused.fetch_xor(true, Ordering::Relaxed);
                            }
                            FakeAction::EmitStatusChanged => {
                                let _ = iface
                                    .get()
                                    .await
                                    .playback_status_changed(iface.signal_emitter())
                                    .await;
                            }
                        }
                    }
                    // Dropping the connection releases the name: the Player must
                    // see the vanish.
                });
            })
            .expect("spawn the fake player thread");
        ready_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("fake player startup timed out")
            .expect("fake player startup failed");

        let (events_tx, events_rx) = crossbeam_channel::unbounded::<Event>();
        let (commands_tx, commands_rx) = crossbeam_channel::unbounded::<Command>();
        let _handle = spawn_on(Some(address), priority(&["fake"]), events_tx, commands_rx)
            .expect("spawn the Player thread");

        // The initial selection is read into a full snapshot.
        let snapshot = expect_player(&events_rx, Status::Playing);
        assert_eq!(snapshot.name, "org.mpris.MediaPlayer2.fake");
        assert_eq!(snapshot.identity, "FakePlayer");
        assert_eq!(snapshot.track.title.as_deref(), Some("Fake Title"));
        assert_eq!(snapshot.track.artists, vec!["One", "Two"]);
        assert_eq!(snapshot.track.album.as_deref(), Some("Fake Album"));
        assert_eq!(snapshot.track.length_us, Some(200_000_000));
        assert_eq!(snapshot.track.art_url, None);
        assert_eq!(snapshot.rate, 1.0);
        assert!(snapshot.caps.can_go_next);
        assert!(!snapshot.caps.can_previous);
        assert!(snapshot.caps.can_play);
        assert!(snapshot.caps.can_pause);
        assert!(!snapshot.caps.can_seek);
        assert_eq!(snapshot.shuffle, None);
        assert_eq!(snapshot.loop_status, None);
        assert_eq!(snapshot.position_us, 42_000_000);

        // Each command is followed by a fresh snapshot.
        commands_tx.send(Command::Next).unwrap();
        expect_player(&events_rx, Status::Playing);
        commands_tx.send(Command::SeekTo(50_000_000)).unwrap();
        expect_player(&events_rx, Status::Playing);
        commands_tx.send(Command::PlayPause).unwrap();
        let snapshot = expect_player(&events_rx, Status::Paused);
        assert_eq!(snapshot.track.title.as_deref(), Some("Fake Title"));

        // A `PropertiesChanged` from the player also produces a fresh snapshot.
        actions_tx.send_blocking(FakeAction::TogglePause).unwrap();
        actions_tx
            .send_blocking(FakeAction::EmitStatusChanged)
            .unwrap();
        expect_player(&events_rx, Status::Playing);

        // The fake player goes away: `Vanished`, then no new selection.
        drop(actions_tx);
        match events_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Event::Vanished) => {}
            other => panic!("expected a Vanished event, got {other:?}"),
        }

        drop(commands_tx);
        let _ = daemon.kill();
        let _ = daemon.wait();
    }
}
