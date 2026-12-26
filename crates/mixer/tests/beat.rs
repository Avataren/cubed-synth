//! The song's beat on its way through the mixer: what a synth and an effect beside a song are told,
//! frame by frame, for every kind of song, transport and block; and the tempo that is set where no
//! song says one.

#![cfg(feature = "songs")]

#[path = "common/clip_song.rs"]
mod clip_song;
#[path = "common/midi_bank.rs"]
mod midi_bank;
#[path = "common/midi_songs.rs"]
mod midi_songs;

use std::sync::{Arc, Mutex};

use cubed_dsp::Beat;
use cubed_midi::{Meta, MidiFile, Sequence, Track};
use cubed_mixer::midi::{MidiSongPlayer, SynthOptions};
use cubed_mixer::songs::{NativeBuild, NativeSongPlayer, PlayerSong, SongOptions};
use cubed_mixer::{
    wire, BusId, Command, Insert, Mixer, MixerConfig, PlaySource, SongControl, SongLoop, Source,
    SourceEvent, SourceId, Start, VoiceId,
};
use cubed_tracker::native::{NativeSong, Number};
use midi_songs::QUARTER;
use serde_json::json;

const RATE: f32 = 48_000.0;
const SONG: VoiceId = VoiceId(1);

/// Beats a minute, the place and whether a song runs, of every frame.
type Told = Arc<Mutex<Vec<(f64, f64, bool)>>>;

fn write_down(told: &Told, beat: &Beat, frames: usize) {
    let mut told = told.lock().unwrap();
    told.extend((0..frames).map(|i| (beat.bpm(i), beat.place(i), beat.runs(i))));
}

/// A source and an insert that write down what they are told.
struct Listens(Told, Beat);

impl Source for Listens {
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) -> bool {
        left.fill(0.0);
        right.fill(0.0);
        write_down(&self.0, &self.1, left.len());
        true
    }

    fn follow(&mut self, beat: &Beat) {
        self.1 = *beat;
    }
}

impl Insert for Listens {
    fn process(&mut self, left: &mut [f32], _: &mut [f32]) {
        write_down(&self.0, &self.1, left.len());
    }

    fn beat(&mut self, beat: &Beat) {
        self.1 = *beat;
    }
}

struct Rig {
    mixer: Mixer,
    beside: Told,
    effect: Told,
    block: usize,
}

impl Rig {
    /// A mixer with a listener that started before the song, and one in the master bus.
    fn new(song: Option<Box<dyn Source>>, block: usize) -> Rig {
        let mut mixer = Mixer::new(MixerConfig {
            sample_rate: RATE,
            max_block: block,
            ..Default::default()
        });
        let (beside, effect) = (Told::default(), Told::default());
        let listens = |told: &Told| Box::new(Listens(told.clone(), Beat::default()));
        let sources: [Option<Box<dyn Source>>; 2] = [Some(listens(&beside)), song];
        for (i, source) in sources.into_iter().enumerate() {
            let Some(source) = source else { continue };
            let slot = SourceId(i as u32);
            mixer.apply(Command::PrepareSource(slot, source));
            let play = PlaySource::new(VoiceId(i as u64), slot, BusId::MASTER);
            mixer.apply(Command::PlaySource(play));
        }
        mixer.apply(Command::SetInsert {
            bus: BusId::MASTER,
            slot: 0,
            insert: Some(listens(&effect)),
        });
        Rig {
            mixer,
            beside,
            effect,
            block,
        }
    }

    fn control(&mut self, control: SongControl) {
        self.mixer.apply(Command::SourceEvent {
            voice: SONG,
            event: SourceEvent::Song(control),
        });
    }

    /// Renders whole blocks up to at least `frames` more, and returns what the source was told of
    /// them; the effect was told the same.
    fn run(&mut self, frames: usize) -> Vec<(f64, f64, bool)> {
        let from = self.beside.lock().unwrap().len();
        let frames = frames.next_multiple_of(self.block);
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
        self.mixer.process(&mut left, &mut right);
        let beside = self.beside.lock().unwrap()[from..].to_vec();
        assert_eq!(beside, self.effect.lock().unwrap()[from..]);
        assert_eq!(beside.len(), frames);
        beside
    }
}

