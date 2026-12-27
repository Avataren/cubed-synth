//! A mixer playing on the default output device through cpal.
//!
//! The mixer lives in the device's callback. The game thread talks to it
//! through two lock-free rings: commands one way, events and released objects
//! the other. Meters, the frame clock and timing are published through
//! atomics, so reading them never waits on the audio thread.
//!
//! What another device gives (a microphone, a guitar) comes in by [`NativeHost::connect_input`]:
//! the thread that captures it fills the [`InputWriter`] it returns, and the callback hands the
//! mixer ([`Mixer::set_input`]) as much as each block needs (`input` has the rest of it).

use std::sync::atomic::{fence, AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use cubed_dsp::beat::{Beat, BEAT_WORDS};

use crate::input::{input_line, InputReader, InputWriter};
use crate::{
    Analysis, BusId, BusMeter, Capture, Command, Event, Mixer, MixerConfig, Returned, TapSet,
    TAP_FRAMES,
};

/// The callback renders at most this many frames between ring checks.
const CHUNK: usize = 1024;
/// Frames in a step of a synth's engine.
const STEP: u32 = 128;
/// Inputs that can be connected and taken away between two callbacks.
const INPUTS: usize = 16;

/// How long the device's delay is averaged over, in seconds: on a device that asks in uneven steps it
/// moves from callback to callback.
const LATENCY_SECONDS: f32 = 0.5;
/// A delay beyond this is a device's mistake, not a delay.
const LATENCY_MAX: Duration = Duration::from_secs(5);

/// The delay a callback's time stamps tell, in seconds: from the callback until what it writes is
/// heard. `None` for a device that does not know (both stamps the same, or the wrong way round).
fn told_latency(info: &cpal::OutputCallbackInfo) -> Option<f32> {
    let stamps = info.timestamp();
    stamps
        .playback
        .checked_duration_since(stamps.callback)
        .filter(|delay| !delay.is_zero() && *delay < LATENCY_MAX)
        .map(|delay| delay.as_secs_f32())
}

/// The averaged delay after a callback of `seconds` that told `told`; the first is taken as it is.
fn averaged_latency(average: f32, told: Option<f32>, seconds: f32) -> f32 {
    match told {
        None => average,
        Some(told) if average == 0.0 => told,
        Some(told) => average + (told - average) * (seconds / LATENCY_SECONDS).min(1.0),
    }
}

/// Sizes for [`NativeHost::open`], and what to ask the device for.
#[derive(Clone, Copy, Debug)]
pub struct HostConfig {
    pub max_voices: usize,
    pub max_buses: usize,
    pub max_clips: usize,
    /// The sample rate to ask the device for, in Hz. `None` is the device's own; a rate it cannot run
    /// falls back to that too (see [`NativeHost::sample_rate`] for the one that opened).
    pub sample_rate: Option<u32>,
    /// The output buffer to ask for, in frames: the less, the less delay and the less room for a busy
    /// moment. `None` is the device's default; a size outside what the device supports is brought inside
    /// it, and one it refuses falls back to the default.
    pub buffer_frames: Option<u32>,
    /// Commands that can wait for the next callback.
    pub command_capacity: usize,
    /// Events and released objects that can wait for the next `poll`.
    pub return_capacity: usize,
}

impl Default for HostConfig {
    fn default() -> Self {
        let mixer = MixerConfig::default();
        Self {
            max_voices: mixer.max_voices,
            max_buses: mixer.max_buses,
            max_clips: mixer.max_clips,
            sample_rate: None,
            buffer_frames: None,
            command_capacity: 4096,
            return_capacity: 4096,
        }
    }
}

/// The host's view of the audio thread.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HostStatus {
    pub sample_rate: u32,
    /// Frames rendered so far.
    pub frame: u64,
    pub voices: u32,
    /// The last callback's frames and how long it took.
    pub callback_frames: u32,
    pub callback_us: f32,
    /// The slowest callback since the previous `status` call.
    pub callback_max_us: f32,
    /// The last callback's time as a share of the audio it rendered (1 = no
    /// time to spare).
    pub load: f32,
    pub rejected_commands: u64,
    pub dropped_events: u64,
    /// Objects freed on the audio thread because a queue was full.
    pub freed_on_audio_thread: u64,
    /// Stream errors that did not stop the output (a reroute, denied
    /// realtime scheduling).
    pub warnings: u64,
    /// The device went away or the stream broke; the host must be reopened.
    pub failed: bool,
}

/// The audio thread's work since the stream began. Two readings give the load between them
/// ([`load_since`](HostWork::load_since)), which one callback's time ([`HostStatus::load`]) is too
/// restless for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostWork {
    /// Frames rendered.
    pub frames: u64,
    /// Time spent rendering them.
    pub busy_ns: u64,
    /// Callbacks that took longer than the audio they rendered: sound was lost, or nearly.
    pub late: u64,
}

impl HostWork {
    /// The share of its time the audio thread was busy since `earlier` (1 = all of it). `None` if
    /// nothing was rendered in between, or `earlier` is another stream's.
    pub fn load_since(&self, earlier: &HostWork, sample_rate: u32) -> Option<f32> {
        let frames = self.frames.checked_sub(earlier.frames).filter(|&n| n > 0)?;
        let busy = self.busy_ns.checked_sub(earlier.busy_ns)?;
        Some((busy as f64 * 1e-9 * f64::from(sample_rate) / frames as f64) as f32)
    }
}

