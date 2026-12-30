//! A native (`.cmod`) song steered and read while it plays in a mixer, the way `ahx_song.rs` does for
//! AHX songs: stop and play, seek, loop, mute and solo, a preview, the position and levels, live edits
//! (a cell, a patch parameter, the tempo) also as wire bytes, the end of a song, a rebuilt song taking
//! over, the files a host hands it. The songs are built in code (the voice bank and the sequencer are
//! proved against the DAW by `native_bank.rs` and the tracker's tests); what is checked here is the
//! adapter between them and the mixer.

#![cfg(feature = "songs")]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cubed_dsp::live::ParamEdit;
use cubed_dsp::patch_edit::PatchDoc;
use cubed_dsp::traits::PortId;
use cubed_mixer::songs::{
    lead_frames, native_warnings, open_controlled_song, open_native, open_native_bytes,
    open_native_with, open_song, NativeBuild, NativeSongPlayer, PlayerSong, SongFormat,
    SongOptions, SongPlayer, LIVE_CELL_MAX_ORDER_ROWS,
};
use cubed_mixer::{
    swap_commands, wire, BusId, BusSettings, Command, Event, Mixer, MixerConfig, PlaySource,
    SongCell, SongControl, SongLoop, SongReader, Source, SourceEvent, SourceId, VoiceId,
};
use cubed_tracker::native::{
    pack, read_cmod, to_json, LiveCell, NativeEntry, NativeObserver, NativeOptions, NativePattern,
    NativePlayer, NativeProgram, NativeSong, Number, Strip, Studio, WriteMode,
};
use serde_json::{json, Value};

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;
const VOICE: VoiceId = VoiceId(7);
const MUSIC: BusId = BusId(1);
/// Frames of a row at 120 bpm and speed 6: 0.125 s.
const ROW: usize = 6_000;

// ---- patches ---------------------------------------------------------------

const GLOBAL_FREQUENCY: &str = "00000000-0000-4000-8000-000000000001";
const GLIDE: &str = "00000000-0000-4000-8000-000000000002";
const GLOBAL_VELOCITY: &str = "00000000-0000-4000-8000-000000000003";
const GATE_MIXER: &str = "00000000-0000-4000-8000-000000000004";
const MIXER: &str = "00000000-0000-4000-8000-000000000005";
const OSCILLATOR: &str = "00000000-0000-4000-8000-000000000006";
const ENVELOPE: &str = "00000000-0000-4000-8000-000000000007";
const FILTER: &str = "00000000-0000-4000-8000-000000000008";

fn connection(from: &str, to: &str, target: u32, amount: f64, modulation: i32) -> Value {
    json!({
        "fromId": from, "toId": to, "target": target, "amount": amount,
        "modulationType": modulation, "modulationTransformation": 0,
    })
}

/// A plain patch: one oscillator through a filter to the voice mixer under an amp envelope;
/// `voices` voices, no effects, a 5 ms attack, a 100 ms release.
fn patch(voices: usize, waveform: i32) -> Value {
    let node = |id: &str, kind: &str, name: &str| json!({"id": id, "type": kind, "name": name});
    json!({
        "metadata": {"id": "test", "name": "Test", "version": 1},
        "synthState": {
            "layout": {
                "voiceCount": voices,
                "canonicalVoice": {
                    "id": 0,
                    "nodes": {
                        "global_frequency": [node(GLOBAL_FREQUENCY, "global_frequency", "Global Frequency")],
                        "glide": [node(GLIDE, "glide", "Glide")],
                        "global_velocity": [node(GLOBAL_VELOCITY, "global_velocity", "Global Velocity")],
                        "gatemixer": [node(GATE_MIXER, "gatemixer", "Gate Mixer")],
                        "mixer": [node(MIXER, "mixer", "Mixer")],
                        "oscillator": [node(OSCILLATOR, "oscillator", "Oscillator")],
                        "filter": [node(FILTER, "filter", "Filter")],
                        "envelope": [node(ENVELOPE, "envelope", "Amp Envelope")],
                    },
                    "connections": [
                        connection(GATE_MIXER, GLIDE, 26, 1.0, 2),
                        connection(GLOBAL_FREQUENCY, GLIDE, 0, 1.0, 2),
                        connection(GATE_MIXER, ENVELOPE, 26, 1.0, 2),
                        connection(GLIDE, FILTER, 9, 1.0, 2),
                        connection(GLIDE, OSCILLATOR, 9, 1.0, 2),
                        connection(OSCILLATOR, FILTER, 0, 1.0, 2),
                        connection(FILTER, MIXER, 0, 1.0, 2),
                        connection(ENVELOPE, MIXER, 17, 1.0, 0),
                    ],
                },
                "globalNodes": {},
            },
            "oscillators": {OSCILLATOR: {
                "id": OSCILLATOR, "phase_mod_amount": 0, "freq_mod_amount": 0,
                "detune_oct": 0, "detune_semi": 0, "detune_cents": 0, "detune": 0,
                "hard_sync": false, "gain": 0.8, "feedback_amount": 0, "waveform": waveform,
                "active": true, "unison_voices": 1, "spread": 0, "wave_index": 0,
            }},
            "filters": {FILTER: {
                "id": FILTER, "cutoff": 8000, "resonance": 0.2, "keytracking": 0,
                "comb_frequency": 220, "comb_dampening": 0.5, "oversampling": 0, "gain": 0.5,
                "filter_type": 0, "filter_slope": 0, "active": true,
            }},
            "envelopes": {ENVELOPE: {
                "id": ENVELOPE, "attack": 0.005, "decay": 0.1, "sustain": 0.7, "release": 0.1,
                "active": true, "attackCurve": 0, "decayCurve": 0, "releaseCurve": 0,
            }},
            "glides": {GLIDE: {"id": GLIDE, "time": 0, "active": false}},
            "velocity": {"sensitivity": 1, "randomize": 0, "active": true},
            "noise": {"noiseType": 0, "cutoff": 1, "gain": 1, "is_enabled": false},
        },
        "audioAssets": {},
    })
}

/// A sine under an envelope that is easy to see begin and end: a 1 ms attack, full sustain,
/// a release of `release` seconds. Sounds at the level it is given.
fn click_patch(voices: usize, release: f64) -> Value {
    let mut p = patch(voices, 0);
    let env = &mut p["synthState"]["envelopes"][ENVELOPE];
    env["attack"] = json!(0.001);
    env["decay"] = json!(0.001);
    env["sustain"] = json!(1.0);
    env["release"] = json!(release);
    p
}

/// The patch with macro 0 as the voice's gain (closed at 0), open to start with.
fn macro_gain_patch(voices: usize) -> Value {
    let mut doc = PatchDoc::from_value(click_patch(voices, 0.002)).unwrap();
    doc.set_macro_route(0, MIXER, PortId::GainMod, 1.0, 0, 0)
        .unwrap();
    doc.set_macro_value(0, 1.0).unwrap();
    doc.into_value()
}

// ---- songs -----------------------------------------------------------------

/// Puts a note on a pattern. A blank string is no cell of that column.
fn put(
    pattern: &mut NativePattern,
    track: usize,
    row: u32,
    note: &str,
    instrument: &str,
    volume: &str,
) {
    let mut entry = NativeEntry::new(row);
    let text = |s: &str| (!s.is_empty()).then(|| s.to_string());
    entry.note = text(note);
    entry.instrument = text(instrument);
    entry.volume = text(volume);
    pattern.tracks[track].entries.push(entry);
}

/// Puts an effect in column 1 of a row.
fn put_effect(pattern: &mut NativePattern, track: usize, row: u32, effect: &str) {
    let mut entry = NativeEntry::new(row);
    entry.macro_ = Some(effect.to_string());
    pattern.tracks[track].entries.push(entry);
}

/// A song of `patterns` (played in order) whose slot `i + 1` holds `patches[i]`.
fn song_of(patches: &[Value], patterns: Vec<NativePattern>, bpm: u32, speed: u32) -> NativeSong {
    let mut song = NativeSong::empty();
    for (i, p) in patches.iter().enumerate() {
        let id = format!("p{}", i + 1);
        song.patches.push((id.clone(), Arc::from(p.to_string())));
        song.slots[i].patch_id = Some(id);
    }
    song.bpm = Number::from(bpm);
    song.initial_speed = speed;
    song.sequence = patterns.iter().map(|p| p.id.clone()).collect();
    song.current_pattern_id = song.sequence.first().cloned();
    song.patterns = patterns.into_iter().map(Arc::new).collect();
    song
}

/// Two patterns (16 and 8 rows, 4 tracks) at 120 bpm and speed 6: instrument 1 (a click sine, 4
/// voices) plays on track 0, instrument 2 (a saw) on track 1; tracks 2 and 3 are empty. A row
/// is 6000 frames, the song 3 seconds.
fn base_song() -> NativeSong {
    base_song_of(click_patch(4, 0.002), patch(2, 1))
}

/// [`base_song`] with other patches in slots 1 and 2.
fn base_song_of(first: Value, second: Value) -> NativeSong {
    let mut a = NativePattern::new("pattern-1", "A", 16, 4);
    for (row, note) in [(0, "C-4"), (4, "E-4"), (8, "G-4"), (12, "C-5")] {
        put(&mut a, 0, row, note, "01", "80");
    }
    put(&mut a, 1, 2, "C-3", "02", "80");
    put(&mut a, 1, 10, "G-2", "02", "80");
    let mut b = NativePattern::new("pattern-2", "B", 8, 4);
    put(&mut b, 0, 0, "A-3", "01", "80");
    put(&mut b, 1, 4, "D-3", "02", "80");
    song_of(&[first, second], vec![a, b], 120, 6)
}

/// One pattern of `rows` rows and 2 tracks with a click instrument in slot 1 and nothing written.
fn empty_song(rows: u32) -> (NativeSong, NativePattern) {
    let pattern = NativePattern::new("pattern-1", "A", rows, 2);
    (
        song_of(&[click_patch(2, 0.002)], vec![pattern.clone()], 120, 6),
        pattern,
    )
}

// ---- the rig ---------------------------------------------------------------

struct Rig {
    mixer: Mixer,
    reader: Arc<dyn SongReader>,
}

fn rig_of(source: Box<dyn Source>) -> Rig {
    let mut mixer = Mixer::new(MixerConfig {
        sample_rate: RATE,
        max_block: BLOCK,
        ..MixerConfig::default()
    });
    mixer.apply(Command::SetBus(MUSIC, BusSettings::default()));
    let reader = source.song_reader().expect("a song has a reader");
    mixer.apply(Command::PrepareSource(SourceId(0), source));
    mixer.apply(Command::PlaySource(PlaySource::new(
        VOICE,
        SourceId(0),
        MUSIC,
    )));
    Rig { mixer, reader }
}

fn rig(song: NativeSong, stopped: bool) -> Rig {
    rig_with(song, SongOptions::default(), stopped)
}

fn rig_with(song: NativeSong, options: SongOptions, stopped: bool) -> Rig {
    rig_of(open_native(song, RATE, options, stopped).unwrap())
}

impl Rig {
    fn control(&mut self, control: SongControl) {
        self.mixer.apply(Command::SourceEvent {
            voice: VOICE,
            event: SourceEvent::Song(control),
        });
    }

    fn control_by_wire(&mut self, control: SongControl) {
        let mut bytes = Vec::new();
        assert!(wire::encode(
            &Command::SourceEvent {
                voice: VOICE,
                event: SourceEvent::Song(control),
            },
            &mut bytes,
        ));
        for command in wire::decode(&bytes) {
            self.mixer.apply(command.unwrap());
        }
    }

    /// `blocks` blocks of 128 frames, left and right summed.
    fn blocks(&mut self, blocks: usize) -> Vec<f32> {
        let mut out = Vec::with_capacity(blocks * BLOCK);
        let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
        for _ in 0..blocks {
            self.mixer.process(&mut l, &mut r);
            out.extend(l.iter().zip(&r).map(|(a, b)| a + b));
        }
        out
    }

