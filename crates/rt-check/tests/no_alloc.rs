//! Every source the engine's mixer will host renders its blocks without
//! allocating or freeing: after a warm-up, each 128-frame block is checked.
//!
//! cargo test -p cubed-rt-check
//!
//! With `CUBED_RT_TRACE=1` every counted allocation prints a backtrace.

use cubed_ahx::player::AhxPlayer;
use cubed_dsp::audio_engine::AudioEngine;
use cubed_dsp::biquad::FilterType;
use cubed_dsp::effect_stack::EffectStack;
use cubed_dsp::graph::{ModulationTransformation, ModulationType};
use cubed_dsp::impulse_generator::ImpulseResponseGenerator;
use cubed_dsp::nodes::{
    AnalogOscillatorStateUpdate, Bitcrusher, Chorus, Compressor, Convolver, Delay, FilterSlope,
    Freeverb, Limiter, LimiterMode, Saturation, Waveform,
};
use cubed_dsp::{AutomationFrame, PortId};
use cubed_mixer::songs::{open_song, SongFormat, SongOptions};
use cubed_mixer::{
    BusId, BusSettings, Clip, ClipId, Command, DspInsert, Duck, Effect, EffectKind, Listener,
    Mixer, MixerConfig, Play, PlaySource, SendSettings, SourceId, Spatial, SpatialMode, Start,
    VoiceId,
};
use cubed_mixer::{PlaySfx, SfxPreset, SourceEvent, SynthSource};
use cubed_opl::a2::live::LiveEdit;
use cubed_opl::a2::player::{A2Loop, A2Player};
use cubed_opl::audition::OplAudition;
use cubed_opl::edit::A2mDoc;
use cubed_opl::fm::FmPatch;
use cubed_rt_check::{allocations_during, trace_allocations, CountingAllocator};
use cubed_sid::stream::SidChipPlayer;
use cubed_sid::{SidModel, SidSong, SidSongPlayer};
use cubed_tracker::{Loop, Player, PlayerOptions, Probe, LEVEL_SLOTS, SCOPE_FRAMES};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

const RATE: u32 = 48_000;
const BLOCK: usize = 128;
const BLOCKS_PER_SECOND: usize = RATE as usize / BLOCK;
/// Blocks rendered before counting, so one-time setup (tables built on first
/// use, buffers sized to the first block) is not counted.
const WARMUP_BLOCKS: usize = BLOCKS_PER_SECOND;

/// Calls `render(block)` for a second of warm-up, then for `seconds` more,
/// failing at the first of those blocks that allocates or frees.
fn assert_no_alloc(name: &str, seconds: usize, mut render: impl FnMut(usize)) {
    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    for block in 0..WARMUP_BLOCKS {
        render(block);
    }
    for block in WARMUP_BLOCKS..WARMUP_BLOCKS + seconds * BLOCKS_PER_SECOND {
        let events = allocations_during(|| render(block));
        assert_eq!(
            events, 0,
            "{name}: block {block} made {events} allocations or frees"
        );
    }
}