enum Back {
    Event(Event),
    Returned(Returned),
    Input(Box<InputReader>),
}

struct Shared {
    frame: AtomicU64,
    voices: AtomicU32,
    /// Per bus slot: exists (0/1), peak left, peak right, RMS left, RMS right
    /// (f32 bits).
    meters: Box<[AtomicU32]>,
    callback_frames: AtomicU32,
    /// The device's delay in seconds (f32 bits), 0 until it has told one.
    latency: AtomicU32,
    callback_ns: AtomicU64,
    callback_max_ns: AtomicU64,
    /// See [`HostWork`]; written by the callback alone.
    busy_ns: AtomicU64,
    late: AtomicU64,
    rejected_commands: AtomicU64,
    dropped_events: AtomicU64,
    freed_on_audio_thread: AtomicU64,
    warnings: AtomicU64,
    failed: AtomicBool,
    beat: BeatCell,
}

/// Where the beat is, from the audio thread to the others: a reader that comes while it is
/// written looks again.
#[derive(Default)]
struct BeatCell {
    /// Odd while the words are written.
    turn: AtomicU32,
    words: [AtomicU64; BEAT_WORDS],
}

impl BeatCell {
    fn store(&self, beat: &Beat) {
        let turn = self.turn.load(Ordering::Relaxed);
        self.turn.store(turn.wrapping_add(1), Ordering::Relaxed);
        fence(Ordering::Release);
        for (cell, word) in self.words.iter().zip(beat.to_words()) {
            cell.store(word.to_bits(), Ordering::Relaxed);
        }
        self.turn.store(turn.wrapping_add(2), Ordering::Release);
    }

    /// `None` before the first one, and if every look met a writer.
    fn load(&self, rate: f32) -> Option<Beat> {
        for _ in 0..100 {
            let turn = self.turn.load(Ordering::Acquire);
            if turn == 0 {
                return None;
            }
            let words =
                std::array::from_fn(|i| f64::from_bits(self.words[i].load(Ordering::Relaxed)));
            fence(Ordering::Acquire);
            if turn % 2 == 0 && turn == self.turn.load(Ordering::Relaxed) {
                return Some(Beat::from_words(&words, rate));
            }
            std::hint::spin_loop();
        }
        None
    }
}

const METER_FIELDS: usize = 5;

impl Shared {
    fn new(max_buses: usize) -> Shared {
        Shared {
            frame: AtomicU64::new(0),
            voices: AtomicU32::new(0),
            meters: (0..max_buses * METER_FIELDS)
                .map(|_| AtomicU32::new(0))
                .collect(),
            callback_frames: AtomicU32::new(0),
            latency: AtomicU32::new(0),
            callback_ns: AtomicU64::new(0),
            callback_max_ns: AtomicU64::new(0),
            busy_ns: AtomicU64::new(0),
            late: AtomicU64::new(0),
            rejected_commands: AtomicU64::new(0),
            dropped_events: AtomicU64::new(0),
            freed_on_audio_thread: AtomicU64::new(0),
            warnings: AtomicU64::new(0),
            failed: AtomicBool::new(false),
            beat: BeatCell::default(),
        }
    }
}

/// The input the callback reads, and the one that takes its place once it has faded out.
struct Inputs {
    changes: rtrb::Consumer<Option<Box<InputReader>>>,
    now: Option<Box<InputReader>>,
    next: Option<Box<InputReader>>,
}

impl Inputs {
    /// Takes what the host connected or took away, and tells the input how many frames this
    /// callback has. What is done with goes to `free`.
    fn begin(&mut self, frames: usize, mut free: impl FnMut(Box<InputReader>)) {
        while let Ok(change) = self.changes.pop() {
            if let Some(now) = &mut self.now {
                now.close();
            }
            if let Some(never) = std::mem::replace(&mut self.next, change) {
                free(never);
            }
        }
        if self.now.as_ref().is_none_or(|now| now.is_over()) {
            if let Some(old) = std::mem::replace(&mut self.now, self.next.take()) {
                free(old);
            }
        }
        if let Some(now) = &mut self.now {
            now.begin(frames);
        }
    }
}

/// What the device callback owns.
struct Callback {
    mixer: Mixer,
    inputs: Inputs,
    commands: rtrb::Consumer<Command>,
    back: rtrb::Producer<Back>,
    shared: Arc<Shared>,
    left: Vec<f32>,
    right: Vec<f32>,
    channels: usize,
    sample_rate: f32,
    /// The device's delay in seconds (`averaged_latency`), 0 until it has told one.
    latency: f32,
    /// Released objects the full return ring could not take, kept for the
    /// next callback instead of being freed here.
    lost: u64,
}