    fn run(&mut self, seconds: f64) -> Vec<f32> {
        self.blocks((seconds * RATE as f64) as usize / BLOCK)
    }

    fn events(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        self.mixer.drain_events(|e| events.push(e));
        events
    }

    fn position(&self) -> (u16, u16) {
        let s = self.reader.status();
        (s.order, s.row)
    }
}

fn energy(x: &[f32]) -> f32 {
    x.iter().map(|s| s * s).sum()
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, s| m.max(s.abs()))
}

fn rms(x: &[f32]) -> f32 {
    (energy(x) / x.len().max(1) as f32).sqrt()
}

/// The frames of `seconds`.
fn at(seconds: f64) -> usize {
    (seconds * RATE as f64) as usize
}

/// A cell as the wire carries it.
fn live_cell(pattern: u16, row: u16, track: u8, cell: LiveCell) -> SongControl {
    let packed = pack(&cell);
    SongControl::SetCell(SongCell {
        pattern,
        row,
        channel: track,
        note: packed.note,
        period: packed.period,
        instrument: packed.instrument,
        volume: packed.volume,
        effect: packed.effect,
        param: packed.param,
    })
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("tracker")
        .join("tests")
        .join("fixtures")
        .join("native")
}

fn fixture(name: &str) -> Vec<u8> {
    let path = fixtures().join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

// ---- the transport ---------------------------------------------------------

#[test]
fn a_song_opened_stopped_is_silent_until_played_and_keeps_its_voice() {
    let mut rig = rig(base_song(), true);
    assert_eq!(peak(&rig.run(0.5)), 0.0);
    let s = rig.reader.status();
    assert!(!s.playing && !s.preview);
    assert_eq!((s.order, s.row, s.pattern), (0, 0, 0));
    assert_eq!((s.speed, s.tempo), (6, 120), "{s:?}");
    assert_eq!(rig.reader.channels(), 4);
    assert!(rig.reader.alive());
    let mut levels = [0.0f32; 40];
    rig.reader.levels(&mut levels);
    assert!(levels.iter().all(|&l| l == 0.0), "{levels:?}");

    rig.control(SongControl::Play);
    assert!(energy(&rig.run(1.0)) > 1.0);
    let s = rig.reader.status();
    assert!(
        s.playing && s.rows >= 8 && s.frames == 562 * BLOCK as u64,
        "{s:?}"
    );
    rig.reader.levels(&mut levels);
    assert!(levels[..4].iter().any(|&l| l > 0.001), "{levels:?}");

    rig.control(SongControl::Stop);
    rig.run(0.2);
    assert!(!rig.reader.status().playing);
    assert_eq!(peak(&rig.run(0.3)), 0.0, "the releases have played out");
    assert!(rig.events().is_empty());
    assert!(rig.mixer.is_playing(VOICE), "the voice is kept");
}

/// An instrument of a newer program, or a damaged one, with a node and an effect of types that
/// this program does not know: the song opens and plays with what it does know. (Two tracks
/// share the instrument and one has a volume: its effects are asked whether they are on.)
#[test]
fn an_instrument_with_nodes_of_unknown_types_plays() {
    let known = click_patch(4, 0.002);
    let mut newer = known.clone();
    let nodes = &mut newer["synthState"]["layout"]["canonicalVoice"]["nodes"];
    nodes["granulator"] = json!([{"id": "00000000-0000-4000-8000-00000000abcd",
        "type": "granulator", "name": "Grains"}]);
    nodes["shimmer"] = json!([{"id": "12345", "type": "shimmer", "name": "Shimmer"}]);
    let mut sounds = Vec::new();
    for (mut instrument, chain) in [(known, json!([])), (newer, json!(["12345"]))] {
        instrument["synthState"]["effectChain"] = chain;
        let mut song = base_song_of(instrument, patch(2, 1));
        put(
            Arc::make_mut(&mut song.patterns[0]),
            2,
            0,
            "G-4",
            "01",
            "80",
        );
        let quiet = Strip {
            volume: 0.5,
            ..Strip::default()
        };
        let tracks = vec![Some(quiet)];
        song.studio = Some(Arc::new(Studio {
            tracks,
            ..Studio::default()
        }));
        sounds.push(rig(song, false).run(1.0));
    }
    assert!(energy(&sounds[0]) > 1.0);
    let ratio = energy(&sounds[1]) / energy(&sounds[0]);
    assert!((ratio - 1.0).abs() < 0.01, "{ratio}");
}

/// An instrument made with today's nodes: the init patch, with a node of this type in it too.
fn new_patch(node: Option<&str>) -> Value {
    let mut patch = PatchDoc::new("New");
    if let Some(node) = node {
        let id = patch.add_node(node).unwrap();
        let nodes = patch.nodes();
        let mixer = &nodes.iter().find(|n| n.type_name == "mixer").unwrap().id;
        let (from, to) = (PortId::AudioOutput0, PortId::AudioInput0);
        patch.connect(&id, from, mixer, to, 1.0, 1, 0).unwrap();
    }
    patch.into_value()
}

/// The build opens every gate for a sample to warm the engines up. That is a note to an envelope that
/// starts at once and to whatever is struck or plucked, and it must not be heard.
#[test]
fn what_warmed_the_instruments_up_is_not_heard() {
    for node in [None, Some("string"), Some("percussion"), Some("modal")] {
        let mut rig = rig(base_song_of(new_patch(node), new_patch(node)), true);
        let quiet = peak(&rig.run(0.5));
        assert_eq!(quiet, 0.0, "{node:?}: a stopped song");
        rig.control(SongControl::Play);
        let note = peak(&rig.run(0.1));
        assert!(note > 0.01, "{node:?}: the note sounds: {note}");
    }
}

#[test]
fn the_position_is_the_row_that_is_heard() {
    let mut rig = rig(base_song(), true);
    rig.control(SongControl::Play);
    // 16 rows, then 8, then round again: every status is the row the frames handed out are in.
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..70 {
        rig.run(0.05);
        let s = rig.reader.status();
        let row = (s.frames as usize / ROW) % 24;
        let want = if row < 16 {
            (0, row as u16)
        } else {
            (1, row as u16 - 16)
        };
        assert_eq!((s.order, s.row), want, "{s:?}");
        assert_eq!(s.pattern, want.0, "the pattern index of the order");
        assert_eq!(s.rows as usize, s.frames as usize / ROW + 1, "{s:?}");
        assert_eq!((s.speed, s.tempo), (6, 120));
        seen.insert(want);
    }
    assert_eq!(
        seen.len(),
        24,
        "every row of both patterns, then round again"
    );
}

#[test]
fn seek_clamps_and_a_range_loop_holds_the_song_to_its_rows() {
    let mut rig = rig(base_song(), true);
    rig.control(SongControl::Seek { order: 1, row: 3 });
    rig.run(0.1);
    let s = rig.reader.status();
    assert_eq!((s.order, s.row, s.playing), (1, 3, false), "{s:?}");
    rig.control_by_wire(SongControl::Seek {
        order: 50,
        row: 500,
    });
    rig.run(0.1);
    assert_eq!(rig.position(), (1, 7), "out of range clamps");

    rig.control(SongControl::Loop(SongLoop::Range {
        order: 0,
        row0: 4,
        row1: 7,
    }));
    rig.control(SongControl::Seek { order: 0, row: 4 });
    rig.control(SongControl::Play);
    let mut rows = std::collections::BTreeSet::new();
    for _ in 0..60 {
        rig.run(0.05);
        rows.insert(rig.position());
    }
    assert_eq!(rows, [(0, 4), (0, 5), (0, 6), (0, 7)].into_iter().collect());
    // A seek while it plays moves it from there.
    rig.control(SongControl::Loop(SongLoop::None));
    rig.control(SongControl::Seek { order: 1, row: 2 });
    rig.run(0.01);
    assert_eq!(rig.position(), (1, 2));
    assert!(rig.reader.status().playing);
}

#[test]
fn stop_rewinds_to_the_row_that_is_heard_and_play_resumes_there() {
    // Only row 7 has a note: it is inside the sequencer's look-ahead when the song is stopped
    // in row 6, so a stop that kept the sequencer's own position would lose it.
    let (mut song, _) = empty_song(16);
    let mut pattern = NativePattern::new("pattern-1", "A", 16, 2);
    put(&mut pattern, 0, 7, "C-4", "01", "80");
    song.patterns = vec![Arc::new(pattern)];
    let mut rig = rig(song, true);
    rig.control(SongControl::Play);
    rig.blocks(326);
    let before = rig.reader.status();
    assert_eq!((before.order, before.row), (0, 6), "{before:?}");
    assert_eq!(before.frames % BLOCK as u64, 0);
    rig.control(SongControl::Stop);
    rig.blocks(1);
    let s = rig.reader.status();
    assert_eq!((s.order, s.row), (0, 6), "{s:?}");
    assert!(!s.playing);
    assert_eq!(
        s.rows, before.rows,
        "the rows of the look-ahead were not heard, so not counted"
    );
    assert_eq!(
        peak(&rig.run(0.5)),
        0.0,
        "the note of row 7 was dropped with the look-ahead"
    );

    rig.control(SongControl::Play);
    rig.blocks(1);
    assert_eq!(
        rig.position(),
        (0, 6),
        "play resumes at the row that was heard"
    );
    assert_eq!(
        rig.reader.status().rows,
        before.rows + 1,
        "the row is started again, and the rows of the dropped look-ahead are not counted"
    );
    let heard = rig.run(0.5);
    assert!(rms(&heard) > 0.01, "row 7 plays");
    assert_eq!(rig.position(), (0, 10), "four rows on from row 6");
}

#[test]
fn play_while_playing_and_stop_while_stopped_change_nothing() {
    let mut rig = rig(base_song(), true);
    rig.control(SongControl::Stop);
    rig.control(SongControl::Play);
    rig.run(0.5);
    let before = rig.reader.status();
    rig.control(SongControl::Play);
    rig.run(0.1);
    let after = rig.reader.status();
    assert!(after.playing && after.frames > before.frames);
    assert!(
        (after.order, after.row) >= (before.order, before.row) && after.rows > before.rows,
        "plays on, no restart: {before:?} {after:?}"
    );
    rig.control(SongControl::Stop);
    let stopped = rig.reader.status();
    rig.control(SongControl::Stop);
    rig.run(0.2);
    let again = rig.reader.status();
    assert_eq!((stopped.order, stopped.row), (again.order, again.row));
}

#[test]
fn timing_is_a_set_now_override() {
    let mut rig = rig(base_song(), true);
    rig.control_by_wire(SongControl::Timing {
        tempo: 240,
        speed: 6,
    });
    let s = rig.reader.status();
    assert_eq!(
        (s.speed, s.tempo),
        (6, 120),
        "published after the next block"
    );
    rig.run(0.01);
    let s = rig.reader.status();
    assert_eq!((s.speed, s.tempo), (6, 240), "{s:?}");
    rig.control(SongControl::Play);
    rig.run(1.0);
    let s = rig.reader.status();
    assert_eq!((s.speed, s.tempo), (6, 240));
    // 240 bpm: a row every 3000 frames.
    assert_eq!(s.rows as usize, s.frames as usize / (ROW / 2) + 1, "{s:?}");
    // Speed 3 at 120 bpm is the same.
    let mut rig2 = self::rig(base_song(), true);
    rig2.control(SongControl::Timing {
        tempo: 120,
        speed: 3,
    });
    rig2.control(SongControl::Play);
    rig2.run(1.0);
    let s = rig2.reader.status();
    assert_eq!((s.speed, s.tempo), (3, 120));
    assert_eq!(s.rows as usize, s.frames as usize / (ROW / 2) + 1, "{s:?}");
}

// ---- mute, solo, levels ----------------------------------------------------

#[test]
fn mute_and_solo_work_by_track() {
    let mut rig = rig(base_song(), true);
    rig.control(SongControl::Play);
    let all = energy(&rig.run(2.0));
    assert!(all > 1.0);
    rig.control_by_wire(SongControl::MuteMask(0b1111));
    rig.run(0.2);
    assert!(peak(&rig.run(0.5)) < 1e-4, "everything muted");
    rig.control_by_wire(SongControl::MuteMask(0));
    rig.control_by_wire(SongControl::SoloMask(0b0001));
    rig.control(SongControl::Seek { order: 0, row: 0 });
    let solo0 = energy(&rig.run(2.0));
    rig.control_by_wire(SongControl::SoloMask(0b0010));
    rig.control(SongControl::Seek { order: 0, row: 0 });
    let solo1 = energy(&rig.run(2.0));
    assert!(solo0 < all && solo1 < all, "{solo0} {solo1} {all}");
    assert!(solo0 > 0.0 && solo1 > 0.0);
    // Solo wins over mute: a muted track that is soloed is heard.
    rig.control(SongControl::SoloMask(0));
    rig.control(SongControl::Mute {
        channel: 0,
        on: true,
    });
    rig.control(SongControl::Solo {
        channel: 0,
        on: true,
    });
    rig.control(SongControl::Seek { order: 0, row: 0 });
    let both = energy(&rig.run(2.0));
    assert!((both / solo0 - 1.0).abs() < 0.05, "{both} {solo0}");
    // A channel past the song's changes nothing.
    rig.control(SongControl::Mute {
        channel: 200,
        on: true,
    });
    rig.control(SongControl::Solo {
        channel: 40,
        on: true,
    });
    rig.run(0.1);
}

#[test]
fn a_track_that_is_not_heard_is_silent_from_its_first_sample() {
    let (mut song, mut pattern) = empty_song(16);
    put(&mut pattern, 0, 0, "C-4", "01", "80");
    put(&mut pattern, 1, 4, "G-4", "01", "80");
    song.patterns = vec![Arc::new(pattern)];
    // Heard: the note of row 0 is in the first block.
    let mut open = rig(song.clone(), true);
    open.control(SongControl::Play);
    assert!(peak(&open.blocks(2)) > 0.01);
    // A solo set before the first block silences track 0 from sample 0 (not a fade).
    let mut solo = rig(song, true);
    solo.control_by_wire(SongControl::SoloMask(0b10));
    solo.control(SongControl::Play);
    assert_eq!(peak(&solo.run(0.2)), 0.0, "track 0's note, never heard");
    assert!(
        rms(&solo.run(0.5)) > 0.01,
        "the soloed track 1 plays at row 4"
    );
}

#[test]
fn the_levels_are_each_tracks_and_fall_24_db_a_second() {
    let mut rig = rig(base_song(), true);
    rig.control(SongControl::Play);
    rig.run(0.6);
    let mut levels = [0.0f32; 40];
    assert_eq!(
        rig.reader.levels(&mut levels),
        5,
        "four tracks and the preview"
    );
    assert!(levels[0] > 0.01, "track 0 sounds: {levels:?}");
    assert!(levels[1] > 0.01, "track 1 sounds: {levels:?}");
    assert_eq!(
        (levels[2], levels[3], levels[4]),
        (0.0, 0.0, 0.0),
        "{levels:?}"
    );
    // A muted track reads 0 once its note has gone through the fade.
    rig.control(SongControl::Mute {
        channel: 1,
        on: true,
    });
    rig.run(0.1);
    rig.reader.levels(&mut levels);
    assert_eq!(levels[1], 0.0, "{levels:?}");
    rig.control(SongControl::Mute {
        channel: 1,
        on: false,
    });
    // Stopped, the levels fall: 24 dB in a second.
    rig.control(SongControl::Stop);
    rig.blocks(1);
    let first = {
        rig.reader.levels(&mut levels);
        levels[0].max(levels[1])
    };
    rig.run(0.05);
    rig.reader.levels(&mut levels);
    let a = levels[0].max(levels[1]);
    rig.run(0.25);
    rig.reader.levels(&mut levels);
    let b = levels[0].max(levels[1]);
    assert!(first > 0.0 && a > 0.0 && b > 0.0, "{first} {a} {b}");
    let ratio = b / a;
    let want = 10f32.powf(-24.0 * 0.25 / 20.0);
    assert!((ratio / want - 1.0).abs() < 0.06, "{ratio} against {want}");
    rig.run(3.0);
    rig.reader.levels(&mut levels);
    assert!(
        levels.iter().all(|&l| l == 0.0),
        "read 0 below -60 dB: {levels:?}"
    );
}

// ---- preview ---------------------------------------------------------------

#[test]
fn a_preview_sounds_over_a_stopped_song_and_goes_when_asked() {
    let mut rig = rig(base_song(), true);
    let channels = rig.reader.channels();
    assert_eq!(peak(&rig.run(0.2)), 0.0);
    rig.control_by_wire(SongControl::PreviewOn {
        instrument: 1,
        note: 60,
        velocity: 1.0,
        duration: 0,
    });
    assert!(energy(&rig.run(0.3)) > 1.0, "the preview is heard");
    let s = rig.reader.status();
    assert!(s.preview && !s.playing, "{s:?}");
    let mut levels = [0.0f32; 40];
    rig.reader.levels(&mut levels);
    assert!(levels[channels] > 0.01, "{levels:?}");
    assert!(levels[..channels].iter().all(|&l| l == 0.0));
    rig.control(SongControl::PreviewOff);
    rig.run(1.0);
    assert!(!rig.reader.status().preview);
    assert_eq!(peak(&rig.run(0.2)), 0.0);

    // A timed note lets go by itself, 0.1 s here.
    rig.control(SongControl::PreviewOn {
        instrument: 2,
        note: 64,
        velocity: 0.5,
        duration: 4_800,
    });
    let heard = rig.run(0.5);
    assert!(energy(&heard[..at(0.09)]) > 0.1);
    assert!(
        peak(&heard[at(0.25)..]) < 1e-3,
        "gone after its 0.1 s and the release"
    );
    rig.run(1.0);
    assert!(!rig.reader.status().preview);
    // A second preview takes over from the first.
    for note in [60, 67] {
        rig.control(SongControl::PreviewOn {
            instrument: 1,
            note,
            velocity: 1.0,
            duration: 0,
        });
        rig.run(0.1);
    }
    assert!(rig.reader.status().preview);

    // Muting the song does not mute it, and playing the song does not stop it.
    rig.control(SongControl::MuteMask(0xffff_ffff));
    rig.control(SongControl::Play);
    let over = rig.run(0.3);
    assert!(
        rms(&over[at(0.1)..]) > 0.01,
        "audible over a muted, playing song"
    );
    rig.control(SongControl::PreviewOff);
}

#[test]
fn an_instrument_with_no_engine_cannot_be_previewed_until_it_is_built() {
    let mut song = base_song();
    // A third instrument no cell uses.
    song.patches
        .push(("p3".into(), Arc::from(click_patch(2, 0.002).to_string())));
    song.slots[2].patch_id = Some("p3".into());
    let preview = SongControl::PreviewOn {
        instrument: 3,
        note: 60,
        velocity: 1.0,
        duration: 0,
    };
    let mut cold = rig(song.clone(), true);
    cold.control(preview);
    assert_eq!(peak(&cold.run(0.3)), 0.0, "no engine for slot 3");
    assert!(!cold.reader.status().preview);
    // Asked for in the build, it sounds.
    let build = NativeBuild {
        extra_slots: vec![3],
        ..NativeBuild::default()
    };
    let mut warm =
        rig_of(open_native_with(song, RATE, SongOptions::default(), true, &build).unwrap());
    warm.control(preview);
    assert!(energy(&warm.run(0.3)) > 1.0);
    // And an instrument number that is no slot at all is ignored.
    warm.control(SongControl::PreviewOn {
        instrument: 200,
        note: 60,
        velocity: 1.0,
        duration: 0,
    });
    warm.control(SongControl::PreviewOn {
        instrument: 0,
        note: 60,
        velocity: f32::NAN,
        duration: 0,
    });
    warm.run(0.1);
    assert!(warm.mixer.is_playing(VOICE));
}

// ---- live edits ------------------------------------------------------------

/// A rig for the empty song with the instrument in slot 1 built (no cell names it, so the build
/// is asked for it, as the host does for an instrument it is about to write).
fn empty_rig() -> Rig {
    let (song, _) = empty_song(16);
    let build = NativeBuild {
        extra_slots: vec![1],
        ..NativeBuild::default()
    };
    rig_of(open_native_with(song, RATE, SongOptions::default(), true, &build).unwrap())
}

#[test]
fn a_live_cell_is_heard_when_the_song_gets_to_its_row() {
    let mut rig = empty_rig();
    rig.control(SongControl::Play);
    let mut all = rig.blocks(at(0.3) / BLOCK);
    assert_eq!(peak(&all), 0.0, "the song is empty");
    // A note at row 8 (1 s in), on track 1, as the wire carries it.
    rig.control_by_wire(live_cell(
        0,
        8,
        1,
        LiveCell {
            note: 60,
            instrument: 1,
            volume: Some(0x80),
            ..Default::default()
        },
    ));
    all.extend(rig.run(1.5));
    let first = all.iter().position(|s| s.abs() > 1e-4).expect("it sounds");
    assert!(
        (8 * ROW - BLOCK..=8 * ROW + 600).contains(&first),
        "the note starts at its row, frame {first} against {}",
        8 * ROW
    );
    let heard = &all[first..];
    assert!(rms(&heard[2_000..]) > 0.02);
    // A cell can be cleared again: the note-off cell ends it.
    rig.control_by_wire(live_cell(
        0,
        10,
        1,
        LiveCell {
            note: 255,
            ..Default::default()
        },
    ));
    rig.run(0.7);
    assert_eq!(peak(&rig.run(0.3)), 0.0, "released at row 10");
    // A cell the song does not have (a pattern, a row, a track) changes nothing and breaks nothing.
    for (pattern, row, track) in [(77, 0, 0), (0, 99, 0), (0, 0, 9)] {
        rig.control_by_wire(live_cell(pattern, row, track, LiveCell::default()));
    }
    assert!(rig.mixer.is_playing(VOICE));
    assert!(rig.reader.status().playing);
}

#[test]
fn a_live_cell_edit_on_a_stopped_song_plays_when_it_starts() {
    let mut rig = empty_rig();
    rig.control_by_wire(live_cell(
        0,
        2,
        0,
        LiveCell {
            note: 67,
            instrument: 1,
            volume: Some(0x80),
            effect: b'4',
            param: 0x24,
            ..Default::default()
        },
    ));
    rig.control(SongControl::Play);
    let heard = rig.run(0.6);
    assert_eq!(peak(&heard[..at(0.24)]), 0.0);
    assert!(rms(&heard[at(0.3)..]) > 0.02);
}

/// The level a live cell sounds at on row 2 of an empty song whose instrument 1 has macro 0 as the
/// voice's gain (open in the patch): a cell edit sent as wire bytes, heard from 0.3 to 0.7 s.
fn level_of_live_cell(cell: LiveCell) -> f32 {
    let pattern = NativePattern::new("pattern-1", "A", 16, 2);
    let song = song_of(&[macro_gain_patch(2)], vec![pattern], 120, 6);
    let build = NativeBuild {
        extra_slots: vec![1],
        ..NativeBuild::default()
    };
    let mut rig =
        rig_of(open_native_with(song, RATE, SongOptions::default(), true, &build).unwrap());
    rig.control_by_wire(live_cell(0, 2, 0, cell));
    rig.control(SongControl::Play);
    let out = rig.run(0.8);
    rms(&out[at(0.30)..at(0.7)])
}

#[test]
fn every_column_of_a_live_cell_over_the_wire_reaches_the_sound() {
    // Macro 0 is the voice's gain: `M00` closes it, `M80` opens it half way (128/255).
    let note = |volume: Option<u8>, effect: (u8, u8), effect2: (u8, u8)| LiveCell {
        note: 60,
        instrument: 1,
        volume,
        effect: effect.0,
        param: effect.1,
        effect2: effect2.0,
        param2: effect2.1,
    };
    let (none, m00, m80) = ((0, 0), (b'M', 0x00), (b'M', 0x80));
    let full = level_of_live_cell(note(Some(0x80), none, none));
    assert!(full > 0.1, "{full}");
    let near = |level: f32, want: f32, what: &str| {
        assert!(
            (level - want).abs() < 0.03 * full,
            "{what}: {level} against {want} (full level {full})"
        );
    };
    // The volume column: 0x40 is half of 0x80; `00` is a volume (silence), not no volume.
    near(
        level_of_live_cell(note(Some(0x40), none, none)),
        full / 2.0,
        "volume 40",
    );
    near(
        level_of_live_cell(note(Some(0x00), none, none)),
        0.0,
        "volume 00",
    );
    // Effect column 1 and effect column 2, each with its own letter and parameter.
    near(
        level_of_live_cell(note(Some(0x80), m00, none)),
        0.0,
        "M00 in column 1",
    );
    near(
        level_of_live_cell(note(Some(0x80), none, m00)),
        0.0,
        "M00 in column 2",
    );
    near(
        level_of_live_cell(note(Some(0x80), m80, none)),
        full / 2.0,
        "M80 in column 1",
    );
    near(
        level_of_live_cell(note(Some(0x80), none, m80)),
        full / 2.0,
        "M80 in column 2",
    );
    // Both columns at once: column 2 comes after column 1, so it has the last word.
    near(
        level_of_live_cell(note(Some(0x80), m00, m80)),
        full / 2.0,
        "M00, then M80",
    );
    near(
        level_of_live_cell(note(Some(0x80), m80, m00)),
        0.0,
        "M80, then M00",
    );
}

/// The empty song of `empty_rig`, its order list `orders` long (the same 16-row pattern again and
/// again: `16 * orders` rows to walk for a cell edit).
fn long_empty_rig(orders: usize) -> Rig {
    let (mut song, _) = empty_song(16);
    song.sequence = (0..orders).map(|_| "pattern-1".to_string()).collect();
    let build = NativeBuild {
        extra_slots: vec![1],
        ..NativeBuild::default()
    };
    rig_of(open_native_with(song, RATE, SongOptions::default(), true, &build).unwrap())
}

#[test]
fn a_live_cell_edit_of_a_song_with_a_huge_order_list_is_left_to_a_rebuild() {
    // A cell edit re-walks every row of every order position (the tone-portamento pass), so on a
    // song whose order list is that long the host rebuilds instead: the adapter ignores the edit.
    let cell = live_cell(
        0,
        2,
        0,
        LiveCell {
            note: 60,
            instrument: 1,
            volume: Some(0x80),
            ..Default::default()
        },
    );
    let at_the_limit = LIVE_CELL_MAX_ORDER_ROWS / 16;
    let mut heard = Vec::new();
    for orders in [at_the_limit, at_the_limit + 1] {
        let mut rig = long_empty_rig(orders);
        rig.control_by_wire(cell);
        rig.control(SongControl::Play);
        heard.push(peak(&rig.run(0.6)));
    }
    assert!(
        heard[0] > 0.05,
        "up to the limit the edit is live: {heard:?}"
    );
    assert_eq!(heard[1], 0.0, "past it the edit is ignored: {heard:?}");
    // The limit is far above what songs are: a few hundred rows, a few thousand at the most.
    let player = |orders| {
        let (mut song, _) = empty_song(64);
        song.sequence = (0..orders).map(|_| "pattern-1".to_string()).collect();
        NativeSongPlayer::new(
            song,
            RATE,
            SongOptions::default(),
            true,
            &NativeBuild::default(),
        )
        .unwrap()
    };
    assert!(player(4096).accepts_cell_edits(), "4096 orders of 64 rows");
    assert!(!player(8192).accepts_cell_edits(), "8192 orders of 64 rows");
}

/// The oscillator's gain at a quarter of its level, as the engine's edit carries it.
fn oscillator_gain(value: f64) -> ParamEdit {
    let mut doc = PatchDoc::from_value(click_patch(2, 0.002)).unwrap();
    doc.set_param(OSCILLATOR, "gain", &json!(value))
        .unwrap()
        .edit
        .unwrap()
}

/// A song that holds one note for its whole length.
fn held_note_song(patch: Value) -> NativeSong {
    let mut pattern = NativePattern::new("pattern-1", "A", 64, 2);
    put(&mut pattern, 0, 0, "C-4", "01", "40");
    song_of(&[patch], vec![pattern], 120, 6)
}

#[test]
fn a_patch_edit_over_the_wire_changes_the_sound_and_the_slot_volume_scales_it() {
    let mut rig = rig(held_note_song(click_patch(2, 0.002)), true);
    rig.control(SongControl::Play);
    rig.run(0.2);
    let level = rms(&rig.run(0.3));
    assert!(level > 0.02);
    // The engine's own parameter: the oscillator's gain 0.8 -> 0.2, on the sounding voice.
    rig.control_by_wire(SongControl::SetPatchParam {
        instrument: 1,
        edit: oscillator_gain(0.2),
    });
    rig.run(0.3);
    let quieter = rms(&rig.run(0.3));
    assert!((quieter / level - 0.25).abs() < 0.04, "{quieter} / {level}");
    rig.control_by_wire(SongControl::SetPatchParam {
        instrument: 1,
        edit: oscillator_gain(0.8),
    });
    rig.run(0.3);
    assert!((rms(&rig.run(0.3)) / level - 1.0).abs() < 0.04);

    // The slot's volume, `PATCH_GAIN`: half as loud, then twice (the level of the note, 0.25, is
    // well under full scale), then silent.
    rig.control_by_wire(SongControl::SetPatchParam {
        instrument: 1,
        edit: ParamEdit::gain(0.5),
    });
    rig.run(0.3);
    assert!((rms(&rig.run(0.3)) / level - 0.5).abs() < 0.03);
    rig.control_by_wire(SongControl::SetPatchParam {
        instrument: 1,
        edit: ParamEdit::gain(2.0),
    });
    rig.run(0.3);
    assert!((rms(&rig.run(0.3)) / level - 2.0).abs() < 0.06);
    rig.control(SongControl::SetPatchParam {
        instrument: 1,
        edit: ParamEdit::gain(0.0),
    });
    rig.run(0.3);
    assert!(peak(&rig.run(0.3)) < 1e-3);
    // An instrument the song has no engine for, a node the patch lacks, a value that is no number:
    // nothing changes and nothing breaks.
    for (instrument, edit) in [
        (9, ParamEdit::gain(1.0)),
        (1, ParamEdit::new(77, 0, 1.0)),
        (1, ParamEdit::gain(f32::NAN)),
        (0, ParamEdit::gain(1.0)),
        (130, ParamEdit::macro_value(2, 1.0)),
    ] {
        rig.control_by_wire(SongControl::SetPatchParam { instrument, edit });
    }
    rig.control(SongControl::SetPatchParam {
        instrument: 1,
        edit: ParamEdit::gain(1.0),
    });
    rig.run(0.3);
    assert!((rms(&rig.run(0.3)) / level - 1.0).abs() < 0.04);
}

#[test]
fn a_macro_edit_reaches_the_sounding_voices() {
    let mut rig = rig(held_note_song(macro_gain_patch(2)), true);
    rig.control(SongControl::Play);
    rig.run(0.2);
    let open = rms(&rig.run(0.2));
    assert!(open > 0.02);
    rig.control_by_wire(SongControl::SetPatchParam {
        instrument: 1,
        edit: ParamEdit::macro_value(0, 0.0),
    });
    rig.run(0.1);
    assert!(peak(&rig.run(0.2)) < 1e-3, "macro 0 closed the voice");
    rig.control_by_wire(SongControl::SetPatchParam {
        instrument: 1,
        edit: ParamEdit::macro_value(0, 1.0),
    });
    rig.run(0.1);
    assert!((rms(&rig.run(0.2)) / open - 1.0).abs() < 0.05);
}

#[test]
fn a_seek_puts_the_macros_back_to_the_patchs_own_values() {
    // Macro 0 is the voice's gain, open in the patch. The row-4 note closes it (`M00`) for good.
    let mut pattern = NativePattern::new("pattern-1", "A", 16, 2);
    put(&mut pattern, 0, 0, "C-4", "01", "80");
    put(&mut pattern, 0, 4, "C-4", "01", "80");
    put_effect(&mut pattern, 0, 4, "M00");
    let mut rig = rig(song_of(&[macro_gain_patch(2)], vec![pattern], 120, 6), true);
    rig.control(SongControl::Play);
    assert!(rms(&rig.run(0.4)[at(0.1)..]) > 0.02, "open at the start");
    rig.run(0.3);
    assert!(peak(&rig.run(0.3)) < 1e-3, "closed from row 4 on");
    // A seek while it plays: from the patch's values again.
    rig.control(SongControl::Seek { order: 0, row: 0 });
    assert!(
        rms(&rig.run(0.4)[at(0.1)..]) > 0.02,
        "open again after a seek"
    );
    rig.run(0.3);
    assert!(peak(&rig.run(0.3)) < 1e-3);
    // A seek of a stopped song, then play.
    rig.control(SongControl::Stop);
    rig.control(SongControl::Seek { order: 0, row: 0 });
    rig.control(SongControl::Play);
    assert!(
        rms(&rig.run(0.4)[at(0.1)..]) > 0.02,
        "and after a stop, a seek and a play"
    );
}

// ---- the end of a song -----------------------------------------------------

/// One pattern of 8 rows (a second) with a note on row 0 held to the end (no key off), on an
/// instrument whose release is `release` seconds.
fn one_second_song(release: f64, extra: impl FnOnce(&mut NativePattern)) -> NativeSong {
    let mut pattern = NativePattern::new("pattern-1", "A", 8, 2);
    put(&mut pattern, 0, 0, "C-4", "01", "80");
    extra(&mut pattern);
    song_of(&[click_patch(2, release)], vec![pattern], 120, 6)
}

fn not_looped() -> SongOptions {
    SongOptions {
        looped: false,
        ..SongOptions::default()
    }
}

#[test]
fn a_controlled_song_stops_at_the_top_when_it_is_not_looped_and_goes_round_when_it_is() {
    let song = one_second_song(0.002, |_| {});
    let mut rig = rig_with(song.clone(), not_looped(), true);
    rig.control(SongControl::Play);
    rig.run(0.9);
    let s = rig.reader.status();
    assert!(s.playing && s.row == 7, "{s:?}");
    rig.run(0.3);
    let s = rig.reader.status();
    assert!(!s.playing, "stopped at the end: {s:?}");
    assert_eq!((s.order, s.row), (0, 0), "at the top");
    assert!(rig.mixer.is_playing(VOICE), "the voice is kept");
    assert!(rig.events().is_empty());
    assert_eq!(peak(&rig.run(0.5)), 0.0, "and silent");
    // Play starts it again.
    rig.control(SongControl::Play);
    assert!(energy(&rig.run(0.3)) > 1.0);
    assert!(rig.reader.status().playing);

    // `Looped(true)` makes it go round.
    let mut rig = rig_with(song.clone(), not_looped(), true);
    rig.control(SongControl::Looped(true));
    rig.control(SongControl::Play);
    rig.run(2.5);
    let s = rig.reader.status();
    assert!(s.playing && s.rows >= 16, "{s:?}");
    // And `Looped(false)` ends it at the end of the round it is in.
    rig.control(SongControl::Looped(false));
    rig.run(1.0);
    assert!(!rig.reader.status().playing);
    assert_eq!(rig.position(), (0, 0));
}

#[test]
fn turning_looped_off_in_the_second_round_ends_that_round_and_not_at_once() {
    let song = one_second_song(0.002, |p| put(p, 0, 1, "###", "", ""));
    let mut rig = rig_with(song, SongOptions::default(), true);
    rig.control(SongControl::Play);
    rig.run(1.5);
    assert!(rig.reader.status().playing);
    rig.control(SongControl::Looped(false));
    rig.run(0.3);
    let s = rig.reader.status();
    assert!(s.playing, "round two plays on: {s:?}");
    rig.run(0.4);
    assert!(!rig.reader.status().playing, "and stops at its end, 2 s");
}

/// The frequency of a tone, by its rising zero crossings.
fn hz_of(x: &[f32]) -> f32 {
    let crossings = x.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
    crossings as f32 * RATE / x.len() as f32
}

/// 8 rows at 121 bpm and speed 6: 47,604 frames, which is not where a block ends, so the mixer's own
/// stop at the end of a round comes after the wrap, not at it.
const ROUND: usize = 47_604;

/// One mono voice holds E-3 (a release of half a second) when the song wraps, and the next round's first
/// note, C-3, is already scheduled on that very voice.
fn e_then_c_song() -> NativeSong {
    let mut pattern = NativePattern::new("pattern-1", "A", 8, 2);
    put(&mut pattern, 0, 0, "C-3", "01", "80");
    put(&mut pattern, 0, 7, "E-3", "01", "80");
    song_of(&[click_patch(1, 0.5)], vec![pattern], 121, 6)
}

/// Plays the song of `e_then_c_song` and, when `looped_off`, tells it not to loop 18 ms before its
/// `round`-th wrap (1 = the end of the first round): the sequencer, 20 ms ahead of the audio, has run
/// past the wrap by then. Returns the pitch of what rings 50..350 ms after the wrap and the status at
/// 600 ms after it.
fn ring_after_wrap(round: usize, looped_off: bool) -> (f32, cubed_mixer::SongStatus) {
    let wrap = round * ROUND;
    // The first block to be rendered after the block that ran the sequencer past the wrap (it runs
    // to head + 128 + 960 frames), so the toggle comes after the sequencer has seen the wrap.
    let blocks_before = (wrap - 1_088) / BLOCK + 2;
    assert!(
        blocks_before * BLOCK < wrap && wrap - blocks_before * BLOCK < at(0.02),
        "the toggle is just before the wrap"
    );
    let mut rig = rig_with(e_then_c_song(), SongOptions::default(), true);
    rig.control(SongControl::Play);
    let first = rig.blocks(blocks_before);
    assert!(energy(&first) > 1.0);
    if looped_off {
        rig.control(SongControl::Looped(false));
    }
    let after = rig.blocks((wrap + at(0.6) - blocks_before * BLOCK) / BLOCK);
    let from = wrap - blocks_before * BLOCK;
    let tail = &after[from + at(0.05)..from + at(0.35)];
    assert!(rms(tail) > 0.01, "something rings after wrap {round}");
    (hz_of(tail), rig.reader.status())
}

#[test]
fn looped_off_just_before_a_wrap_drops_the_next_round_that_was_already_scheduled() {
    // Not looping any more means the song ends at the end of the round it is in, whichever round
    // that is: nothing of the next round (scheduled in the bank already, 20 ms ahead) is heard, and
    // the voice rings out its own note, E-3, at its own pitch, where the control run goes on to the
    // next round's C-3.
    for round in 1..=3 {
        let (c, status) = ring_after_wrap(round, false);
        assert!(
            (c - 130.8).abs() < 8.0,
            "round {}'s C-3 follows when the song loops on: {c}",
            round + 1
        );
        assert!(status.playing, "wrap {round}: {status:?}");
        let (e, ended) = ring_after_wrap(round, true);
        assert!(
            (e - 164.8).abs() < 8.0,
            "round {round}'s E-3 rings out after wrap {round}: {e}"
        );
        assert!(!ended.playing, "wrap {round}: {ended:?}");
        assert_eq!((ended.order, ended.row), (0, 0), "stopped at the top");
    }
}

#[test]
fn looped_back_on_after_a_late_looped_off_cannot_take_the_dropped_round_back() {
    // The next round was dropped from the bank when the song was told not to loop: the song ends at
    // the wrap whatever it is told after. A song under control stops at the top (`Play` starts it
    // again), one nobody controls ends its voice.
    let blocks_before = (ROUND - 1_088) / BLOCK + 2;
    for controlled in [true, false] {
        let mut rig = rig_with(e_then_c_song(), SongOptions::default(), controlled);
        if controlled {
            rig.control(SongControl::Play);
        }
        rig.blocks(blocks_before);
        rig.control(SongControl::Looped(false));
        rig.blocks(1);
        rig.control(SongControl::Looped(true));
        rig.run(1.0);
        let s = rig.reader.status();
        assert!(!s.playing, "controlled {controlled}: {s:?}");
        if controlled {
            assert_eq!((s.order, s.row), (0, 0), "stopped at the top");
            assert!(rig.mixer.is_playing(VOICE));
            rig.control(SongControl::Play);
            assert!(energy(&rig.run(0.3)) > 1.0, "and plays again");
            assert!(rig.reader.status().playing);
        } else {
            assert!(rig.events().contains(&Event::Ended(VOICE)));
            assert!(!rig.mixer.is_playing(VOICE));
        }
    }
}

#[test]
fn a_wrap_the_look_ahead_had_seen_is_forgotten_by_a_stop_and_a_seek() {
    // The sequencer had seen the wrap (20 ms ahead) and the adapter has it noted when the transport
    // is cut. The song goes on from where it was put, and is told not to loop at once: it ends at
    // the end of that round, and not at the old wrap's frame a few blocks on.
    let blocks_before = (ROUND - 1_088) / BLOCK + 2;
    for seek in [false, true] {
        let mut rig = rig_with(e_then_c_song(), SongOptions::default(), true);
        rig.control(SongControl::Play);
        rig.blocks(blocks_before);
        if seek {
            // Row 3 of 8 (the round is a second long): five rows, 0.62 s, to go.
            rig.control(SongControl::Seek { order: 0, row: 3 });
        } else {
            // The row heard is the last, 7: 0.12 s to go once it plays again.
            rig.control(SongControl::Stop);
            rig.blocks(1);
            rig.control(SongControl::Play);
        }
        rig.control(SongControl::Looped(false));
        rig.run(0.05);
        let s = rig.reader.status();
        assert!(s.playing, "seek {seek}: the round plays on: {s:?}");
        rig.run(0.9);
        assert!(
            !rig.reader.status().playing,
            "seek {seek}: and ends with its own end"
        );
    }
}

/// Records where a looped song wraps, as an independent sequencer sees it.
struct Wraps(Vec<f64>);

impl NativeObserver for Wraps {
    fn all_notes_off(&mut self, time: f64) {
        self.0.push(time);
    }
}

#[test]
fn a_song_shorter_than_the_look_ahead_ends_at_the_first_wrap_the_audio_has_not_reached() {
    // Two rows of one tick each at 255 bpm: a round is 19.6 ms, so the sequencer's look-ahead holds
    // two wraps at a time. `Looped(false)` ends the song at the end of the round that is being
    // heard, the first wrap from the frame the bank has got to, and not at a later one.
    let mut pattern = NativePattern::new("pattern-1", "A", 2, 2);
    put(&mut pattern, 0, 0, "C-4", "01", "80");
    let song = song_of(&[click_patch(2, 0.002)], vec![pattern], 255, 1);
    let mut oracle = NativePlayer::new(
        NativeProgram::build(&song).unwrap(),
        RATE,
        NativeOptions::default(),
    );
    oracle.play(0);
    let mut wraps = Wraps(Vec::new());
    oracle.advance_to(at(3.0) as u64, &mut wraps);
    let wraps: Vec<u64> = wraps.0.iter().map(|&t| oracle.frame_at(t)).collect();
    assert!(wraps.len() > 100, "{} wraps in 3 s", wraps.len());
    let (mut left, mut right) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
    let (mut plain, mut two_in_flight) = (0, 0);
    // The first twenty toggles, and the first dozen of the rest whose look-ahead holds two wraps.
    for blocks_before in 100..1000 {
        let head = (blocks_before * BLOCK) as u64;
        let first = wraps.iter().copied().find(|&w| w >= head).unwrap();
        let second = wraps.iter().copied().find(|&w| w > first).unwrap();
        // The sequencer has run to `head + lead` (it ran to `head - 128 + 128 + lead` last block).
        let two = second < head + lead_frames(RATE);
        if two && two_in_flight < 12 {
            two_in_flight += 1;
        } else if !two && plain < 20 {
            plain += 1;
        } else {
            continue;
        }
        let mut player = NativeSongPlayer::new(
            song.clone(),
            RATE,
            SongOptions::default(),
            false,
            &NativeBuild::default(),
        )
        .unwrap();
        for _ in 0..blocks_before {
            player.render(&mut left, &mut right);
        }
        player.set_looped(false);
        // The song is over once the audio has reached that wrap.
        let mut over = None;
        for block in blocks_before..blocks_before + 20 {
            player.render(&mut left, &mut right);
            if !player.status().playing {
                over = Some(block + 1);
                break;
            }
        }
        let over = over.expect("the song ends within a few rounds") * BLOCK;
        // (Seen at a block's end, and the toggle takes effect in the next block at the earliest.)
        let want = (first.div_ceil(BLOCK as u64) as usize).max(blocks_before + 1) * BLOCK;
        assert_eq!(
            over, want,
            "toggled at frame {head}: the first wrap from there is {first}, the next {second}"
        );
    }
    assert_eq!((plain, two_in_flight), (20, 12));
}

#[test]
fn the_daws_old_pitch_is_a_build_option() {
    // A-4 is 440 Hz. The DAW's Amiga period model played every note from MIDI 59 up at 245.22 Hz
    // (a bug it has been fixed of); `NativeBuild::daw_pitch` is that, for comparing with it.
    let mut pattern = NativePattern::new("pattern-1", "A", 8, 2);
    put(&mut pattern, 0, 0, "A-4", "01", "80");
    let song = song_of(&[click_patch(1, 0.002)], vec![pattern], 120, 6);
    let hz = |daw_pitch: bool| {
        let build = NativeBuild {
            daw_pitch,
            ..NativeBuild::default()
        };
        let source =
            open_native_with(song.clone(), RATE, SongOptions::default(), false, &build).unwrap();
        hz_of(&rig_of(source).run(0.6)[at(0.1)..at(0.6)])
    };
    assert!((hz(false) - 440.0).abs() < 8.0, "{}", hz(false));
    assert!((hz(true) - 245.22).abs() < 8.0, "{}", hz(true));
}

#[test]
fn an_uncontrolled_song_ends_with_the_song_after_its_tails_ring_out() {
    // The held note's release is half a second: the voice goes on that long past the last row.
    let song = one_second_song(0.5, |_| {});
    let player = NativeSongPlayer::new(
        song.clone(),
        RATE,
        not_looped(),
        false,
        &NativeBuild::default(),
    )
    .unwrap();
    let tail = player.tail_frames() as usize;
    assert!(
        (at(0.5)..at(0.8)).contains(&tail),
        "the longest release, 0.5 s, and a little: {tail}"
    );
    let mut rig = rig_of(Box::new(PlayerSong::new(player, false, false)));
    let mut ended = None;
    let mut out = Vec::new();
    for block in 0..(4 * RATE as usize / BLOCK) {
        out.extend(rig.blocks(1));
        if rig.events().contains(&Event::Ended(VOICE)) {
            ended = Some((block + 1) * BLOCK);
            break;
        }
    }
    let ended = ended.expect("the song ends");
    assert!(
        ended >= at(1.0) + tail && ended <= at(1.0) + tail + 2 * BLOCK,
        "ends a tail after its last row: {ended}"
    );
    assert!(
        rms(&out[at(1.05)..at(1.3)]) > 0.005,
        "the held note is still ringing after the last row"
    );
    assert!(
        peak(&out[ended - 4 * BLOCK..]) < 1e-3,
        "and has rung out when the voice goes"
    );

    // The same song opened with `open_song` does the same, from its bytes.
    let bytes = cubed_tracker::native::write_cmod(&song).unwrap();
    let mut rig = rig_of(
        open_native_bytes(&bytes, RATE, not_looped(), false, &NativeBuild::default()).unwrap(),
    );
    let mut count = 0;
    while count < 8 * RATE as usize / BLOCK {
        rig.blocks(1);
        count += 1;
        if rig.events().contains(&Event::Ended(VOICE)) {
            break;
        }
    }
    assert!(
        count * BLOCK > at(1.4) && count * BLOCK < at(1.7),
        "{count}"
    );

    // Looped, it never ends.
    let mut rig = rig_with(song, SongOptions::default(), false);
    rig.run(4.0);
    assert!(rig.events().is_empty());
}

#[test]
fn a_jump_past_the_end_stops_the_song_looped_or_not() {
    // `B05` at row 3: the order list has one position, so the jump goes past the end and the DAW
    // stops, whether it loops or not.
    let song = one_second_song(0.002, |p| put_effect(p, 1, 3, "B05"));
    for looped in [true, false] {
        let options = SongOptions {
            looped,
            ..SongOptions::default()
        };
        let mut rig = rig_with(song.clone(), options, true);
        rig.control(SongControl::Play);
        rig.run(0.3);
        assert!(rig.reader.status().playing, "looped {looped}");
        rig.run(0.3);
        let s = rig.reader.status();
        assert!(!s.playing, "looped {looped}: {s:?}");
        assert_eq!(
            (s.order, s.row),
            (0, 0),
            "looped {looped}: stopped at the top"
        );
        assert!(
            rig.mixer.is_playing(VOICE),
            "looped {looped}: the voice is kept"
        );
        rig.run(0.5);
        assert_eq!(
            peak(&rig.run(0.3)),
            0.0,
            "the notes were let go (looped {looped})"
        );
        // Play starts it from the top again.
        rig.control(SongControl::Play);
        rig.run(0.2);
        let s = rig.reader.status();
        assert!(s.playing && s.row <= 1, "looped {looped}: {s:?}");
    }
}

#[test]
fn an_uncontrolled_song_that_a_jump_past_the_end_stopped_ends_its_voice_looped_or_not() {
    // The DAW stops at a `Bxx` past the order list whether it loops or not, so a voice nobody
    // controls (a game's `play_music(.., loop = true)`) ends there and is not left silent for ever.
    let song = one_second_song(0.002, |p| put_effect(p, 1, 3, "B05"));
    for looped in [true, false] {
        let options = SongOptions {
            looped,
            ..SongOptions::default()
        };
        let mut rig = rig_with(song.clone(), options, false);
        let mut ended = None;
        for block in 0..(3 * RATE as usize / BLOCK) {
            rig.blocks(1);
            if rig.events().contains(&Event::Ended(VOICE)) {
                ended = Some((block + 1) * BLOCK);
                break;
            }
        }
        let ended = ended.unwrap_or_else(|| panic!("looped {looped}: the voice never ends"));
        // Row 3 ends at 0.5 s; the release is 2 ms and the longest tail a little more.
        assert!(
            (at(0.5)..at(0.8)).contains(&ended),
            "looped {looped}: ends at frame {ended}"
        );
        assert!(!rig.mixer.is_playing(VOICE), "looped {looped}");
    }
}

// ---- files, tracks, determinism -------------------------------------------

#[test]
fn a_rebuilt_song_takes_over_at_the_place_of_the_old_one() {
    let mut rig = rig(base_song(), true);
    rig.control(SongControl::Seek { order: 0, row: 4 });
    rig.control(SongControl::Loop(SongLoop::Pattern { order: 0 }));
    rig.control(SongControl::Play);
    rig.run(0.7);
    let at = rig.reader.status();
    assert!(at.playing);
    // The edited song (here a tempo of 180) is opened stopped in another slot; one batch
    // crossfades it in and puts it where the old one is.
    let mut edited = base_song();
    edited.bpm = Number::from(180);
    let new = open_native(edited, RATE, SongOptions::default(), true).unwrap();
    let new_reader = new.song_reader().unwrap();
    rig.mixer.apply(Command::PrepareSource(SourceId(1), new));
    let new_voice = VoiceId(8);
    let mut batch = Vec::from(swap_commands(
        VOICE,
        PlaySource::new(new_voice, SourceId(1), MUSIC),
        2_400,
    ));
    for control in [
        SongControl::Seek {
            order: at.order,
            row: at.row,
        },
        SongControl::Loop(SongLoop::Pattern { order: at.order }),
        SongControl::Play,
    ] {
        batch.push(Command::SourceEvent {
            voice: new_voice,
            event: SourceEvent::Song(control),
        });
    }
    for command in batch {
        rig.mixer.apply(command);
    }
    let crossfade = rig.run(0.6);
    assert!(energy(&crossfade[..2_400]) > 0.0, "the old voice fades out");
    assert!(energy(&crossfade[2_400..]) > 0.0, "the new one plays");
    let s = new_reader.status();
    assert!(s.playing);
    assert_eq!(s.order, at.order, "the same pattern, looped");
    assert_eq!(s.tempo, 180, "the edited song");
    assert!(!rig.mixer.is_playing(VOICE), "the old voice has ended");
    assert!(rig.mixer.is_playing(new_voice));
    assert!(rig.events().contains(&Event::Ended(VOICE)));
}

#[test]
fn bytes_that_are_no_song_are_refused_and_every_container_opens() {
    for bytes in [
        &b"not a song"[..],
        b"",
        b"PK\x03\x04 and then nothing",
        b"{\"version\": 3}",
        b"{}",
    ] {
        for stopped in [true, false] {
            let refused = open_controlled_song(
                SongFormat::Native,
                bytes,
                RATE,
                SongOptions::default(),
                stopped,
            );
            assert!(refused.is_err(), "{:?}", String::from_utf8_lossy(bytes));
        }
        assert!(open_song(SongFormat::Native, bytes, RATE, SongOptions::default()).is_err());
        assert!(open_native_bytes(
            bytes,
            RATE,
            SongOptions::default(),
            true,
            &NativeBuild::default()
        )
        .is_err());
    }
    assert_eq!(SongFormat::from_extension("CMOD"), Some(SongFormat::Native));
    assert_eq!(SongFormat::from_extension("cmod"), Some(SongFormat::Native));

    // The ZIP the DAW writes, and the plain JSON of its first version: the same song, bit for bit.
    let zip = fixture("n32_polyphony.cmod");
    let json = to_json(&read_cmod(&zip).unwrap(), WriteMode::Lossless)
        .unwrap()
        .into_bytes();
    assert!(zip.starts_with(b"PK") && json.starts_with(b"{"));
    let render = |bytes: &[u8]| {
        let source = open_controlled_song(
            SongFormat::Native,
            bytes,
            RATE,
            SongOptions::default(),
            false,
        )
        .unwrap();
        let mut rig = rig_of(source);
        assert!(rig.reader.alive() && rig.reader.channels() > 0);
        rig.run(2.0)
    };
    let (a, b) = (render(&zip), render(&json));
    assert!(energy(&a) > 1.0, "the song plays");
    assert!(
        a.iter().zip(&b).all(|(x, y)| x.to_bits() == y.to_bits()),
        "both containers are the same song"
    );
    // A stopped one is silent until played.
    let mut stopped = rig_of(
        open_controlled_song(SongFormat::Native, &zip, RATE, SongOptions::default(), true).unwrap(),
    );
    assert!(peak(&stopped.run(0.5)) < 1e-9);
    stopped.control(SongControl::Play);
    assert!(energy(&stopped.run(1.0)) > 1.0);
}

#[test]
fn a_song_of_the_committed_fixtures_renders_the_same_bytes_twice() {
    // Notes, a macro ramp, a pattern with delays and retriggers: every engine is built inside a
    // seeded scope, so two builds of one song are one sound.
    for name in [
        "n32_polyphony.cmod",
        "n01_notes_basic.cmod",
        "n09_vibrato.cmod",
        "n28_macros.cmod",
        "n31_interpolation.cmod",
        "n15_ext_pattern_delay.cmod",
    ] {
        let bytes = fixture(name);
        let render = || {
            let mut rig = rig_of(
                open_native_bytes(
                    &bytes,
                    RATE,
                    SongOptions::default(),
                    false,
                    &NativeBuild::default(),
                )
                .unwrap(),
            );
            rig.run(2.5)
        };
        let (a, b) = (render(), render());
        assert!(energy(&a) > 0.01, "{name} plays");
        assert!(
            a.iter().zip(&b).all(|(x, y)| x.to_bits() == y.to_bits()),
            "{name}: two renders differ"
        );
    }
}

#[test]
fn only_the_first_32_tracks_play_and_the_song_says_so() {
    let play = |tracks: usize, track: usize| {
        let mut pattern = NativePattern::new("pattern-1", "A", 8, tracks);
        put(&mut pattern, track, 0, "C-4", "01", "80");
        song_of(&[click_patch(2, 0.002)], vec![pattern], 120, 6)
    };
    let last = play(32, 31);
    assert!(native_warnings(&last).is_empty());
    let mut rig = rig(last, false);
    assert_eq!(rig.reader.channels(), 32);
    assert!(energy(&rig.run(0.5)) > 1.0, "track 32 plays");

    let beyond = play(33, 32);
    let warnings = native_warnings(&beyond);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("33") && warnings[0].contains("32"),
        "{warnings:?}"
    );
    let player = NativeSongPlayer::new(
        beyond.clone(),
        RATE,
        SongOptions::default(),
        false,
        &NativeBuild::default(),
    )
    .unwrap();
    assert_eq!(player.warnings(), warnings.as_slice());
    let mut rig = rig_of(open_native(beyond, RATE, SongOptions::default(), false).unwrap());
    assert_eq!(rig.reader.channels(), 32);
    assert_eq!(peak(&rig.run(0.5)), 0.0, "track 33 is not played");
}

