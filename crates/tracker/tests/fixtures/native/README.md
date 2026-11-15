# Native (.cmod) fixtures: the DAW as the oracle

`.cmod` is the DAW's (another_synth) native synth tracker file: a ZIP with one `song.json`
(`{"version": 1..5, "data": {...}}`, `moduleFormat` `native`). Everything in this directory was produced
by running the DAW's own loader and playback engine, so the Rust player and the file reader can be tested
against what the DAW really does instead of against a reading of its source.

What is committed here is only the **result**: songs (`.cmod`), the DAW's scheduled event stream for each,
the DAW's loader output for each, and the small tool that writes the songs. The harness that drives the
DAW (TypeScript, a few hundred lines, it imports the DAW's sources through vite-node) is **not** committed,
and neither are the user's real songs (they live in `~/Downloads`; real-song tests are env-gated with
`CUBED_DAW_CMODS`, see the tracker tests).

## Files, per song `<name>` (n01 .. n76, see `index.json` for what each one is about)

| file | what it is |
|---|---|
| `<name>.cmod` | the song, written by `tools/make_songs.py` in the shape the DAW writes (v5, 130 slots, 2-space JSON, deflate ZIP) |
| `<name>.events.json` | the DAW's scheduled event stream, **pre-fix** DAW (pitch mode `daw`, below) |
| `<name>.ratio.events.json` | the same with the **fixed** DAW (pitch mode `ratio`); **only present when it differs** (24 of 76 songs); when absent `<name>.events.json` serves both modes |
| `<name>.golden.json` | the `daw` stream as the DAW's golden tuples (`[0,type,inst,track,t,midi,vel,freq,pan,offset,tickSec]` ...), the format of the DAW's own `src/tests/golden/event-stream` files; one line |
| `<name>.steps.json` | the playback song the DAW builds from the loaded file (`buildPlaybackSong`): patterns, steps, speed and tempo commands, interpolation ramps. The target of the Rust step builder; independent of the pitch mode; one line. It is dumped AFTER the playback engine has loaded the song, so a tone portamento row (`3xy`, `5xy`) with no note of its own carries the target the engine's `precomputeTonePortaTargets` wrote into its `midi` (the last note the track stated, across patterns, as the pass filled it on the pattern's first visit); the Rust program keeps that target in `NStep::tp_midi` and the test compares `midi` with `tp_midi` |
| `<name>.canonical.json` | what the DAW would write back after loading the file (`serializeSong`). The target of `WriteMode::DawCanonical`; compact JSON, compare as parsed values |
| `index.json` | per song: window `seconds`, `loop`, `startSequence`, `startRow`, `pitchSensitive`, header bpm and speed, the pattern shapes, a one-line `desc`, the files and the `result` (event and row counts, `ended`, `endTime`, `finalState`, `ratioDiffers`); `variants` (the container, version and unknown-key files, compared with `n04_cxx`), `followDaw` (the DAW's targets for the lenient `negative/` files), `daw` (which DAW), `windowLimited`, `stoppedWithoutSongEnd`, `sizes`, `trimmed` |
| `containers/` | 15 files holding **the same song** (`n04_cxx`) in other container shapes: plain JSON, plain JSON with a BOM, compact JSON, CRLF text, STORED and DEFLATE (two writers), data-descriptor flag, no UTF-8 name flag, archive comment, an extra entry after, a directory entry before, an entry not named `.json`, a non-`song.json` name that comes first, UTF-8 text in the title. The DAW loads all of them and plays them identically; the Rust reader must too. `containers/utf8_title.canonical.json` is the DAW's re-save of the UTF-8 file (it is not `n04_cxx`'s: the title differs) and `index.json` `variants["containers/utf8_title.cmod"].title` is the title that must survive: `Søgne – 夜 ♪ 🎹` |
| `versions/` | `n04_cxx` as file versions 1, 2, 3 and 4 (and version 1 as plain JSON), and as version `5.0` (the number written with a fraction: JavaScript cannot tell it from `5`, so the DAW loads it, and so must the reader). The DAW upgrades each to the same song; its canonical re-save is the same value as `n04_cxx.canonical.json` (see `index.json` `variants`) |
| `unknown_keys.cmod` + `unknown_keys.canonical.json` | unknown keys at every level. The DAW drops unknown keys at `data` and slot level and keeps them at pattern, track, entry, patch, `patch.metadata` and `synthState` level; it drops `songPatches` no slot references |
| `negative/` | 31 `.cmod` files the reader must refuse or treat like the DAW; `negative/expected.json` says which: `rust` (`refuse`, `follow-daw`, `either`) is OUR policy, `why` names the defect, `daw` is what the DAW's loader did (`loads`, `failedAt` parse/store/app, node's error text, informational only). `refuse` = always an error whatever the DAW does; `follow-daw` = accept exactly when the DAW loads it; `either` = the DAW refuses, our reader may be lenient, our writer must never produce it. The DAW is more lenient than we are on 12 of the `refuse` files: it loads a native file tagged `xm`, `protracker`, `s3m`, `ahx`, `sid` or `a2m`, one with a sampler slot, a ZIP with a wrong CRC-32, a zip64 ZIP, the 129 MiB ZIP, and it sniffs XM and MOD magic and imports those modules; it silently ignores every bad version. The files: foreign `moduleFormat` tags (6), `sampler_slot`, versions `0 6 99 -1 4.5 null "5"`, `no_data`, `not_json`, `empty_file`, `empty_zip`, `truncated_zip`, `sequence_not_array`, `bom_json_zip`, `zip_bad_crc`, `zip_encrypted` (flag bit 0), `zip_zip64` (0xFFFFFFFF sizes), `zip_unknown_method` (12), `zip_over_cap` (a valid song padded with whitespace to 129 MiB uncompressed, about 130 KB deflated: over the 128 MiB cap of RECONCILED C14, so a reader without the cap loads it), `payload_xm` and `payload_mod` (real module headers: not a ZIP, not JSON), and the three `follow-daw` files `empty_data`, `no_patterns`, `sequence_unknown_ids`. For each `follow-daw` file the DAW's answer is committed as `negative/<stem>.canonical.json` (what it loaded and would re-save), `.steps.json` and `.events.json` (3 s window; `index.json` `followDaw`): a song with no pattern gets one default `Pattern 1` of `patternRows` rows with 8 tracks `T01..T08`, which is the whole sequence and the current pattern; **its id is a random UUID in the DAW, written as `00000000-0000-4000-8000-000000000000` in these files** (compare ignoring that id); a sequence naming no pattern becomes `[first pattern]` |
| `extra/` | `tone_porta_revisit.cmod` (`tools/make_tone_porta_revisit.py`) and the DAW's `tone_porta_revisit.steps.json`: a sequence that visits patterns more than once, which pins what the engine's tone-portamento pass does on a revisit (a pattern keeps the target its first visit filled, and takes it as a stated note on the second). Steps only: no event stream |
| `cells.json` | the DAW's cell parsers' answers (`parseTrackerNoteSymbol`, `normalizeInstrumentId`, `parseTrackerVolume`, `parseEffectCommand`) for 267 note, 162 instrument, 475 volume and 1149 effect-column strings: every shape the grammar has a rule for, and the odd ones around them (white space of every kind, Unicode that upper-cases or reads as a digit, hex and exponent spellings, 256 hex digits). The Rust parsers must agree on every one (`tests/native_program.rs`, `the_parsers_agree_with_the_daw_on_a_corpus`). Format in the file's `about`; one row a line. See "cells.json" below |
| `tools/` | `make_songs.py`, `make_cells_inputs.py`, `lib/cmodzip.py`, `patches/*.json`: regenerate the `.cmod` files and the inputs of `cells.json` (stdlib only) |