impl Callback {
    fn fill<T: SizedSample + FromSample<f32>>(
        &mut self,
        data: &mut [T],
        info: &cpal::OutputCallbackInfo,
    ) {
        let started = Instant::now();
        while let Ok(command) = self.commands.pop() {
            self.mixer.apply(command);
        }
        let channels = self.channels.max(1);
        let frames = data.len() / channels;
        let seconds = frames as f32 / self.sample_rate;
        // The first callback finds the device empty: what it tells is not the delay to come.
        if self.mixer.frame() > 0 {
            self.latency = averaged_latency(self.latency, told_latency(info), seconds);
        }
        let mut freed = 0;
        let back = &mut self.back;
        self.inputs.begin(frames, |input| {
            if back.push(Back::Input(input)).is_err() {
                freed += 1;
            }
        });
        // (The mixer is given an input for one of its own blocks at a time.)
        let most = match self.inputs.now {
            Some(_) => self.mixer.config().max_block.min(CHUNK),
            None => CHUNK,
        };
        let mut done = 0;
        while done < frames {
            let n = (frames - done).min(most);
            if let Some(input) = &mut self.inputs.now {
                let (left, right) = (&mut self.left[..n], &mut self.right[..n]);
                if input.read(left, right) {
                    self.mixer.set_input(left, right);
                }
            }
            self.mixer
                .process(&mut self.left[..n], &mut self.right[..n]);
            let out = &mut data[done * channels..(done + n) * channels];
            for (i, frame) in out.chunks_exact_mut(channels).enumerate() {
                let (l, r) = (self.left[i], self.right[i]);
                if channels == 1 {
                    frame[0] = T::from_sample(0.5 * (l + r));
                    continue;
                }
                frame[0] = T::from_sample(l);
                frame[1] = T::from_sample(r);
                for extra in &mut frame[2..] {
                    *extra = T::from_sample(0.0);
                }
            }
            done += n;
        }

        let back = &mut self.back;
        let mut lost = 0;
        self.mixer.drain_events(|event| {
            if back.push(Back::Event(event)).is_err() {
                lost += 1;
            }
        });
        self.mixer.take_returned(|item| {
            // A full ring hands the item back; it is then freed here, which is
            // what the ring is sized to avoid.
            if back.push(Back::Returned(item)).is_err() {
                freed += 1;
            }
        });
        self.lost += lost;
        self.publish(started, frames, freed);
    }