#[test]
fn a_song_that_cannot_be_built_says_why() {
    let mut song = base_song();
    song.patterns.clear();
    song.sequence.clear();
    let err = open_native(song, RATE, SongOptions::default(), true)
        .err()
        .unwrap();
    assert!(err.contains("no patterns"), "{err}");
    // A patch that is no patch names its slot.
    let mut song = base_song();
    song.patches[1].1 = Arc::from("{\"not\": \"a patch\"}");
    let err = open_native(song, RATE, SongOptions::default(), true)
        .err()
        .unwrap();
    assert!(err.contains("instrument 02"), "{err}");
    // A sample rate no engine runs at.
    let err = open_native(base_song(), 100.0, SongOptions::default(), true)
        .err()
        .unwrap();
    assert!(err.contains("sample rate"), "{err}");
}

#[test]
fn the_start_order_is_the_subsong() {
    let options = SongOptions {
        subsong: 1,
        ..SongOptions::default()
    };
    let mut rig = rig_with(base_song(), options, true);
    rig.run(0.01);
    assert_eq!(rig.position(), (1, 0));
    rig.control(SongControl::Play);
    rig.run(0.5);
    assert_eq!(rig.position().0, 1);
    // Out of range clamps.
    let options = SongOptions {
        subsong: 99,
        ..SongOptions::default()
    };
    let mut rig = rig_with(base_song(), options, true);
    rig.run(0.01);
    assert_eq!(rig.position(), (1, 0));
}