/// Two patterns of sixteen rows at 120 beats a minute (6,000 frames a row), with commands.
fn cells(commands: &[(usize, u32, &str)]) -> NativeSong {
    let mut song = clip_song::song(
        &[midi_bank::Patch::steady("steady").to_string()],
        &[16, 16],
        1,
    );
    song.bpm = Number::from(120);
    for pattern in 0..2 {
        let list: Vec<_> = commands
            .iter()
            .filter(|c| c.0 == pattern)
            .map(|&(_, row, effect)| (row, "", 0, "", effect))
            .collect();
        clip_song::cells(&mut song, pattern, 0, &list);
    }
    song
}

fn native(song: NativeSong, stopped: bool) -> Box<dyn Source> {
    let options = SongOptions::default();
    let build = NativeBuild::default();
    let player = NativeSongPlayer::new(song, RATE, options, stopped, &build).unwrap();
    Box::new(PlayerSong::new(player, true, true))
}

fn midi(tempos: &[(u64, f64)], notes: u64) -> Box<dyn Source> {
    let mut track = Track::new();
    for &(tick, bpm) in tempos {
        track.add(tick, Meta::bpm(bpm));
    }
    for i in 0..notes {
        track.note(i * QUARTER as u64, 100, 0, 60, 100);
    }
    let sequence = Arc::new(Sequence::new(&MidiFile::single(QUARTER, track)));
    let bank = midi_bank::bank(json!([{"program": 0, "patch": "steady"}]), json!([]));
    let options = SynthOptions::default();
    let player = MidiSongPlayer::new(sequence, &bank, RATE, &options).unwrap();
    Box::new(PlayerSong::new(player, true, false))
}

/// The place is `from` at the first frame and goes on at `bpm`, to a thousandth of a frame.
fn goes_on(told: &[(f64, f64, bool)], from: f64, bpm: f64) {
    for (i, &(b, place, runs)) in told.iter().enumerate() {
        let due = from + i as f64 * bpm / 60.0 / RATE as f64;
        let frames_off = (place - due) / (bpm / 60.0 / RATE as f64);
        assert!(frames_off.abs() < 1e-3, "frame {i}: {place}, not {due}");
        assert!((b - bpm).abs() < 1e-6 && runs, "frame {i}: {b} {runs}");
    }
}

#[test]
fn a_song_of_cells_says_where_its_beat_is() {
    for block in [128, 512, 100] {
        // The tempo changes on row 6 (at 1.5 beats) and the speed on row 8 (at 2).
        let song = cells(&[(0, 6, "F60"), (0, 8, "F03")]);
        let mut rig = Rig::new(Some(native(song, false)), block);
        let told = rig.run(100_000);
        goes_on(&told[..36_000], 0.0, 120.0);
        // 96 beats a minute: a row is 7,500 frames, and half of that at speed 3.
        goes_on(&told[36_000..], 1.5, 96.0);
    }
}

#[test]
fn a_loop_a_jump_and_a_seek_take_the_beat_with_them() {
    for block in [128, 512] {
        // Eight rows, and it goes on in the middle of the second pattern.
        let song = cells(&[(0, 7, "D08")]);
        let mut rig = Rig::new(Some(native(song, false)), block);
        let told = rig.run(17 * 6_000);
        goes_on(&told[..96_000], 0.0, 120.0);
        // The top again.
        goes_on(&told[96_000..], 0.0, 120.0);
        // Moved to row 4 of the first, from the next block on.
        rig.control(SongControl::Seek { order: 0, row: 4 });
        goes_on(&rig.run(6_000), 1.0, 120.0);
        // Two rows round and round.
        rig.control(SongControl::Loop(SongLoop::Range {
            order: 0,
            row0: 6,
            row1: 7,
        }));
        rig.control(SongControl::Seek { order: 0, row: 6 });
        let told = rig.run(36_000);
        for round in told[..36_000].chunks(12_000) {
            goes_on(round, 1.5, 120.0);
        }
    }
}

#[test]
fn the_tempo_a_person_turns_counts_from_the_next_row() {
    let mut rig = Rig::new(Some(native(cells(&[]), false)), 128);
    rig.run(12_800);
    rig.control(SongControl::Timing {
        tempo: 150,
        speed: 0,
    });
    let told = rig.run(24_000);
    // The sequencer is 20 ms ahead: row 3 begins at 18,000 as it would have.
    goes_on(&told[..18_000 - 12_800], 12_800.0 / 24_000.0, 120.0);
    goes_on(&told[18_000 - 12_800..], 0.75, 150.0);
}