    fn publish(&self, started: Instant, frames: usize, freed: u64) {
        let shared = &self.shared;
        let stats = self.mixer.stats();
        shared.frame.store(self.mixer.frame(), Ordering::Relaxed);
        shared.voices.store(stats.voices, Ordering::Relaxed);
        shared.beat.store(&self.mixer.beat());
        for (i, cell) in shared
            .meters
            .as_chunks::<METER_FIELDS>()
            .0
            .iter()
            .enumerate()
        {
            let meter = self.mixer.meter(BusId(i as u16));
            let m = meter.unwrap_or_default();
            cell[0].store(meter.is_some() as u32, Ordering::Relaxed);
            cell[1].store(m.peak[0].to_bits(), Ordering::Relaxed);
            cell[2].store(m.peak[1].to_bits(), Ordering::Relaxed);
            cell[3].store(m.rms[0].to_bits(), Ordering::Relaxed);
            cell[4].store(m.rms[1].to_bits(), Ordering::Relaxed);
        }
        shared
            .rejected_commands
            .store(stats.rejected_commands, Ordering::Relaxed);
        shared
            .dropped_events
            .store(stats.dropped_events + self.lost, Ordering::Relaxed);
        shared
            .freed_on_audio_thread
            .fetch_add(freed, Ordering::Relaxed);
        let elapsed = started.elapsed().as_nanos() as u64;
        shared
            .callback_frames
            .store(frames as u32, Ordering::Relaxed);
        shared
            .latency
            .store(self.latency.to_bits(), Ordering::Relaxed);
        shared.callback_ns.store(elapsed, Ordering::Relaxed);
        shared.callback_max_ns.fetch_max(elapsed, Ordering::Relaxed);
        shared.busy_ns.fetch_add(elapsed, Ordering::Relaxed);
        if elapsed as f64 * 1e-9 * f64::from(self.mixer.config().sample_rate) > frames as f64 {
            shared.late.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// A mixer playing on the default output device.
pub struct NativeHost {
    _stream: cpal::Stream,
    commands: rtrb::Producer<Command>,
    inputs: rtrb::Producer<Option<Box<InputReader>>>,
    /// What the connected input tells of itself.
    input: Option<Arc<crate::input::Shared>>,
    back: rtrb::Consumer<Back>,
    shared: Arc<Shared>,
    sample_rate: u32,
    device_name: String,
    /// The fixed buffer the stream was opened with, in frames (`None`: the device's default).
    buffer_frames: Option<u32>,
    /// The taps the host has switched on (see `enable_tap`).
    taps: TapSet,
}

/// What the default output device can run, for a settings page to offer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutputCapabilities {
    pub device_name: String,
    /// The rate the device runs at unless asked otherwise.
    pub default_rate: u32,
    /// The common rates the device runs, ascending, with its default among them.
    pub rates: Vec<u32>,
    /// The smallest and largest output buffer it accepts, in frames, when it says.
    pub buffer_frames: Option<(u32, u32)>,
}

/// The sample rates a settings page offers, when the device can run them.
const COMMON_RATES: [u32; 11] = [
    8_000, 11_025, 16_000, 22_050, 32_000, 44_100, 48_000, 88_200, 96_000, 176_400, 192_000,
];

/// The common rates inside any of the `ranges` (min, max inclusive), and `default`, ascending.
fn rates_within(ranges: &[(u32, u32)], default: u32) -> Vec<u32> {
    let mut rates: Vec<u32> = COMMON_RATES
        .iter()
        .copied()
        .filter(|rate| ranges.iter().any(|(min, max)| min <= rate && rate <= max))
        .collect();
    rates.push(default);
    rates.sort_unstable();
    rates.dedup();
    rates
}

/// The buffer to open with: `want` frames brought inside the device's range, or the default.
fn buffer_for(want: Option<u32>, supported: &cpal::SupportedBufferSize) -> cpal::BufferSize {
    match (want.filter(|frames| *frames > 0), supported) {
        (Some(frames), cpal::SupportedBufferSize::Range { min, max }) => {
            cpal::BufferSize::Fixed(frames.clamp(*min, *max))
        }
        (Some(frames), cpal::SupportedBufferSize::Unknown) => cpal::BufferSize::Fixed(frames),
        (None, _) => cpal::BufferSize::Default,
    }
}

/// Whether the stream builder below handles samples of this format.
fn handled(format: cpal::SampleFormat) -> bool {
    matches!(
        format,
        cpal::SampleFormat::F32
            | cpal::SampleFormat::I16
            | cpal::SampleFormat::U16
            | cpal::SampleFormat::I32
    )
}

/// The configuration to open: the device's default, or the same shape (channels and sample format when it
/// has them, else any it can handle) at the rate `want` when the device runs that.
fn choose_config(
    device: &cpal::Device,
    default: cpal::SupportedStreamConfig,
    want: Option<u32>,
) -> cpal::SupportedStreamConfig {
    let Some(want) = want else { return default };
    if default.sample_rate() == want {
        return default;
    }
    let Ok(ranges) = device.supported_output_configs() else {
        return default;
    };
    let mut other_format = None;
    for range in ranges {
        if range.min_sample_rate() > want
            || want > range.max_sample_rate()
            || range.channels() != default.channels()
        {
            continue;
        }
        if range.sample_format() == default.sample_format() {
            return range.with_sample_rate(want);
        }
        if other_format.is_none() && handled(range.sample_format()) {
            other_format = Some(range.with_sample_rate(want));
        }
    }
    other_format.unwrap_or(default)
}

/// What the default output device runs, without opening it.
pub fn output_capabilities() -> Result<OutputCapabilities, String> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or("no audio output device")?;
    let device_name = device
        .description()
        .map(|d| d.to_string())
        .unwrap_or_else(|_| "unknown device".to_string());
    let default = device
        .default_output_config()
        .map_err(|e| format!("cannot query {device_name}: {e}"))?;
    let mut ranges = Vec::new();
    let mut buffers: Option<(u32, u32)> = None;
    if let Ok(configs) = device.supported_output_configs() {
        for range in
            configs.filter(|r| r.channels() == default.channels() && handled(r.sample_format()))
        {
            ranges.push((range.min_sample_rate(), range.max_sample_rate()));
            if let cpal::SupportedBufferSize::Range { min, max } = range.buffer_size() {
                buffers =
                    Some(buffers.map_or((*min, *max), |(lo, hi)| (lo.min(*min), hi.max(*max))));
            }
        }
    }
    let default_rate = default.sample_rate();
    Ok(OutputCapabilities {
        device_name,
        default_rate,
        rates: rates_within(&ranges, default_rate),
        buffer_frames: buffers,
    })
}

impl NativeHost {
    /// Opens the default output device and starts a mixer on it with only the master bus: at the rate
    /// and with the buffer the config asks for when the device allows them, at its own otherwise.
    pub fn open(config: HostConfig) -> Result<NativeHost, String> {
        let wanted = config.buffer_frames.filter(|frames| *frames > 0);
        match Self::open_with(&config, wanted) {
            // A device that refuses the buffer size still plays, with its own.
            Err(error) if wanted.is_some() => Self::open_with(&config, None).map_err(|_| error),
            result => result,
        }
    }

    fn open_with(config: &HostConfig, buffer: Option<u32>) -> Result<NativeHost, String> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or("no audio output device")?;
        let device_name = device
            .description()
            .map(|d| d.to_string())
            .unwrap_or_else(|_| "unknown device".to_string());
        let default = device
            .default_output_config()
            .map_err(|e| format!("cannot query {device_name}: {e}"))?;
        let supported = choose_config(&device, default, config.sample_rate);
        let sample_rate = supported.sample_rate();
        let channels = supported.channels();
        let buffer_size = buffer_for(buffer, supported.buffer_size());
        let fixed = match buffer_size {
            cpal::BufferSize::Fixed(frames) => Some(frames),
            cpal::BufferSize::Default => None,
        };
        let stream_config = cpal::StreamConfig {
            channels,
            sample_rate,
            buffer_size,
        };