#[test]
fn controls_for_other_formats_are_ignored() {
    let mut rig = rig(base_song(), true);
    rig.control(SongControl::Play);
    rig.run(0.2);
    for control in [
        SongControl::SeekVoice {
            voice: 1,
            order: 3,
            row: 3,
        },
        SongControl::VoiceLoop {
            voice: 0,
            range: Some((0, 1)),
        },
        SongControl::SetOrder {
            order: 0,
            channel: 0,
            pattern: 1,
            transpose: 0,
        },
        SongControl::SetRestart(1),
        SongControl::SetTableRow {
            table: 0,
            row: 0,
            left: 1,
            right: 2,
        },
        SongControl::SidChip {
            model: 1,
            revision: 0,
        },
        SongControl::SetInstrument(Default::default()),
    ] {
        rig.control(control);
    }
    rig.run(0.2);
    let s = rig.reader.status();
    assert!(s.playing, "{s:?}");
    // None of them switched the scopes on (`Scopes` is the adapter's own control, and is tested apart).
    let mut scope = [0.0f32; 64];
    assert_eq!(rig.reader.scope(0, &mut scope), 0);
}

#[test]
fn the_song_keeps_its_time_at_other_sample_rates() {
    // A row is 0.125 s whatever the rate; the position is read at the frame the audio is at.
    for rate in [22_050.0f32, 44_100.0, 96_000.0] {
        let mut player = NativeSongPlayer::new(
            base_song(),
            rate,
            SongOptions::default(),
            false,
            &NativeBuild::default(),
        )
        .unwrap();
        let (mut l, mut r) = ([0.0f32; 128], [0.0f32; 128]);
        let mut loudest = 0.0f32;
        for block in 1..=(3.0 * rate as f64 / 128.0) as usize {
            player.render(&mut l, &mut r);
            loudest = l.iter().chain(&r).fold(loudest, |m, s| m.max(s.abs()));
            let s = player.status();
            let t = block as f64 * 128.0 / rate as f64;
            // The row the audio is in (the last row of a round is the 24th).
            let row = (t / 0.125 + 1e-9).floor() as usize % 24;
            let want = if row < 16 {
                (0, row as u16)
            } else {
                (1, row as u16 - 16)
            };
            assert_eq!((s.order, s.row), want, "{rate} Hz at {t} s: {s:?}");
        }
        assert!(loudest > 0.05, "{rate} Hz: the song sounds");
    }
}