## The two pitch modes

The DAW had a bug (commit 98630b9c): a native note is a MIDI number with no period, but the Amiga period
model clamps periods to 113..856, so every note from MIDI 59 (B-3) up played at 245.22 Hz, an arpeggio past
the 36-entry table at 0 Hz, and slides, vibrato and arpeggio ran in period units. It is fixed in the DAW
(`FormatProfile.periodDomainNotes`, false for native; fix commit `76a3e222`, parent `f88f9962`).

* `<name>.events.json` / `<name>.golden.json` = the **pre-fix** DAW ("daw" mode). Reproduced by setting
  `NATIVE_PROFILE.periodDomainNotes = true` on the fixed code. Checked: re-running all 76 songs (and the variants and the `follow-daw` files) against the
  `packages/tracker-playback` of `f88f9962` gives byte-identical events, golden, steps and canonical files (315 files compared, 0 differ).
  The Rust player runs this with `NativeBuild { daw_pitch: true }` (RECONCILED R1, C12). (A `.ratio.golden.json` that restated the ratio stream as tuples was dropped to stay under the size budget; `<name>.ratio.events.json` is the ratio target.)
* `<name>.ratio.events.json` = the **fixed** DAW ("ratio" mode): equal temperament
  (`440 * 2^((midi-69)/12)`), a slide unit is 1/16 semitone, vibrato in semitones, arpeggio steps in semitones.
  This is the pitch domain the Studio plays. The Rust player's default (`daw_pitch: false`) is compared with it.