        let mixer = Mixer::new(MixerConfig {
            sample_rate: sample_rate as f32,
            max_voices: config.max_voices,
            max_buses: config.max_buses,
            max_clips: config.max_clips,
            ..MixerConfig::default()
        });
        let max_buses = mixer.config().max_buses;
        let (commands, commands_rx) = rtrb::RingBuffer::new(config.command_capacity.max(1));
        let (back_tx, back) = rtrb::RingBuffer::new(config.return_capacity.max(1));
        let shared = Arc::new(Shared::new(max_buses));
        let (inputs, changes) = rtrb::RingBuffer::new(INPUTS);
        let mut callback = Callback {
            mixer,
            inputs: Inputs {
                changes,
                now: None,
                next: None,
            },
            commands: commands_rx,
            back: back_tx,
            shared: shared.clone(),
            left: vec![0.0; CHUNK],
            right: vec![0.0; CHUNK],
            channels: channels as usize,
            sample_rate: sample_rate as f32,
            latency: 0.0,
            lost: 0,
        };
        let errors = shared.clone();
        let on_error = move |error: cpal::Error| match error.kind() {
            cpal::ErrorKind::DeviceNotAvailable
            | cpal::ErrorKind::HostUnavailable
            | cpal::ErrorKind::StreamInvalidated => errors.failed.store(true, Ordering::Relaxed),
            _ => {
                errors.warnings.fetch_add(1, Ordering::Relaxed);
            }
        };

        let format = supported.sample_format();
        let stream = match format {
            cpal::SampleFormat::F32 => device.build_output_stream(
                stream_config,
                move |data: &mut [f32], info: &cpal::OutputCallbackInfo| callback.fill(data, info),
                on_error,
                None,
            ),
            cpal::SampleFormat::I16 => device.build_output_stream(
                stream_config,
                move |data: &mut [i16], info: &cpal::OutputCallbackInfo| callback.fill(data, info),
                on_error,
                None,
            ),
            cpal::SampleFormat::U16 => device.build_output_stream(
                stream_config,
                move |data: &mut [u16], info: &cpal::OutputCallbackInfo| callback.fill(data, info),
                on_error,
                None,
            ),
            cpal::SampleFormat::I32 => device.build_output_stream(
                stream_config,
                move |data: &mut [i32], info: &cpal::OutputCallbackInfo| callback.fill(data, info),
                on_error,
                None,
            ),
            other => {
                return Err(format!(
                    "{device_name} wants {other:?} samples, which are not supported"
                ))
            }
        }
        .map_err(|e| format!("cannot open {device_name}: {e}"))?;
        stream
            .play()
            .map_err(|e| format!("cannot start {device_name}: {e}"))?;

        Ok(NativeHost {
            _stream: stream,
            commands,
            inputs,
            input: None,
            back,
            shared,
            sample_rate,
            device_name,
            buffer_frames: fixed,
            taps: TapSet::new(max_buses),
        })
    }

