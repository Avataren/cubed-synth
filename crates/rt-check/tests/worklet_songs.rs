//! The worklet's module-song exports on the render callback's thread: a module
//! (or a chip song, or a native synth song) opened stopped and followed, steered by decoded commands, and cut for the
//! page (`cw_songs_prepare`) every few quanta, allocate and free nothing. A binary of
//! its own, since the exports share one global mixer.

use cubed_dsp::live::ParamEdit;
use cubed_dsp::patch_edit::PatchDoc;
use cubed_mixer::{
    wire, BusId, BusSettings, Command, PlaySource, SongCell, SongControl, SongInstrument, SongLoop,
    SourceEvent, SourceId, VoiceId,
};
use cubed_rt_check::{allocations_during, trace_allocations, CountingAllocator};
use cubed_tracker::native::{pack, read_cmod, LiveCell};
use cubed_worklet as w;

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

const RATE: f32 = 48_000.0;

fn put(bytes: &[u8], at: *mut u8) {
    // SAFETY: the export just made room for the bytes.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), at, bytes.len()) }
}

fn encode(command: Command) -> Vec<u8> {
    let mut bytes = Vec::new();
    assert!(wire::encode(&command, &mut bytes));
    bytes
}

/// The oscillator gain of a patch as the engine's edit carries it: what a patch editor sends over wire tag 33.
fn oscillator_edit(patch: &str, value: f64) -> ParamEdit {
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

/// A MIDI file of twelve bars: chords, a line and drums on three channels.
fn midi_file() -> Vec<u8> {
    let mut events = vec![0, 0xC1, 33];
    for beat in 0..48u8 {
        for message in [
            [0x90, 60 + beat % 7, 90],
            [0x91, 40 + beat % 5, 100],
            [0x99, 36 + beat % 3, 100],
        ] {
            events.push(0);
            events.extend(message);
        }
        for (gap, message) in [
            (96, [0x80, 60 + beat % 7, 64]),
            (0, [0x81, 40 + beat % 5, 64]),
        ] {
            events.push(gap);
            events.extend(message);
        }
    }
    events.extend([0, 0xFF, 0x2F, 0]);
    let mut file = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk".to_vec();
    file.extend((events.len() as u32).to_be_bytes());
    file.extend(events);
    file
}

#[test]
fn followed_songs_render_and_report_without_allocating() {
    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    w::cw_init(RATE, 0, 0, 0, 1, 2);
    let send = |command: Command| {
        let bytes = encode(command);
        put(&bytes, w::cw_inbox(bytes.len() as u32));
        assert_eq!(w::cw_apply(bytes.len() as u32), 1);
    };
    send(Command::SetBus(BusId(1), BusSettings::default()));
    // The modules (formats 3, 4, 5), an Adlib song (format 1), the chip songs and three native synth songs (format
    // 6: a small fixture of the tracker, the worklet's demo of 16 tracks on 6 instruments, and the demo with a
    // seventh instrument no cell names, built with the slot asked for: the cold preview), built here as the
    // worklet builds them, in the message handler.
    let names = [
        ("tracker/tests/fixtures/demo.mod", 3),
        ("tracker/tests/fixtures/demo.s3m", 4),
        ("tracker/tests/fixtures/demo.xm", 5),
        ("opl/tests/fixtures/a2m/NAB622/corridors of time.a2m", 1),
        ("ahx/tests/fixtures/songs/a_new_beginning.ahx", 0),
        ("sid/tests/fixtures/sid/s3-chain.asid", 2),
        ("sid/tests/fixtures/psid/arp.sid", 2),
        ("tracker/tests/fixtures/native/n56_pattern_shapes.cmod", 6),
        ("worklet/test/fixtures/native_demo.cmod", 6),
        ("worklet/test/fixtures/native_cold.cmod", 6),
    ];
    for (slot, (name, format)) in names.iter().enumerate() {
        let module = std::fs::read(format!("{}/../{name}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        put(&module, w::cw_file_buffer(module.len() as u32));
        if name.ends_with("native_cold.cmod") {
            // The page's `extraSlots: [7]`.
            w::cw_prepare_extra_slot(7);
        }
        assert_eq!(
            w::cw_prepare_module(slot as u32, *format, 0, 1, -1.0, 1),
            1,
            "{name}"
        );
        send(Command::PlaySource(PlaySource::new(
            VoiceId(10 + slot as u64),
            SourceId(slot as u32),
            BusId(1),
        )));
    }
    // A MIDI file (format 7) and a MIDI synth played by messages (format 8).
    let sounds = br#"{"programs": [{"channel": 0, "program": 0}, {"channel": 1, "program": 48}],
        "kits": [{"channel": 9, "keys": [36, 38, 42, 46]}]}"#;
    for (slot, format, bytes) in [(10u32, 7, &midi_file()[..]), (11, 8, &sounds[..])] {
        put(bytes, w::cw_file_buffer(bytes.len() as u32));
        assert_eq!(
            w::cw_prepare_module(slot, format, 0, 1, -1.0, 1),
            1,
            "format {format}"
        );
        send(Command::PlaySource(PlaySource::new(
            VoiceId(10 + slot as u64),
            SourceId(slot),
            BusId(1),
        )));
    }
    let song = |voice: u64, control: SongControl| {
        encode(Command::SourceEvent {
            voice: VoiceId(voice),
            event: SourceEvent::Song(control),
        })
    };
    // What the page sends, one batch every 200 quanta; the encoding is the page's.
    let mut script: Vec<Vec<u8>> = Vec::new();
    for voice in 10..22 {
        script.push(
            [
                song(voice, SongControl::Scopes(true)),
                song(voice, SongControl::Seek { order: 1, row: 4 }),
                song(voice, SongControl::Play),
            ]
            .concat(),
        );
        script.push(
            [
                song(
                    voice,
                    SongControl::Loop(SongLoop::Range {
                        order: 1,
                        row0: 4,
                        row1: 11,
                    }),
                ),
                song(voice, SongControl::SoloMask(0b101)),
                song(
                    voice,
                    SongControl::PreviewOn {
                        instrument: 2,
                        note: 60,
                        velocity: 0.9,
                        duration: 6_000,
                    },
                ),
            ]
            .concat(),
        );
        script.push(
            [
                song(voice, SongControl::Stop),
                song(voice, SongControl::Seek { order: 0, row: 0 }),
                song(voice, SongControl::SoloMask(0)),
                song(
                    voice,
                    SongControl::PreviewOn {
                        instrument: 5,
                        note: 64,
                        velocity: 1.0,
                        duration: 0,
                    },
                ),
            ]
            .concat(),
        );
        script.push(
            [
                song(voice, SongControl::PreviewOff),
                song(voice, SongControl::Loop(SongLoop::Pattern { order: 2 })),
                song(voice, SongControl::Play),
                song(voice, SongControl::Scopes(false)),
            ]
            .concat(),
        );
    }
    // What only an Adlib song takes: live edits of an instrument, a cell's second effect and
    // the timing, as the page sends them (wire tags 32, 31 and 30).
    script.push(
        [
            song(
                13,
                SongControl::SetInstrument(SongInstrument {
                    number: 1,
                    fm: [
                        0x21, 0x31, 0x4f, 0x0b, 0xf2, 0xf1, 0x72, 0x7a, 0x03, 0x01, 0x0e,
                    ],
                    ..Default::default()
                }),
            ),
            song(
                13,
                SongControl::SetCell(SongCell {
                    pattern: 0,
                    row: 6,
                    channel: 1,
                    note: 40,
                    instrument: 1,
                    effect: 0x0c,
                    param: 0x20,
                    period: 0x0a03,
                    ..Default::default()
                }),
            ),
            song(
                13,
                SongControl::Timing {
                    tempo: 60,
                    speed: 5,
                },
            ),
            song(13, SongControl::Scopes(true)),
        ]
        .concat(),
    );
    // What only a native song takes (the demo, voice 18): live cells packed as the engine packs them (wire
    // tag 31), the timing, and its patch parameters (wire tag 33): the instrument's volume, a macro, the
    // oscillator's gain on every voice of the bass, and a node that is not there.
    let demo = read_cmod(
        &std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("worklet")
                .join("test")
                .join("fixtures")
                .join("native_demo.cmod"),
        )
        .unwrap(),
    )
    .unwrap();
    let cell = |note: u8, instrument: u8, effect: u8, param: u8| {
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
            pattern: 1,
            row: 9,
            channel: 2,
            note: packed.note,
            period: packed.period,
            instrument: packed.instrument,
            volume: packed.volume,
            effect: packed.effect,
            param: packed.param,
        })
    };
    script.push(
        [
            song(18, SongControl::Play),
            song(18, cell(64, 2, b'M', 0x20)),
            song(
                18,
                SongControl::SetPatchParam {
                    instrument: 2,
                    edit: ParamEdit::gain(0.6),
                },
            ),
            song(
                18,
                SongControl::SetPatchParam {
                    instrument: 3,
                    edit: ParamEdit::macro_value(1, 0.4),
                },
            ),
            song(
                18,
                SongControl::SetPatchParam {
                    instrument: 1,
                    edit: oscillator_edit(&demo.patches[0].1, 0.3),
                },
            ),
            song(
                18,
                SongControl::SetPatchParam {
                    instrument: 5,
                    edit: ParamEdit::new(77, 3, 0.5),
                },
            ),
            song(
                18,
                SongControl::Timing {
                    tempo: 200,
                    speed: 4,
                },
            ),
            song(18, cell(255, 0, 0, 0)),
            song(18, SongControl::Scopes(true)),
            // The cold song: a preview of instrument 7, which no cell names (its engine was asked for).
            song(19, SongControl::Play),
            song(
                19,
                SongControl::PreviewOn {
                    instrument: 7,
                    note: 57,
                    velocity: 1.0,
                    duration: 20_000,
                },
            ),
            song(19, SongControl::Scopes(true)),
        ]
        .concat(),
    );
    // What only MIDI takes: messages, to the file's synth (voice 20) and the one that is played (wire tag 34).
    for round in 0..4u8 {
        let mut batch = Vec::new();
        for voice in [20, 21] {
            for message in [
                [0xB0, 64, round * 40],
                [0xE1, 0, 30 * round],
                [0x90, 50 + round, 100],
                [0x91, 60 + 5 * round, 90],
                [0x99, 42 + 4 * (round % 2), 110],
                [0x80, 50, 64],
                [0xD1, 80, 0],
                [0xC1, 7 * round, 0],
                [0xFF, 0, 0],
            ] {
                batch.extend(encode(Command::SourceEvent {
                    voice: VoiceId(voice),
                    event: SourceEvent::Midi(message),
                }));
            }
        }
        script.push(batch);
    }
    let mut reported = 0;
    let mut scoped = 0;
    // The loudest sample the native songs' scopes (source slots 7 to 9) held when the page cut them.
    let mut native_scope = 0.0f32;
    for q in 0..(script.len() * 200) {
        let batch = script.get(q / 200).filter(|_| q % 200 == 0);
        if let Some(bytes) = batch {
            put(bytes, w::cw_inbox(bytes.len() as u32));
        }
        let len = batch.map_or(0, |b| b.len() as u32);
        let events = allocations_during(|| {
            if len > 0 {
                w::cw_apply(len);
            }
            w::cw_process(128);
            if q % 6 == 0 {
                let count = w::cw_songs_prepare() as usize;
                reported += count;
                // The page reads what was cut.
                // SAFETY: the buffers hold what `cw_songs_prepare` just cut.
                let status = unsafe {
                    std::slice::from_raw_parts(
                        w::cw_song_status(),
                        count * w::cw_song_status_words() as usize,
                    )
                };
                let levels = unsafe {
                    std::slice::from_raw_parts(
                        w::cw_song_levels(),
                        count * w::cw_song_level_slots() as usize,
                    )
                };
                let _ = (status.iter().sum::<u32>(), levels.iter().sum::<f32>());
                let n = w::cw_song_scope_count() as usize;
                scoped += n;
                if n > 0 {
                    // SAFETY: the buffers hold what `cw_songs_prepare` just cut.
                    let (sources, channels, data) = unsafe {
                        (
                            std::slice::from_raw_parts(w::cw_song_scope_sources(), n),
                            std::slice::from_raw_parts(w::cw_song_scope_channels(), n),
                            std::slice::from_raw_parts(
                                w::cw_song_scope_data(),
                                w::cw_song_scope_len() as usize,
                            ),
                        )
                    };
                    let frames = w::cw_song_scope_frames() as usize;
                    let mut at = 0;
                    for (source, channels) in sources.iter().zip(channels) {
                        let size = *channels as usize * frames;
                        if (7..10).contains(source) {
                            native_scope = data[at..at + size]
                                .iter()
                                .fold(native_scope, |m, x| m.max(x.abs()));
                        }
                        at += size;
                    }
                }
            }
        });
        assert_eq!(events, 0, "quantum {q}: {events} allocations or frees");
    }
    assert!(reported > 100, "songs were reported: {reported}");
    assert!(scoped > 20, "scopes were cut: {scoped}");
    assert!(
        native_scope > 0.01 && native_scope.is_finite(),
        "the native songs' channel scopes carry their sound: {native_scope}"
    );
    assert_eq!(w::cw_rejected(), 0);
    assert_eq!(w::cw_bad_batches(), 0);
}