* Notes-only, volume, macro, flow and timing songs are identical in both modes (no `ratio` file). The 24 songs
  with a ratio file are exactly the 24 flagged `pitchSensitive` in `index.json`.
* **Exact pitch is only guaranteed for MIDI 24..58** (C-1 .. A#3) in the `daw` stream: B-3 (59) is already clamped.
  Every song that is not flagged `pitchSensitive` stays inside that range; the flagged ones either use slides,
  vibrato and arpeggio, or (n30, n40, n54, n64, n68) play notes outside the range (n30 and n68: the MIDI 60
  of a fresh track, see below; n54: one B-3). For those the `daw` stream documents the bug and only the `ratio`
  stream is a meaningful pitch target.
* How the fix was validated against the pre-fix code: `ratio_vs_old.ts` of the harness drives the pre-98630b9c
  effect processor and the fixed one through 22 scenario groups; 20 give identical commands (the other 2 differ
  because of later unrelated commits: fine vibrato restating its offset, EDx emitting no tick-0 pitch).

## Window, loop and start rules

Per song in `index.json`: `seconds` (the window), `loop`, `startSequence`, `startRow`.

* The stream is the DAW's engine on a manual clock, `lookahead` 0.5 s (the app's `defaultLookaheadSeconds`),
  clock step 0.1 s. The streams are the same for lookahead 0.2/0.5/1.5 and clock steps 0.05/0.1/0.25 (the one
  exception is a clock step larger than the lookahead, which re-times late rows; never used).
* **Events and rows with `t >= seconds` are dropped** (the dump counts them in `droppedAfterWindow`). Ignore any
  event of the Rust player at or after the window. The window is long enough for the song to end in every
  case except `windowLimited` (the songs still playing at the end of the window: loops and endless backward
  jumps, by design: n23, n25, n44, n46, n48, n62). Nothing was trimmed to fit a size limit (`trimmed: false`).