    /// The fixed buffer the stream was opened with, in frames; `None` when it runs on the device's own.
    pub fn buffer_frames(&self) -> Option<u32> {
        self.buffer_frames
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    /// Queues a command for the next callback; gives it back if the queue is
    /// full.
    // A command is large (a sound effect travels as plain data, so the audio
    // thread never frees it), and it comes back by value to be retried.
    #[allow(clippy::result_large_err)]
    pub fn send(&mut self, command: Command) -> Result<(), Command> {
        self.commands.push(command).map_err(|e| match e {
            rtrb::PushError::Full(command) => command,
        })
    }

    /// Hands over the events since the last call, frees what the mixer let
    /// go of, and passes finished recordings to `on_capture`.
    pub fn poll(
        &mut self,
        mut on_event: impl FnMut(Event),
        mut on_capture: impl FnMut(Box<Capture>),
    ) {
        while let Ok(item) = self.back.pop() {
            match item {
                Back::Event(event) => on_event(event),
                Back::Returned(Returned::Capture(capture)) => on_capture(capture),
                Back::Returned(other) => drop(other),
                Back::Input(input) => drop(input),
            }
        }
    }

    /// The output's delay in seconds: from the moment the device asks for a block until the block's
    /// first frame is heard. What the device tells with each callback, averaged over half a second; for
    /// one that tells nothing, one buffer. `None` before the first callback.
    pub fn output_latency(&self) -> Option<f64> {
        let told = f32::from_bits(self.shared.latency.load(Ordering::Relaxed));
        if told > 0.0 {
            return Some(f64::from(told));
        }
        let frames = self.shared.callback_frames.load(Ordering::Relaxed);
        (frames > 0).then(|| f64::from(frames) / f64::from(self.sample_rate.max(1)))
    }

    /// How long the blocks are that the device asks for, in seconds; 0 before the first.
    pub fn block_seconds(&self) -> f64 {
        let frames = self.shared.callback_frames.load(Ordering::Relaxed);
        f64::from(frames) / f64::from(self.sample_rate.max(1))
    }

    /// Connects an input: what the thread that captures it pushes into the writer, frames of
    /// `channels` (1 or 2) at `rate` a second by that device's clock, is what every source of the
    /// mixer hears ([`crate::Source::hear`]). One that is connected already fades out and makes
    /// room. It is heard some 0.2 s after the first frames. When the writer says that it
    /// [`is_abandoned`](InputWriter::is_abandoned), nobody listens to it any more.
    pub fn connect_input(&mut self, rate: f64, channels: usize) -> Result<InputWriter, String> {
        if !(1_000.0..=768_000.0).contains(&rate) || !(1..=2).contains(&channels) {
            return Err(format!("no input has {channels} channels at {rate} Hz"));
        }
        let (writer, reader) = input_line(rate, channels, f64::from(self.sample_rate));
        let shared = reader.shared();
        self.inputs
            .push(Some(Box::new(reader)))
            .map_err(|_| "the output does not run".to_string())?;
        self.input = Some(shared);
        Ok(writer)
    }

    /// Takes the input away, with a fade. Fails if the output does not run.
    pub fn disconnect_input(&mut self) -> Result<(), String> {
        self.input = None;
        self.inputs
            .push(None)
            .map_err(|_| "the output does not run".to_string())
    }

    /// The input's delay in seconds, at most: from the moment a frame is at the input until the
    /// callback begins that plays it, and the 127 frames that a synth or a song can be late where
    /// the callback's frames are no multiple of 128.
    /// [`output_latency`](NativeHost::output_latency) goes on from there, so the two together are
    /// the way from in to out, but for what the converters of the input take (its device tells
    /// that, if anybody does). `None` while nothing of an input is played: none is connected, it
    /// was only just, or it stands still.
    pub fn input_latency(&self) -> Option<f64> {
        let delay = self.input.as_ref()?.delay()?;
        let frames = self.shared.callback_frames.load(Ordering::Relaxed);
        Some(delay + f64::from(late_frames(frames)) / f64::from(self.sample_rate.max(1)))
    }

    /// How often the connected input was too late, so that a gap was heard.
    pub fn input_gaps(&self) -> u32 {
        self.input.as_ref().map_or(0, |input| input.gaps())
    }

    /// Frames rendered so far.
    pub fn frame(&self) -> u64 {
        self.shared.frame.load(Ordering::Relaxed)
    }

    /// The bus's latest meter, if it exists.
    pub fn meter(&self, bus: BusId) -> Option<BusMeter> {
        let start = bus.0 as usize * METER_FIELDS;
        let cell = self.shared.meters.get(start..start + METER_FIELDS)?;
        let f = |i: usize| f32::from_bits(cell[i].load(Ordering::Relaxed));
        (cell[0].load(Ordering::Relaxed) == 1).then(|| BusMeter {
            peak: [f(1), f(2)],
            rms: [f(3), f(4)],
        })
    }

    /// Switches the bus's tap on (`true`) or off: the bus keeps its latest 4,096
    /// frames after its fader for [`Analysis::scope`], at the cost of a copy
    /// per block, and costs nothing while it is off. The bus must exist (create
    /// it first). Switching on a bus that has one starts it afresh. Fails if the
    /// command queue is full or the bus slot is beyond the mixer's.
    pub fn enable_tap(&mut self, bus: BusId, enable: bool) -> Result<(), String> {
        if !enable {
            self.taps.disable(bus);
            return self
                .send(Command::SetTap(bus, None))
                .map_err(|_| "the command queue is full".to_string());
        }
        let tap = self
            .taps
            .enable(bus, TAP_FRAMES)
            .ok_or_else(|| format!("bus {} is beyond the mixer's buses", bus.0))?;
        self.send(Command::SetTap(bus, Some(tap))).map_err(|_| {
            self.taps.disable(bus);
            "the command queue is full".to_string()
        })
    }

    /// Whether the bus's tap is switched on.
    pub fn tap_enabled(&self, bus: BusId) -> bool {
        self.taps.get(bus).is_some()
    }

    /// Timing and counters; resets the slowest-callback figure.
    pub fn status(&self) -> HostStatus {
        let s = &self.shared;
        let frames = s.callback_frames.load(Ordering::Relaxed);
        let ns = s.callback_ns.load(Ordering::Relaxed);
        let budget_ns = frames as f64 / self.sample_rate as f64 * 1e9;
        HostStatus {
            sample_rate: self.sample_rate,
            frame: s.frame.load(Ordering::Relaxed),
            voices: s.voices.load(Ordering::Relaxed),
            callback_frames: frames,
            callback_us: ns as f32 / 1000.0,
            callback_max_us: s.callback_max_ns.swap(0, Ordering::Relaxed) as f32 / 1000.0,
            load: if budget_ns > 0.0 {
                (ns as f64 / budget_ns) as f32
            } else {
                0.0
            },
            rejected_commands: s.rejected_commands.load(Ordering::Relaxed),
            dropped_events: s.dropped_events.load(Ordering::Relaxed),
            freed_on_audio_thread: s.freed_on_audio_thread.load(Ordering::Relaxed),
            warnings: s.warnings.load(Ordering::Relaxed),
            failed: s.failed.load(Ordering::Relaxed),
        }
    }

    /// The audio thread's work so far; costs three loads.
    pub fn work(&self) -> HostWork {
        let s = &self.shared;
        HostWork {
            frames: s.frame.load(Ordering::Relaxed),
            busy_ns: s.busy_ns.load(Ordering::Relaxed),
            late: s.late.load(Ordering::Relaxed),
        }
    }

    /// Where the beat is ([`Mixer::beat`]) after the block that was rendered last, for a synth that is built to
    /// take the place of one that plays (`SynthSource::from_patch_on`). `None` before the first block.
    pub fn beat(&self) -> Option<Beat> {
        self.shared.beat.load(self.sample_rate as f32)
    }

    pub fn failed(&self) -> bool {
        self.shared.failed.load(Ordering::Relaxed)
    }
}

impl Analysis for NativeHost {
    fn sample_rate(&self) -> f32 {
        self.sample_rate as f32
    }

