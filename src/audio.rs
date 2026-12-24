//! What the **Visualizer** hears: the sound on the desktop's default output.
//!
//! A PipeWire capture stream is connected to the monitor ports of the current
//! default sink (the system mix), and follows the default sink when it changes
//! (USB DAC to AirPods, for example). An FFT worker turns the samples into 48
//! log-spaced bands and publishes the latest [`Spectrum`] lock-free.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io::Cursor;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use pipewire as pw;
use rustfft::FftPlanner;
use rustfft::num_complex::Complex;
use triple_buffer::{Input, TripleBuffer};

/// Samples per FFT window.
const FFT_SIZE: usize = 2048;
/// How often the FFT worker looks for new samples.
const FFT_POLL: Duration = Duration::from_millis(16);
/// Without samples for this long, the Spectrum is flagged silent.
const SILENCE_TIMEOUT: Duration = Duration::from_millis(500);
/// First reconnect delay after a failing session.
const BACKOFF_START: Duration = Duration::from_millis(500);
/// Largest reconnect delay.
const BACKOFF_MAX: Duration = Duration::from_secs(5);
/// How long the first connection waits for the default-sink metadata.
const TARGET_WAIT: Duration = Duration::from_secs(3);
/// Upper bound on queued samples, so a stalled FFT worker cannot grow the
/// queue without end (~170 ms of 48 kHz stereo).
const MAX_QUEUED: usize = 8192;

/// The number of bands the Visualizer draws.
pub const BANDS: usize = 48;

/// The loudness of each band, 0.0 to 1.0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spectrum {
    pub level: [f32; BANDS],
    /// True while PipeWire delivers no samples (nothing is playing anywhere).
    pub silent: bool,
}

/// Read access to the latest Spectrum from the compositor thread.
pub struct Handle {
    reader: Arc<Mutex<triple_buffer::Output<Spectrum>>>,
}

impl Handle {
    /// The most recent Spectrum. Never blocks; the same value comes back until
    /// the audio threads publish a newer one.
    pub fn spectrum(&self) -> Spectrum {
        *lock(&self.reader).read()
    }
}

/// Start the audio threads and return the reader. The capture runs on its own
/// PipeWire main loop thread and the FFT on a worker ("pixamp-fft"); a PipeWire
/// restart reconnects with backoff from 0.5 s up to 5 s.
pub fn spawn() -> anyhow::Result<Handle> {
    pw::init();

    let (buffer, reader) = TripleBuffer::new(&Spectrum {
        level: [0.0; BANDS],
        silent: true,
    })
    .split();
    let shared = Arc::new(Shared {
        samples: Mutex::new(SampleQueue::default()),
        sample_rate: AtomicU32::new(48000),
        target: Mutex::new(None),
        error: Mutex::new(None),
        changed: Condvar::new(),
        quit: AtomicBool::new(false),
    });

    thread::Builder::new()
        .name("pixamp-fft".into())
        .spawn({
            let shared = Arc::clone(&shared);
            move || fft_worker(shared, buffer)
        })
        .context("failed to spawn the pixamp-fft thread")?;

    thread::Builder::new()
        .name("pixamp-audio-ctl".into())
        .spawn({
            let shared = Arc::clone(&shared);
            move || controller(shared)
        })
        .context("failed to spawn the audio controller thread")?;

    Ok(Handle {
        reader: Arc::new(Mutex::new(reader)),
    })
}

/// Take a lock ignoring a poisoned guard: a panic on one thread must not turn
/// every later audio update into a panic on the PipeWire callback thread.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default)]
struct SampleQueue {
    queue: VecDeque<f32>,
    last_sample: Option<Instant>,
}

/// State shared between the PipeWire session, the controller and the FFT
/// worker.
struct Shared {
    samples: Mutex<SampleQueue>,
    sample_rate: AtomicU32,
    /// Node name of the current default audio sink, from the `default`
    /// metadata object.
    target: Mutex<Option<String>>,
    /// Error that ended the current session.
    error: Mutex<Option<String>>,
    /// Signalled whenever `target` or `error` change.
    changed: Condvar,
    quit: AtomicBool,
}

