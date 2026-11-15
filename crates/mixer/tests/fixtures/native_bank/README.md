# Native voice bank fixtures: the DAW's own song bank as the oracle

The synth voice bank of a native (`.cmod`) song (`crates/mixer/src/songs/native_bank.rs`) is the another_synth DAW's
song bank in Rust: which voice a note takes, when the voice it replaces drops its gate, the pulse of a stolen voice,
per-voice gain, macros on every voice of an instrument, pan as macro 0 of one voice. `tests/native_bank.rs` holds it
against what the DAW's **real** bank does, not against a reading of the DAW's source.

## Where the numbers come from

The DAW's `TrackerSongBank` + `PooledInstrument` + `TrackVoiceRegistry` (another_synth `src/audio/tracker/`,
`src/audio/pooled-instrument-factory.ts`, HEAD `76a3e222`) were run headless under vite-node with a recording fake
`AudioContext`: every `AudioParam` call the bank makes (`setValueAtTime`, `linearRampToValueAtTime`,
`exponentialRampToValueAtTime`, `cancelScheduledValues`) is recorded and replayed through a model of Blink's
automation timeline (checked against a real headless browser: 330 lanes, 0 differ), per voice, for each song. That
harness (TypeScript, `daw-harness/`, with its own README) is **not** in this repository, like the DAW; what is here
is the reduction the Rust tests need and the script that makes it. Real songs are never committed.

| file | what |
|---|---|
| `<name>.json` | the DAW **before the pitch fix** (`--pitch daw`): what the Rust bank must equal with `NativeBuild { daw_pitch: true }` |
| `<name>.ratio.json` | the **fixed** DAW (`--pitch ratio`), only for the 24 songs where it differs; the default `daw_pitch: false` is held against it (else against `<name>.json`) |
| `index.json` | per song: name, source `.cmod`, the window in seconds, loop, start order and row |
| `b01..b10_*.cmod` | ten tiny songs for what the tracker's `n01..n76` do not reach at the bank level: slot volume, portamento, a 4-voice pool with 6 tracks, long and no release, macro base values and a route, an instrument switch on one track, stray key-offs, a loop wrap over a polyphonic instrument, two key-offs in a row. The `n` songs are read from `crates/tracker/tests/fixtures/native/` |
| `make_bank_songs.py` | writes the `b` songs (stdlib; the ZIP writer and the template patches come from the tracker fixtures: `python3 -I make_bank_songs.py [OUT]`; the bytes equal the committed files) |
| `reduce_bank.py` | the reduction (below), stdlib only |

A reduction file is `{format, name, pitch, daw, rate, seconds, loop, startSequence, startRow, instruments[], notes[],
voices[], master[], allocs[], dropped[]}`:

* `notes[]`: one line per note-on, retrigger and note-off the engine sent: `t`, `kind`, `inst`, `track`, `midi`, the
  `voice` it took, `stolenNote` (the note it took the voice from while that was still held), `pulse`, `owner`, the
  gate-low writes `released` on the way, for a key-off `how` the DAW released it;
* `voices[]`: per instrument voice the events of its `gate`, `frequency`, `gain` and four `macro` lanes as
  `[t, kind, value]` (`s` set, `l` linear ramp, `e` exponential ramp; a ramp ENDS at `t` and starts at the event before
  it), `ph: "play"` only. A lane starts in its start-up state (gate 0, gain 1, the macros' base values, 440 Hz): the
  DAW's `load` and `start` events at t = 0 are not kept;
* `master[]`: the song's global volume (`Gxx`);
* `allocs[]`: for every note the pool placed, the pool's state before it chose (`rr`, `held[]`, `lastUsed[]`,
  `released[]` in seconds, 0 = never) and what it chose (`voice`, `stolen`): the oracle of the Rust `Pool`;
* `dropped[]`: the per-voice commands the DAW ignored (no voice for the track).

86 songs, 110 files, 732 KB. `index.json` and the dumps carry the DAW commit; `n01..n68` and the `b` songs were
dumped in the first pass (P0b), `n69..n76` by running the same harness over the tracker's committed fixtures: the
dumps of `n01..n68` came out byte for byte the same (91 files compared), so the harness and the DAW did not move.