    fn scope(&self, bus: BusId, left: &mut [f32], right: &mut [f32]) -> usize {
        self.taps.scope(bus, left, right)
    }

    fn scope_position(&self, bus: BusId) -> u64 {
        self.taps.position(bus)
    }

    fn levels(&self, bus: BusId) -> Option<BusMeter> {
        self.meter(bus)
    }
}

#[cfg(test)]
mod beat_tests {
    use super::*;

    #[test]
    fn a_beat_is_read_whole_while_it_is_written() {
        let cell = Arc::new(BeatCell::default());
        assert_eq!(cell.load(48_000.0), None);
        let beat = |i: u64| Beat::running(60.0 + i as f64, 3.0 * i as f64, 48_000.0);
        cell.store(&beat(1));
        let writer = {
            let cell = Arc::clone(&cell);
            std::thread::spawn(move || (1..200_000).for_each(|i| cell.store(&beat(i % 100))))
        };
        let mut seen = 0;
        while !writer.is_finished() {
            if let Some(read) = cell.load(48_000.0) {
                let i = read.bpm(0) - 60.0;
                assert_eq!(read, beat(i as u64));
                seen += 1;
            }
        }
        writer.join().unwrap();
        assert!(seen > 0);
        assert_eq!(cell.load(48_000.0), Some(beat(199_999 % 100)));
    }
}

#[cfg(test)]
mod latency_tests {
    use super::*;
    use cpal::{OutputCallbackInfo, OutputStreamTimestamp, StreamInstant};

    fn told(callback_ms: u64, playback_ms: u64) -> Option<f32> {
        told_latency(&OutputCallbackInfo::new(OutputStreamTimestamp {
            callback: StreamInstant::from_millis(callback_ms),
            playback: StreamInstant::from_millis(playback_ms),
        }))
    }

    #[test]
    fn a_devices_delay_is_the_time_between_its_stamps() {
        assert_eq!(told(1000, 1021), Some(0.021));
        // Unknown: the same instant, one before the callback, one that cannot be.
        assert_eq!(told(1000, 1000), None);
        assert_eq!(told(1000, 990), None);
        assert_eq!(told(1000, 7000), None);
    }

    #[test]
    fn the_delay_settles_on_the_middle_of_what_the_device_tells() {
        // The first figure counts at once; a device that tells nothing changes nothing.
        let mut average = averaged_latency(0.0, Some(0.020), 0.01);
        assert_eq!(average, 0.020);
        assert_eq!(averaged_latency(average, None, 0.01), 0.020);
        // Two seconds of 10 ms callbacks that swing between 20 and 30 ms.
        for i in 0..200 {
            average = averaged_latency(average, Some(0.020 + 0.010 * (i % 2) as f32), 0.01);
        }
        assert!((average - 0.025).abs() < 0.001, "{average}");
        // A callback longer than the average takes over, never past it.
        assert_eq!(averaged_latency(average, Some(0.040), 2.0), 0.040);
    }
}

#[cfg(test)]
mod input_tests {
    use super::*;
    use crate::{PlaySource, Source, SourceId, VoiceId};
    use cpal::{OutputCallbackInfo, OutputStreamTimestamp, StreamInstant};

    /// Plays what it hears.
    #[derive(Default)]
    struct Through(Vec<f32>);

    impl Source for Through {
        fn hear(&mut self, left: &[f32], _: &[f32]) {
            assert!(self.0.is_empty());
            self.0.extend_from_slice(left);
        }
        fn render(&mut self, left: &mut [f32], right: &mut [f32]) -> bool {
            if self.0.is_empty() {
                self.0.resize(left.len(), 0.0);
            }
            left.copy_from_slice(&self.0);
            right.copy_from_slice(&self.0);
            self.0.clear();
            true
        }
    }