/// Why a session ended.
#[derive(Debug)]
enum Outcome {
    Quit,
    /// The default sink changed; reconnect immediately.
    Retarget,
    Error(String),
}

fn controller(shared: Arc<Shared>) {
    let mut backoff = BACKOFF_START;
    while !shared.quit.load(Ordering::Relaxed) {
        let (outcome, streamed) = run_session(&shared);
        match outcome {
            Outcome::Quit => return,
            Outcome::Retarget => backoff = BACKOFF_START,
            Outcome::Error(message) => {
                if streamed {
                    // The session worked for a while; start over optimistically.
                    backoff = BACKOFF_START;
                } else {
                    tracing::warn!(message, backoff = ?backoff, "audio capture failed; reconnecting");
                    sleep_until(backoff, &shared.quit);
                    backoff = (backoff * 2).min(BACKOFF_MAX);
                }
            }
        }
    }
}

fn sleep_until(delay: Duration, quit: &AtomicBool) {
    let deadline = Instant::now() + delay;
    while !quit.load(Ordering::Relaxed) {
        let now = Instant::now();
        if now >= deadline {
            return;
        }
        thread::sleep((deadline - now).min(Duration::from_millis(100)));
    }
}

/// What `wait_for` decided.
enum Stop {
    Quit,
    Error(String),
    Ready,
    Timeout,
}

/// Block until `ready` holds on the shared state, the deadline passes, an
/// error arrives or a shutdown is requested. Wakes at least every 250 ms.
fn wait_for(
    shared: &Shared,
    my_target: &Option<String>,
    deadline: Instant,
    ready: &dyn Fn(&Option<String>, &Option<String>) -> bool,
) -> Stop {
    let mut error = lock(&shared.error);
    loop {
        if shared.quit.load(Ordering::Relaxed) {
            return Stop::Quit;
        }
        if let Some(message) = error.clone() {
            return Stop::Error(message);
        }
        let target = lock(&shared.target);
        if ready(&target, my_target) {
            return Stop::Ready;
        }
        let now = Instant::now();
        if now >= deadline {
            return Stop::Timeout;
        }
        let (guard, _) = shared
            .changed
            .wait_timeout(error, (deadline - now).min(Duration::from_millis(250)))
            .unwrap_or_else(PoisonError::into_inner);
        error = guard;
    }
}

/// Record a new default sink name and wake whoever waits for it.
fn update_target(shared: &Shared, name: Option<String>) {
    {
        let mut target = lock(&shared.target);
        if *target == name {
            return;
        }
        *target = name;
    }
    tracing::info!(target = ?lock(&shared.target), "default audio sink changed");
    shared.changed.notify_all();
}