/// A fixture file from another crate's `tests/` directory.
fn fixture(path: &str) -> Vec<u8> {
    let path = format!("{}/../{path}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

#[test]
fn sid_song_player() {
    for path in ["s3-chain.asid", "s59-drum-example.asid"] {
        for model in [SidModel::Sid8580, SidModel::Sid6581] {
            let song = SidSong::parse(&fixture(&format!("sid/tests/fixtures/sid/{path}")))
                .expect("fixture parses");
            let mut player =
                SidSongPlayer::with_model(song, model, RATE as f64, 0).expect("player builds");
            let mut out = [0f32; BLOCK];
            let (mut a, mut b, mut c) = ([0f32; BLOCK], [0f32; BLOCK], [0f32; BLOCK]);
            assert_no_alloc(&format!("{path} {model:?}"), 5, |_| {
                player.render_taps(&mut out, [&mut a, &mut b, &mut c]);
            });
        }
    }
}

/// The register-stream player that PSID playback feeds: a few timed writes
/// per block, as a 50 Hz play routine spreads them.
#[test]
fn sid_chip_player() {
    let mut player = SidChipPlayer::new(true, RATE as f64, 985_248.0).expect("player builds");
    player.write(24, 0x0f); // volume
    player.write(5, 0x09); // voice 1 attack/decay
    player.write(6, 0xa0); // voice 1 sustain/release
    let mut out = [0f32; BLOCK];
    let (mut a, mut b, mut c) = ([0f32; BLOCK], [0f32; BLOCK], [0f32; BLOCK]);
    assert_no_alloc("SidChipPlayer", 5, |block| {
        let freq = (block * 37 % 0xffff) as u16;
        player.write_after(10, 0, freq as u8);
        player.write_after(20, 1, (freq >> 8) as u8);
        player.write_after(1_000, 4, if block % 40 < 20 { 0x41 } else { 0x40 });
        player.render(&mut out, &mut a, &mut b, &mut c);
    });
}

#[test]
fn ahx_player() {
    for path in ["a_new_beginning.ahx", "a_little_cyberfunk.hvl"] {
        for hifi in [false, true] {
            let bytes = fixture(&format!("ahx/tests/fixtures/songs/{path}"));
            let mut player = AhxPlayer::new(&bytes, RATE, 2).expect("fixture parses");
            player.set_hifi(hifi);
            player.play();
            let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
            assert_no_alloc(&format!("{path} hifi={hifi}"), 10, |_| {
                player.render(&mut left, &mut right);
            });
        }
    }
}

#[test]
fn a2m_player() {
    for path in [
        "NAB622/corridors of time.a2m",
        "Kvee/mega man 3 title.a2m",
        "Kvee/ym3812 funk.a2m",
    ] {
        let bytes = fixture(&format!("opl/tests/fixtures/a2m/{path}"));
        let mut player = A2Player::new(&bytes, RATE as f64).expect("player builds");
        player.play();
        let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
        assert_no_alloc(path, 10, |_| {
            player.render(&mut left, &mut right);
        });
    }
}

/// An Adlib Tracker II song under live control: seeks (the chip, the resampler
/// and the engine reset in place), mutes and solos, every kind of loop, the
/// position and levels read every block, and live edits of cells, instruments,
/// macros and timing landing in the song as it plays.
#[test]
fn a2m_live_control() {
    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    let bytes = fixture("opl/tests/fixtures/a2m/NAB622/corridors of time.a2m");
    let mut doc = A2mDoc::from_bytes(&bytes).unwrap();
    // Edits made up front, off the audio thread: what the host would send.
    let mut edits: Vec<LiveEdit> = Vec::new();
    for (i, op) in [
        serde_json::json!({"op": "set_cell", "pattern": 0, "row": 20, "channel": 2, "note": 60, "instrument": 1}),
        serde_json::json!({"op": "set_instrument", "instrument": 1, "carrier": {"attack": 9}, "feedback": 3}),
        serde_json::json!({"op": "set_arpeggio_macro", "macro": 2, "length": 2, "entries": [{"entry": 2, "value": 7}]}),
        serde_json::json!({"op": "set_fm_macro", "macro": 3, "length": 1, "steps": [{"step": 1, "duration": 3}]}),
        serde_json::json!({"op": "set_vibrato_macro", "macro": 2, "length": 2, "data": [0, 5]}),
        serde_json::json!({"op": "set_tempo", "tempo": 80}),
    ]
    .into_iter()
    .enumerate()
    {
        doc.apply(&op).unwrap_or_else(|e| panic!("op {i}: {e}"));
        edits.extend(doc.live_edits().expect("a live edit"));
    }
    assert!(edits.len() >= 6);
    let mut player = A2Player::new(&bytes, RATE as f64).expect("player builds");
    player.set_levels_enabled(true);
    player.play();
    let tracks = player.track_count();
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    let mut levels = [0f32; 32];
    let mut sounded = 0.0f32;
    // One warm-up second, then 30 counted ones.
    for block in 0..BLOCKS_PER_SECOND {
        player.render(&mut left, &mut right);
        let _ = block;
    }
    for block in 0..30 * BLOCKS_PER_SECOND {
        let (second, in_second) = (block / BLOCKS_PER_SECOND, block % BLOCKS_PER_SECOND);
        let events = allocations_during(|| {
            if in_second == 0 {
                player.seek(second % 4, second % 7 * 4);
                match second {
                    2 => player.set_mute(1, true),
                    3 => player.set_loop(A2Loop::Pattern(1)),
                    4 => player.pause(),
                    5 => player.play(),
                    6 => player.set_loop(A2Loop::Range {
                        order: 0,
                        row0: 2,
                        row1: 9,
                    }),
                    7 => player.set_solo(0, true),
                    8 => player.set_solo(0, false),
                    9 => player.set_loop(A2Loop::None),
                    10..=15 => {
                        let landed = player.apply_edit(&edits[second - 10]);
                        assert!(landed, "edit {} did not land", second - 10);
                    }
                    _ => {}
                }
            }
            player.render(&mut left, &mut right);
            let status = player.status();
            assert!(status.speed > 0);
            let n = player.track_levels(&mut levels);
            assert_eq!(n, tracks);
        });
        assert_eq!(
            events, 0,
            "second {second}: block {block} made {events} allocations or frees"
        );
        sounded += levels.iter().cloned().fold(0.0, f32::max);
    }
    assert!(sounded > 0.0, "the song sounded");
}

/// The instrument audition: notes on and off, a patch edit under a held note, and
/// a note struck every few blocks (voices stolen), with no allocation.
#[test]
fn opl_audition() {
    let mut a = OplAudition::new(RATE as f64, FmPatch::plain());
    let mut patch = FmPatch::plain();
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    assert_no_alloc("OplAudition", 10, |block| {
        if block % 7 == 0 {
            a.note_on(
                48 + (block % 29) as u8,
                0.5 + (block % 3) as f32 * 0.25,
                if block % 2 == 0 { 3_000 } else { 0 },
            );
        }
        if block % 23 == 0 {
            a.note_off(48 + ((block + 5) % 29) as u8);
        }
        if block % 31 == 0 {
            patch.fm[9] = (block % 8) as u8;
            patch.fm[10] = (block % 16) as u8;
            a.set_patch(patch);
        }
        if block % 301 == 0 {
            a.all_notes_off();
        }
        a.render(&mut left, &mut right);
    });
}

/// A tracker module from its very first block (a player allocates nothing
/// once built), through seeks, mutes and the song's loop. With
/// `CUBED_MODULES=<dir>`, every module in that directory too.
#[test]
fn tracker_player() {
    let mut songs = vec![
        (
            "demo.mod".to_string(),
            fixture("tracker/tests/fixtures/demo.mod"),
        ),
        (
            "demo.s3m".to_string(),
            fixture("tracker/tests/fixtures/demo.s3m"),
        ),
        (
            "demo.xm".to_string(),
            fixture("tracker/tests/fixtures/demo.xm"),
        ),
    ];
    if let Some(dir) = std::env::var_os("CUBED_MODULES") {
        for entry in std::fs::read_dir(dir).expect("CUBED_MODULES is a directory") {
            let path = entry.unwrap().path();
            if cubed_tracker::sniff(&std::fs::read(&path).unwrap()).is_some() {
                songs.push((path.display().to_string(), std::fs::read(&path).unwrap()));
            }
        }
    }
    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    for (name, bytes) in songs {
        let module = cubed_tracker::load(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        let channels = module.channels;
        let mut player = Player::new(module, RATE as f32, PlayerOptions::default());
        let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
        for block in 0..30 * BLOCKS_PER_SECOND {
            let events = allocations_during(|| {
                if block == 10 * BLOCKS_PER_SECOND {
                    player.seek(1, 4);
                    player.set_channel_muted(0, true);
                }
                if block == 20 * BLOCKS_PER_SECOND {
                    player.set_channel_muted(0, false);
                    player.set_pattern_loop(true);
                }
                player.render(&mut left, &mut right);
            });
            assert_eq!(
                events, 0,
                "{name} ({channels} channels): block {block} made {events} allocations or frees"
            );
        }
    }
}

/// A tracker module under live control: stop and play, seeks, every kind of
/// loop, mutes and solos, note previews of every instrument (AdLib included),
/// and a probe read every block with the channel scopes switched on and off.
#[test]
fn tracker_live_control() {
    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    for name in ["demo.mod", "demo.s3m", "demo.xm"] {
        let bytes = fixture(&format!("tracker/tests/fixtures/{name}"));
        let module = cubed_tracker::load(&bytes).unwrap();
        let instruments = module.samples.len().max(module.instruments.len()).max(1);
        let mut player = Player::new(module, RATE as f32, PlayerOptions::default());
        let probe = Probe::new(player.module().channels);
        player.attach_probe(probe.clone());
        let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
        let (mut levels, mut ring) = ([0f32; LEVEL_SLOTS], [0f32; SCOPE_FRAMES]);
        let mut sounded = 0.0f32;
        for block in 0..40 * BLOCKS_PER_SECOND {
            let (second, in_second) = (block / BLOCKS_PER_SECOND, block % BLOCKS_PER_SECOND);
            let events = allocations_during(|| {
                if in_second == 0 {
                    player.seek(second % 4, second % 7);
                    probe.set_scopes(second % 6 < 4);
                    match second {
                        2 => player.set_mute_mask(0b10),
                        3 => player.set_loop(Loop::Pattern(1)),
                        4 => player.stop(),
                        5 => player.play(),
                        6 => player.set_loop(Loop::Range {
                            order: 0,
                            row0: 2,
                            row1: 9,
                        }),
                        7 => player.set_solo_mask(0b101),
                        8 => player.set_solo_mask(0),
                        9 => player.set_loop(Loop::None),
                        _ => {}
                    }
                }
                if in_second == 10 {
                    let duration = if second % 2 == 0 { 4_800 } else { 0 };
                    player.preview_on(
                        (1 + second % instruments) as u8,
                        (36 + second * 5 % 48) as u8,
                        0.8,
                        duration,
                    );
                }
                if in_second == 200 {
                    player.preview_off();
                }
                player.render(&mut left, &mut right);
                let _ = probe.status();
                probe.levels(&mut levels);
                for channel in 0..probe.channels() {
                    probe.scope(channel, &mut ring);
                }
            });
            sounded = sounded.max(levels.iter().fold(0.0, |m, &l| m.max(l)));
            assert_eq!(
                events, 0,
                "{name}: block {block} made {events} allocations or frees"
            );
        }
        assert!(sounded > 0.01, "{name} sounded");
    }
}

/// A module song steered through the mixer: opened stopped, every `SongControl`
/// applied from decoded wire bytes (as the worklet does), and read back.
#[test]
fn mixer_song_control() {
    use cubed_mixer::songs::open_module_song;
    use cubed_mixer::{wire, SongCell, SongControl, SongLoop, SONG_LEVEL_SLOTS, SONG_SCOPE_FRAMES};
    let rate = RATE as f32;
    let mut mixer = Mixer::new(MixerConfig {
        sample_rate: rate,
        max_block: BLOCK,
        ..MixerConfig::default()
    });
    let music = BusId(1);
    mixer.apply(Command::SetBus(music, BusSettings::default()));
    let song = open_module_song(
        SongFormat::Xm,
        &fixture("tracker/tests/fixtures/demo.xm"),
        rate,
        SongOptions::default(),
        true,
    )
    .unwrap();
    let reader = song.song_reader().unwrap();
    let voice = VoiceId(5);
    mixer.apply(Command::PrepareSource(SourceId(0), song));
    mixer.apply(Command::PlaySource(PlaySource::new(
        voice,
        SourceId(0),
        music,
    )));
    let controls = [
        SongControl::Scopes(true),
        SongControl::Seek { order: 1, row: 8 },
        SongControl::Play,
        SongControl::SetCell(SongCell {
            pattern: 1,
            row: 9,
            channel: 2,
            note: 64,
            instrument: 2,
            volume: 0x30,
            ..Default::default()
        }),
        SongControl::Loop(SongLoop::Range {
            order: 1,
            row0: 8,
            row1: 15,
        }),
        SongControl::Mute {
            channel: 2,
            on: true,
        },
        SongControl::SoloMask(0b11),
        SongControl::PreviewOn {
            instrument: 2,
            note: 64,
            velocity: 1.0,
            duration: 2_000,
        },
        SongControl::Stop,
        SongControl::Seek { order: 0, row: 0 },
        SongControl::Looped(false),
        SongControl::Loop(SongLoop::Pattern { order: 2 }),
        SongControl::Play,
        SongControl::SoloMask(0),
        SongControl::MuteMask(0),
        SongControl::PreviewOn {
            instrument: 1,
            note: 48,
            velocity: 0.5,
            duration: 0,
        },
        SongControl::PreviewOff,
        SongControl::Loop(SongLoop::None),
        SongControl::Looped(true),
        SongControl::Scopes(false),
    ];
    // The wire bytes are made here, off the audio thread; decoding and applying
    // them is what the audio thread does.
    let encoded: Vec<Vec<u8>> = controls
        .iter()
        .map(|&control| {
            let mut bytes = Vec::new();
            wire::encode(
                &Command::SourceEvent {
                    voice,
                    event: SourceEvent::Song(control),
                },
                &mut bytes,
            );
            bytes
        })
        .collect();
    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    let (mut levels, mut ring) = ([0f32; SONG_LEVEL_SLOTS], [0f32; SONG_SCOPE_FRAMES]);
    let per_control = BLOCKS_PER_SECOND / 2;
    let events = allocations_during(|| {
        for (i, bytes) in encoded.iter().enumerate() {
            for command in wire::decode(bytes) {
                mixer.apply(command.unwrap());
            }
            for _ in 0..per_control {
                mixer.process(&mut left, &mut right);
                mixer.drain_events(|_| {});
                let _ = reader.status();
                reader.levels(&mut levels);
                reader.scope(i % 4, &mut ring);
            }
        }
    });
    assert_eq!(events, 0, "{events} allocations or frees");
    assert!(reader.alive() && mixer.is_playing(voice));
}

/// An Adlib song steered through the mixer the same way, from its very first block (the
/// song is built and warmed up off the audio thread): every control as decoded wire bytes,
/// live edits of cells, an instrument and the timing, a preview over the song that an
/// instrument edit reaches, the scopes switched on and off, and the readers read each block.
#[test]
fn mixer_a2m_song_control() {
    use cubed_mixer::songs::{open_a2m, open_opl_audition};
    use cubed_mixer::{
        wire, SongCell, SongControl, SongInstrument, SongLoop, SONG_LEVEL_SLOTS, SONG_SCOPE_FRAMES,
    };
    let rate = RATE as f32;
    let bytes = fixture("opl/tests/fixtures/a2m/NAB622/corridors of time.a2m");
    let mut mixer = Mixer::new(MixerConfig {
        sample_rate: rate,
        max_block: BLOCK,
        ..MixerConfig::default()
    });
    let music = BusId(1);
    mixer.apply(Command::SetBus(music, BusSettings::default()));
    let song = open_a2m(
        cubed_opl::a2::parse(&bytes).unwrap(),
        rate,
        SongOptions::default(),
        true,
    )
    .unwrap();
    let reader = song.song_reader().unwrap();
    let (voice, audition) = (VoiceId(5), VoiceId(6));
    mixer.apply(Command::PrepareSource(SourceId(0), song));
    mixer.apply(Command::PlaySource(PlaySource::new(
        voice,
        SourceId(0),
        music,
    )));
    let plain = SongInstrument {
        number: 1,
        fm: [
            0x21, 0x21, 0x3f, 0x00, 0xf2, 0xf4, 0x24, 0x27, 0x00, 0x00, 0x00,
        ],
        ..Default::default()
    };
    mixer.apply(Command::PrepareSource(
        SourceId(1),
        open_opl_audition(&plain, rate, 4),
    ));
    mixer.apply(Command::PlaySource(PlaySource::new(
        audition,
        SourceId(1),
        music,
    )));
    let mut edited = plain;
    edited.fm[4] = 0xa4;
    edited.fm[9] = 3;
    let controls = [
        SongControl::Scopes(true),
        SongControl::Seek { order: 1, row: 8 },
        SongControl::Play,
        SongControl::SetCell(SongCell {
            pattern: 1,
            row: 9,
            channel: 2,
            note: 49,
            instrument: 2,
            effect: 0x0c,
            param: 0x20,
            period: 0x0a03,
            ..Default::default()
        }),
        SongControl::PreviewOn {
            instrument: 2,
            note: 60,
            velocity: 1.0,
            duration: 0,
        },
        SongControl::SetInstrument(SongInstrument {
            number: 2,
            ..edited
        }),
        SongControl::Loop(SongLoop::Range {
            order: 1,
            row0: 8,
            row1: 15,
        }),
        SongControl::Mute {
            channel: 2,
            on: true,
        },
        SongControl::SoloMask(0b11),
        SongControl::Timing {
            tempo: 60,
            speed: 5,
        },
        SongControl::PreviewOff,
        SongControl::Stop,
        SongControl::Seek { order: 0, row: 0 },
        SongControl::Looped(false),
        SongControl::Loop(SongLoop::Pattern { order: 2 }),
        SongControl::Play,
        SongControl::SoloMask(0),
        SongControl::MuteMask(0),
        SongControl::PreviewOn {
            instrument: 1,
            note: 48,
            velocity: 0.5,
            duration: 2_000,
        },
        SongControl::SetInstrument(plain),
        SongControl::Loop(SongLoop::None),
        SongControl::Looped(true),
        SongControl::Scopes(false),
        SongControl::Scopes(true),
        SongControl::Seek { order: 3, row: 40 },
    ];
    let encode = |voice, event| {
        let mut bytes = Vec::new();
        wire::encode(&Command::SourceEvent { voice, event }, &mut bytes);
        bytes
    };
    // The wire bytes are made here, off the audio thread; decoding and applying
    // them is what the audio thread does.
    let mut encoded: Vec<Vec<u8>> = controls
        .iter()
        .map(|&control| encode(voice, SourceEvent::Song(control)))
        .collect();
    // The audition voice's: a chord, an edit under it, the releases.
    for event in [
        SourceEvent::NoteOn {
            note: 57,
            velocity: 1.0,
            duration: 0,
        },
        SourceEvent::NoteOn {
            note: 64,
            velocity: 0.7,
            duration: 20_000,
        },
        SourceEvent::Song(SongControl::SetInstrument(edited)),
        SourceEvent::NoteOff { note: 57 },
        SourceEvent::AllNotesOff,
    ] {
        encoded.push(encode(audition, event));
    }
    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    let (mut levels, mut ring) = ([0f32; SONG_LEVEL_SLOTS], [0f32; SONG_SCOPE_FRAMES]);
    let per_control = BLOCKS_PER_SECOND / 3;
    let mut sounded = 0.0f32;
    let events = allocations_during(|| {
        for (i, bytes) in encoded.iter().enumerate() {
            for command in wire::decode(bytes) {
                mixer.apply(command.unwrap());
            }
            for _ in 0..per_control {
                mixer.process(&mut left, &mut right);
                mixer.drain_events(|_| {});
                let _ = reader.status();
                reader.levels(&mut levels);
                reader.scope(i % 18, &mut ring);
                sounded = sounded.max(levels.iter().cloned().fold(0.0, f32::max));
            }
        }
    });
    assert_eq!(events, 0, "{events} allocations or frees");
    assert!(sounded > 0.0, "the song sounded");
    assert!(reader.alive() && mixer.is_playing(voice));
}

/// An AHX song steered through the mixer the same way, from its very first block: every control
/// as decoded wire bytes (a step, a position entry, the restart too), a preview, and the readers
/// read each block.
#[test]
fn mixer_ahx_song_control() {
    use cubed_mixer::songs::open_ahx;
    use cubed_mixer::{wire, SongCell, SongControl, SongLoop, SONG_LEVEL_SLOTS};
    let rate = RATE as f32;
    let song =
        cubed_ahx::format::parse(&fixture("ahx/tests/fixtures/songs/a_new_beginning.ahx")).unwrap();
    let track = song.positions[1].track[2] as u16;
    let mut mixer = Mixer::new(MixerConfig {
        sample_rate: rate,
        max_block: BLOCK,
        ..MixerConfig::default()
    });
    let music = BusId(1);
    mixer.apply(Command::SetBus(music, BusSettings::default()));
    let source = open_ahx(song, rate, SongOptions::default(), true).unwrap();
    let reader = source.song_reader().unwrap();
    let voice = VoiceId(5);
    mixer.apply(Command::PrepareSource(SourceId(0), source));
    mixer.apply(Command::PlaySource(PlaySource::new(
        voice,
        SourceId(0),
        music,
    )));
    let controls = [
        SongControl::Seek { order: 1, row: 8 },
        SongControl::Play,
        SongControl::SetCell(SongCell {
            pattern: track,
            row: 9,
            note: 40,
            instrument: 2,
            effect: 0x0c,
            param: 0x20,
            ..Default::default()
        }),
        SongControl::SetOrder {
            order: 1,
            channel: 2,
            pattern: track as u8,
            transpose: -5,
        },
        SongControl::SetRestart(1),
        SongControl::PreviewOn {
            instrument: 2,
            note: 60,
            velocity: 1.0,
            duration: 0,
        },
        SongControl::Loop(SongLoop::Range {
            order: 1,
            row0: 8,
            row1: 15,
        }),
        SongControl::Mute {
            channel: 2,
            on: true,
        },
        SongControl::SoloMask(0b11),
        SongControl::PreviewOff,
        SongControl::Stop,
        SongControl::Seek { order: 0, row: 0 },
        SongControl::Looped(false),
        SongControl::Loop(SongLoop::Pattern { order: 2 }),
        SongControl::Play,
        SongControl::SoloMask(0),
        SongControl::MuteMask(0),
        SongControl::PreviewOn {
            instrument: 1,
            note: 48,
            velocity: 0.5,
            duration: 2_000,
        },
        SongControl::Loop(SongLoop::None),
        SongControl::Looped(true),
        SongControl::Scopes(true),
        SongControl::Seek { order: 3, row: 20 },
    ];
    let encoded: Vec<Vec<u8>> = controls
        .iter()
        .map(|&control| {
            let mut bytes = Vec::new();
            wire::encode(
                &Command::SourceEvent {
                    voice,
                    event: SourceEvent::Song(control),
                },
                &mut bytes,
            );
            bytes
        })
        .collect();
    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    let mut levels = [0f32; SONG_LEVEL_SLOTS];
    let per_control = BLOCKS_PER_SECOND / 3;
    let mut sounded = 0.0f32;
    let events = allocations_during(|| {
        for bytes in &encoded {
            for command in wire::decode(bytes) {
                mixer.apply(command.unwrap());
            }
            for _ in 0..per_control {
                mixer.process(&mut left, &mut right);
                mixer.drain_events(|_| {});
                let _ = reader.status();
                reader.levels(&mut levels);
                sounded = sounded.max(levels.iter().cloned().fold(0.0, f32::max));
            }
        }
    });
    assert_eq!(events, 0, "{events} allocations or frees");
    assert!(sounded > 0.0, "the song sounded");
    assert!(reader.alive() && mixer.is_playing(voice));
}

/// A SID song steered through the mixer the same way, from its very first block: every control as
/// decoded wire bytes (a row, an instrument and a table row too), the scopes on, and the readers read
/// each block.
#[test]
fn mixer_sid_song_control() {
    use cubed_mixer::songs::open_sid;
    use cubed_mixer::{
        wire, SongCell, SongControl, SongInstrument, SongLoop, SONG_LEVEL_SLOTS, SONG_SCOPE_FRAMES,
    };
    let rate = RATE as f32;
    let song = cubed_sid::SidSong::parse(&fixture("sid/tests/fixtures/sid/s3-chain.asid")).unwrap();
    let mut mixer = Mixer::new(MixerConfig {
        sample_rate: rate,
        max_block: BLOCK,
        ..MixerConfig::default()
    });
    let music = BusId(1);
    mixer.apply(Command::SetBus(music, BusSettings::default()));
    let source = open_sid(song, rate, SongOptions::default(), true).unwrap();
    let reader = source.song_reader().unwrap();
    let voice = VoiceId(5);
    mixer.apply(Command::PrepareSource(SourceId(0), source));
    mixer.apply(Command::PlaySource(PlaySource::new(
        voice,
        SourceId(0),
        music,
    )));
    let controls = [
        SongControl::Scopes(true),
        SongControl::Seek { order: 0, row: 8 },
        SongControl::Play,
        SongControl::SetCell(SongCell {
            pattern: 0,
            row: 9,
            note: 49,
            instrument: 1,
            effect: 0x0f,
            param: 4,
            ..Default::default()
        }),
        SongControl::SetInstrument(SongInstrument {
            number: 1,
            fm: [0x08, 0xf4, 0x41, 2, 1, 0, 1, 1, 0, 0, 0],
            ..Default::default()
        }),
        SongControl::SetTableRow {
            table: 1,
            row: 0,
            left: 0x90,
            right: 0,
        },
        // Another chip, and back: a model and a 6581 revision.
        SongControl::SidChip {
            model: 2,
            revision: 0,
        },
        SongControl::SidChip {
            model: 1,
            revision: 1,
        },
        SongControl::SidChip {
            model: 0,
            revision: 0,
        },
        SongControl::PreviewOn {
            instrument: 1,
            note: 60,
            velocity: 1.0,
            duration: 0,
        },
        SongControl::Loop(SongLoop::Range {
            order: 0,
            row0: 4,
            row1: 11,
        }),
        SongControl::Mute {
            channel: 2,
            on: true,
        },
        SongControl::SoloMask(0b11),
        SongControl::PreviewOff,
        SongControl::Stop,
        SongControl::Seek { order: 0, row: 0 },
        SongControl::Looped(false),
        SongControl::Loop(SongLoop::Pattern { order: 0 }),
        SongControl::Play,
        SongControl::SoloMask(0),
        SongControl::MuteMask(0),
        SongControl::PreviewOn {
            instrument: 1,
            note: 48,
            velocity: 0.5,
            duration: 2_000,
        },
        SongControl::Loop(SongLoop::None),
        SongControl::Looped(true),
        SongControl::Scopes(false),
        SongControl::Scopes(true),
        SongControl::Seek { order: 1, row: 4 },
        // Each voice by its own place: playing, stopped, and a place that is not there.
        SongControl::SeekVoice {
            voice: 2,
            order: 0,
            row: 9,
        },
        SongControl::Stop,
        SongControl::SeekVoice {
            voice: 1,
            order: 0,
            row: 5,
        },
        SongControl::SeekVoice {
            voice: 7,
            order: 3,
            row: 99,
        },
        SongControl::Play,
        // A voice's own loop: set, one that is not there, cleared; set again past its range.
        SongControl::VoiceLoop {
            voice: 1,
            range: Some((0, 0)),
        },
        SongControl::VoiceLoop {
            voice: 1,
            range: Some((9, 12)),
        },
        SongControl::Seek { order: 0, row: 3 },
        SongControl::VoiceLoop {
            voice: 1,
            range: None,
        },
        SongControl::VoiceLoop {
            voice: 2,
            range: Some((0, 0)),
        },
        SongControl::VoiceLoop {
            voice: 2,
            range: None,
        },
    ];
    let encoded: Vec<Vec<u8>> = controls
        .iter()
        .map(|&control| {
            let mut bytes = Vec::new();
            wire::encode(
                &Command::SourceEvent {
                    voice,
                    event: SourceEvent::Song(control),
                },
                &mut bytes,
            );
            bytes
        })
        .collect();
    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    let (mut levels, mut ring) = ([0f32; SONG_LEVEL_SLOTS], [0f32; SONG_SCOPE_FRAMES]);
    let per_control = BLOCKS_PER_SECOND / 3;
    let mut sounded = 0.0f32;
    let events = allocations_during(|| {
        for (i, bytes) in encoded.iter().enumerate() {
            for command in wire::decode(bytes) {
                mixer.apply(command.unwrap());
            }
            for _ in 0..per_control {
                mixer.process(&mut left, &mut right);
                mixer.drain_events(|_| {});
                let _ = reader.status();
                reader.levels(&mut levels);
                reader.scope(i % 3, &mut ring);
                sounded = sounded.max(levels.iter().cloned().fold(0.0, f32::max));
            }
        }
    });
    assert_eq!(events, 0, "{events} allocations or frees");
    assert!(sounded > 0.0, "the song sounded");
    assert!(reader.alive() && mixer.is_playing(voice));
}

/// A PSID tune through the mixer, from its very first block (the player is built, its init run, off the audio
/// thread): play, stop, mutes and solos as decoded wire bytes, the scopes on and off, and the readers read each
/// block. The tune's code runs live inside `render`.
#[test]
fn mixer_psid_song_control() {
    use cubed_mixer::songs::open_psid_at;
    use cubed_mixer::{wire, SongControl, SONG_LEVEL_SLOTS, SONG_SCOPE_FRAMES};
    let rate = RATE as f32;
    let tune = fixture("sid/tests/fixtures/psid/arp.sid");
    let mut mixer = Mixer::new(MixerConfig {
        sample_rate: rate,
        max_block: BLOCK,
        ..MixerConfig::default()
    });
    let music = BusId(1);
    mixer.apply(Command::SetBus(music, BusSettings::default()));
    let source = open_psid_at(&tune, rate, Some(0), 1.5, true).unwrap();
    let reader = source.song_reader().unwrap();
    let voice = VoiceId(5);
    mixer.apply(Command::PrepareSource(SourceId(0), source));
    mixer.apply(Command::PlaySource(PlaySource::new(
        voice,
        SourceId(0),
        music,
    )));
    let controls = [
        SongControl::Scopes(true),
        SongControl::Play,
        SongControl::Mute {
            channel: 1,
            on: true,
        },
        SongControl::SoloMask(0b101),
        SongControl::SidChip {
            model: 2,
            revision: 0,
        },
        SongControl::SidChip {
            model: 1,
            revision: 4,
        },
        // What a tune cannot take on the audio thread is ignored, allocating nothing.
        SongControl::Seek { order: 0, row: 3 },
        SongControl::PreviewOn {
            instrument: 1,
            note: 60,
            velocity: 1.0,
            duration: 0,
        },
        SongControl::Stop,
        SongControl::SoloMask(0),
        SongControl::MuteMask(0),
        SongControl::Play,
        SongControl::Looped(false),
        SongControl::Scopes(false),
        SongControl::Scopes(true),
    ];
    let encoded: Vec<Vec<u8>> = controls
        .iter()
        .map(|&control| {
            let mut bytes = Vec::new();
            wire::encode(
                &Command::SourceEvent {
                    voice,
                    event: SourceEvent::Song(control),
                },
                &mut bytes,
            );
            bytes
        })
        .collect();
    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    let (mut levels, mut ring) = ([0f32; SONG_LEVEL_SLOTS], [0f32; SONG_SCOPE_FRAMES]);
    let per_control = BLOCKS_PER_SECOND / 2;
    let mut sounded = 0.0f32;
    let events = allocations_during(|| {
        for (i, bytes) in encoded.iter().enumerate() {
            for command in wire::decode(bytes) {
                mixer.apply(command.unwrap());
            }
            for _ in 0..per_control {
                mixer.process(&mut left, &mut right);
                mixer.drain_events(|_| {});
                let _ = reader.status();
                reader.levels(&mut levels);
                reader.scope(i % 3, &mut ring);
                sounded = sounded.max(levels.iter().cloned().fold(0.0, f32::max));
            }
        }
    });
    assert_eq!(events, 0, "{events} allocations or frees");
    assert!(sounded > 0.0, "the tune sounded");
    assert!(reader.alive() && mixer.is_playing(voice));
}

/// The DAW's native synth song the worklet's tests play (`worklet/test/fixtures/native_demo.cmod`, written by
/// `make_native_demo.py`): 16 tracks on 6 instruments, two of them with wavetables.
fn native_demo() -> Vec<u8> {
    fixture("worklet/test/fixtures/native_demo.cmod")
}

/// The oscillator gain of a patch as the engine's edit carries it: what a patch editor sends over wire tag 33.
fn oscillator_edit(patch: &str, value: f64) -> cubed_dsp::live::ParamEdit {
    use cubed_dsp::patch_edit::PatchDoc;
    let mut doc = PatchDoc::from_value(serde_json::from_str(patch).unwrap()).unwrap();
    let node = doc
        .nodes()
        .into_iter()
        .find(|n| n.type_name == "oscillator")
        .expect("the patch has an oscillator")
        .id;
    doc.set_param(&node, "gain", &serde_json::json!(value))
        .unwrap()
        .edit
        .unwrap()
}

/// A native song through the mixer, from its very first block (the six engines are built and warmed up, off the
/// audio thread, when it opens): every control as decoded wire bytes (a cell packed as the engine packs it, a
/// preview, the instrument's volume, a macro, an oscillator's gain and a node that is not there, the loops, the
/// mutes, the timing, the transport), and the readers read each block.
#[test]
fn mixer_native_song_control() {
    use cubed_dsp::live::ParamEdit;
    use cubed_mixer::songs::open_native;
    use cubed_mixer::{wire, SongCell, SongControl, SongLoop, SONG_LEVEL_SLOTS, SONG_SCOPE_FRAMES};
    use cubed_tracker::native::{pack, read_cmod, LiveCell};
    let rate = RATE as f32;
    let song = read_cmod(&native_demo()).unwrap();
    let bass = oscillator_edit(&song.patches[0].1, 0.3);
    let mut mixer = Mixer::new(MixerConfig {
        sample_rate: rate,
        max_block: BLOCK,
        ..MixerConfig::default()
    });
    let music = BusId(1);
    mixer.apply(Command::SetBus(music, BusSettings::default()));
    let source = open_native(song, rate, SongOptions::default(), true).unwrap();
    let reader = source.song_reader().unwrap();
    assert_eq!(reader.channels(), 16);
    let voice = VoiceId(5);
    mixer.apply(Command::PrepareSource(SourceId(0), source));
    mixer.apply(Command::PlaySource(PlaySource::new(
        voice,
        SourceId(0),
        music,
    )));
    let cell = |pattern, row, channel, note, instrument, effect, param| {
        let packed = pack(&LiveCell {
            note,
            instrument,
            volume: Some(0x90),
            effect,
            param,
            effect2: b'4',
            param2: 0x37,
        });
        SongControl::SetCell(SongCell {
            pattern,
            row,
            channel,
            note: packed.note,
            period: packed.period,
            instrument: packed.instrument,
            volume: packed.volume,
            effect: packed.effect,
            param: packed.param,
        })
    };
    let controls = [
        SongControl::Scopes(true),
        SongControl::Seek { order: 1, row: 8 },
        SongControl::Play,
        cell(1, 9, 2, 64, 2, b'M', 0x20),
        SongControl::PreviewOn {
            instrument: 2,
            note: 60,
            velocity: 1.0,
            duration: 0,
        },
        SongControl::SetPatchParam {
            instrument: 2,
            edit: ParamEdit::gain(0.6),
        },
        SongControl::SetPatchParam {
            instrument: 3,
            edit: ParamEdit::macro_value(1, 0.4),
        },
        SongControl::SetPatchParam {
            instrument: 1,
            edit: bass,
        },
        // A node that is not there is ignored, allocating nothing.
        SongControl::SetPatchParam {
            instrument: 5,
            edit: ParamEdit::new(77, 3, 0.5),
        },
        SongControl::Loop(SongLoop::Range {
            order: 1,
            row0: 8,
            row1: 15,
        }),
        SongControl::Mute {
            channel: 2,
            on: true,
        },
        SongControl::SoloMask(0b11),
        SongControl::Timing {
            tempo: 200,
            speed: 4,
        },
        cell(0, 4, 7, 255, 0, 0, 0),
        SongControl::PreviewOff,
        SongControl::Stop,
        SongControl::Seek { order: 0, row: 0 },
        SongControl::Looped(false),
        SongControl::Loop(SongLoop::Pattern { order: 2 }),
        SongControl::Play,
        SongControl::SoloMask(0),
        SongControl::MuteMask(0),
        SongControl::PreviewOn {
            instrument: 4,
            note: 48,
            velocity: 0.5,
            duration: 2_000,
        },
        SongControl::SetPatchParam {
            instrument: 2,
            edit: ParamEdit::gain(1.0),
        },
        SongControl::Loop(SongLoop::None),
        SongControl::Looped(true),
        SongControl::Scopes(false),
        SongControl::Scopes(true),
        SongControl::Seek { order: 3, row: 8 },
    ];
    let encoded: Vec<Vec<u8>> = controls
        .iter()
        .map(|&control| {
            let mut bytes = Vec::new();
            assert!(wire::encode(
                &Command::SourceEvent {
                    voice,
                    event: SourceEvent::Song(control),
                },
                &mut bytes,
            ));
            bytes
        })
        .collect();
    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    let (mut levels, mut ring) = ([0f32; SONG_LEVEL_SLOTS], [0f32; SONG_SCOPE_FRAMES]);
    let per_control = BLOCKS_PER_SECOND / 4;
    let mut sounded = 0.0f32;
    let mut moved = 0u32;
    // The loudest sample each channel's scope held (every channel is read every block).
    let mut scoped = [0.0f32; 16];
    let events = allocations_during(|| {
        for bytes in &encoded {
            for command in wire::decode(bytes) {
                mixer.apply(command.unwrap());
            }
            for _ in 0..per_control {
                mixer.process(&mut left, &mut right);
                mixer.drain_events(|_| {});
                moved = moved.max(reader.status().rows);
                reader.levels(&mut levels);
                for (channel, loudest) in scoped.iter_mut().enumerate() {
                    let got = reader.scope(channel, &mut ring);
                    *loudest = ring[..got].iter().fold(*loudest, |m, x| m.max(x.abs()));
                }
                sounded = sounded.max(levels.iter().cloned().fold(0.0, f32::max));
            }
        }
    });
    assert_eq!(events, 0, "{events} allocations or frees");
    assert!(sounded > 0.0, "the song sounded");
    assert!(moved > 20, "the song played rows: {moved}");
    // The scopes carry the song's sound now (they read 0 before the voice taps were wired): most
    // of the demo's 16 tracks sounded under the steering, and no scope holds a stray sample.
    let heard = scoped.iter().filter(|&&p| p > 1e-3).count();
    assert!(
        heard >= 10,
        "channels with a scope: {heard} of 16: {scoped:?}"
    );
    assert!(
        scoped.iter().all(|p| p.is_finite() && *p < 8.0),
        "{scoped:?}"
    );
    assert!(reader.alive() && mixer.is_playing(voice));
}

/// What `drive_native_bank` did.
struct Driven {
    peak: f32,
    notes: u32,
    steals: u32,
    /// The loudest sample any of the 16 tracks' scopes held.
    scope_peak: f32,
}

/// Drives a voice bank whose instruments are the slots 1 to `instruments`, for `blocks` blocks from its very first
/// one (the engines are built and warmed up in `VoiceBank::build`, off the audio thread), and fails at the first
/// block that allocates or frees. Each instrument gets a note every other block from sixteen tracks in turn (so a
/// patch of up to eight voices has its held voices stolen), and with it, in turn, a step to another pitch, a glide
/// to one, a step, a linear and a from-the-last gain ramp, a macro step and a macro ramp; now and then the song
/// volume, previews, the mute mask, edits of a slot volume, of a macro and of a node that is not there,
/// all-notes-off, stop and restart.
fn drive_native_bank(
    bank: &mut cubed_mixer::songs::VoiceBank,
    instruments: u8,
    blocks: usize,
) -> Driven {
    use cubed_dsp::live::ParamEdit;
    use cubed_tracker::native::{
        InterpKind, MacroGlide, NativeCommand, NativeCtx, PitchEnd, VolumeEnd,
    };
    bank.set_capture(true);
    let lead = bank.lead_frames();
    let at = |head: u64, ahead: u64| (head + lead + ahead) as f64 / RATE as f64;
    let ctx = |slot: u8, track: usize, time: f64| NativeCtx {
        time,
        order: 0,
        pattern: 0,
        row: 0,
        track,
        instrument: slot,
        tick_seconds: 0.018,
    };
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    let mut driven = Driven {
        peak: 0.0,
        notes: 0,
        steals: 0,
        scope_peak: 0.0,
    };
    for block in 0..blocks {
        let head = (block * BLOCK) as u64;
        let mut scope_peak = driven.scope_peak;
        let events = allocations_during(|| {
            let until = at(head, 3 * BLOCK as u64);
            for slot in 1..=instruments {
                if !(block + slot as usize).is_multiple_of(2) {
                    continue;
                }
                let track = (block / 2 * 3 + slot as usize * 5) % 16;
                let midi = 36.0 + ((block * 7 + slot as usize * 5) % 30) as f64;
                bank.command(
                    head,
                    &ctx(slot, track, at(head, 0)),
                    &NativeCommand::NoteOn {
                        midi,
                        velocity: 60 + (block % 60) as u8,
                        frequency: 440.0 * ((midi - 69.0) / 12.0).exp2(),
                        pan: None,
                        offset: None,
                    },
                );
                driven.notes += 1;
                driven.steals += bank.last_note().is_some_and(|n| n.stolen_held) as u32;
                // What the song says about that voice a little after its note.
                let c = ctx(slot, track, at(head, 5 + 2 * (block as u64 % 7)));
                let command = match (block / 2 + slot as usize) % 4 {
                    0 => NativeCommand::Pitch {
                        frequency: 200.0 + (block % 40) as f64 * 9.0,
                        source: None,
                        end: PitchEnd::Step,
                    },
                    1 => NativeCommand::Pitch {
                        frequency: 150.0 + (block % 25) as f64 * 11.0,
                        source: None,
                        end: PitchEnd::Exponential { until },
                    },
                    2 => NativeCommand::Volume {
                        volume: (block % 10) as f64 / 10.0,
                        end: match block % 3 {
                            0 => VolumeEnd::Step,
                            1 => VolumeEnd::Linear { until },
                            _ => VolumeEnd::FromPrevious,
                        },
                    },
                    _ => NativeCommand::Macro {
                        index: (block % 4) as u8,
                        value: (block % 7) as f64 / 7.0,
                        ramp: (block % 4 < 2).then_some(MacroGlide {
                            target: (block % 5) as f64 / 5.0,
                            until,
                            kind: if block % 4 == 0 {
                                InterpKind::Linear
                            } else {
                                InterpKind::Exponential
                            },
                        }),
                    },
                };
                bank.command(head, &c, &command);
            }
            // A key-off now and then, and the rest of what a song or its editor does.
            if block % 5 == 4 {
                let slot = 1 + (block / 5 % instruments as usize) as u8;
                let off = ctx(slot, (block / 2 * 3 + slot as usize * 5) % 16, at(head, 17));
                bank.command(head, &off, &NativeCommand::NoteOff { midi: None });
            }
            let slot = 1 + (block / 101 % instruments as usize) as u8;
            match block % 101 {
                10 => bank.global_volume(head, at(head, 19), 0.5),
                20 => bank.global_volume(head, at(head, 19), 1.0),
                30 => bank.all_notes_off(head, at(head, 23)),
                40 => {
                    bank.preview_on(head, slot, 60, 0.7, 0);
                }
                45 => bank.preview_off(head),
                50 => bank.set_audible(0b1010_0110),
                55 => bank.set_audible(u32::MAX),
                60 => {
                    let _ = bank.edit_param(head, slot, ParamEdit::gain(0.5));
                    let _ = bank.edit_param(head, slot, ParamEdit::macro_value(1, 0.25));
                    let _ = bank.edit_param(head, slot, ParamEdit::new(77, 3, 1.0));
                }
                70 => bank.restart(head),
                80 => bank.stop(head),
                _ => {}
            }
            bank.render_block(head, &mut left, &mut right);
            bank.for_each_capture(|_, frames| assert_eq!(frames.len(), BLOCK));
            for track in 0..16 {
                let scope = bank.track_scope(track);
                assert_eq!(scope.len(), BLOCK);
                scope_peak = scope.iter().fold(scope_peak, |m, x| m.max(x.abs()));
            }
            let _ = (
                bank.track_peaks(),
                bank.preview_peak(),
                bank.lane_overflows(),
            );
        });
        assert_eq!(
            events, 0,
            "block {block} made {events} allocations or frees"
        );
        assert!(
            left.iter().chain(&right).all(|s| s.is_finite()),
            "block {block}"
        );
        driven.peak = left
            .iter()
            .chain(&right)
            .fold(driven.peak, |m, s| m.max(s.abs()));
        driven.scope_peak = scope_peak;
    }
    assert_eq!(bank.lane_overflows(), 0, "no lane overflowed");
    assert!(
        driven.scope_peak > 0.01 && driven.scope_peak.is_finite(),
        "the tracks' scopes carried sound: {}",
        driven.scope_peak
    );
    driven
}

/// The native song's voice bank on its own, from its very first block: the six instruments of the demo song
/// (two with wavetables), see `drive_native_bank`.
#[test]
fn native_voice_bank() {
    use cubed_mixer::songs::{slots_to_build, NativeBuild, VoiceBank};
    use cubed_tracker::native::{read_cmod, NativeProgram};
    let song = read_cmod(&native_demo()).unwrap();
    let program = NativeProgram::build(&song).unwrap();
    let build = NativeBuild::default();
    let slots = slots_to_build(&song, &program, &build);
    assert_eq!(slots.len(), 6, "every instrument of the song has an engine");
    let mut bank = VoiceBank::build(&slots, RATE as f32, &build).unwrap();
    let driven = drive_native_bank(&mut bank, 6, 6 * BLOCKS_PER_SECOND);
    assert!(driven.peak > 0.01, "the bank sounded: {}", driven.peak);
    assert!(
        driven.notes > 5_000 && driven.steals > 500,
        "{} notes, {} steals",
        driven.notes,
        driven.steals
    );
}

/// Every patch of the DAW's own bank (`dsp/tests/fixtures/daw_patches.json`: eight, with wavetables, a sampler's
/// kind of drum, pads with effects, 1 to 8 voices) as the only instrument of a bank, from its very first block, and
/// with `WGPU_CUBE_LIBRARY=<the engine's asset library>` every `patch` asset of that library too (the 52 of the
/// another_synth factory bank, 3 MB wavetable patches among them): a path of an engine that allocates when a voice
/// first sounds (a wavetable, an arpeggiator, an LFO that retriggers, a sampler) shows up here.
#[test]
fn native_voice_bank_plays_every_patch() {
    use cubed_mixer::songs::{BankSlot, NativeBuild, VoiceBank};
    use std::sync::Arc;
    let mut patches: Vec<(String, Arc<str>)> = Vec::new();
    let bank: serde_json::Value =
        serde_json::from_slice(&fixture("dsp/tests/fixtures/daw_patches.json")).unwrap();
    for p in bank["patches"].as_array().unwrap() {
        let name = p["metadata"]["name"].as_str().unwrap().to_string();
        patches.push((name, Arc::from(p.to_string())));
    }
    assert_eq!(patches.len(), 8);
    match std::env::var_os("WGPU_CUBE_LIBRARY") {
        None => eprintln!("(WGPU_CUBE_LIBRARY is not set: the factory bank is skipped)"),
        Some(root) => {
            let root = std::path::PathBuf::from(root);
            let index: serde_json::Value =
                serde_json::from_slice(&std::fs::read(root.join("library.json")).unwrap()).unwrap();
            let records: Vec<&serde_json::Value> = match &index["assets"] {
                serde_json::Value::Object(map) => map.values().collect(),
                serde_json::Value::Array(list) => list.iter().collect(),
                _ => Vec::new(),
            };
            for record in records.into_iter().filter(|r| r["kind"] == "patch") {
                let (Some(id), Some(file)) = (record["id"].as_str(), record["file"].as_str())
                else {
                    continue;
                };
                let text = std::fs::read_to_string(root.join("assets").join(id).join(file))
                    .unwrap_or_else(|e| panic!("{id}: {e}"));
                patches.push((format!("library/{id}"), Arc::from(text)));
            }
        }
    }
    let mut silent = Vec::new();
    for (name, patch) in &patches {
        let slot = BankSlot {
            slot: 1,
            patch: patch.clone(),
            volume: 1.0,
        };
        let mut bank = VoiceBank::build(&[slot], RATE as f32, &NativeBuild::default())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let driven = drive_native_bank(&mut bank, 1, 3 * BLOCKS_PER_SECOND);
        if driven.peak < 1e-4 {
            silent.push(name.clone());
        }
        assert!(driven.notes > 500 && driven.steals > 0, "{name}");
    }
    eprintln!("{} patches, silent: {silent:?}", patches.len());
    assert!(silent.is_empty(), "patches that made no sound: {silent:?}");
}

/// The DAW's synth engine: 8 voices of an FM-into-subtractive patch (two
/// oscillators, 4-voice unison, a 24 dB low-pass, two envelopes; the
/// `patch_render` bench's) through chorus, delay and reverb, with notes
/// starting and stopping.
#[test]
fn synth_engine() {
    const VOICES: usize = 8;
    let mut engine = synth_patch(VOICES).expect("patch builds");
    let mut frame = AutomationFrame::with_dimensions(VOICES, 4, BLOCK);
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    assert_no_alloc("AudioEngine", 5, |block| {
        // Each voice holds a note for a quarter second, then rests as long.
        for voice in 0..VOICES {
            let gate = if (block / 47 + voice) % 2 == 0 {
                1.0
            } else {
                0.0
            };
            let hz = 110.0 * 2f32.powf(voice as f32 / 4.0);
            frame.set_voice_values(voice, gate, hz, 1.0, 1.0);
        }
        engine.process_with_frame(&frame, 1.0, &mut left, &mut right);
    });
}

/// A patch saved by the DAW (an analog and a wavetable oscillator, a
/// sampler, an LFO, a filter, an envelope), loaded from its JSON, with notes
/// starting and stopping on its 8 voices.
#[test]
fn daw_patch() {
    let mut engine = AudioEngine::new_with_block_size(RATE as f32, 8, BLOCK);
    let json = String::from_utf8(fixture("dsp/tests/real_patch.json")).unwrap();
    let voices = engine.init_with_patch(&json).expect("the patch loads");
    let mut frame = AutomationFrame::with_dimensions(voices, 4, BLOCK);
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    assert_no_alloc("DAW patch", 5, |block| {
        for voice in 0..voices {
            let gate = if (block / 41 + voice) % 2 == 0 {
                1.0
            } else {
                0.0
            };
            let hz = 130.0 * 2f32.powf(voice as f32 / 5.0);
            frame.set_voice_values(voice, gate, hz, 1.0, 1.0);
        }
        engine.process_with_frame(&frame, 1.0, &mut left, &mut right);
    });
}

/// A patch with a sample (looping, ping-pong) and a 16-frame wavetable put in through the edit
/// layer, played on 4 voices while the table's position, the loop and the root note are edited:
/// the render path with the assets allocates nothing.
#[test]
fn synth_with_a_sample_and_a_wavetable() {
    use cubed_dsp::audio_engine::native::AudioEngine as Native;
    use cubed_dsp::live::ParamEdit;
    use cubed_dsp::patch_edit::PatchDoc;
    use cubed_dsp::wav::{base64_encode, encode_wav_i16};
    use serde_json::json;

    let mut doc = PatchDoc::new("assets");
    let mixer = doc
        .nodes()
        .into_iter()
        .find(|n| n.type_name == "mixer")
        .unwrap()
        .id;
    let sampler = doc.add_node("sampler").unwrap();
    let table = doc.add_node("wavetable_oscillator").unwrap();
    for node in [&sampler, &table] {
        doc.connect(
            node,
            PortId::AudioOutput0,
            &mixer,
            PortId::AudioInput0,
            1.0,
            2,
            0,
        )
        .unwrap();
    }
    let samples: Vec<f32> = (0..24_000)
        .map(|n| 0.5 * (n as f32 * 0.07).sin() + 0.2 * (n as f32 * 0.31).sin())
        .collect();
    doc.apply(
        &json!({"op": "load_sample", "node": sampler, "root_note": 60,
        "data": base64_encode(&encode_wav_i16(&samples, 1, 48_000))}),
    )
    .unwrap();
    doc.apply(
        &json!({"op": "set_sample", "node": sampler, "loop_mode": "pingpong",
        "loop_start": 0.2, "loop_end": 0.8}),
    )
    .unwrap();
    doc.apply(
        &json!({"op": "wavetable_preset", "node": table, "preset": "pulsePWM", "frames": 16}),
    )
    .unwrap();
    doc.set_voice_count(4).unwrap();

    let mut engine = Native::new_with_block_size(RATE as f32, 4, BLOCK);
    let voices = engine
        .init_with_patch(&doc.to_json())
        .expect("the patch loads");
    let mut frame = AutomationFrame::with_dimensions(voices, 4, BLOCK);
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    let edit = |doc: &mut PatchDoc, id: &str, key: &str, value: f64| -> ParamEdit {
        doc.set_param(id, key, &json!(value)).unwrap().edit.unwrap()
    };
    let mut edits = vec![
        edit(&mut doc, &table, "wave_index", 0.0),
        edit(&mut doc, &table, "wave_index", 1.0),
        edit(&mut doc, &sampler, "rootNote", 48.0),
        edit(&mut doc, &sampler, "loopMode", 1.0),
        edit(&mut doc, &sampler, "loopStart", 0.4),
        edit(&mut doc, &sampler, "loopEnd", 0.6),
        edit(&mut doc, &table, "wave_index", 0.5),
    ];
    edits.reverse();
    assert_no_alloc("a sample and a wavetable", 5, |block| {
        for voice in 0..voices {
            let gate = if (block / 47 + voice) % 2 == 0 {
                1.0
            } else {
                0.0
            };
            frame.set_voice_values(voice, gate, 110.0 * 2f32.powf(voice as f32 / 3.0), 1.0, 1.0);
        }
        if block >= WARMUP_BLOCKS && block % 60 == 0 {
            if let Some(e) = edits.pop() {
                engine.edit_param(e).unwrap();
            }
        }
        engine.fill_macro_values(&mut frame);
        engine.process_with_frame_instrument(&frame, &mut left, &mut right);
    });
    assert!(edits.is_empty(), "every edit was sent");
}

fn synth_patch(voices: usize) -> Result<AudioEngine, String> {
    let rate = RATE as f32;
    let mut engine = AudioEngine::new_with_block_size(rate, voices, BLOCK);
    engine.init(rate, voices);

    let mixer = engine.create_mixer_node()?;
    let filter = engine.create_filter_node()?;
    let carrier = engine.create_oscillator_node()?;
    let modulator = engine.create_oscillator_node()?;
    let amp_env = engine.create_envelope_node()?;
    let mod_env = engine.create_envelope_node()?;

    let osc = |waveform, detune, unison_voices| AnalogOscillatorStateUpdate {
        id: None,
        phase_mod_amount: 0.0,
        freq_mod_amount: 0.0,
        detune_oct: 0.0,
        detune_semi: 0.0,
        detune_cents: 0.0,
        detune,
        wave_index: 0.0,
        hard_sync: false,
        gain: 1.0,
        active: true,
        feedback_amount: 0.0,
        waveform,
        unison_voices,
        spread: 10.0,
    };
    engine.update_oscillator(carrier, &osc(Waveform::Saw, 0.0, 4))?;
    engine.update_oscillator(modulator, &osc(Waveform::Sine, -1200.0, 1))?;
    engine.update_envelope_node(amp_env, 0.005, 0.2, 0.8, 0.3, 1.0, 1.0, 1.0, true)?;
    engine.update_envelope_node(mod_env, 0.05, 0.7, 0.25, 0.2, 1.0, -2.3, 1.0, true)?;
    engine.update_filters(
        filter,
        1800.0,
        0.4,
        1.0,
        0.0,
        220.0,
        0.5,
        1,
        FilterType::LowPass,
        FilterSlope::Db24,
    )?;

    let add = ModulationType::Additive;
    let none = ModulationTransformation::None;
    let links = [
        (modulator, carrier, PortId::PhaseMod, 1.0, add),
        (mod_env, carrier, PortId::ModIndex, 8.0, add),
        (carrier, filter, PortId::AudioInput0, 0.8, add),
        (filter, mixer, PortId::AudioInput0, 1.0, add),
        (amp_env, mixer, PortId::GainMod, 1.0, ModulationType::VCA),
    ];
    for (from, to, port, amount, kind) in links {
        engine.connect_nodes(from, PortId::AudioOutput0, to, port, amount, kind, none)?;
    }

    engine.set_chorus_active(true);
    engine.set_delay_active(true);
    engine.set_reverb_active(true);
    Ok(engine)
}

/// The effects as bus inserts: an `EffectStack` of every stereo effect.
#[test]
fn effect_stack() {
    let rate = RATE as f32;
    let ir: Vec<f32> = (0..4_800)
        .map(|i| (i as f32 * 0.37).sin() * (-(i as f32) / 900.0).exp())
        .collect();
    let mut stack = EffectStack::new(BLOCK);
    stack.add_effect(Box::new(Chorus::new(
        rate, 65.0, 15.0, 5.0, 0.5, 0.3, 0.5, 90.0,
    )));
    stack.add_effect(Box::new(Delay::new(rate, 2000.0, 500.0, 0.5, 0.1)));
    stack.add_effect(Box::new(Freeverb::new(rate, 0.95, 0.5, 0.3, 0.7, 1.0)));
    stack.add_effect(Box::new(Convolver::new(ir, BLOCK, rate)));
    stack.add_effect(Box::new(Limiter::new(rate, -0.5, 0.1, 50.0, 1.5, true)));
    stack.add_effect(Box::new(Compressor::new(
        rate, -12.0, 4.0, 10.0, 80.0, 3.0, 0.5,
    )));
    stack.add_effect(Box::new(Saturation::new(2.0, 0.5)));
    stack.add_effect(Box::new(Bitcrusher::new(12, 4, 0.5)));

    let mut input = [0f32; BLOCK];
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    assert_no_alloc("EffectStack", 5, |block| {
        for (i, s) in input.iter_mut().enumerate() {
            let t = (block * BLOCK + i) as f32 / rate;
            *s = 0.5 * (std::f32::consts::TAU * 220.0 * t).sin();
        }
        stack.process_audio(&input, &input, &mut left, &mut right);
    });
}

/// The effects' newer modes, switched to and fro, and a convolver that is switched on
/// while it plays: whoever builds it, the audio thread does not.
#[test]
fn effect_modes() {
    let rate = RATE as f32;
    let plate = ImpulseResponseGenerator::new(rate).plate_recipe(1.0, 0.6);
    let mut stack = EffectStack::new(BLOCK);
    stack.add_effect(Box::new(Chorus::new(
        rate, 65.0, 15.0, 5.0, 0.5, 0.3, 0.5, 90.0,
    )));
    stack.add_effect(Box::new(Limiter::new(rate, -12.0, 0.1, 50.0, 1.5, true)));
    stack.add_effect(Box::new(Compressor::new(
        rate, -24.0, 4.0, 10.0, 80.0, 3.0, 0.5,
    )));
    stack.add_effect(Box::new(Convolver::from_recipe(plate, BLOCK, rate)));

    let mut input = [0f32; BLOCK];
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    assert_no_alloc("the effects' modes", 3, |block| {
        let turn = block / 100;
        let [chorus, limiter, compressor, convolver] = &mut stack.effects[..] else {
            unreachable!()
        };
        let chorus = chorus.node.as_any_mut().downcast_mut::<Chorus>();
        chorus.unwrap().set_clean(turn % 2 == 1);
        let limiter = limiter.node.as_any_mut().downcast_mut::<Limiter>();
        let mode = LimiterMode::from_index(turn as i32 % 3);
        limiter.unwrap().set_mode(mode);
        let compressor = compressor.node.as_any_mut().downcast_mut::<Compressor>();
        compressor.unwrap().set_smooth(turn % 2 == 0);
        // First after the warm-up.
        convolver.node.set_active(turn > 4 && turn % 5 < 3);
        for (i, s) in input.iter_mut().enumerate() {
            let t = (block * BLOCK + i) as f32 / rate;
            *s = 0.8 * (std::f32::consts::TAU * 220.0 * t).sin();
        }
        stack.process_audio(&input, &input, &mut left, &mut right);
    });
}

/// The game mixer: six buses, a reverb on a return fed by sends, 48 voices
/// of looping and one-shot clips (most of them spatial, in 2D and 3D), and
/// every block a few plays, stops, fader moves, pan changes and listener and
/// emitter moves applied as commands.
#[test]
fn mixer() {
    let rate = RATE as f32;
    let mut mixer = Mixer::new(MixerConfig {
        sample_rate: rate,
        ..MixerConfig::default()
    });
    let reverb = BusId(6);
    for bus in 1..=6 {
        mixer.apply(Command::SetBus(BusId(bus), BusSettings::default()));
    }
    let mut verb = DspInsert::new(Freeverb::new(rate, 0.9, 0.5, 1.0, 0.0, 1.0));
    verb.node_mut().set_active(true);
    mixer.apply(Command::SetInsert {
        bus: reverb,
        slot: 0,
        insert: Some(Box::new(verb)),
    });
    for bus in 1..=3 {
        mixer.apply(Command::SetSend {
            bus: BusId(bus),
            slot: 0,
            send: Some(SendSettings {
                to: reverb,
                level_db: -12.0,
                pre_fader: false,
            }),
        });
    }
    for clip in 0..4u32 {
        let frames = 2_000 + clip as usize * 7_000;
        let samples = (0..frames).map(|i| (i as f32 * 0.05).sin() * 0.2).collect();
        let pcm = if clip % 2 == 0 {
            Clip::mono(22_050.0 + clip as f32 * 9_000.0, samples)
        } else {
            Clip::stereo(44_100.0, samples, vec![0.1; frames])
        };
        mixer.apply(Command::AddClip(ClipId(clip), std::sync::Arc::new(pcm)));
    }

    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    let mut next_voice = 0u64;
    assert_no_alloc("Mixer", 10, |block| {
        for _ in 0..2 {
            next_voice += 1;
            let v = next_voice;
            let mode = if v.is_multiple_of(2) {
                SpatialMode::Full
            } else {
                SpatialMode::Planar
            };
            let spatial = (!v.is_multiple_of(4)).then(|| Spatial {
                velocity: [3.0, 0.0, -1.0],
                ..Spatial::new(mode, [(v % 9) as f32 - 4.0, 0.0, -((v % 13) as f32)])
            });
            mixer.apply(Command::Play(Play {
                pitch: 0.5 + (v % 7) as f32 * 0.25,
                pan: (v % 5) as f32 * 0.5 - 1.0,
                looped: v.is_multiple_of(3),
                start: Start::AtFrame(mixer.frame() + v % 200),
                spatial,
                ..Play::new(
                    VoiceId(v),
                    ClipId((v % 4) as u32),
                    BusId(1 + (v % 5) as u16),
                )
            }));
            if v > 40 {
                mixer.apply(Command::Stop(VoiceId(v - 40), 2_000));
            }
        }
        let t = block as f32 * 0.01;
        mixer.apply(Command::SetListener(Listener {
            position: [t.sin() * 3.0, 0.0, t.cos() * 3.0],
            velocity: [1.0, 0.0, 0.0],
            ..Listener::default()
        }));
        for v in next_voice.saturating_sub(30)..next_voice {
            mixer.apply(Command::SetVoicePosition {
                voice: VoiceId(v),
                position: [
                    (v as f32 + t).sin() * 20.0,
                    0.0,
                    (v as f32 + t).cos() * 20.0,
                ],
                velocity: [5.0, 0.0, 5.0],
            });
            mixer.apply(Command::SetVoiceOcclusion {
                voice: VoiceId(v),
                amount: ((v + block as u64) % 5) as f32 * 0.25,
            });
        }
        let bus = BusId(1 + (block % 5) as u16);
        mixer.apply(Command::SetBusGain(bus, -((block % 24) as f32)));
        mixer.apply(Command::SetBusPan(bus, ((block % 9) as f32 - 4.0) / 4.0));
        mixer.process(&mut left, &mut right);
        mixer.drain_events(|_| {});
        mixer.take_returned(drop);
    });
}

/// Taps on the master and two buses, switched on, replaced and off again every
/// few blocks, with a reader on the same thread: the tap's write, its read, the
/// spectrum and its smoothing allocate nothing.
#[test]
fn mixer_taps() {
    use cubed_mixer::{smooth_bins, Spectrum, Tap, TapSet};
    let rate = RATE as f32;
    let mut mixer = Mixer::new(MixerConfig {
        sample_rate: rate,
        ..MixerConfig::default()
    });
    for bus in 1..=2 {
        mixer.apply(Command::SetBus(BusId(bus), BusSettings::default()));
    }
    let samples = (0..5_000).map(|i| (i as f32 * 0.07).sin() * 0.3).collect();
    mixer.apply(Command::AddClip(
        ClipId(0),
        std::sync::Arc::new(Clip::mono(rate, samples)),
    ));
    for v in 0..6u64 {
        mixer.apply(Command::Play(Play {
            looped: true,
            ..Play::new(VoiceId(v), ClipId(0), BusId(1 + (v % 2) as u16))
        }));
    }
    let mut taps = TapSet::new(mixer.config().max_buses);
    let spare: Vec<_> = (0..3).map(|_| Tap::new(4096)).collect();
    for bus in 0..=2u16 {
        let tap = taps.enable(BusId(bus), 4096).unwrap();
        mixer.apply(Command::SetTap(BusId(bus), Some(tap)));
    }

    let mut spectrum = Spectrum::new(2048);
    let mut bars = vec![0.0f32; 64];
    let mut previous = Vec::with_capacity(64);
    let (mut sl, mut sr) = (vec![0f32; 2048], vec![0f32; 2048]);
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    // The smoothing state is sized by its first call.
    smooth_bins(&mut bars, &mut previous, 0.5, 0.1);
    assert_no_alloc("Taps", 3, |block| {
        // A tap put in place of the bus's and then taken off, by command.
        let bus = BusId((block % 3) as u16);
        match block % 7 {
            0 => mixer.apply(Command::SetTap(bus, Some(spare[block % 3].clone()))),
            3 => mixer.apply(Command::SetTap(bus, None)),
            _ => {}
        }
        mixer.process(&mut left, &mut right);
        mixer.drain_events(|_| {});
        mixer.take_returned(drop);
        // The host's side: read a scope and make bars of it, every block.
        for bus in 0..=2u16 {
            let got = taps.scope(BusId(bus), &mut sl, &mut sr);
            if got > 0 {
                spectrum.log_bins(
                    &sl[..got],
                    &sr[..got],
                    rate,
                    &mut bars,
                    20.0,
                    20_000.0,
                    -90.0,
                );
                smooth_bins(&mut bars, &mut previous, 0.6, 0.12);
            }
        }
    });
}

/// A rebuilt synth swapped in for a playing one through the worklet's exports:
/// each render quantum's warm-up slice, the events copied to the warming synth
/// and the swap itself (a crossfade, notes arriving) allocate nothing; the
/// begin (which builds the synth and its event log) is outside the count, as it
/// is in the message handler.
#[test]
fn worklet_swap() {
    use cubed_dsp::patch_edit::PatchDoc;
    use cubed_worklet as w;
    use serde_json::json;
    let _ = trace_allocations;
    let mut doc = PatchDoc::new("swap");
    let env = doc
        .nodes()
        .into_iter()
        .find(|n| n.type_name == "envelope")
        .unwrap()
        .id;
    doc.set_param(&env, "decay", &json!(0.4)).unwrap();
    let patch = doc.to_json().into_bytes();
    let put = |bytes: &[u8], at: *mut u8| {
        // SAFETY: the export just made room for the bytes.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), at, bytes.len()) }
    };
    let send = |command: Command| {
        let mut bytes = Vec::new();
        assert!(cubed_mixer::wire::encode(&command, &mut bytes));
        put(&bytes, w::cw_inbox(bytes.len() as u32));
        assert_eq!(w::cw_apply(bytes.len() as u32), 1);
    };
    w::cw_init(RATE as f32, 0, 0, 0, 1, 2);
    send(Command::SetBus(BusId(1), BusSettings::default()));
    put(&patch, w::cw_file_buffer(patch.len() as u32));
    assert_eq!(w::cw_prepare_synth(0, 0), 1);
    send(Command::PlaySource(PlaySource::new(
        VoiceId(1),
        SourceId(0),
        BusId(1),
    )));
    let note = |voice: u64, note: u8| Command::SourceEvent {
        voice: VoiceId(voice),
        event: SourceEvent::NoteOn {
            note,
            velocity: 0.9,
            duration: 0,
        },
    };
    send(note(1, 57));
    for _ in 0..WARMUP_BLOCKS {
        w::cw_warm_step(128);
        w::cw_process(128);
    }

    put(&patch, w::cw_file_buffer(patch.len() as u32));
    let mut play = Vec::new();
    cubed_mixer::wire::encode(
        &Command::PlaySource(PlaySource::new(VoiceId(2), SourceId(1), BusId(1))),
        &mut play,
    );
    put(&play, w::cw_swap_play_buffer(play.len() as u32));
    let held = w::cw_held_buffer(1);
    // SAFETY: room for two floats.
    unsafe { std::slice::from_raw_parts_mut(held, 2) }.copy_from_slice(&[57.0, 0.9]);
    assert_eq!(w::cw_swap_begin(1, 0, 1.0, 1_200, 2_000, 6, 1), 1);

    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    let mut done = false;
    let mut bytes = Vec::with_capacity(64);
    for q in 0..2_000 {
        // Notes and edits keep arriving for the old voice (the command encoding
        // is the page's, outside the audio thread: made before counting).
        bytes.clear();
        if q % 40 == 0 {
            cubed_mixer::wire::encode(&note(1, 50 + (q / 40 % 12) as u8), &mut bytes);
            put(&bytes, w::cw_inbox(bytes.len() as u32));
        }
        let n = bytes.len() as u32;
        let events = allocations_during(|| {
            if n > 0 {
                w::cw_apply(n);
            }
            if w::cw_warm_step(128) == 2 {
                done = true;
            }
            w::cw_process(128);
        });
        assert_eq!(events, 0, "quantum {q}: {events} allocations or frees");
        if done && q > 0 {
            // A few more after the swap, through the crossfade.
            for _ in 0..40 {
                let events = allocations_during(|| {
                    w::cw_warm_step(128);
                    w::cw_process(128);
                });
                assert_eq!(events, 0);
            }
            break;
        }
    }
    assert!(done, "the swap finished");
}

/// Songs through the mixer, counted from their first block (the songs are
/// built and warmed up off the audio thread): two at a time crossfading on
/// a music bus that ducks under effects, through every built-in effect with
/// its parameters moving.
#[test]
fn mixer_songs() {
    let rate = RATE as f32;
    let songs = [
        (
            "ahx/tests/fixtures/songs/a_new_beginning.ahx",
            SongFormat::Ahx,
        ),
        (
            "ahx/tests/fixtures/songs/a_little_cyberfunk.hvl",
            SongFormat::Ahx,
        ),
        (
            "opl/tests/fixtures/a2m/NAB622/corridors of time.a2m",
            SongFormat::A2m,
        ),
        ("sid/tests/fixtures/sid/s3-chain.asid", SongFormat::Sid),
        ("tracker/tests/fixtures/demo.mod", SongFormat::Mod),
        ("tracker/tests/fixtures/demo.s3m", SongFormat::S3m),
        ("tracker/tests/fixtures/demo.xm", SongFormat::Xm),
    ];
    let mut mixer = Mixer::new(MixerConfig {
        sample_rate: rate,
        ..MixerConfig::default()
    });
    let (sfx, music) = (BusId(1), BusId(2));
    mixer.apply(Command::SetBus(sfx, BusSettings::default()));
    mixer.apply(Command::SetBus(
        music,
        BusSettings {
            duck: Some(Duck::new(sfx, 9.0)),
            ..BusSettings::default()
        },
    ));
    mixer.apply(Command::AddClip(
        ClipId(0),
        std::sync::Arc::new(Clip::mono(rate, vec![0.3; 6_000])),
    ));
    for (slot, kind) in EffectKind::ALL.into_iter().take(8).enumerate() {
        mixer.apply(Command::SetInsert {
            bus: music,
            slot: slot as u8,
            insert: Some(Effect::new(kind).build(rate, BLOCK)),
        });
    }
    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    let fade = RATE / 2;
    for (i, (path, format)) in songs.into_iter().enumerate() {
        let song = open_song(format, &fixture(path), rate, SongOptions::default())
            .unwrap_or_else(|e| panic!("{path}: {e}"));
        let voice = VoiceId(100 + i as u64);
        mixer.apply(Command::PrepareSource(SourceId(i as u32 % 2), song));
        let events = allocations_during(|| {
            mixer.apply(Command::PlaySource(PlaySource {
                gain: 0.0,
                ..PlaySource::new(voice, SourceId(i as u32 % 2), music)
            }));
            mixer.apply(Command::FadeVoice {
                voice,
                gain: 1.0,
                frames: fade,
            });
            if i > 0 {
                mixer.apply(Command::Stop(VoiceId(99 + i as u64), fade));
            }
            for block in 0..3 * BLOCKS_PER_SECOND {
                let sweep = (block % 100) as f32 / 100.0;
                for slot in 0..8 {
                    mixer.apply(Command::SetInsertParam {
                        bus: music,
                        slot,
                        param: (block % 3) as u8,
                        value: 0.2 + sweep * 900.0,
                    });
                }
                if block % 50 == 0 {
                    mixer.apply(Command::Play(Play::new(
                        VoiceId(block as u64),
                        ClipId(0),
                        sfx,
                    )));
                }
                mixer.process(&mut left, &mut right);
                mixer.drain_events(|_| {});
            }
        });
        assert_eq!(events, 0, "{path}: {events} allocations or frees");
        // Ended songs come back to be freed here, off the audio thread.
        mixer.take_returned(drop);
    }
}

/// The equaliser on a bus, every block with a few of its 52 parameters moved by commands:
/// gains, frequencies, Qs, types, the band switches, bypass and the graphic mode (whose fit is
/// solved on the audio thread when a frequency, Q, type or switch changes).
#[test]
fn mixer_eq() {
    let rate = RATE as f32;
    let mut mixer = Mixer::new(MixerConfig {
        sample_rate: rate,
        ..MixerConfig::default()
    });
    let bus = BusId(1);
    mixer.apply(Command::SetBus(bus, BusSettings::default()));
    let eq = Effect::new(EffectKind::Eq);
    mixer.apply(Command::SetInsert {
        bus,
        slot: 0,
        insert: Some(eq.build(rate, BLOCK)),
    });
    let samples: Vec<f32> = (0..9_001)
        .map(|i| ((i * 7919 % 2003) as f32 / 1001.5 - 1.0) * 0.3)
        .collect();
    mixer.apply(Command::AddClip(
        ClipId(0),
        std::sync::Arc::new(Clip::mono(rate, samples)),
    ));
    mixer.apply(Command::Play(Play {
        looped: true,
        ..Play::new(VoiceId(1), ClipId(0), bus)
    }));
    // The parameter numbers, looked up here: the lookups by name allocate.
    let param = |name: &str| EffectKind::Eq.param(name).expect("a parameter") as u8;
    let fields = ["gain_db", "freq_hz", "q", "enabled", "type"];
    let band_params: Vec<[u8; 5]> = (1..=10)
        .map(|band| fields.map(|what| param(&format!("band{band}_{what}"))))
        .collect();
    let (graphic, bypass) = (param("graphic"), param("bypass"));
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    assert_no_alloc("Mixer with Eq", 6, |block| {
        let t = block as f32;
        for (band, params) in band_params.iter().enumerate() {
            let band = band + 1;
            let mut set = |field: usize, value: f32| {
                mixer.apply(Command::SetInsertParam {
                    bus,
                    slot: 0,
                    param: params[field],
                    value,
                });
            };
            set(0, (t * 0.07 + band as f32).sin() * 14.0);
            if block % 5 == 0 {
                set(1, 40.0 * (1.0 + band as f32 * 1.7 + (t * 0.01).sin()));
            }
            if block % 7 == 0 {
                set(2, 0.3 + (t * 0.03 + band as f32).cos().abs() * 4.0);
            }
            if block % 11 == 0 {
                set(3, (block / 11 + band) as f32 % 2.0);
            }
            if block % 13 == 0 {
                set(4, ((block / 13 + band) % 3) as f32);
            }
        }
        for (param, every) in [(graphic, 17), (bypass, 19)] {
            if block % every == 0 {
                mixer.apply(Command::SetInsertParam {
                    bus,
                    slot: 0,
                    param,
                    value: (block / every % 2) as f32,
                });
            }
        }
        if block % 23 == 0 {
            mixer.apply(Command::SetInsertBypass {
                bus,
                slot: 0,
                bypass: block % 2 == 0,
            });
        }
        mixer.process(&mut left, &mut right);
        mixer.drain_events(|_| {});
    });
    assert!(left.iter().chain(&right).all(|s| s.is_finite()));
}

/// A stream through the mixer while another thread pushes frames into it.
#[test]
fn mixer_stream() {
    let rate = RATE as f32;
    let mut mixer = Mixer::new(MixerConfig {
        sample_rate: rate,
        ..MixerConfig::default()
    });
    mixer.apply(Command::SetBus(BusId(1), BusSettings::default()));
    let (mut writer, stream) = cubed_mixer::stream::stream(48_000, 44_100.0, rate);
    let feeder = std::thread::spawn(move || {
        let chunk: Vec<f32> = (0..2048).map(|i| (i as f32 * 0.01).sin() * 0.3).collect();
        let mut pushed = 0;
        while pushed < 44_100 * 6 && !writer.is_abandoned() {
            let n = writer.push(&chunk);
            pushed += n;
            if n == 0 {
                std::thread::yield_now();
            }
        }
        writer.finish();
    });
    mixer.apply(Command::PrepareSource(SourceId(0), Box::new(stream)));
    mixer.apply(Command::PlaySource(PlaySource::new(
        VoiceId(1),
        SourceId(0),
        BusId(1),
    )));
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    // Rendering outruns a feeder that waits for a processor, so the limit is in
    // time and not in frames.
    let begun = std::time::Instant::now();
    // Counted on this thread only (the counter is per thread).
    let mut ended = false;
    while !ended {
        let events = allocations_during(|| mixer.process(&mut left, &mut right));
        assert_eq!(events, 0, "a stream block allocated or freed");
        mixer.drain_events(|e| ended |= e == cubed_mixer::Event::Ended(VoiceId(1)));
        assert!(begun.elapsed().as_secs() < 30, "the stream never ended");
        std::thread::yield_now();
    }
    mixer.take_returned(drop);
    feeder.join().unwrap();
}

/// The DAW patch as a mixer voice, counted from its first block (the
/// patch is loaded off the audio thread), with notes arriving as events:
/// chords on and off, more notes than voices, and one-shots with durations.
#[test]
fn mixer_synth() {
    let rate = RATE as f32;
    let json = String::from_utf8(fixture("dsp/tests/real_patch.json")).unwrap();
    let synth = SynthSource::from_patch(&json, rate).expect("the patch loads");
    let mut mixer = Mixer::new(MixerConfig {
        sample_rate: rate,
        ..MixerConfig::default()
    });
    mixer.apply(Command::SetBus(BusId(1), BusSettings::default()));
    mixer.apply(Command::PrepareSource(SourceId(0), Box::new(synth)));
    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    let events = allocations_during(|| {
        mixer.apply(Command::PlaySource(PlaySource::new(
            VoiceId(1),
            SourceId(0),
            BusId(1),
        )));
        for block in 0..5 * BLOCKS_PER_SECOND {
            if block % 37 == 0 {
                let base = 48 + (block / 37 % 12) as u8;
                for k in [0, 4, 7] {
                    mixer.apply(Command::SourceEvent {
                        voice: VoiceId(1),
                        event: SourceEvent::NoteOn {
                            note: base + k,
                            velocity: 0.8,
                            duration: if k == 7 { 6_000 } else { 0 },
                        },
                    });
                }
            }
            if block % 37 == 20 {
                mixer.apply(Command::SourceEvent {
                    voice: VoiceId(1),
                    event: SourceEvent::AllNotesOff,
                });
            }
            mixer.process(&mut left, &mut right);
            mixer.drain_events(|_| {});
        }
    });
    assert_eq!(events, 0, "{events} allocations or frees");
}

/// Procedural sound effects started straight from commands, several every
/// block, spatial and not, at different pitches and seeds.
#[test]
fn mixer_sfx() {
    let rate = RATE as f32;
    let mut mixer = Mixer::new(MixerConfig {
        sample_rate: rate,
        ..MixerConfig::default()
    });
    mixer.apply(Command::SetBus(BusId(1), BusSettings::default()));
    let sounds: Vec<_> = SfxPreset::ALL
        .iter()
        .map(|p| p.sfx().normalized(0.5, rate))
        .collect();
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    let mut next = 0u64;
    assert_no_alloc("sound effects", 5, |block| {
        for _ in 0..3 {
            next += 1;
            let mut sfx = sounds[next as usize % sounds.len()];
            sfx.seed = next;
            let spatial = next
                .is_multiple_of(2)
                .then(|| Spatial::new(SpatialMode::Full, [(next % 7) as f32 - 3.0, 0.0, -4.0]));
            mixer.apply(Command::PlaySfx(PlaySfx {
                pitch: 0.75 + (next % 5) as f32 * 0.125,
                spatial,
                ..PlaySfx::new(VoiceId(next), sfx, BusId(1))
            }));
        }
        let _ = block;
        mixer.process(&mut left, &mut right);
        mixer.drain_events(|_| {});
    });
}

/// Engine sounds started from commands and steered every block (as a game's vehicles
/// are each frame), revving, sliding and stopping; a new one starts as one ends.
#[test]
fn mixer_engine() {
    use cubed_mixer::{EngineControls, EngineSound, PlayEngine};
    let mut mixer = Mixer::new(MixerConfig {
        sample_rate: RATE as f32,
        ..MixerConfig::default()
    });
    mixer.apply(Command::SetBus(BusId(1), BusSettings::default()));
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    let mut next = 0u64;
    let start = |mixer: &mut Mixer, voice: u64| {
        let engine = EngineSound {
            cylinders: [4, 6, 8, 2][voice as usize % 4],
            seed: voice,
            crackle: 1.0,
            ..EngineSound::default()
        };
        mixer.apply(Command::PlayEngine(PlayEngine {
            spatial: Some(Spatial::new(SpatialMode::Full, [voice as f32, 0.0, -5.0])),
            ..PlayEngine::new(VoiceId(voice), engine, BusId(1))
        }));
    };
    assert_no_alloc("engine sounds", 5, |block| {
        if block % 120 == 0 {
            next += 1;
            start(&mut mixer, next);
            if next > 2 {
                mixer.apply(Command::Stop(VoiceId(next - 2), 256));
            }
        }
        for voice in next.saturating_sub(1)..=next {
            let t = (block % 120) as f32 / 120.0;
            mixer.apply(Command::SetEngine {
                voice: VoiceId(voice),
                controls: EngineControls {
                    rpm: 200.0 + 6000.0 * t,
                    throttle: if t < 0.7 { 1.0 } else { 0.0 },
                    load: if t < 0.7 { 0.8 } else { -0.4 },
                    speed: 40.0 * t,
                    skid: if t > 0.5 { 1.0 } else { 0.0 },
                },
            });
        }
        mixer.process(&mut left, &mut right);
        mixer.drain_events(|_| {});
    });
}

/// Parameter edits on a running synth: every parameter of every node type set
/// to a few values while notes play, counted from the edit through the blocks
/// that ramp or duck for it. A parameter that cannot be changed without
/// allocating would show up here.
#[test]
fn synth_live_edits() {
    use cubed_dsp::audio_engine::native::AudioEngine as Native;
    use cubed_dsp::catalog::{self, ParamKind};
    use cubed_dsp::live::ParamEdit;
    use cubed_dsp::patch_edit::PatchDoc;
    use serde_json::json;

    let rate = RATE as f32;
    let mut doc = PatchDoc::new("edits");
    for spec in catalog::NODES.iter().filter(|n| n.deletable) {
        if !doc.nodes().iter().any(|n| n.type_name == spec.type_name) {
            doc.add_node(spec.type_name).unwrap();
        }
    }
    doc.set_voice_count(4).unwrap();
    for effect in doc.effects() {
        let _ = doc.set_param(&effect.id, "active", &json!(true));
    }
    let mut engine = Native::new_with_block_size(rate, 4, BLOCK);
    let voices = engine
        .init_with_patch(&doc.to_json())
        .expect("the patch loads");
    let mut frame = AutomationFrame::with_dimensions(voices, 4, BLOCK);
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    let mut block = 0usize;
    let mut render = |engine: &mut Native, frame: &mut AutomationFrame| {
        for voice in 0..voices {
            let gate = if (block / 53 + voice).is_multiple_of(2) {
                1.0
            } else {
                0.0
            };
            frame.set_voice_values(voice, gate, 110.0 * 2f32.powf(voice as f32 / 3.0), 1.0, 1.0);
        }
        block += 1;
        engine.fill_macro_values(frame);
        engine.set_input(&[0.3; BLOCK], &[-0.2; BLOCK]);
        engine.process_with_frame_instrument(frame, &mut left, &mut right);
    };
    for _ in 0..WARMUP_BLOCKS {
        render(&mut engine, &mut frame);
    }

    // Every edit made ahead (making them allocates; sending them must not).
    let mut edits: Vec<(String, ParamEdit)> = Vec::new();
    for node in doc.nodes() {
        let Some(spec) = catalog::node_spec(&node.type_name) else {
            continue;
        };
        for param in spec.params {
            let values = match param.kind {
                ParamKind::Bool => vec![json!(false), json!(true)],
                ParamKind::Enum => (0..param.options.len()).map(|i| json!(i)).collect(),
                ParamKind::Int => vec![json!(param.min), json!(param.max), json!(param.default)],
                ParamKind::Float => {
                    vec![json!(param.min), json!(param.max), json!(param.default)]
                }
            };
            for value in values {
                // (None for a parameter that needs the synth built again.)
                let Some(edit) = doc.set_param(&node.id, param.key, &value).unwrap().edit else {
                    assert!(param.rebuild, "{}.{}", node.type_name, param.key);
                    continue;
                };
                edits.push((format!("{}.{} = {value}", node.type_name, param.key), edit));
            }
        }
    }
    edits.push(("instrument gain".to_string(), ParamEdit::gain(0.4)));
    edits.push(("macro".to_string(), ParamEdit::macro_value(1, 0.7)));
    // A macro that is given each parameter of an effect in turn, moved, and taken off it.
    for node in doc.effects() {
        let spec = catalog::node_spec(&node.type_name).unwrap();
        for param in spec.params {
            let ends = [param.min, param.max].map(f64::from);
            let route = doc.set_macro_effect(2, &node.id, param.key, ends[0], ends[1]);
            let Ok(route) = route else { continue };
            let label = format!("{}.{} on a macro", node.type_name, param.key);
            edits.extend(route.map(|edit| (label.clone(), edit)));
            for to in [1.0, 0.0] {
                edits.push((label.clone(), ParamEdit::macro_value(2, to)));
            }
            let off = doc.remove_macro_effect(None, &node.id, param.key).unwrap();
            edits.push((label, off));
        }
    }

    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    let mut failures = Vec::new();
    let only = std::env::var("CUBED_RT_ONLY").ok();
    for (label, edit) in &edits {
        if only
            .as_ref()
            .is_some_and(|only| !label.contains(only.as_str()))
        {
            continue;
        }
        let events = allocations_during(|| {
            engine.edit_param(*edit).unwrap();
            for _ in 0..14 {
                render(&mut engine, &mut frame);
            }
        });
        if events != 0 {
            failures.push(format!("{label}: {events} allocations or frees"));
        }
    }
    assert!(
        failures.is_empty(),
        "edits that allocate:\n{}",
        failures.join("\n")
    );
    assert!(edits.len() > 150);
}

/// Effects that were off since the engine was built, turned on by an edit, and a
/// voice whose first note comes long after the start, with a macro on an output:
/// what they need is there before the audio thread runs them.
#[test]
fn synth_first_uses() {
    use cubed_dsp::audio_engine::native::AudioEngine as Native;
    use cubed_dsp::patch_edit::PatchDoc;
    use serde_json::json;

    let mut doc = PatchDoc::new("first");
    let osc = doc
        .nodes()
        .into_iter()
        .find(|n| n.type_name == "oscillator");
    let osc = osc.expect("an oscillator").id;
    doc.set_macro_route(0, &osc, PortId::GainMod, 0.1, 1, 0)
        .unwrap();
    doc.set_voice_count(2).unwrap();
    for effect in doc.effects() {
        let _ = doc.set_param(&effect.id, "active", &json!(false));
    }
    // An older patch may have one on an output, which the editor does not offer.
    let mut patch = doc.value().clone();
    patch["synthState"]["macros"]["routes"][0]["targetPort"] = json!(PortId::AudioOutput0 as u32);
    let mut engine = Native::new_with_block_size(RATE as f32, 2, BLOCK);
    let voices = engine.init_with_patch(&patch.to_string()).unwrap();
    let mut frame = AutomationFrame::with_dimensions(voices, 4, BLOCK);
    let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
    let mut render = |engine: &mut Native, second: f32| {
        frame.set_voice_values(0, 1.0, 220.0, 1.0, 1.0);
        frame.set_voice_values(1, second, 330.0, 1.0, 1.0);
        engine.fill_macro_values(&mut frame);
        engine.process_with_frame_instrument(&frame, &mut left, &mut right);
    };
    for _ in 0..100 {
        render(&mut engine, 0.0);
    }
    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    let events = allocations_during(|| render(&mut engine, 1.0));
    assert_eq!(events, 0, "a voice's first note");
    for effect in doc.effects() {
        // (The limiter cannot be turned off.)
        let Ok(set) = doc.set_param(&effect.id, "active", &json!(true)) else {
            continue;
        };
        let Some(edit) = set.edit else { continue };
        let events = allocations_during(|| {
            engine.edit_param(edit).unwrap();
            render(&mut engine, 1.0);
        });
        assert_eq!(events, 0, "{} turned on", effect.type_name);
    }
}