// ---- every song of the fixtures, steered at random --------------------------

/// A small deterministic generator (xorshift64*), so a failing run repeats.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// A control chosen at random, edits and nonsense included.
fn random_control(random: &mut Random) -> SongControl {
    match random.below(18) {
        0 => SongControl::Play,
        1 => SongControl::Stop,
        2 => SongControl::Seek {
            order: random.below(6) as u16,
            row: random.below(70) as u16,
        },
        3 => SongControl::Loop(SongLoop::Range {
            order: random.below(4) as u16,
            row0: random.below(16) as u16,
            row1: random.below(40) as u16,
        }),
        4 => SongControl::Loop(SongLoop::None),
        5 => SongControl::MuteMask(random.next() as u32),
        6 => SongControl::SoloMask(if random.below(2) == 0 {
            0
        } else {
            random.next() as u32
        }),
        7 => SongControl::PreviewOn {
            instrument: random.below(8) as u8,
            note: random.below(128) as u8,
            velocity: random.below(100) as f32 / 80.0,
            duration: random.below(30_000) as u32,
        },
        8 => SongControl::PreviewOff,
        9 => SongControl::Looped(random.below(2) == 0),
        10 => SongControl::Timing {
            tempo: random.below(256) as u8,
            speed: random.below(40) as u8,
        },
        11 => SongControl::SetPatchParam {
            instrument: random.below(8) as u8,
            edit: if random.below(2) == 0 {
                ParamEdit::gain(random.below(30) as f32 / 10.0)
            } else {
                ParamEdit::macro_value(random.below(5) as usize, random.below(11) as f32 / 10.0)
            },
        },
        12 => SongControl::SetPatchParam {
            instrument: random.below(8) as u8,
            edit: ParamEdit::new(random.next() as u128, random.below(30) as u16, f32::NAN),
        },
        _ => live_cell(
            random.below(6) as u16,
            random.below(70) as u16,
            random.below(34) as u8,
            LiveCell {
                note: [0, 255, 128, 1, 60, 127, 200][random.below(7) as usize],
                instrument: random.below(133) as u8,
                volume: (random.below(2) == 0).then(|| random.next() as u8),
                effect: b"0123456789ABCDEFGHKLMNOPRTUXZ?"[random.below(30) as usize],
                param: random.next() as u8,
                effect2: b"0123456789ABCDEF"[random.below(16) as usize],
                param2: random.next() as u8,
            },
        ),
    }
}