* **Loop OFF is the default** (the DAW's own golden harness does the same; the app defaults to ON). Songs with
  `loop: true` are n25, n44, n46, n48, n50, n62.
* `songEnd`: `ended` = the engine fired `songEnd`; `endTime` = the exact `nextRowTime` the song ends at (a
  cumulative double sum: accumulate row times the same way); `finalState` `stopped` or `playing` after the window.
  `stoppedWithoutSongEnd` (n22, n50) are songs the engine `stop()`s without `songEnd` (a `Bxx` past the order list).
* A mid-song start (`startSequence` / `startRow`: n51, n52) scans the earlier rows for speed, tempo and each
  track's instrument; jumps in the skipped rows are ignored.
* All times are verbatim IEEE doubles in JS shortest form: Rust's `f64` parse round-trips them exactly.

## Event stream format (`*.events.json`)

Pretty-printed header, then `"rows": [...]` and `"events": [...]` with **one compact object per line**:
`{tool, source, moduleFormat, options:{pitch,seconds,loop,startSequence,startRow,lookahead,clockStep},
song:{title,author,bpm,initialSpeed,sequence,patterns:[{id,rows,tracks,steps}],instrumentsPrepared},
songEnd:{ended,firedAtClock,endTime,finalState}, droppedAfterWindow, rows, events}`.

`events[]` are in the DAW's **dispatch order**, not time order: per step (track order) tick 0 first, then that
step's ticks 1..T-1, before the next track's tick 0. Every event has `seq` (dispatch index), `k` (kind), `t`,
and when emitted inside a row `order`, `row`, `pat`; loop-restart events (`allOff`, `global`) carry none.

| `k` | fields |
|---|---|
| `noteOn` | `track, inst, midi, vel` (int 0..127 = round(vol*127); the exact level follows as a `volume` step), `freq` (Hz), `pan` (macro 0 of the row as 0..1, else null), `offset, tick` |
| `noteOff` | `track, inst, midi` (or null) |
| `pitch` | `track, inst, voice` (-1), `freq, ramp` (null, `linear`, `exponential`), `src` (null, `table`, `target`) |
| `volume` | `track, inst, voice, vol` (0..1), `ramp` (null = the bank ramps from the previous event, `linear`, `exponential`, `step`) |
| `pan` | `track, inst, voice, pan` (8xx, E8x) |
| `macro` | `inst, idx` (0..3), `val`, `ramp:{to, at, interp}` or null (no track, as in the DAW's handler) |
| `retrigger` | `track, inst, midi, vel` (0..255), `freq` |
| `global` `filter` `allOff` `envPos` `sampleOffset` | `gain`; `active` (E0x); none; `track,inst,voice,tick` (Lxx); `track,inst,voice,offset` (9xx) |

`rows[]` = one entry per scheduled row: `{t, order, row, repeat?, speed, bpm, rowSec, tickSec, ev:[first,end)}`.
`speed` and `bpm` are the values AFTER the row's own F commands, which govern the whole row including its ticks.
`repeat: true` marks an EEx pattern-delay repeat.

## Comparison rules for the Rust tests (RECONCILED C12, C16)

* Compare after **canonical ordering**: stable sort by `(time rounded to 1 ns, group, emission index)`. The DAW
  emits all ticks of one track before the next track's; the Rust player emits by time, so only the order INSIDE one
  `(time, group)` is compared, never the order between groups. The group is, for every event kind:
  * **track events** (`noteOn noteOff pitch volume pan retrigger envPos sampleOffset`): the track number;
  * **`macro`** (it has an `inst` but no track): the instrument text as written in the event (`"01"`, `"100"`, and
    the unparseable `"0A"` exists in n55), a group of its own, compared as a string (C16 said `1000 +
    instrument`, which has no value for `0A`);
  * **`filter`, `global`, `allOff`** (no track and no instrument; exactly these three): one fixed group that sorts
    **before** every track and macro group at the same time.
  Ties inside one group keep the DAW's dispatch order (the `seq` field), and the Rust emission order must match it
  there. Where that bites, measured over all 100 streams (76 `daw` + 24 `ratio`): a track's `noteOn, volume, pitch`
  at one tick; two `macro` events of one instrument at one time, which come in track order (n31, n39, n53, n56); and
  the fixed group's `allOff, global, global` (n25) or `allOff, global` (n44, n62) of a loop wrap, which carry no row.
  Events at different times are at least 9.8 ms apart in every stream and events at one time are bit-identical
  doubles, so the 1 ns rounding only has to absorb the float noise of a different summation order and never merges
  two DAW times. Floats equal to 1e-9 relative; ints and strings exact; plus `songEnd`. Ignore events with
  `t >= seconds`.
* `daw_pitch: true` runs against `<name>.events.json` (`.golden.json`); `daw_pitch: false` against
  `<name>.ratio.events.json` when it exists, else against `<name>.events.json`.
* Steps: the Rust step builder's output for each song equals `<name>.steps.json` (field names are the DAW's;
  map, do not copy).
* `<name>.canonical.json`: `write_cmod_with(.., WriteMode::DawCanonical)` of the loaded song, parsed, equals it
  through a **number-normalising comparator** (JS prints `1` where Python and serde print `1.0`; the
  fixtures contain both forms on purpose, n67). Key order does not matter.
* Never compare compressed `.cmod` bytes: they depend on the zlib build of whoever generated them. Compare
  what they decompress to.

## What the songs pin down (answers measured on the DAW)

* **R7 (n53, n68): an `EF0` effect (invert loop, which does nothing) in effect column 1 or 2 of a macro-only
  row, of an instrument-plus-macro row, or on the start or end row of a macro interpolation range STOPS the
  retrigger of the track's last note** (also on a track that never played, where the unguarded row revives
  MIDI 60 at velocity 127: 245.22 Hz pre-fix, 261.63 Hz fixed). The guarded row emits only the macro event and
  a tick-0 `pitch` restate of the held note. So the Studio's ramp guard cell `EF0` works. `E00` (a filter
  toggle: it emits a `filter` event) and `EF1` guard too; `000` is "no effect" and does not. In both pitch modes.