/// Extract the sink name from a `default.audio.sink` metadata value, which is
/// JSON like `{"name": "alsa_output.foo", ...}`. Not a JSON parser on purpose:
/// only this one member is needed.
fn default_sink_name(value: Option<&str>) -> Option<String> {
    let value = value?;
    let pos = value.find("\"name\"")?;
    let rest = &value[pos + "\"name\"".len()..];
    let rest = rest.split_once(':')?.1.trim_start();
    let rest = rest.strip_prefix('"')?;
    let name = rest.split('"').next()?;
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

/// One PipeWire session: thread loop, core, metadata tracking and capture
/// stream, torn down cleanly on every exit path.
fn run_session(shared: &Arc<Shared>) -> (Outcome, bool) {
    *lock(&shared.error) = None;
    let streamed = Arc::new(AtomicBool::new(false));

    // SAFETY: pw_thread_loop_new has no documented preconditions beyond a
    // valid name; the crate marks the constructor unsafe pending review.
    let thread_loop = unsafe { pw::thread_loop::ThreadLoopRc::new(Some("pixamp-audio"), None) };
    let thread_loop = match thread_loop {
        Ok(tl) => tl,
        Err(e) => {
            tracing::warn!(error = %e, "cannot create the PipeWire thread loop");
            return (
                Outcome::Error("cannot create the PipeWire thread loop".into()),
                false,
            );
        }
    };
    thread_loop.start();

    // Everything created in here is dropped in reverse order while the
    // thread-loop lock is still held, on every `?` and on success alike.
    let session = || -> Result<Outcome, String> {
        use pw::spa::param::audio::{AudioFormat, AudioInfoRaw};
        use pw::spa::param::format::{MediaSubtype, MediaType};
        use pw::spa::param::{ParamType, format_utils};
        use pw::spa::utils::Direction;
        use pw::stream::StreamState;

        let guard = thread_loop.lock();
        let context = pw::context::ContextRc::new(&thread_loop, None).map_err(|e| e.to_string())?;
        let core = context.connect_rc(None).map_err(|e| e.to_string())?;

        let core_listener = core
            .add_listener_local()
            .error({
                let shared = shared.clone();
                move |id, _seq, res, message| {
                    tracing::warn!(id, res, message, "PipeWire core error");
                    *lock(&shared.error) = Some(message.to_string());
                    shared.changed.notify_all();
                }
            })
            .register();

        let registry = core.get_registry_rc().map_err(|e| e.to_string())?;
        let metadata_slot: Rc<
            RefCell<Option<(pw::metadata::Metadata, pw::metadata::MetadataListener)>>,
        > = Rc::new(RefCell::new(None));
        let metadata_bound = Rc::new(Cell::new(false));
        let registry_listener = registry
            .add_listener_local()
            .global({
                let registry = registry.clone();
                let metadata_slot = Rc::clone(&metadata_slot);
                let metadata_bound = metadata_bound.clone();
                let shared = shared.clone();
                move |global| {
                    if metadata_bound.get()
                        || global.type_.to_str() != "PipeWire:Interface:Metadata"
                    {
                        return;
                    }
                    let Some(props) = &global.props else {
                        return;
                    };
                    if props.get("metadata.name") != Some("default") {
                        return;
                    }
                    let metadata: pw::metadata::Metadata = match registry.bind(global) {
                        Ok(m) => m,
                        Err(e) => {
                            tracing::warn!(error = %e, "cannot bind the default metadata");
                            return;
                        }
                    };
                    let listener = metadata
                        .add_listener_local()
                        .property({
                            let shared = Arc::clone(&shared);
                            move |_subject, key, _type, value| {
                                if key == Some("default.audio.sink") {
                                    update_target(&shared, default_sink_name(value));
                                }
                                0
                            }
                        })
                        .register();
                    *metadata_slot.borrow_mut() = Some((metadata, listener));
                    metadata_bound.set(true);
                }
            })
            .register();
        drop(guard);

        // Give the metadata dump a moment to name the default sink, so the
        // first connection can pin target.object to it.
        let initial = lock(&shared.target).clone();
        match wait_for(
            shared,
            &initial,
            Instant::now() + TARGET_WAIT,
            &|target, _| target.is_some(),
        ) {
            Stop::Quit => return Ok(Outcome::Quit),
            Stop::Error(message) => return Ok(Outcome::Error(message)),
            _ => {}
        }
        let target = lock(&shared.target).clone();

        // The capture stream: F32 preferred, S16 fallback, stereo, at the
        // graph rate (rate is left unset so the graph rate is accepted).
        let enum_format = pw::spa::pod::object!(
            pw::spa::utils::SpaTypes::ObjectParamFormat,
            pw::spa::param::ParamType::EnumFormat,
            pw::spa::pod::property!(
                pw::spa::param::format::FormatProperties::MediaType,
                Id,
                MediaType::Audio
            ),
            pw::spa::pod::property!(
                pw::spa::param::format::FormatProperties::MediaSubtype,
                Id,
                MediaSubtype::Raw
            ),
            pw::spa::pod::property!(
                pw::spa::param::format::FormatProperties::AudioFormat,
                Choice,
                Enum,
                Id,
                AudioFormat::F32LE,
                AudioFormat::F32LE,
                AudioFormat::S16LE
            ),
            pw::spa::pod::property!(
                pw::spa::param::format::FormatProperties::AudioChannels,
                Int,
                2
            ),
        );
        let values: Vec<u8> = pw::spa::pod::serialize::PodSerializer::serialize(
            Cursor::new(Vec::new()),
            &pw::spa::pod::Value::Object(enum_format),
        )
        .map_err(|e| e.to_string())?
        .0
        .into_inner();
        let mut params = [pw::spa::pod::Pod::from_bytes(&values).unwrap()];

        let guard = thread_loop.lock();
        let mut props = pw::properties::properties! {
            *pw::keys::MEDIA_CLASS => "Stream/Input/Audio",
            *pw::keys::NODE_NAME => "pixamp",
            *pw::keys::APP_NAME => "pixamp",
        };
        props.insert(*pw::keys::STREAM_CAPTURE_SINK, "true");
        // PW_KEY_TARGET_OBJECT is not exported without the v0_3_44 feature.
        if let Some(name) = &target {
            props.insert("target.object", name.clone());
        }
        let stream =
            pw::stream::StreamBox::new(&core, "pixamp", props).map_err(|e| e.to_string())?;

        let stream_listener = stream
            .add_local_listener_with_user_data(StreamData::default())
            .param_changed({
                let shared = shared.clone();
                move |_stream, data, id, param| {
                    if id != ParamType::Format.as_raw() {
                        return;
                    }
                    let Some(param) = param else {
                        return;
                    };
                    let Ok((media_type, media_subtype)) = format_utils::parse_format(param) else {
                        return;
                    };
                    if media_type != MediaType::Audio || media_subtype != MediaSubtype::Raw {
                        return;
                    }
                    let mut info = AudioInfoRaw::new();
                    if info.parse(param).is_err() {
                        return;
                    }
                    data.format = info.format();
                    shared.sample_rate.store(info.rate(), Ordering::Relaxed);
                    tracing::info!(
                        rate = info.rate(),
                        channels = info.channels(),
                        format = ?info.format(),
                        "capture format negotiated"
                    );
                }
            })
            .process({
                let shared = shared.clone();
                move |stream, data| {
                    let stride = match data.format {
                        AudioFormat::F32LE => 4,
                        AudioFormat::S16LE => 2,
                        _ => return,
                    };
                    let Some(mut buffer) = stream.dequeue_buffer() else {
                        tracing::trace!("capture starved of buffers");
                        return;
                    };
                    let datas = buffer.datas_mut();
                    let Some(data) = datas.first_mut() else {
                        return;
                    };
                    let (offset, size) = {
                        let chunk = data.chunk();
                        (chunk.offset() as usize, chunk.size() as usize)
                    };
                    let Some(raw) = data.data() else {
                        return;
                    };
                    let end = offset.saturating_add(size).min(raw.len());
                    let start = offset.min(end);
                    let bytes = &raw[start..end];
                    let mut queue = lock(&shared.samples);
                    queue.last_sample = Some(Instant::now());
                    if stride == 4 {
                        for chunk in bytes.as_chunks::<4>().0 {
                            queue.queue.push_back(f32::from_le_bytes(*chunk));
                        }
                    } else {
                        for chunk in bytes.as_chunks::<2>().0 {
                            let s = i16::from_le_bytes(*chunk);
                            queue.queue.push_back(s as f32 / i16::MAX as f32);
                        }
                    }
                    while queue.queue.len() > MAX_QUEUED {
                        queue.queue.pop_front();
                    }
                }
            })
            .state_changed({
                let shared = shared.clone();
                let streamed = streamed.clone();
                move |_stream, _data, old, new| {
                    tracing::debug!(?old, ?new, "capture stream state");
                    match new {
                        StreamState::Streaming => streamed.store(true, Ordering::Relaxed),
                        StreamState::Error(message) => {
                            tracing::warn!(message, "capture stream error");
                            *lock(&shared.error) = Some(message);
                            shared.changed.notify_all();
                        }
                        _ => {}
                    }
                }
            })
            .register()
            .map_err(|e| e.to_string())?;

        stream
            .connect(
                Direction::Input,
                None,
                pw::stream::StreamFlags::AUTOCONNECT
                    | pw::stream::StreamFlags::MAP_BUFFERS
                    | pw::stream::StreamFlags::RT_PROCESS,
                &mut params,
            )
            .map_err(|e| e.to_string())?;
        drop(guard);

        // Run until shutdown, a PipeWire error or a default-sink change.
        let outcome = loop {
            match wait_for(
                shared,
                &target,
                Instant::now() + Duration::from_secs(3600),
                &|current, mine| current != mine,
            ) {
                Stop::Quit => break Outcome::Quit,
                Stop::Error(message) => break Outcome::Error(message),
                Stop::Ready => break Outcome::Retarget,
                Stop::Timeout => continue,
            }
        };

        // Tear everything down while the loop is locked, in creation order's
        // reverse: listeners before their proxies.
        let guard = thread_loop.lock();
        drop(stream_listener);
        drop(stream);
        drop(metadata_slot.borrow_mut().take());
        drop(registry_listener);
        drop(core_listener);
        drop(registry);
        drop(core);
        drop(context);
        drop(guard);
        Ok(outcome)
    };

    let result = session();
    thread_loop.stop();
    let streamed = streamed.load(Ordering::Relaxed);
    match result {
        Ok(outcome) => (outcome, streamed),
        Err(error) => {
            tracing::warn!(error, "audio session failed");
            (Outcome::Error(error), streamed)
        }
    }
}

/// The negotiated capture format, updated by `param_changed`.
struct StreamData {
    format: pw::spa::param::audio::AudioFormat,
}

impl Default for StreamData {
    fn default() -> Self {
        Self {
            format: pw::spa::param::audio::AudioFormat::Unknown,
        }
    }
}

/// Turn queued samples into a Spectrum every 16 ms.
fn fft_worker(shared: Arc<Shared>, mut input: Input<Spectrum>) {
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(FFT_SIZE);
    let window: Vec<f32> = (0..FFT_SIZE)
        .map(|n| {
            (0.5 * (1.0 - (2.0 * std::f64::consts::PI * n as f64 / FFT_SIZE as f64).cos())) as f32
        })
        .collect();
    // A full-scale sine lands at 1.0 after this scaling, whatever the
    // window's coherent gain is.
    let scale = 2.0 / (FFT_SIZE as f32 * window.iter().sum::<f32>() / FFT_SIZE as f32);

    let mut samples = vec![0.0f32; FFT_SIZE];
    let mut magnitudes = vec![0.0f32; FFT_SIZE];
    let mut frame = vec![Complex::new(0.0, 0.0); FFT_SIZE];
    let mut level = [0.0f32; BANDS];

    while !shared.quit.load(Ordering::Relaxed) {
        thread::sleep(FFT_POLL);
        let silent = {
            let mut queue = lock(&shared.samples);
            let silent = queue
                .last_sample
                .is_none_or(|t| t.elapsed() >= SILENCE_TIMEOUT);
            let ready = queue.queue.len();
            let skip = ready.saturating_sub(FFT_SIZE);
            let keep = ready - skip;
            samples[..FFT_SIZE - keep].fill(0.0);
            for (i, sample) in queue.queue.drain(skip..).enumerate() {
                samples[FFT_SIZE - keep + i] = sample;
            }
            silent
        };
        for (i, sample) in samples.iter().enumerate() {
            frame[i] = Complex::new(sample * window[i], 0.0);
        }
        fft.process(&mut frame);
        for (mag, bin) in magnitudes.iter_mut().zip(&frame) {
            *mag = bin.norm() * scale;
        }
        to_bands(
            &magnitudes,
            shared.sample_rate.load(Ordering::Relaxed),
            &mut level,
        );
        input.write(Spectrum { level, silent });
    }
}

/// The 49 edges of the bands: 35 Hz to 16 kHz, equally spaced logarithmically.
pub fn band_edges() -> [f32; BANDS + 1] {
    const F_MIN: f32 = 35.0;
    const F_MAX: f32 = 16000.0;
    let step = (F_MAX / F_MIN).ln() / BANDS as f32;
    let mut edges = [F_MIN; BANDS + 1];
    for (i, edge) in edges.iter_mut().enumerate().take(BANDS).skip(1) {
        *edge = F_MIN * (i as f32 * step).exp();
    }
    edges[BANDS] = F_MAX;
    edges
}

/// Reduce per-bin magnitudes (linear, one per FFT bin of a `bin_count`-sample
/// window at `sample_rate`) to band levels: a band is the loudest bin between
/// its edges, mapped from decibels so that -60 dBFS is 0.0 and 0 dBFS is 1.0,
/// clamped. Pure, and the unit-tested heart of the band mapping.
pub fn to_bands(magnitudes: &[f32], sample_rate: u32, out: &mut [f32; BANDS]) {
    let hz_per_bin = sample_rate as f32 / magnitudes.len() as f32;
    let edges = band_edges();
    for (band, level) in out.iter_mut().enumerate() {
        let first = ((edges[band] / hz_per_bin).ceil() as usize).min(magnitudes.len());
        let last = ((edges[band + 1] / hz_per_bin).ceil() as usize).min(magnitudes.len());
        let loudest = if first < last {
            magnitudes[first..last]
                .iter()
                .copied()
                .fold(0.0f32, f32::max)
        } else {
            0.0
        };
        *level = if loudest > 0.0 {
            ((20.0 * loudest.log10()) + 60.0) / 60.0
        } else {
            0.0
        }
        .clamp(0.0, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn band_edges_span_35hz_to_16khz_log_spaced() {
        let edges = band_edges();
        assert_eq!(edges[0], 35.0);
        assert_eq!(edges[BANDS], 16000.0);
        for pair in edges.windows(2) {
            assert!(pair[0] < pair[1], "edges not increasing: {pair:?}");
        }
    }

    #[test]
    fn to_bands_peaks_in_the_band_holding_the_bin() {
        const RATE: u32 = 48000;
        let mut magnitudes = vec![0.0f32; FFT_SIZE];
        let bin = ((1000.0 * FFT_SIZE as f32 / RATE as f32).round() as usize).min(FFT_SIZE - 1);
        magnitudes[bin] = 1.0;

        let mut level = [0.0f32; BANDS];
        to_bands(&magnitudes, RATE, &mut level);

        let freq = bin as f32 * RATE as f32 / FFT_SIZE as f32;
        let edges = band_edges();
        let band = edges
            .windows(2)
            .position(|w| w[0] <= freq && freq < w[1])
            .expect("bin frequency inside the band range");
        assert!(
            freq > 900.0 && freq < 1100.0,
            "bin chosen is near 1 kHz: {freq}"
        );
        assert!(
            (level[band] - 1.0).abs() < 1e-3,
            "the 1 kHz band should be at or near 1.0, got {}",
            level[band]
        );
        let loud: Vec<usize> = (0..BANDS).filter(|&b| level[b] > 0.0).collect();
        assert_eq!(loud, vec![band], "exactly the 1 kHz band should be loud");
        assert_eq!(level[0], 0.0, "bands far below 1 kHz are silent");
        assert_eq!(level[BANDS - 1], 0.0, "bands far above 1 kHz are silent");
    }

    #[test]
    fn to_bands_silence_is_zero() {
        let magnitudes = vec![0.0f32; FFT_SIZE];
        let mut level = [0.5f32; BANDS];
        to_bands(&magnitudes, 48000, &mut level);
        assert_eq!(level, [0.0; BANDS]);
    }

    #[test]
    fn default_sink_name_is_extracted_from_metadata_json() {
        assert_eq!(
            default_sink_name(Some(r#"{"name": "alsa_output.usb", "metaindex": 3}"#)).as_deref(),
            Some("alsa_output.usb")
        );
        assert_eq!(
            default_sink_name(Some(r#"{"index": 0, "name": "auto_null"}"#)).as_deref(),
            Some("auto_null")
        );
        assert_eq!(default_sink_name(Some("")), None);
        assert_eq!(default_sink_name(None), None);
    }
}