#[test]
fn every_song_of_the_fixtures_survives_being_steered_at_random() {
    let mut names: Vec<String> = std::fs::read_dir(fixtures())
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with('n') && n.ends_with(".cmod"))
        .collect();
    names.sort();
    assert!(names.len() >= 70, "{} fixture songs", names.len());
    let mut random = Random(0x5eed_cafe_f00d_0001);
    let mut played = 0;
    let mut heard = 0usize;
    for name in &names {
        let bytes = fixture(name);
        let song = read_cmod(&bytes).unwrap_or_else(|e| panic!("{name}: cannot be read: {e}"));
        let stopped = random.below(2) == 0;
        let options = SongOptions {
            looped: random.below(3) != 0,
            subsong: random.below(3) as usize,
            ..SongOptions::default()
        };
        let source = open_native(song, RATE, options, stopped)
            .unwrap_or_else(|e| panic!("{name}: cannot be opened: {e}"));
        let mut rig = rig_of(source);
        let mut sounded = false;
        for step in 0..40 {
            if step % 3 == 0 {
                for _ in 0..1 + random.below(3) {
                    let control = random_control(&mut random);
                    if random.below(2) == 0 {
                        rig.control_by_wire(control);
                    } else {
                        rig.control(control);
                    }
                }
            }
            let out = rig.blocks(1 + random.below(30) as usize);
            assert!(
                out.iter().all(|s| s.is_finite()),
                "{name}: a sample is not a number"
            );
            sounded |= peak(&out) > 1e-3;
            let s = rig.reader.status();
            assert!(
                s.order < 4096 && s.row < 4096 && s.pattern < 4096,
                "{name}: {s:?}"
            );
            assert!(s.speed >= 1, "{name}: {s:?}");
            let mut levels = [0.0f32; 40];
            rig.reader.levels(&mut levels);
            assert!(
                levels.iter().all(|l| l.is_finite() && *l >= 0.0),
                "{name}: {levels:?}"
            );
        }
        assert!(
            rig.mixer.is_playing(VOICE) || !stopped,
            "{name}: a song under control keeps its voice"
        );
        played += 1;
        heard += sounded as usize;
    }
    // Every song reads and opens (a failure above names it); how many sounded under all the steering
    // is printed, so a drift shows (a song that stays silent for ever is not an error here: a seek
    // or a mute may have been the last word).
    assert_eq!(played, names.len());
    println!("{heard} of {played} fixture songs sounded");
    assert!(heard >= 40, "{heard} of {played} sounded");
}