    /// The callback without a device, by the computer's own clock.
    #[test]
    fn the_callback_hands_the_mixer_what_a_thread_captures() {
        let (_commands, commands_rx) = rtrb::RingBuffer::new(4);
        let (back_tx, mut back) = rtrb::RingBuffer::new(64);
        let (mut inputs, changes) = rtrb::RingBuffer::new(INPUTS);
        let mut mixer = Mixer::new(MixerConfig::default());
        let through = Box::new(Through::default());
        mixer.apply(Command::PrepareSource(SourceId(0), through));
        mixer.apply(Command::PlaySource(PlaySource::new(
            VoiceId(1),
            SourceId(0),
            BusId::MASTER,
        )));
        let mut callback = Callback {
            mixer,
            inputs: Inputs {
                changes,
                now: None,
                next: None,
            },
            commands: commands_rx,
            back: back_tx,
            shared: Arc::new(Shared::new(1)),
            left: vec![0.0; CHUNK],
            right: vec![0.0; CHUNK],
            channels: 2,
            sample_rate: 48_000.0,
            latency: 0.0,
            lost: 0,
        };
        let info = OutputCallbackInfo::new(OutputStreamTimestamp {
            callback: StreamInstant::from_millis(0),
            playback: StreamInstant::from_millis(10),
        });
        let mut data = [0.0f32; 2 * 441];
        callback.fill(&mut data, &info);
        assert!(data.iter().all(|x| *x == 0.0));

        // A card that gives ones, 480 frames every 10 ms.
        let (mut writer, reader) = input_line(48_000.0, 1, 48_000.0);
        let told = reader.shared();
        assert!(inputs.push(Some(Box::new(reader))).is_ok());
        let begun = Instant::now();
        let mut turns = 0;
        let mut turn = |callback: &mut Callback, writer: &mut InputWriter| {
            turns += 1;
            std::thread::sleep(
                (begun + Duration::from_millis(10 * turns))
                    .saturating_duration_since(Instant::now()),
            );
            writer.push(&[1.0; 480]);
            callback.fill(&mut data, &info);
            callback.fill(&mut data[..2 * 39], &info);
            data[2 * 441 - 1]
        };
        assert_eq!(turn(&mut callback, &mut writer), 0.0);
        assert_eq!(told.delay(), None, "it listens to the clocks first");
        // (A busy computer may wake this thread late: it goes on until it is whole.)
        let whole = |heard: f32| (heard - 1.0).abs() < 1e-3;
        let heard = (0..500).any(|_| whole(turn(&mut callback, &mut writer)));
        assert!(heard, "{:?}", told.delay());
        let delay = told.delay().expect("it plays");
        assert!((0.005..0.2).contains(&delay), "{delay}");

        // Another takes its place, and then none.
        let (next, reader) = input_line(44_100.0, 2, 48_000.0);
        assert!(inputs.push(Some(Box::new(reader))).is_ok());
        (0..4).for_each(|_| _ = turn(&mut callback, &mut writer));
        assert!(back.pop().is_ok_and(|item| matches!(item, Back::Input(_))));
        assert!(writer.is_abandoned() && !next.is_abandoned());
        assert!(inputs.push(None).is_ok());
        (0..2).for_each(|_| _ = turn(&mut callback, &mut writer));
        assert!(back.pop().is_ok_and(|item| matches!(item, Back::Input(_))));
        assert!(next.is_abandoned() && callback.inputs.now.is_none());
    }
}

#[cfg(test)]
mod config_tests {
    use super::*;

    #[test]
    fn the_rates_offered_are_the_common_ones_the_device_runs_and_its_default() {
        // A device that runs 44.1 kHz up to 96 kHz, and nothing else.
        let rates = rates_within(&[(44_100, 96_000)], 48_000);
        assert_eq!(rates, vec![44_100, 48_000, 88_200, 96_000]);
        // An odd default is offered too, once.
        assert_eq!(
            rates_within(&[(48_000, 48_000)], 47_999),
            vec![47_999, 48_000]
        );
        assert_eq!(rates_within(&[], 48_000), vec![48_000]);
        // Two ranges (a device with a gap between them).
        assert_eq!(
            rates_within(&[(8_000, 16_000), (44_100, 48_000)], 44_100),
            vec![8_000, 11_025, 16_000, 44_100, 48_000]
        );
    }

    #[test]
    fn a_requested_buffer_is_brought_inside_the_devices_range() {
        let range = cpal::SupportedBufferSize::Range { min: 64, max: 2048 };
        assert!(matches!(
            buffer_for(Some(512), &range),
            cpal::BufferSize::Fixed(512)
        ));
        assert!(matches!(
            buffer_for(Some(16), &range),
            cpal::BufferSize::Fixed(64)
        ));
        assert!(matches!(
            buffer_for(Some(99_999), &range),
            cpal::BufferSize::Fixed(2048)
        ));
        // A device that does not say gets what was asked, and is retried on its default if it refuses.
        let unknown = cpal::SupportedBufferSize::Unknown;
        assert!(matches!(
            buffer_for(Some(256), &unknown),
            cpal::BufferSize::Fixed(256)
        ));
        // Nothing asked, or nothing sensible (0): the device's own.
        assert!(matches!(
            buffer_for(None, &range),
            cpal::BufferSize::Default
        ));
        assert!(matches!(
            buffer_for(Some(0), &range),
            cpal::BufferSize::Default
        ));
    }
}

/// How much later than its callback a synth or a song can play what it hears, in frames, with
/// callbacks of so many frames: their engines make steps of 128, and a step that begins within a
/// callback waits for the rest of its input.
fn late_frames(callback: u32) -> u32 {
    if callback.is_multiple_of(STEP) {
        0
    } else {
        STEP - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_callback_of_whole_steps_makes_no_synth_late() {
        assert_eq!([128, 256, 1024].map(late_frames), [0; 3]);
        assert_eq!([64, 441, 480, 1000].map(late_frames), [127; 4]);
    }

    #[test]
    fn the_load_is_the_time_spent_between_two_readings() {
        let at = |frames, busy_ns| HostWork {
            frames,
            busy_ns,
            late: 0,
        };
        // A quarter of a second of audio that took 50 ms.
        let (a, b) = (at(48_000, 900_000_000), at(60_000, 950_000_000));
        assert!((b.load_since(&a, 48_000).unwrap() - 0.2).abs() < 1e-6);
        assert_eq!(a.load_since(&a, 48_000), None, "nothing rendered");
        assert_eq!(a.load_since(&b, 48_000), None, "a stream opened again");
    }
}
