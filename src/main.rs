//! Pixamp's entry point: the command line, the threads, and the compositor loop.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use crossbeam_channel::unbounded;
use tracing_subscriber::EnvFilter;

use pixamp::config::{self, Config};
use pixamp::i18n;
use pixamp::model::Model;
use pixamp::spotify::{service, soloist};
use pixamp::{audio, look, palette, status, text, theme, wayland};

const USAGE: &str = "\
pixamp: a retro pixel controller and visualizer for Spotify playback

USAGE:
    pixamp [--monitor <description>] [--config <file>]
    pixamp auth soloist-key
    pixamp --version | --help

Shows on the monitor whose description contains the configured text (default
`XENEON EDGE`), read from ~/.config/pixamp/config.toml. `auth soloist-key`
reads the Spotify Soloist API key hidden from a terminal or from stdin and
passes it to Soloist's setup-api-key command.
";

fn main() {
    std::process::exit(run());
}

fn run() -> i32 {
    let mut monitor: Option<String> = None;
    let mut config_path: Option<PathBuf> = None;
    let mut auth_soloist_key = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--version" => {
                println!("pixamp {}", env!("CARGO_PKG_VERSION"));
                return 0;
            }
            "--help" | "-h" => {
                println!("{USAGE}");
                return 0;
            }
            "--monitor" => match args.next() {
                Some(value) => monitor = Some(value),
                None => return usage_error("--monitor needs a value"),
            },
            "--config" => match args.next() {
                Some(value) => config_path = Some(PathBuf::from(value)),
                None => return usage_error("--config needs a value"),
            },
            "auth" => match args.next() {
                Some(value) if value == "soloist-key" => auth_soloist_key = true,
                Some(value) => return usage_error(&format!("unknown auth command `{value}`")),
                None => return usage_error("auth needs a subcommand"),
            },
            other if other.starts_with("--monitor=") => {
                monitor = Some(other["--monitor=".len()..].to_string())
            }
            other if other.starts_with("--config=") => {
                config_path = Some(PathBuf::from(&other["--config=".len()..]))
            }
            other => return usage_error(&format!("unknown argument `{other}`")),
        }
    }

    if auth_soloist_key {
        return match auth_soloist_key_command(config_path.unwrap_or_else(config::default_path)) {
            Ok(()) => {
                println!(
                    "Spotify Soloist API key set. Dashboard: {} Downloads: {}",
                    soloist::DASHBOARD_URL,
                    soloist::DOWNLOADS_URL
                );
                0
            }
            Err(e) => {
                eprintln!("pixamp: {e}");
                1
            }
        };
    }

    if look::requested() {
        return match look::run() {
            Ok(code) => code,
            Err(e) => {
                eprintln!("pixamp: {e:#}");
                1
            }
        };
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();

    match start(monitor, config_path.unwrap_or_else(config::default_path)) {
        Ok(()) => 0,
        Err(e) => {
            tracing::error!("{e:#}");
            eprintln!("pixamp: {e:#}");
            1
        }
    }
}

fn usage_error(message: &str) -> i32 {
    eprintln!("pixamp: {message}\n\n{USAGE}");
    2
}

fn auth_soloist_key_command(config_path: PathBuf) -> Result<(), String> {
    let config = Config::load(&config_path)?;
    let binary = soloist::resolve_soloist_for_config(&config)?.path;
    let paths = soloist::SoloistPaths::from_config(&config);
    let key = soloist::read_hidden_key()?;
    soloist::setup_api_key(&binary, &paths, &key)
}

fn start(monitor: Option<String>, config_path: PathBuf) -> anyhow::Result<()> {
    let loaded = Config::load(&config_path);
    let config_error = loaded.as_ref().err().cloned();
    let mut config = loaded.unwrap_or_else(|e| {
        eprintln!("pixamp: {e}; using defaults");
        Config::default()
    });
    if let Some(monitor) = monitor {
        config.monitor = monitor;
    }
    tracing::info!(monitor = %config.monitor, language = %i18n::language(), "starting pixamp {}", env!("CARGO_PKG_VERSION"));

    let theme = theme::load_current();
    let palette = palette::derive(&theme);
    let watcher = theme::ThemeWatcher::new().context("watching the Omarchy theme")?;

    let (commands, commands_rx) = unbounded();
    let (ui_commands, ui_rx) = unbounded();
    let (worker_events, worker_rx) = unbounded();
    let spotify = service::spawn(
        config.clone(),
        commands.clone(),
        commands_rx,
        ui_rx,
        worker_events,
    )
    .context("starting the pixamp-spotify worker")?;
    let audio = audio::spawn().context("starting audio capture")?;
    let status = status::spawn();

    let state_path = config::state_path(&config.monitor);
    let today = chrono::Local::now().date_naive();
    let listening_seconds = config::load_listening(&state_path)
        .filter(|l| l.day == today)
        .map_or(0.0, |l| l.seconds);
    let mut model = Model::new(palette, listening_seconds, Instant::now());
    model.dim_after = Duration::from_secs(config.idle.dim_minutes.max(1) * 60);

    let (app_events, app_rx) = unbounded();
    let (wake_tx, wake_rx) = std::os::unix::net::UnixStream::pair()?;
    let wake_tx = Arc::new(wake_tx);
    // The Player thread's events reach the compositor loop through this hub,
    // which also wakes the loop for each one.
    {
        let wake_tx = Arc::clone(&wake_tx);
        let app_events = app_events.clone();
        std::thread::Builder::new()
            .name("pixamp-hub".into())
            .spawn(move || {
                let mut stream: &std::os::unix::net::UnixStream = &wake_tx;
                for event in worker_rx.iter() {
                    let _ = app_events.send(wayland::AppEvent::Worker(event));
                    let _ = stream.write(&[1]);
                }
            })?;
    }

    let text = text::Text::new()?;
    let app = wayland::App {
        config_error,
        config,
        model,
        text,
        events: app_rx,
        event_tx: app_events,
        commands,
        ui_commands,
        audio,
        status,
        theme: watcher,
        state_path,
        wake_tx,
        wake_rx,
    };
    let result = wayland::run(app);
    drop(spotify);
    result
}