// ---- scopes ------------------------------------------------------------------

/// The frames the engines' output limiter looks ahead (1.5 ms; every patch has one on): the mix
/// is this much later than the voices a scope is made of.
const LIMITER_LAG: usize = 72;

/// A patch with its compressor off. Without a `compressors` entry the chain a patch gets has one on
/// at -12 dB, and with the limiter that is the DAW's master dynamics; a scope is made before the
/// effects, so it only equals the mix when there is none.
fn uncompressed(mut p: Value) -> Value {
    p["synthState"]["compressors"] = json!({"10005": {
        "id": "10005", "active": false, "thresholdDb": -12.0, "ratio": 4.0,
        "attackMs": 10.0, "releaseMs": 80.0, "makeupGainDb": 3.0, "mix": 0.5,
    }});
    p
}

fn player_of(song: NativeSong, stopped: bool) -> NativeSongPlayer {
    NativeSongPlayer::new(
        song,
        RATE,
        SongOptions::default(),
        stopped,
        &NativeBuild::default(),
    )
    .unwrap()
}

/// What a player rendered in chunks of the given sizes (cycled): the mix as `(l + r) / 2`, and
/// each channel's scope frames as `scope` handed them out after each chunk.
struct Played {
    mix: Vec<f32>,
    left: Vec<f32>,
    right: Vec<f32>,
    scopes: Vec<Vec<f32>>,
}

fn play_chunks(
    player: &mut NativeSongPlayer,
    frames: usize,
    sizes: &[usize],
    mut each: impl FnMut(&mut NativeSongPlayer, usize),
) -> Played {
    let channels = player.channels();
    let mut played = Played {
        mix: Vec::new(),
        left: Vec::new(),
        right: Vec::new(),
        scopes: vec![Vec::new(); channels],
    };
    let (mut l, mut r) = ([0.0f32; 256], [0.0f32; 256]);
    let mut out = [0.0f32; 256];
    let mut i = 0;
    while played.mix.len() < frames {
        let k = sizes[i % sizes.len()];
        i += 1;
        player.render(&mut l[..k], &mut r[..k]);
        played.left.extend_from_slice(&l[..k]);
        played.right.extend_from_slice(&r[..k]);
        played
            .mix
            .extend(l[..k].iter().zip(&r[..k]).map(|(a, b)| (a + b) * 0.5));
        for (c, scope) in played.scopes.iter_mut().enumerate() {
            let got = player.scope(c, &mut out[..k]);
            scope.extend_from_slice(&out[..got]);
            // A channel that gave fewer frames (scopes off) keeps the streams the same length.
            scope.resize(played.mix.len(), 0.0);
        }
        each(player, i);
    }
    played
}

#[test]
fn a_scope_is_what_the_track_made_in_the_chunk_rendered_and_the_tracks_add_up_to_the_mix() {
    // Odd chunk sizes, so a chunk begins and ends in the middle of the player's 128-frame
    // blocks: the frames `scope` returns must be the ones `render` handed out, in order, so
    // that the tracks' scopes summed are the mix (a limiter's lookahead later; both
    // instruments have no compressor and play under the limiter's threshold).
    let song = base_song_of(
        uncompressed(click_patch(4, 0.002)),
        uncompressed(patch(2, 1)),
    );
    let mut player = player_of(song, true);
    player.set_scopes(true);
    player.control(SongControl::Play);
    let sizes = [1, 7, 100, 128, 255, 256, 33, 129, 64, 200];
    let p = play_chunks(&mut player, at(3.4), &sizes, |_, _| {});
    assert!(peak(&p.mix) > 0.05, "the song sounded");
    let sum = |i: usize| p.scopes.iter().map(|s| s[i]).sum::<f32>();
    let error = (0..p.mix.len() - LIMITER_LAG)
        .map(|i| (sum(i) - p.mix[i + LIMITER_LAG]).abs())
        .fold(0.0, f32::max);
    assert!(
        error <= 1e-6,
        "the tracks' scopes summed against the mix: {error} (mix peak {})",
        peak(&p.mix)
    );
    // Track 0 (a click sine) and 1 (a saw) have a scope of their own; 2 and 3 have no notes.
    assert!(rms(&p.scopes[0]) > 0.02, "{}", rms(&p.scopes[0]));
    assert!(rms(&p.scopes[1]) > 0.01, "{}", rms(&p.scopes[1]));
    assert_eq!(peak(&p.scopes[2]), 0.0);
    assert_eq!(peak(&p.scopes[3]), 0.0);
    // A chunk is at most what the player keeps (the ring less the staged block): a longer one
    // is cut to the newest frames.
    let mut long = [0.0f32; 1000];
    assert_eq!(player.scope(0, &mut long), 384);
    assert_eq!(player.scope(4, &mut long), 0, "no such channel");
}