* n54: every effect letter `0-9 A B C D E F G H K L R T U X` in column 1 (pattern 1) and in column 2 (pattern 2)
  gives the same stream; so do the `Ex` subcommands (patterns 3, 4), `E6x` (5, 6), `EEx` (7, 8) and the `B` and `D`
  pairs, checked event by event. The one difference is `T22`: the tremor phase is not reset by a new note and
  survives into the second pattern, so its volume gates start at another tick. With both columns holding an effect,
  column 1 wins (also `B` over `D`, and `D` over `B`, by column). An `Fxx` beside an effect in the other column
  runs both; two macros: column 2 wins; two speeds or two tempos: the first one wins.
* n55: instrument text is `Number(text)` formatted to at least two digits: `1`, `001`, `1e0` are `01`, ` 7 ` is
  `07`, `0x10` is `16`, `+2` is `02`, `100` and `130` stay (slots 100 and 130 exist and play), `131`, `0A`, `00`,
  `1.5`, `-1` and `abc` stay as written and name no slot. The empty string keeps the sticky instrument.
* n57-n60: header bpm above 255 plays at 255, below 32 (and 0) at 32; `F21` is 33 bpm; 255 bpm at speed 1 gives
  9.8 ms rows with no ticks after tick 0.
* n61, n62: `Dxx` past the length of the pattern it lands in goes to that pattern's LAST row; on the last
  pattern with loop OFF it ends the song, with loop ON it wraps to the last row of the first pattern.