/// A stopped song has its tempo still, and the beat goes on at it from where the song was left.
#[test]
fn a_stopped_song_keeps_its_tempo_and_a_song_that_is_gone_leaves_it() {
    let mut rig = Rig::new(Some(native(cells(&[(0, 0, "F96")]), false)), 128);
    rig.run(24_000);
    rig.control(SongControl::Stop);
    let left = rig.run(12_800);
    let last = left.last().unwrap();
    let place = 36_864.0 * 150.0 / 60.0 / 48_000.0;
    assert!(!last.2 && last.0 == 150.0, "{last:?}");
    assert!((last.1 - place).abs() < 1e-2, "{} for {place}", last.1);
    // What the program sets does not count while the song is there, and does without it.
    rig.mixer.apply(Command::SetTempo(90.0));
    assert_eq!(rig.run(128)[0].0, 150.0);
    rig.mixer.apply(Command::Stop(SONG, 0));
    rig.run(256);
    assert_eq!(rig.run(128)[0].0, 150.0);
    rig.mixer.apply(Command::SetTempo(90.0));
    let told = rig.run(256);
    assert_eq!((told[0].0, told[0].2), (90.0, false));
    assert!(told[0].1 > last.1);
}

#[test]
fn without_a_song_the_tempo_is_what_the_program_set() {
    let mut rig = Rig::new(None, 128);
    let told = rig.run(48_000);
    assert_eq!(told[0], (120.0, 0.0, false));
    // As bytes, as a page sends it.
    let mut bytes = Vec::new();
    assert!(wire::encode(&Command::SetTempo(60.0), &mut bytes));
    for command in wire::decode(&bytes) {
        rig.mixer.apply(command.unwrap());
    }
    let told = rig.run(48_000);
    assert_eq!((told[0].0, told[0].2), (60.0, false));
    // (Blocks of 128 do not end on the second.)
    assert!((told[0].1 - 2.0).abs() < 0.01 && (told[24_000].1 - told[0].1 - 0.5).abs() < 1e-9);
    // What is no tempo is not taken.
    for bpm in [f32::NAN, 0.0, -10.0, f32::INFINITY] {
        rig.mixer.apply(Command::SetTempo(bpm));
    }
    assert_eq!(rig.run(128)[0].0, 60.0);
}

#[test]
fn a_midi_song_says_where_its_beat_is() {
    for block in [128, 512, 100] {
        // 24,000 frames a quarter, from the third one on 40,000.
        let song = midi(&[(0, 120.0), (2 * QUARTER as u64, 72.0)], 6);
        let mut rig = Rig::new(Some(song), block);
        rig.control(SongControl::Play);
        let told = rig.run(100_000);
        // (A MIDI file's tempo is a whole number of microseconds a quarter.)
        let slow = 60e6 / (60e6f64 / 72.0).round();
        goes_on(&told[..48_000], 0.0, 120.0);
        goes_on(&told[48_000..], 2.0, slow);
        // A person's tempo is a scale over all of it.
        rig.control(SongControl::Timing {
            tempo: 144,
            speed: 0,
        });
        let place = told.last().unwrap().1 + slow / 60.0 / RATE as f64;
        let told = rig.run(12_800);
        // (The frames that were made already are at the old one.)
        assert!((told.last().unwrap().0 - 144.0).abs() < 0.01);
        assert!((told[128].1 - place).abs() < 0.01);
    }
}

/// Two songs: the one that was started last says it, as long as it plays.
#[test]
fn the_last_song_that_plays_has_the_say() {
    let mut rig = Rig::new(Some(native(cells(&[(0, 0, "F64")]), false)), 512);
    rig.run(12_000);
    let second = native(cells(&[]), false);
    rig.mixer.apply(Command::PrepareSource(SourceId(2), second));
    let start = rig.mixer.frame() + 700;
    rig.mixer.apply(Command::PlaySource(PlaySource {
        start: Start::AtFrame(start),
        ..PlaySource::new(VoiceId(2), SourceId(2), BusId::MASTER)
    }));
    let told = rig.run(24_000);
    assert_eq!(told[511].0, 100.0);
    // (From the block after the one it starts in.)
    goes_on(&told[1_024..], 324.0 / 24_000.0, 120.0);
    rig.mixer.apply(Command::Stop(VoiceId(2), 0));
    rig.run(512);
    assert_eq!(rig.run(512)[0].0, 100.0);
}