#[test]
fn a_track_is_silent_in_its_scope_when_it_is_muted_or_has_nothing_to_play() {
    let mut player = player_of(base_song(), true);
    player.set_scopes(true);
    player.control(SongControl::Play);
    // Mute track 0 at the start: its notes are silent from their first sample.
    player.control(SongControl::Mute {
        channel: 0,
        on: true,
    });
    let p = play_chunks(&mut player, at(3.0), &[128], |_, _| {});
    assert_eq!(peak(&p.scopes[0]), 0.0, "muted");
    assert!(rms(&p.scopes[1]) > 0.01, "the saw plays on");
    // Unmuted, it plays, and a solo on track 1 silences it again.
    player.control(SongControl::Mute {
        channel: 0,
        on: false,
    });
    player.control(SongControl::Seek { order: 0, row: 0 });
    let p = play_chunks(&mut player, at(1.0), &[128], |_, _| {});
    assert!(rms(&p.scopes[0]) > 0.02, "heard again");
    player.control(SongControl::Solo {
        channel: 1,
        on: true,
    });
    play_chunks(&mut player, at(0.1), &[128], |_, _| {});
    let p = play_chunks(&mut player, at(2.0), &[128], |_, _| {});
    assert_eq!(peak(&p.scopes[0]), 0.0, "left out by a solo");
    assert!(rms(&p.scopes[1]) > 0.01);
}

#[test]
fn scopes_on_or_off_the_audio_is_the_same_bits() {
    // Steered the same way: seeks, a mute, a preview, a patch edit, a live cell, a stop and a play.
    let drive = |scopes: bool| {
        let mut player = player_of(base_song(), true);
        if scopes {
            player.set_scopes(true);
        }
        player.control(SongControl::Play);
        let sizes = [128, 100, 17, 256];
        let p = play_chunks(&mut player, at(6.0), &sizes, |player, i| match i {
            40 => player.control(SongControl::PreviewOn {
                instrument: 2,
                note: 60,
                velocity: 0.9,
                duration: 3_000,
            }),
            90 => player.control(SongControl::Mute {
                channel: 1,
                on: true,
            }),
            140 => player.control(live_cell(
                0,
                4,
                0,
                LiveCell {
                    note: 70,
                    instrument: 1,
                    volume: Some(0x70),
                    effect: 0,
                    param: 0,
                    effect2: 0,
                    param2: 0,
                },
            )),
            200 => player.control(SongControl::SetPatchParam {
                instrument: 1,
                edit: ParamEdit::gain(0.4),
            }),
            260 => player.control(SongControl::Seek { order: 1, row: 2 }),
            330 => {
                player.control(SongControl::Stop);
                player.control(SongControl::Play);
            }
            _ => {}
        });
        (p.left, p.right)
    };
    let (off_l, off_r) = drive(false);
    let (on_l, on_r) = drive(true);
    assert!(peak(&off_l) > 0.05);
    let bits = |x: &[f32]| x.iter().map(|s| s.to_bits()).collect::<Vec<_>>();
    assert_eq!(bits(&off_l), bits(&on_l));
    assert_eq!(bits(&off_r), bits(&on_r));
}

#[test]
fn a_scope_that_is_off_reads_nothing_and_one_that_is_switched_on_starts_flat() {
    let mut player = player_of(base_song(), true);
    player.control(SongControl::Play);
    let mut out = [1.0f32; 64];
    assert_eq!(player.scope(0, &mut out), 0, "off: nothing");
    assert_eq!(out[0], 1.0, "and the buffer is not touched");
    let (mut l, mut r) = ([0.0f32; 64], [0.0f32; 64]);
    // 0.5 s in, with a note sounding: in the middle of a block, switch the scopes on.
    for _ in 0..375 {
        player.render(&mut l, &mut r);
    }
    player.render(&mut l[..40], &mut r[..40]);
    assert!(peak(&l[..40]) > 0.0, "a note sounds");
    player.set_scopes(true);
    player.render(&mut l[..20], &mut r[..20]);
    assert_eq!(player.scope(0, &mut out[..20]), 20);
    assert_eq!(
        peak(&out[..20]),
        0.0,
        "the staged block was rendered before: flat, not stale"
    );
    for _ in 0..4 {
        player.render(&mut l, &mut r);
    }
    assert_eq!(player.scope(0, &mut out), 64);
    assert!(peak(&out) > 0.0, "the next blocks are in");
    player.set_scopes(false);
    assert_eq!(player.scope(0, &mut out), 0, "off again");
    // (The staged block holds 4 more frames of the 128 after the chunks so far.)
    player.set_scopes(true);
    player.render(&mut l[..3], &mut r[..3]);
    assert_eq!(player.scope(0, &mut out[..3]), 3);
    assert_eq!(
        peak(&out[..3]),
        0.0,
        "and on again: nothing kept from before"
    );
}

#[test]
fn the_probe_hands_a_native_songs_scopes_to_a_reader() {
    // Through the mixer, as a host reads them: `Scopes(true)` over the wire, then each channel's
    // ring. Silent channels read flat, the sounding ones do not, a muted one goes flat.
    let mut rig = rig(base_song(), true);
    assert!(!rig.reader.scopes_enabled());
    let mut ring = [1.0f32; 512];
    assert_eq!(
        rig.reader.scope(0, &mut ring),
        0,
        "nothing before the scopes are on"
    );
    rig.control_by_wire(SongControl::Scopes(true));
    rig.control(SongControl::Play);
    let mut loudest = [0.0f32; 4];
    for _ in 0..30 {
        rig.run(0.1);
        for (c, loudest) in loudest.iter_mut().enumerate() {
            let got = rig.reader.scope(c, &mut ring);
            assert!(got > 0 && got <= 512);
            assert!(ring[..got].iter().all(|x| x.is_finite()));
            *loudest = loudest.max(peak(&ring[..got]));
        }
    }
    assert!(rig.reader.scopes_enabled());
    assert!(loudest[0] > 0.05 && loudest[1] > 0.02, "{loudest:?}");
    assert_eq!(loudest[2] + loudest[3], 0.0, "{loudest:?}");
    assert_eq!(rig.reader.scope(4, &mut ring), 0, "no such channel");
    // Ring positions advance with the audio.
    let before = rig.reader.scope_position(0);
    rig.run(0.1);
    assert_eq!(rig.reader.scope_position(0), before + 37 * BLOCK as u64);
    // A muted track's ring goes flat within a few blocks, and the others play on.
    rig.control(SongControl::Mute {
        channel: 0,
        on: true,
    });
    rig.run(0.05);
    let mut after = 0.0f32;
    for _ in 0..20 {
        rig.run(0.1);
        let got = rig.reader.scope(0, &mut ring);
        after = after.max(peak(&ring[..got]));
    }
    assert_eq!(after, 0.0);
    rig.control_by_wire(SongControl::Scopes(false));
    rig.run(0.1);
    let at = rig.reader.scope_position(0);
    rig.run(0.2);
    assert_eq!(
        rig.reader.scope_position(0),
        at,
        "off: the ring does not move"
    );
}

#[test]
fn every_fixture_song_has_scopes_that_change_no_bit_of_its_audio() {
    let mut names: Vec<String> = std::fs::read_dir(fixtures())
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with('n') && n.ends_with(".cmod"))
        .collect();
    names.sort();
    assert!(names.len() >= 70);
    // Every song in a release build; a debug build (the dsp runs slowly there) takes every third.
    let step = if cfg!(debug_assertions) { 3 } else { 1 };
    let names: Vec<String> = names.into_iter().step_by(step).collect();
    let mut scoped = 0;
    for name in &names {
        let drive = |on: bool| {
            let song = read_cmod(&fixture(name)).unwrap();
            let mut player = player_of(song, true);
            player.set_scopes(on);
            player.control(SongControl::Play);
            play_chunks(&mut player, at(1.0), &[128, 77, 256], |_, _| {})
        };
        let off = drive(false);
        let on = drive(true);
        let bits = |x: &[f32]| x.iter().map(|s| s.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(&off.left), bits(&on.left), "{name}");
        assert_eq!(bits(&off.right), bits(&on.right), "{name}");
        assert!(
            on.scopes.iter().flatten().all(|x| x.is_finite()),
            "{name}: a scope sample is not a number"
        );
        assert!(
            off.scopes.iter().flatten().all(|&x| x == 0.0),
            "{name}: scopes off read flat"
        );
        // A scope never hears what the song does not: a song with silent audio has silent scopes.
        let scope_peak = on.scopes.iter().map(|s| peak(s)).fold(0.0, f32::max);
        if peak(&on.mix) == 0.0 {
            assert_eq!(scope_peak, 0.0, "{name}");
        }
        scoped += (scope_peak > 1e-3) as usize;
    }
    println!(
        "{scoped} of {} fixture songs have a scope that sounds",
        names.len()
    );
    assert!(
        scoped * 10 >= names.len() * 8,
        "{scoped} of {}",
        names.len()
    );
}

// ---- the user's own songs ---------------------------------------------------

fn cmods_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                found.extend(cmods_under(&path));
            } else if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("cmod"))
            {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// `CUBED_DAW_CMODS=<dir>` (walked recursively; skipped when unset): every `.cmod` of the folder is
/// opened as a mixer voice, played for 10 seconds and steered a little, and what it costs is printed.
#[test]
fn songs_of_the_users_own_play_through_the_adapter() {
    let Some(dir) = std::env::var_os("CUBED_DAW_CMODS") else {
        return;
    };
    let seconds = 10.0;
    let (mut played, mut shares, mut builds) = (0, Vec::new(), Vec::new());
    for path in cmods_under(Path::new(&dir)) {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let bytes = std::fs::read(&path).unwrap();
        let started = std::time::Instant::now();
        let source = match open_native_bytes(
            &bytes,
            RATE,
            SongOptions::default(),
            true,
            &NativeBuild::default(),
        ) {
            Ok(source) => source,
            Err(e) => {
                println!("{name}: refused: {e}");
                continue;
            }
        };
        let build_ms = started.elapsed().as_secs_f64() * 1e3;
        let mut rig = rig_of(source);
        let channels = rig.reader.channels();
        rig.control(SongControl::Play);
        let started = std::time::Instant::now();
        let mut out = Vec::new();
        for second in 0..seconds as usize {
            if second == 3 {
                rig.control(SongControl::Seek { order: 0, row: 16 });
            }
            if second == 5 {
                rig.control(SongControl::Mute {
                    channel: 0,
                    on: true,
                });
            }
            if second == 7 {
                rig.control(SongControl::Stop);
                rig.control(SongControl::Play);
            }
            out.extend(rig.run(1.0));
        }
        let share = started.elapsed().as_secs_f64() / seconds;
        assert!(out.iter().all(|s| s.is_finite()), "{name}");
        let s = rig.reader.status();
        println!(
            "{name}: {channels} tracks, build {build_ms:.0} ms, {seconds} s in {:.1}% of real time, peak {:.3}, \
             {} rows, at {}:{}",
            share * 100.0,
            peak(&out),
            s.rows,
            s.order,
            s.row
        );
        assert!(s.playing || s.rows > 0, "{name}: {s:?}");
        played += 1;
        shares.push(share);
        builds.push(build_ms);
    }
    if played > 0 {
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
        println!(
            "{played} songs: build {:.0} ms on average, {seconds} s rendered in {:.1}% of real time on average, {:.1}% at worst",
            mean(&builds),
            mean(&shares) * 100.0,
            shares.iter().cloned().fold(0.0, f64::max) * 100.0
        );
    }
}