* n56: patterns of 20, 48, 2, 128 and 65 rows with 2, 4, 1, 3 and 1 tracks under a header `patternRows` of 64.
* n64, n65: the note and volume column grammars. `C--1` is MIDI 0 and `B-9` is 131 (not clamped), `E#2` and `B#2`
  parse (E# is F), flats, `---`, `===` and `C-22` are no note, `###` and ` ### ` release. A volume is
  `parseInt(text, 16)` clamped to 0..255: `4.` is 4, `.8` is none, `1FF` is 255, `0x10` is 16, `-5` is 0, `+7` is 7.
* n66: an entry plays only if its `row` is an integer-valued JSON number inside the pattern (`2.0` matches row 2;
  `1.5`, `-1`, `"3"`, `null`, a missing key and rows past the pattern do not); the last of two entries for one row wins.
* n69: `E4y` / `E7y` select the vibrato / tremolo waveform from `y & 3`: 0 sine, 1 ramp, 2 and 3 square (the same
  stream: there is no random wave), and bit 2 (`y` 4..7) means a new note does not restart the phase. The restart flag
  in force when a note starts is the one the PREVIOUS `E4y`/`E7y` set (a note on the `E4y` row itself still restarts
  after a block whose `y` was 0..3), so blocks 5, 6 and 7 start from the phase the block before left. `UAF`
  (fine vibrato) runs through the same wave and phase as `4xy`. Tremolo uses depth 3 so the volume never clamps.
* n70: `9xx`: `900` reuses the last offset of THAT track (one memory for both effect columns); a note-less `9xx` only
  updates the memory and emits nothing; a note row with no `9xx` has `offset: null` and keeps the memory; a fresh
  track's `900` is offset 0 (not null). `offset` = `xx * 256` frames.
* n71: the `Rxy` volume table is exactly the DAW's: `x` = 1..5 subtract 1 2 4 8 16 /64, 6 = x11/16 (not 2/3),
  7 = x0.5, 8 and 0 = no change, 9..D add 1 2 4 8 16 /64, E = x1.5, F = x2, results clamped to 0..1. `y` = the interval
  in ticks. Memory: `R00` repeats both nibbles, `Rx0` keeps the interval, `R0y` keeps `x` (one packed memory); `E9x`
  neither reads nor changes it (the retrigger velocities are in the `retrigger` events, `vel` 0..255 scale: the
  note's own volume step does not show them).
* n72-n76 (the loader's normalisation, one oddity group per song, compare `n7x.canonical.json` with what the Rust
  reader writes in `DawCanonical` mode and `n7x.steps.json` / `.events.json` with what it plays): n72 `initialSpeed` 99
  plays at 31 (clamped to 1..31), a `currentSong` with no title and no bpm becomes `Untitled song` and 120, missing
  `stepSize`, `currentInstrumentPage`, `activeInstrumentId`, `linearFrequency`, `patternRows` become 1, 0, null, true,
  64, a `currentPatternId` naming no pattern becomes the first sequence entry; n73 `initialSpeed` 0 is clamped to 1
  (a finite number: NOT the default 6); n74 `initialSpeed` `"8"` (a string) is not a finite number, so 6 plays (no
  coercion); n75 pattern `rows` go through `round`, 1..256, default 64: 300 -> 256 (a note on row 255 plays, entries on
  rows 260 and 299 are kept in the file and never play), 0 -> 1, 2.6 -> 3, `"12"` (a string) -> 64, `null` and a
  missing key -> the header `patternRows`, -5 -> 1; n76 a 135-slot list is cut to 130 (a patch that only those slots name is
  dropped with them), a `null` slot becomes a default slot, a slot with no `slot` key gets index + 1, a slot
  naming a patch that is not in `songPatches` stays but plays nothing (the cell's notes are dropped by the bank), and a
  track with no `interpolations` key stays without it (the DAW does not inject `[]`).
  **Duplicate slot numbers (n76, slot 5 written as number 3): the DAW keeps `slot: 3` on both elements (canonical
  shows it) and its song bank builds instrument 03 from the FIRST element numbered 3 (`SawBass1`, index 2); nothing is
  built for 05, so the notes naming instrument 05 are dropped.** The slot's own number is what addresses it, not its
  position. (Seen with the harness's bank dump, which is not committed; the event stream here has the `i05` notes
  as the engine hands them over.) RECONCILED C2 says duplicate slot numbers are "normalised": P1 must decide whether
  to follow the DAW (first element with that number wins, the other is unreachable) or to renumber, and record it.
* A UTF-8 BOM before plain JSON loads; inside a ZIP entry it does not (`negative/bom_json_zip.cmod`).

## The Rust side: `tests/native_player.rs` and `examples/native_log.rs`

The sequencer (`cubed_tracker::native::NativePlayer`) is held against these streams. Every song is played from its
own start, window and loop switch; what the sequencer tells (the rows, the commands, `Gxx`/`E0x`, the wrap's
all-notes-off and global reset) is written as the DAW's event objects and compared after the canonical ordering
above, floats to 1e-9 relative. A glide the sequencer tells as one command (`Pitch{Exponential{until}}`,
`Volume{Linear{until}}`) is the DAW's event at the glide's END (`t` = `until`, ramp `exponential` / `linear`), and a
macro ramp is `ramp:{to, at, interp}` as is. The instrument is compared as text: a slot's two-digit id exactly, and
every id no slot has (`0A`, `00`, `131`, `1.5`, ...) as one class (the sequencer names them all 0). Both pitch modes:
`daw_pitch: true` against `<name>.events.json` and its `<name>.golden.json` tuples, `daw_pitch: false` against
`<name>.ratio.events.json` where there is one. **All 76 songs match in both modes, and so do the three `follow-daw`
files: there is no irreducible difference.** Also compared: the song end (`endTime` to the bit, `songEnd` fired,
`finalState`).

Beyond the committed songs, `CUBED_DAW_STREAMS=<dir>` holds any song the DAW harness dumped against the sequencer (the
dir holds `<name>.cmod`, `<name>.events.json` from `dump_events.sh --pitch daw` and `<name>.ratio.events.json` from
`--pitch ratio`; the window, loop and start come from the file's `options`). The 15 real DAW songs of `~/Downloads`
(60 s, looped for 120 s, started mid-song) and a song with tick effects beside a pattern delay (which no fixture has:
a cell has one effect, so the delay has to sit on another track; its numbers are embedded in the test) were checked this
way and match.

`cargo run -p cubed-tracker --example native_log -- song.cmod [--seconds N] [--loop] [--daw-pitch] [--start ORDER ROW]
[--canonical]` prints the same objects, one per line (rows as `{"k":"row",...}`), to read next to an `events.json`.

## Regenerating

Songs only (stdlib Python, nothing else needed; run from this directory):

```
python3 -I tools/make_songs.py <scratch-outdir>
```

**Write to a scratch directory, never into this one**: the script replaces `index.json` and `negative/expected.json`
with their song-side halves, and the DAW's half (the results, `variants`, `daw`, `sizes`, the `daw` verdict of every
negative file) exists only after the harness has run. It refuses an `<outdir>` whose `index.json` already carries
the DAW's half unless `--force` is given. Compare the regenerated `.cmod` files with the committed ones by what they
decompress to (`song.json`), not by their bytes.

`py -3 -I tools\make_songs.py <outdir>` on Windows. It writes every `.cmod`, `index.json` (before the DAW
adds its results), `containers/`, `versions/`, `negative/` (with the policy half of `expected.json`) and
`unknown_keys.cmod`. The two patches the songs embed are `tools/patches/saw.patch.json` (the Synth Studio
starter "SawBass1") and `epiano.patch.json` ("E. Piano 1"). The JSON each `.cmod` holds is reproducible
everywhere; the deflate bytes depend on the zlib build.

The streams need the DAW and the (uncommitted) harness. This is what was run, on 2026-11-14, DAW commit
`76a3e2222ea030ff6e4c22bb04293724de6b37f5` (the pitch fix; no uncommitted changes), node 24, vite-node, no build step:

```
./run_fixtures.sh OUT_DIR
#   = python3 -I tools/make_songs.py OUT_DIR
#   + ./dump_events.sh --manifest OUT_DIR/index.json
#       for every song, with its own window/loop/start (lookahead 0.5 s, clock step 0.1 s):
#         --pitch daw   -> <name>.events.json, <name>.golden.json, <name>.steps.json, <name>.canonical.json
#         --pitch ratio -> <name>.ratio.events.json and <name>.ratio.golden.json, only when the stream differs
#       and the variants (containers, versions, unknown_keys) against n04_cxx
#       the variants also get their own canonical target when they differ (containers/utf8_title.canonical.json),
#       and so do the `follow-daw` negatives (negative/<stem>.canonical.json, .steps.json, .events.json)
#   + ./check_negative.sh OUT_DIR   (check_daw_load.sh --json --app negative/*.cmod -> negative/expected.json "daw")
#   + finalize_index.py OUT_DIR     (windowLimited, stoppedWithoutSongEnd, sizes, trimmed)
```

Single files: `./dump_events.sh [--out DIR] [--pitch daw|ratio] [--seconds N] [--loop] [--start-seq N]
[--start-row N] [--lookahead S] [--clock-step S] [--golden] [--canonical] [--song] file.cmod`
(`--song` writes `<name>.steps.json`), and `./check_daw_load.sh [--app] [--json] file.cmod...` (the DAW's
`parseSongBuffer`, `loadSongFile`, `serializeSong` and, with `--app`, the whole open-a-file path with a recording
song bank). Running `./run_fixtures.sh` twice, into two different directories, gives byte-identical trees.

## cells.json

`python3 -I tools/make_cells_inputs.py inputs.json` writes the strings; the answers are the DAW's own, from this script run in
the harness (vite-node, `-c vite.config.mjs`, with the DAW checkout at the commit in `cells.json` `daw`), then laid out one row
a line:

```ts
import fs from 'node:fs';
import { parseTrackerNoteSymbol, parseTrackerVolume, parseEffectCommand, normalizeInstrumentId } from '@another-synth/tracker-playback';
const [inp, out] = process.argv.slice(2).filter((a) => a !== '--');
const c = JSON.parse(fs.readFileSync(inp, 'utf8'));
const notes = c.notes.map((t) => { const r = parseTrackerNoteSymbol(t); return [t, r.isNoteOff ? 'off' : r.midi ?? null]; });
const instruments = c.instruments.map((t) => [t, normalizeInstrumentId(t) ?? null]);
const volumes = c.volumes.map((t) => [t, parseTrackerVolume(t) ?? null]);
const effects = c.effects.map((t) => {
  const r = parseEffectCommand(t);
  if (!r) return [t, null];
  if (r.type === 'macro') return [t, ['m', r.index, r.value]];
  if (r.type === 'speed') return [t, ['s', r.speed]];
  if (r.type === 'tempo') return [t, ['t', r.bpm]];
  const e = r.effect;
  return [t, e.extSubtype ? ['e', e.type, e.paramX, e.paramY, e.extSubtype] : ['e', e.type, e.paramX, e.paramY]];
});
fs.writeFileSync(out, JSON.stringify({ notes, instruments, volumes, effects }));
```

`CUBED_CELLS_JSON=<file>` points the test at a bigger corpus (the first run used 6611 strings, all agreeing).

## Not committed

* The user's real DAW songs (`~/Downloads`, `~/Downloads/mods`; env-gated tests only, `CUBED_DAW_CMODS`).
* The TypeScript harness (`dump_events.ts`, `check_daw_load.ts`, `lib/daw.ts`, the vite config and the
  `run_fixtures.sh`, `check_negative.sh`, `finalize_index.py` wrappers) and the DAW itself.
* Per-voice bank automation (gate, frequency and gain lists of the DAW's `PooledInstrument`): the streams here
  stop at the engine's handler calls.