### Regenerating

```sh
cd daw-harness                                    # not in the repository
./dump_bank.sh --manifest <cubed-synth>/crates/tracker/tests/fixtures/native/index.json --out OUT_N
python3 -I <cubed-synth>/crates/mixer/tests/fixtures/native_bank/make_bank_songs.py OUT_B   # or use the committed .cmod
./dump_bank.sh --manifest OUT_B/manifest.json --out OUT_B
python3 -I reduce_bank.py --out <cubed-synth>/crates/mixer/tests/fixtures/native_bank OUT_N OUT_B
```

Do it again, and look at the diff, whenever the DAW's bank, pool or playback engine changes (`dump_bank.sh --verify`
says whether a dump still describes the DAW as it is).

## What the tests compare

`the_bank_is_the_daws_bank_in_pre_fix_pitch` / `..._in_equal_temperament` build the bank from the song's own `.cmod`
(`slots_to_build`: the slots its cells name), drive it with the tracker's `NativePlayer` exactly as the song player
will (`advance_to(head + 128 + lead)` per block of 128 frames, the commands into the bank, and every event a block
passes read out of the lanes before it is played), and compare, for every one of the 86 songs from the song's own
start, loop and window:

* **per voice, every lane**: the same number of events, the same kind, the value to 1e-6 (the gain after
  `min(1, level * slot volume)`, a frequency held to the 20..20000 Hz of the `AudioParam`), the frame within one frame
  of `t * rate` (the largest difference over all songs: 0.989 frames: the DAW's times are doubles, the bank's frames);
* **the notes** by (frame, track, kind): the voice each took, whether it stole a held voice, whether the gate pulsed,
  the instrument; and what each key-off released (the voice the track owned, on whichever instrument);
* **the global volume** events.

In pre-fix pitch 4,797 lane events and 1,057 notes, in equal temperament 4,795 and 1,057, equal. The pool is also
replayed on its own (`the_pool_chooses_...`): for each of 1,418 allocations the pool is put in the state the DAW's
pool was in (47 steals of held voices, 1,371 onto free voices) and must choose the DAW's voice.

## Known differences (the bank does not do what the DAW does; 3 songs, each listed in the test)

All three reach the one DAW behaviour the bank does not copy: **a key-off the track has no voice for**, neither one it
owns nor (on the instrument the row names) one it last started. A key-off the track does have a voice for is copied
whole: the DAW asks the track's owner first, instrument and voice, whatever the row names (an instrument with no
engine, or none), and with no owner the track's last voice on the row's instrument
(`a_key_off_that_names_an_instrument_with_no_engine_still_releases_the_owner`,
`a_key_off_nobody_owns_releases_the_voice_the_track_last_had_on_the_instrument_it_names`).

* `b08_stray_noteoff`, `n64_cell_notes`: a key-off (`===`/`###`) on a track with no voice makes the DAW call
  `instrument.noteOffAtTime(midi, t, trackIndex)`, which `PooledInstrument` reads as a **voice** index: it drops the
  gate of voice number = track number, and when that is not a voice of the instrument (b08: instrument 01 has one
  voice, track 1) the write lands on the **pool neighbour's** voice, an unrelated instrument. The bank ignores a
  key-off with no voice. Differing lanes: b08 `inst 02 voice 2 gate` (an extra gate-low at 0.72 s) and `inst 03 voice
  0 gate` (at 0.6 s); n64 `inst 01 voice 0 gate` (an extra gate-low at 0.6176 s).
* `b10_double_keyoff`: with no midi, no owner, no last voice and no notes (two key-offs in a row on a track), the DAW's
  `cancelScheduledNotes()` runs: `cancelScheduledValues(now)` on gate, frequency and gain of **every voice of the
  instrument, all tracks**, then gate 0 and gain 1 at `now`: everything the instrument had scheduled in its 500 ms
  look-ahead is erased (the piano's note-ons at t = 0 and the ones at 0.96 s and 1.08 s never sound). It is audible as
  dropped notes; the bank ignores the key-off, so all the notes sound. Differing lanes: every lane of instrument 01's
  eight voices that held an erased note (20 lanes).

The test pins exactly these lanes: a difference anywhere else fails it, and so does one of these lanes becoming equal.

## Deviations that these fixtures cannot show (designed, tested elsewhere)

* **Row-anchored ramps.** The DAW's unqualified volume ramp starts at the previous event whatever its age (n07, n09,
  n39: 0.24 to 0.84 s glides). In every fixture that ramp is between two equal levels, so it is a step to the ear, and
  the bank writes the same linear ramp (`VolumeEnd::FromPrevious` with an unchanged level is a ramp, as the DAW's);
  a ramp that would glide from further back than 100 ms to a **different** level is a step
  (`a_volume_ramp_after_a_long_hold_is_a_step_not_the_daws_unanchored_glide`). A glide (`Axy`, `1xx`, `2xx`) starts at
  its row's frame, from the event the first tick wrote there.
* **The gain lane is per sample.** The DAW's gain `AudioParam` is k-rate: read once per 128-frame quantum.
* **Mute and solo** are a 64-sample fade of the voice, not a dropped note.
* **Gate lead and quantisation**: 5 ms is `max(128, ceil(0.005 * rate))` frames (221 at 44.1 kHz), the events are on
  frames, not on the browser's quanta.
* **Look-ahead** is about 20 ms (`lead_frames`), not the DAW's 500 ms, so a lane waits for a handful of events.
* **Transport**: Stop/Play put the round robin back to voice 0 (the DAW's `cancelScheduledNotes` leaves it); a loop wrap
  (`all_notes_off`) leaves it, as the DAW's `cutAllVoicesAtTime` does.
* **The first row after a Play or a Seek** starts on the very frame the bank was restarted at (the DAW's starts a
  look-ahead later, so its gate-low comes well before the note). A note on a voice that was gated at the restart, less
  than a gate lead (5 ms) after it, pulses the gate instead (down at the note, up 5 ms later: the first note is 5 ms late
  in the gate); one that starts a gate lead or more after the restart has the gap and is on time, which is what a host
  gets by starting the sequencer `gate_lead_frames` after `restart`
  (`the_first_hit_after_a_restart_is_heard_on_a_drum_whose_gate_was_still_high`,
  `a_restart_does_not_delay_a_note_that_has_a_gate_lead_to_spare_or_a_voice_that_was_idle`). The same rule covers a note
  that arrives with less than a gate lead of room before the block being rendered on a voice its own track held
  (`a_note_with_less_than_a_gate_lead_of_room_pulses_the_voice_its_track_held`).
* **Mute and solo follow the track that is sounding.** A voice another track's note is about to take keeps its old
  track's fade until that note's frame (the sequencer runs about 20 ms ahead of the block), so a muted track's note does not
  leak and a heard one is not cut early (`a_muted_track_holding_a_voice_is_not_heard_before_an_audible_track_takes_it`,
  `an_audible_track_holding_a_voice_plays_on_until_a_muted_track_takes_it`).
* **Stale owner is reproduced** (the one place where the DAW's own tidiness gap is kept): when a voice is stolen its
  previous track keeps owning it, and that track's next note-on or key-off releases it (n03, b04 in the fixtures).

## Findings the bank-level dump gave that the sequencer-level one could not

* **A slot number is an instrument id; with duplicates the last slot wins.** n76 has two slots numbered 3 (SawBass1 first,
  E. Piano 1 second): the DAW's instrument `03` is the E. Piano (8 voices), because `syncSlots` fills its map in slot
  order. `slots_to_build` does the same. (`NativeSong::slot_index` / `slot_patch` return the first and are wrong for
  this; the model's doc says the DAW builds from the first too, which the dump contradicts.)
* **A retrigger's velocity is 0..255 and the voice's level is `min(1, velocity / 127 * slot volume)`**: the lane holds
  the level (up to 2.008) and the slot volume is applied at render, so a slot volume edit moves a note that is sounding.
