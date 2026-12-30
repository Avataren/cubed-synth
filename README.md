# cubed-synth

The Rust audio code shared by the another_synth web DAW and the wgpu-cube engine:
chip emulators, module players and a modular synth engine. It is plain Rust that
builds on stable, natively and for `wasm32-unknown-unknown`, so the same code can run
in a browser AudioWorklet and in a native audio callback.

| Crate | What it is |
|---|---|
| `cubed-sid` | MOS 6581/8580 SID chip (with measured 6581 revisions), a GoatTracker-style song player for the `ASID` song file, GoatTracker 1 and 2 `.sng` import (`goattracker`, another_synth's importer ported byte for byte) and a GTS5 `.sng` writer, `edit::SidDoc` (the song as data: JSON operations, GoatTracker's limits, undo), player controls for an editor (seek by place, loops, mute and solo, instrument audition, position and peaks, live edits), a register-stream chip player (`stream`), an instrument that plays one note on a chip of its own (`instrument`), and a PSID/RSID player (`psid`: a 6510 and a small C64 that run a C64 `.sid` tune's own code in step with the audio, ported from the DAW's runner) |
| `cubed-ahx` | AHX / HivelyTracker (`.ahx`, `.hvl`) parser and replayer, bit-exact against `hvl_replay.c`, with a band-limited "hifi" path. The writer (`write`: `.ahx` and `.hvl`, byte-identical to the DAW's on all 127 fixtures) and `edit::AhxDoc`, which edits a song as data with JSON operations, format limits and undo; the player takes live control (seek, loops, mute and solo, an audition voice, levels, a `AhxProbe`) and live edits |
| `cubed-opl` | Yamaha OPL2/OPL3 FM chip (a port of ymfm's OPL path), an Adlib Tracker II (`.a2m`) parser, writer and player (which takes live control: seek, loops, mute and solo, position, levels, live edits), `edit::A2mDoc` and `edit::OplInstrumentDoc` (a song and an instrument as data, with JSON operations and undo), `audition::OplAudition`, an OPL instrument played by hand, and `voice::Voice`, one voice of the chip by itself, for a synth that gives every note its own |
| `cubed-tracker` | Tracker modules: ProTracker MOD (Soundtracker, multi-channel), Scream Tracker 3 S3M (AdLib instruments on `cubed-opl`) and FastTracker 2 XM. An editable module model, the parsers, and a replayer ported from another_synth's TypeScript `tracker-playback` (checked against it command for command), with one voice per channel, 32-tap windowed-sinc interpolation, XM envelopes, fadeout and auto-vibrato, the Amiga output filter and stereo separation. The writers (`write_mod`, `write_s3m`, `write_xm`) and `edit::ModuleDoc`, which edits a module as data with JSON operations, format limits and undo. An `Observer` sees every row and command; a `Probe` shows the position, per-channel levels and scopes of a playing player, which also takes live control (stop and play, seek, loops, mute and solo, note preview) |
| `cubed-midi` | MIDI without a synth: messages, Standard MIDI Files read and written, a sequencer that hands out a file's events by the audio block, and the state of a General MIDI module's sixteen channels; depends on nothing |
| `cubed-tab` | Guitar tabs: Guitar Pro files (`.gp3`, `.gp4`, `.gp5`, `.gpx`, `.gp`) read into a score and its notes, a text form that says every note exactly and can be written by hand (`crates/tab/FORMAT.md`), and tabs as people draw them (`e\|--5h7--\|`) read and written. No audio; depends on `cubed-tracker`'s notes only |
| `cubed-dsp` | The synth engine: audio graph, oscillators (analog, wavetable), envelopes, LFOs, filters, chorus, delay, reverb, convolver, compressor, limiter, EQ, voices, automation and patch loading; a catalogue of its node types, patch documents that are edited as data, and live parameter edits |
| `cubed-simd` | The slice of `std::simd` the crates above use, on stable Rust |
| `cubed-mixer` | A game audio mixer: named buses with faders, mute/solo, inserts (built-in `effects` with live parameters, among them a ten-band parametric `eq`), sends and ducking; clip voices and sources (chip songs, streams, synth patches played by note events), 2D/3D placement with doppler, long fades, meters; nothing allocates while it runs. `native` adds a cpal output host and streams fed from another thread; `songs` plays AHX/HVL, A2M and SID songs, MOD/S3M/XM modules and the DAW's native synth songs (`.cmod`) as sources (a module can be steered and read while it plays); `wire` encodes its commands as bytes |
| `cubed-worklet` | `cubed-mixer` as a wasm module for a browser AudioWorklet (raw exports, no JS glue) and its processor, `js/cubed-worklet.js` |
| `cubed-rt-check` | Tests only: every render path checked for allocations with a counting allocator |

## Features

- `wasm` (every crate): the wasm-bindgen classes another_synth's worklets use. Off by
  default; native hosts and other wasm hosts don't need it.
- `nightly-simd` (`cubed-ahx`, `cubed-dsp`): use `std::simd` itself instead of the
  stable fallback in `cubed-simd` (nightly toolchain only). Both give the same results
  lane for lane.
- `native-host` (`cubed-dsp`, on by default): the native `AudioEngine`, the
  counterpart of the wasm one.

- `native` (`cubed-mixer`): `NativeHost`, the mixer on the default output device
  through cpal, and `stream`, a source a decoding thread feeds through a lock-free ring.
- `songs` (`cubed-mixer`; on by default in `cubed-worklet`): `songs::open_song`, the
  chip-music and module players as mixer sources.
- `adlib` (`cubed-tracker`, on by default): S3M AdLib instruments, on a `cubed-opl`
  chip.
- `edit` (`cubed-tracker`, `cubed-ahx`, `cubed-opl`, `cubed-sid`, on by default): `cubed_tracker::edit`,
  `cubed_ahx::edit`, `cubed_opl::edit` and `cubed_sid::edit`, the module, song and instrument edit layers
  (need `serde_json`; nothing in a player calls them, so a worklet drops them at link time).
- `native` (`cubed-tracker`, on by default): `cubed_tracker::native`, the DAW's native synth song, the `.cmod`
  (a ZIP with one `song.json`): `NativeSong`, a model that keeps what it reads (unknown keys at every level and each patch's
  JSON text survive a read and a write), the one reader and writer (`read_cmod`, `read_cmod_json`, `write_cmod`,
  `write_cmod_with(WriteMode::DawCanonical)`, `to_json`, `peek_cmod`) and `PatchInfo` (voices, release, glide, macros and
  effect tails of a patch, read without parsing its audio), the cell grammar (`parse_note`, `parse_instrument`, `parse_volume`,
  `parse_effect`: ports of the DAW's parsers, quirks included) and `NativeProgram`, the song as the steps a player walks
  (`build`, and `set_cell` for a live edit that rebuilds one track without allocating; `LiveCell` is a cell as the numbers
  a live edit carries), and `NativePlayer`, the sequencer: the DAW's playback engine for a native song (transport, `Bxx`
  `Dxx` `E6x` `EEx`, loops, seeks that prime speed, tempo and instruments, a wrap or an end) that owns no voice and
  renders nothing: it tells a `NativeObserver` what each track's voice is told to do (`NativeCommand`, with times in
  song seconds, equal to the DAW's to the last bit), a little ahead of the audio (`advance_to(frame)`), allocating
  nothing after `new`. Also what was recorded into a song: `Recording`, `AudioClip` and `SongAudio`, read and written with
  the sound beside the text, and `SongTimes`, which says when each place of a song is played. Needs `serde`, `serde_json`
  (`float_roundtrip`, `raw_value`; never `preserve_order`), `miniz_oxide` (raw DEFLATE; no `zip` crate) and `cubed-dsp`
  (`flac`).
- `native-edit` (`cubed-tracker`, off by default, the engine's): `cubed_tracker::native::edit::NativeDoc`, the native
  song's edit layer on the `NativeSong` model: the cell as seven numbers (`note instrument volume effect param effect2
  param2`, each column kept as the DAW's text so an `M.5` survives), `apply(json)` with the operations of the module
  family's `ModuleDoc` (cells, ranges, rows, clips, patterns, tracks, order list, header) plus the DAW's interpolation
  gesture (`toggle_interpolation`), instruments (130 slots, `PatchDoc` edits through `patch_op`, one undo step per
  `group`ed drag, a patch, and a file's unknown keys (`SharedExtras`), never copied by a snapshot or an undo step), undo and redo as an inverse-change log that puts
  every entry back where it was (an edit and its undo leave the file byte for byte as it was), recordings and their clips
  (`edit_audio` and its like, under "Recordings in the document" below), and `live_edits()`: the
  cells (`LiveCell`), parameters, macros and slot volumes a playing song takes without being built again. Needs
  `cubed-dsp` (`PatchDoc`, `ParamEdit`).

Every crate builds for `wasm32-unknown-unknown` with its default features and no JS
glue. There `cubed-dsp` seeds its random number generators from
`cubed_dsp::seed::set_seed`, which the host calls with entropy from its main thread
(the `wasm` feature uses the browser's crypto instead).

## Editing a synth: the catalogue, patch documents, live edits

A patch editor (the engine's Synth Studio) works on the DAW's patch JSON as data and
changes it while it plays. Four pieces in `cubed-dsp` and `cubed-mixer` do that; all
of it is plain Rust, native and `wasm32`.

**Catalogue** (`cubed_dsp::catalog`, `catalog_json()`). What an editor needs to know
about the node types the loader builds: the ports of each (numbers from `PortId`,
audio or control, which take modulation, which the engine wires itself), the parameters
(the serde keys of the patch's state structs, kind, range, default, unit, curve, the port
that modulates it), the eight effects, the modulation types and transforms. Tests check
it against the loader's node types, the state structs and the ports of built nodes;
`crates/dsp/tests/fixtures/catalog.json` is a copy that a test keeps equal
(`CUBED_UPDATE_CATALOG=1 cargo test -p cubed-dsp catalog` rewrites it).

**Patch documents** (`cubed_dsp::patch_edit::PatchDoc`). The patch JSON as a value:
`add_node(type) -> id` (with its default state and the wires the engine makes itself),
`remove_node`, `set_param(id, key, value)` (typed, clamped; returns the stored value and a
`ParamEdit` for the running synth), `connect(from, from_port, to, to_port, amount,
modulation, transform)` (an upsert; refuses unknown nodes and ports, loops, a control
signal into an audio input and the inputs the engine wires), `disconnect`, `set_amount`,
macro values and routes, `set_instrument_gain`, `set_oversampling`, `set_voice_count`, effects
(`add_node` of an effect type, `remove_node`, `move_effect`), `set_editor`, `validate`,
`to_json`; `apply(&Value)` runs the same operations from a JSON description (and
`query(&Value)` answers reads). A sampler's sample and a wavetable oscillator's table are
operations too, with an opt-in undo: "Samples and wavetables in patches", below. Two keys are
the editor's: `editor` at the top (positions, view; kept untouched through edits, saving and
loading) and `synthState.effectChain` (the effects in processing order as ids; a patch
without it has the DAW's fixed chain, `"10000"` to `"10007"`). A connection may carry
`fromPort` (a `PortId` number) naming the output it leaves by; one without it takes the
node's first output as before. The native loader also reads `macros` (routes as the DAW's
`connect_macro`: a route replaces the macro's earlier one to that input, an amount of 0
removes it) and `instrumentGain`.

**Macros that move effects.** `synthState.macros.effects` is a list of `{"macroIndex", "targetId", "param", "from", "to"}`:
a parameter of an effect is at `from` with the macro at 0 and at `to` (which may be the smaller) with it at 1, along the
parameter's own curve. `set_macro_effect` and `remove_macro_effect` write it, as operations
`{"op": "macro_effect", "macro": 2, "target": "10002", "key": "mix", "from": 0, "to": 0.45}` and `remove_macro_effect`, whose
result has the `edits` for a synth that plays: nothing is built again. The catalogue marks what can be moved (`"macro": true`:
what a lane moves smoothly, without the size of a room). A parameter belongs to one macro at most. Its own value stays in the
patch and counts again when the route is gone, and an edit by hand meanwhile changes only that. A lane on the parameter itself goes
before the macro while it lasts. The macro is read once a block, as it is for the whole instrument: a note or a cell that bends a
macro for its own voice moves an effect only in a patch of one voice. The parameter begins where its macro has it, and goes no
faster than a lane's while anything sounds. A patch without the key is read, written and played as before; an older version
leaves the key alone and plays the parameter's own value.

**Live edits.** `AudioEngine::edit_param(ParamEdit)` takes a change between blocks and never
allocates. The engine keeps a typed copy of each editable node's state and gives the changed
state to the node's update path, the one a patch takes at load. A small step of a number glides
over 8 blocks (a delay time over 32); a big step, and every parameter that is not a smooth number
(a waveform, an on/off, a filter type), ducks the output, applies the change while it is silent
and brings it back: about 8 ms. The instrument gain and the macros glide per sample over a block
(`process_with_frame_instrument`, `fill_macro_values`). `SynthSource` takes the edit as
`SourceEvent::Param(ParamEdit)` and plays through both. `ParamEdit` is `{ node: u128 (a UUID's
bits, or an effect's decimal id), param: u16 (the index in the catalogue), value: f32 }`; node 0
is the patch (parameter 0 the instrument gain, 1 to 4 the macros).

**Oversampling.** `synthState.oversampling` (1, 2 or 4; a patch without it has 1 and sounds as it always did) runs
the voices, nodes and wires and all, at that multiple of the device's rate, adds them up there and filters the sum
down once, before the effects (halfband FIRs, 100 dB; about 1 µs a block for the synth, however many voices it plays). It is for
FM, sync and hard-driven filters: what would fold back is there and is cut. Of the Studio's 22 starter patches from C3
to C7 the median of what folds goes from -34 dB under the sound to -62 dB at 2 and -74 dB at 4, for twice and four
times the cost of the voices; the brightest at the top of the keyboard need the 4. The notes come out
`AudioEngine::voice_latency_frames()` later (23 frames at 2, 26 at 4). A device at 88.2 kHz or more gives a patch that
asks for 2 what it wants without any, and one that asks for 4 needs 2 there; `AudioEngine::oversampling()` says what
runs. `PatchDoc::set_oversampling` changes it, which takes a new synth, like a structural change.

**Patches from strangers.** A patch that is damaged or means harm is refused or played: no panic, no hang, no
number that is none (`tests/strange_patches.rs`, which damages patches at random). A voice whose sound or pitch is no number, or absurd, is
silenced and starts afresh with the next block; a patch gets at most 64 voices, 64 effects and 16,384 nodes in all of its voices.

**An engine as a bank of tracker voices.** A host that plays one patch as the instrument of a tracker
song (the native song's voice bank) needs four things of the engine, all additive: the DAW's way of playing an
engine does not move by a bit. `AudioEngine::init_with_patch_voices(json, voices)` is `init_with_patch` with a
voice count of the host's choosing (macro routes and live state reach every voice); `AudioEngine::new_empty(rate,
voices, block)` is `new_with_block_size` without the default effect stack that loading a patch throws away (about
4 MB and 1.6 ms per engine, measured by `cargo run --release -p cubed-dsp --example native_cost`; `new_for_patch` is
the same for a host that must keep the bytes it got from `new_with_block_size` under a seed);
`enable_voice_taps()` (allocates, off the audio thread) makes every block leave `voice_peaks()` (the largest
`|left|` or `|right|` of each voice after its gain, before the effects) and, with `set_voice_capture(true)`,
`voice_capture(voice)` (its mono mix); and `AutomationFrame::enable_gain_lanes()` gives each voice a per-sample
gain (`gain_lane_mut(voice)`, in a frame built with the engine's block size) that `process_with_frame` mixes instead of the
block's scalar gain. Taps and lanes
change no output bit and allocate nothing per block (`tests/voice_bank.rs`, `tests/voice_bank_alloc.rs`).
`cubed_dsp::seed::with_deterministic(seed, || ..)` makes every random seed drawn on the thread inside it (the
reverbs' impulse responses, the velocity node's table) come from a splitmix64 stream of `seed`, so the same
patch built twice is the same sound (`tests/deterministic_build.rs`); node ids stay random.

A patch with one voice strikes anew with every note, also when the key before it is still down; its notes are tied only when it glides, or
when its `playing` says `mono` with `legato`.

**Structural changes** (a node or a connection added or removed, an effect moved) build a new
synth from the edited document where allocating is allowed, and swap it in:
`SynthSource::from_patch_with(json, rate, &SynthBuild { held, warm_blocks, one_shot })` starts
the notes the old synth holds and renders `warm_blocks` blocks of 128 frames so their envelopes
are as far along as the old ones (a bass that decayed a second ago must not attack again; the
effects are skipped for all but the last `EFFECT_TAIL_BLOCKS`, which makes a long warm-up about
twice as fast), `PrepareSource` puts it in a slot, and `swap_commands(old, PlaySource,
fade_frames)` gives the batch `PlaySource` (gain 0), `FadeVoice` and `Stop(old)`; 1,500 to 2,500
frames hide it. The crossfade is linear, so two voices playing one note in different phases thin
out for a moment. Natively build and warm up on a thread. In a worklet the render callback is the
only thread, so the swap is sliced (below).

**Swapping in a worklet without a stall.** Send `{type: 'swap', source, bytes, play, oldVoice,
fadeFrames, held: [[note, velocity], ...], warmBlocks, sliceBlocks}`: `bytes` is the edited
patch JSON, `play` the wire-encoded `PlaySource` of the voice that takes over (its voice id, the
slot `source`, bus, gain, pan: `wire::encode` it), `oldVoice` the voice to replace (a number), `held` the
notes the old synth holds and `warmBlocks` how long they have been held, in blocks of 128 frames
(10 s is 3,750; the page can cap it where the patch has settled). The worklet builds the synth at
once (one build, a few milliseconds, in the message handler) and answers `{type: 'swap', phase:
'started'}` (or `'failed'` with `error`, e.g. the old voice is not playing). Then, each render
quantum, before rendering it, it warms the new synth `sliceBlocks` blocks (default 4, at most 32)
while the old voice plays on; the new synth renders faster than real time, so it catches up with
the clock in about `warmBlocks / (sliceBlocks - 1)` quanta (4 blocks a quantum: 10 s of notes in
3.3 s). Heavy patches want a small slice: there is no clock in a worklet to measure the load.
When it has caught up it takes over, in one batch at a block boundary (`swap_commands`), and the
page gets `{type: 'swap', phase: 'done', old, new, frame}`. In the meantime the page keeps
sending notes and edits for the old voice as usual: the worklet copies them to the warming
synth at the moment they would sound there, and after the swap commands that name the old id
(events, `Stop`, gain, ...) are rewritten to reach the new voice, so the page may keep using
the old id or switch to `new`. A newer `'swap'` replaces a pending one; `Stop` of the old voice,
or the old voice ending, gives it up (`{phase: 'cancelled'}` if the voice ended). Natively the
same pieces are `SynthSource::from_patch_with` and `swap_commands`.

**Wire and worklet.** New: command tag 29, `SOURCE_PARAM` (voice `u64`, node `u128`, param `u16`,
value `f32`, little endian); tag 24 (`SOURCE_EVENT`, notes) is unchanged, so older senders keep
working. `cw_held_buffer(count)` gives room for held notes (a note number and a velocity, two
floats each) and `cw_prepare_synth_held(source, one_shot, warm_blocks, held_count)` builds the
synth with them (`cw_prepare_synth` is unchanged). The processor's `'synth'` message takes
`held: [[note, velocity], ...]` and `warmBlocks` (at most 32 are used). Parameter edits and the
native swap's `PlaySource`, `FadeVoice` and `Stop` are ordinary `'commands'`. For the sliced swap:
`cw_swap_play_buffer`, `cw_swap_begin(source, one_shot, old_voice: f64, fade_frames, warm_blocks,
slice_blocks, held_count)`, `cw_warm_step(frames)` (call it ahead of `cw_process` each quantum:
0 idle, 1 warming, 2 took over, 3 given up), `cw_swap_old`, `cw_swap_new`, `cw_swap_pending`.

## The synth's nodes

Beside the DAW's own nodes (`oscillator`, `wavetable_oscillator`, `sampler`, `noise`, `filter`, `envelope`, `lfo`, `mixer`,
`arpeggiator_generator` and the four every voice has) and its eight effects there are **modules**: nodes that are written against
one small interface, `cubed_dsp::modules`. Each file there begins with how its node works and where the method comes from.
The DAW does not know them: a patch that uses one plays in this engine, native and wasm.

| voice node | what it is |
|---|---|
| `va_oscillator` | an analogue synthesizer's oscillator: saw, pulse, triangle and sub from one phase, hard sync, FM through zero, unison up to 8, drift |
| `fm6` | six operators, 32 algorithms: the DX7's way of FM, without its aliasing, with its LFO for vibrato and tremolo and its pitch envelope; a DX7's voice is taken over number by number |
| `phase_distortion` | the Casio CZ's way: a cosine read at a bent speed in two lines, eight waves, ring modulation and noise between them, envelopes of eight steps for pitch, brightness and level, all in the numbers of the instrument's panel; cleaner than the chip, or with its grain |
| `sid` | the sound chip of the Commodore 64 (6581 in five makes, 8580), a whole one for every note, and an instrument as that computer's players had them: tables that change the waveform, the note, the pulse width and the filter once a frame, 50 times a second (see "SID") |
| `tines` | electric pianos: a tine or a reed under a hammer, read by a pickup, so that a hard stroke barks and the bark dies first |
| `fm4` | four operators with eight waves, eight algorithms: the TX81Z's way of FM, at the rate of its chip, with fine and fixed ratios, envelopes with a floor (the shift) and a reverb rate, its LFO, and if asked the coarse counting of the chip and its converter; a voice of it is taken over number by number. Several of them share a keyboard: each has a range of keys, a pan and a turn |
| `opl` | a voice of the FM chip on an AdLib or a Sound Blaster (OPL2, OPL3): two or four operators, two voices side by side or one of its five drums, as the chip counts, in the numbers of its registers; with a player's table of notes, vibrato and velocity (see "AdLib") |
| `harmonic` | a tonewheel organ with drawbars, click and percussion, the ranks of a pipe organ, or 64 partials that are shaped as a whole |
| `spectral_pad` | sections, choirs, organs and glass, drawn as a spectrum with every partial as wide as a crowd plays it; two can be morphed |
| `string` | a string that is plucked, struck by a hammer or driven by a sound, one to four of them with their coupling or with a player each, on a guitar's body or a violin's; also a comb |
| `plucked` | plucked and hammered strings by their partials: finger, pick, hammer or the wind; one to four strings on a bridge that gives way, so that a note falls fast at first, its highs above all, and rings on slowly; low strings that are wound and duller; guitar, lute, banjo, shamisen, gourd, plank, cone or harp as the body, large or too small for the lows; a curved bridge that the string grazes, as a sitar's and a tanpura's |
| `modal` | bars, bells, bowls, drums, plates, blocks: 22 bodies in 7 materials, hit by a mallet or by whatever comes in |
| `coupled` | two bodies that ring together and give each other their energy, both ways: a bar over its tube, a tongue on a box, a bowl, a glass, a steel pan's shell, a steel drum that opens after the stroke, a gong; struck, plucked, or rubbed by a bow, a wet finger, a stick or a hinge for as long as the key is held |
| `blown_bowed` | reeds, brass, flutes and bowed strings as the physics of the instrument; "Violin" is a bow on a body of wood |
| `reed` | a reed on a tube, or free in its frame: oboes, clarinets, saxophones, bagpipes, accordions and mouth organs by what a maker and a player decide; notes in legato pass into one another |
| `flute` | a jet of air over an edge and the air in a pipe behind it: flute, recorder, pan pipes, bottle, shakuhachi, ocarina; the rush of air before the tone, the octave a note begins with, overblowing, a vibrato from the belly |
| `section` | up to sixteen bowed strings on one note, each with its own tuning, vibrato and bow arm, at four desks with a body each; in unison or in octaves |
| `ensemble` | a crowd of up to twenty-four bowed strings, drawn as an ear has it: every partial a crowd of lines, bodies from the violin to the double bass and walls that stay where they are while the pitch moves, bows that scrape as they catch the string; cheaper than `section` |
| `bowed` | bowed strings by the physics of the bow, alone or up to sixteen on one note: rosin that softens as it warms, so that a note begins with its scrape and its slips; bow force, place, speed and turns; a violin, viola, cello or bass, or whichever the note asks for, each with its bridge and its wood, and the first echoes of the walls around them |
| `brass` | lips on a mouthpiece, a tube as long as the note and a bell: trumpet to tuba, alphorn and didgeridoo, one to four players; slurs over the partials, an accent that settles, growl, flutter, and mutes that open and shut |
| `piano` | a piano by its partials: strings in twos and threes that share a bridge, a felt hammer, a soundboard, dampers; or the quills and choirs of a harpsichord |
| `fretted` | an electric guitar or a bass: a string that swings in two directions over frets or bare wood and hits them, a finger, a plectrum or a thumb, a palm, hammer-ons and slides, harmonics under a finger that rests firmly or lightly on the string, one or two magnetic pickups, a drive for each note alone (a chord keeps its notes), and an amplifier that feeds it back; a note can fall fast at first and slowly behind it, deeper the harder it is played |
| `percussion` | drums: skin, plate, noise and click, each with its envelope, one stroke never like the last |
| `drum` | a drum with skins, as physics: two heads with air between them or one over a kettle, struck by a stick, a beater or a brush; snare wires that the head throws off; slap and click |
| `tr808` | the sixteen sounds of the Roland TR-808 as its circuits, in volts, ohms and farads: resonators that a pulse strikes, noise and six square waves through transistors that chop them; tone, decay, snappy and tuning as on the machine, the accent as the height of the pulse, and a bass drum that plays in tune |
| `metal` | hi-hats, rides, crashes, a china, cowbells, triangles, jingles and small bells: hundreds of modes that each ring for themselves, struck from the bell to the edge |
| `hand_drum` | a skin under a hand: conga, bongo, surdo, timbale, with the place, the hardness, the slap and the palm that stays on it |
| `shaker` | many small blows on one hollow thing: beads in a gourd, a stick over a comb, hands that clap |
| `engine` | combustion engines by cylinders, layout, pipes and muffler, driven by speed and load; the edge of the strokes is what an engine has over 1 kHz, and the clean quality of a new node leaves out the hiss the old one has there; the starter motor is a switch, off in a new node |
| `nature` | a fire, rain, thunder, wind, the sea, a brook: beds whose bands swell each by itself, and snaps, drops, strikes and bubbles out of them |
| `blast` | gunshots, explosions, near and far |
| `particles` | many small sounds: gravel, bubbles, debris, sparks |
| `rotor` | motors, turbines, propellers, helicopters, jets, a sword's swing |
| `zdf_filter` | a clean filter, a ladder and a comb that stay in tune at any resonance and take a cutoff that moves at audio rate |
| `dco_voice` | one whole voice of a Juno-106 by its own sliders, 0 to 127: saw, pulse, sub and noise from a steady oscillator, the high-pass switch, a four-pole filter that sings, one envelope, one LFO for all voices |
| `throat` | the voice of a person, a beast or a bird: folds or a syrinx under pressure, a tube of any length with tongue, jaw, lips and nose, and what is done with it: a howl, a bark, a roar, a whinny, a caw, a bird's song, a croak, a snore, a laugh, a scream, babble that says nothing; it gets rough by chance, which is hoarse, or in step, which is large, over a chest that carries what the lips keep back, and the edge of its folds keeps a large one from being dull; a loud one is turned down as a whole, where the old way cut off every stroke; another sound can go through its mouth |
| `singers` | one voice, a few or a choir of twelve: men and women with cords, breath and a throat of their own, who sing ee, eh, ah, oh, oo or hum |
| `formant` | vowels, and the bodies of violins, guitars, horns: resonances that stay where they are while the note moves |
| `shaper` | clipping, folding and an octave rectifier for one voice, oversampled |
| `polymod` | a whole voice of an analog polyphonic: two oscillators with sync, a filter of four poles in two makes, two envelopes, and oscillator B and the filter's envelope at audio rate onto the pitch of A, its pulse width and the filter (poly mod), without their aliasing; up to five of them on a key (unison or a chord), each a little out of the others' step |
| `ring_mod` | one sound times another |
| `stages` | an envelope with up to eight corners that may loop, or a row of steps, at a rate of its own or as notes of the song |
| `acid` | the one voice of a TB-303: a saw or its hollow square, a ladder of diodes solved as a whole, an envelope that only falls, accents that pile up in a capacitor, slides, and a pattern of sixteen steps while a key is held, at the song's tempo or its own |
| `arpeggiator` | plays the notes of a chord one after the other from the one key a voice has: seventeen chords or up to eight steps of one's own with rests, over up to four octaves, up, down, both, at random or as written; note length, swing and accents, at the song's tempo unless it is told not to. Adding it wires it: its pitch moves the voice's, its gate strikes the envelopes. (`arpeggiator_generator` is an older node with one fixed pattern and no settings) |
| `performance` | what a player adds: a vibrato that waits and is never quite even, a value of the note's own, the key, slow drift |
| `audio_input` | what the host hands the engine to be heard: the computer's input or a song's recordings, in stereo, or one side of it, or both as one. A patch with it has one voice, which is held open while there is something to hear; without anything it is silent (see "The computer's input", and "Recordings" under the native synth tracker) |
| `combine` | arithmetic for signals: two made one, curves, thresholds, steps on a scale, sample and hold, slew |

| effect | what it is |
|---|---|
| `space` | rooms, chambers, plates, halls and larger, with modulated lines, shimmer and freeze |
| `motion` | chorus, string ensemble, dimension, flanger, phaser; the dry sound is not touched |
| `bbd_chorus` | the chorus of a Juno-106 from its circuit diagram: I, II, both; its hiss is a knob, at nothing |
| `tape_delay` | an echo on tape, with its wow, its saturation and its pitch as the time changes, or a digital one |
| `rotary` | a rotary speaker: horn and drum at their own speeds, amplifier, microphones |
| `sympathetic` | up to sixteen free strings that ring with what is played, tuned to a chord, a scale, a guitar's open strings or a sitar's taraf, with a buzz if one likes |
| `amp` | a guitar or bass amplifier and its cabinet, for a whole instrument |
| `equalizer` | four bands and two cuts with the curves of analogue circuits at every sample rate |
| `stereo_width` | width by mid and side, the bass in the middle |

`PatchDoc::add_node` takes their names, `catalog_json()` lists their ports and parameters as it does for the others, and live edits
reach them in the same way (a macro reaches an effect by `macros.effects`: "Patch documents", above). An input named after a parameter (`ParamMod1` and up; the catalogue has the label) moves it at audio
rate. `cargo run --release -p cubed-dsp --example module_cost` prints what each takes of a core.

**Old patches sound as they did, to the last bit.** Where one of the older nodes could be better, the better way is a parameter: a
patch without it gets what it always had, a node that `PatchDoc` or an editor adds starts with the new one (the catalogue's `fresh`
beside `default`).

| node | parameter | what the new value does |
|---|---|---|
| `oscillator`, `wavetable_oscillator` | `quality` Clean | tables with the harmonics a note has room for: a saw's aliasing 80 dB down and more, where it was 37 to 58; `unison_width` is how wide its unison is |
| `sampler` | `quality` Sinc | a band-limited reader: no images when played low, no aliasing when played high; `loopMode` AttackLoop plays the start once and then loops |
| `noise` | `quality` Clean | true pink and brown, wide, another for each voice; a cutoff that is where it says |
| `filter` | `response` Exact | cutoff modulation in octaves, key tracking that follows the note, gains that are what they say, in tune at any sample rate; for the ladder also `drive` and `oversampling` |
| `envelope` | `shape` Exponential, `retrigger` Level | a capacitor's curves; a new note starts from the level the last one is at |
| `glide` | `mode` FixedTime, FixedRate | the time is that of the whole glide, or of an octave |
| `global_velocity` | `response` Natural | the velocity to the power of `sensitivity`: 0 ignores it, 1 is the velocity, 2 its square |
| `chorus` | `mode` Clean | the dry sound is not touched, the wet one keeps its highs, for an eighth of the cost |
| `compressor` | `mode` Smooth | a soft knee, honest attack and release times, no distortion of bass notes |
| `limiter` | `mode` True peak | nothing passes the ceiling, between the samples neither |
| `freeverb`, `saturation`, `bitcrusher` | `rate_free`, `oversampling`, `quantizer` | the same decay at every sample rate; harmonics that do not fold back; silence that stays silent |

**Slap bass on `fretted`.** Set `action` low enough for the string to hit the frets. Keep `clatter` small but above zero
so the contact stays soft and the sustained note stays in tune. Raise `impact` to catch fast strokes and use `rasp` and
`rasp_time` to shape the crack of the winding. The two General MIDI basses use `impact` of 0.055 for a thumb stroke
(`strike` 0.75) and 0.016 for a finger pop (`strike` 0). At zero, `impact` leaves the original contact unchanged.

With `frets` on "Each, once a stroke" all twenty frets are under the string, as high as on a measured bass, and count for
one round of hits after a stroke. With `impact` 1 that is a crack over the whole neck, and the note starts in tune: the
frets do not go on shortening the string. Set `top` to 1 with it, or what the hits put in above 5 kHz rings too long, and
the height with `action` (0.11 for a thumb, 0.09 for a pop). The hits bring much more treble than the few places do, so
the tone after it wants another setting.

### Keeping time with the song

What has a speed of its own can take the song's in its place. The parameter is called `tempo_sync` wherever there is one, and `division` is
the length as a note: `cubed_dsp::beat::NOTE_VALUES`, one list in one order for all of them, from 8 bars of four quarters to a thirty-second,
plain, dotted and as a triplet. Entries are only added at its end.

| node | with `tempo_sync` |
|---|---|
| `stages`, its row of steps | a step lasts a `division` (a sixteenth), in the place of `rate`. With `restart` the row begins with the key; without, it stands on the song's beat: the first step is where the song begins, and all voices are at the same one |
| `sid`, its frames | `beat_frames` frames are a beat (24, which at 125 BPM is a European C64's speed), in the place of `frames` a second: from the key on. Off in a new one: a C64 goes by its screen |
| `acid`, its pattern | the song's tempo in the place of `tempo`, for steps of a sixteenth or a triplet: from the key on, or on the song's beat, the pattern as it would be had it begun with the song |
| `opl`, its table | `beat_steps` steps a beat (24) in the place of `step_rate` a second, counted from the key. Off in a new one: the players of the time went by a clock |
| `lfo` | a cycle lasts a `division` (a bar), in the place of `frequency`, and what modulates the frequency does nothing. The start modes keep their meaning: one that begins with the key does so, one that keeps going stands on the song's beat, so that all voices and a seek agree. Off in a new one too: an LFO is as often a vibrato |
| `delay`, `tape_delay` | an echo comes a `division` later (a dotted eighth), in the place of the time in milliseconds; `right_time` and `ping_pong` do what they did. What is longer than the two seconds of the line is halved until it fits. A new tempo is gone to as a new time is: the tape's motor glides there in about a second, a digital echo and the older delay fade over in some hundredths of one |
| `arpeggiator` | on by itself: a note of the arpeggio lasts a `division` (a sixteenth), in the place of `rate`; `restart` as in `stages` |

A stored patch that says nothing of it sounds as it did; a node that `PatchDoc` or an editor adds starts with it on, where that is what one
expects of it (the catalogue's `fresh`).

A step is found from the beat each time it is asked for and nothing is added up, so it is within a frame of where it belongs after ten minutes, at any
block size and sample rate. A tempo that changes inside a step counts from that frame on, for what is left of the step. On the song's beat a loop, a jump
or a seek takes the steps along; a key that comes up to a quarter of a step early is taken for the next step, and one that comes later plays the rest
of the step that is on. While no song runs the steps begin with the key.

**Where the beat comes from.** A `cubed_dsp::Beat` says it for a block: beats (quarters) a minute as they are heard, how many of them lie between
the start of the song and the block's first frame, whether the song runs, and one turn inside the block, where the tempo changes or the song goes elsewhere.

- *An engine alone*: `AutomationFrame::set_beat(Beat)` before a block, `setBeat(bpm, place, runs, sampleRate)` in the DAW's bindings. It holds until
  it is said again: the place goes on by itself. An engine that is told nothing is at 120.
- *The mixer* does it for all that is in it: the song that plays (of several, the one started last) says where it is with `Source::beat`, and
  every other source and every insert on a bus is told (`Source::follow`, `Insert::beat`). A native song and a MIDI file give their beat, with the
  tempo changes inside them and the tempo that a person set on top; a module (MOD, XM, S3M) gives its tempo and no place.
- *`Command::SetTempo(bpm)`* (wire tag 37, a `f32`) is the tempo while there is no song. A song that is there but stopped gives its own.
- `Mixer::beat()` is the beat over the block that comes next, for a synth that is built to take over in a song: `SynthSource::from_patch_on(json, rate,
  &build, Some(&beat))` warms it up in time. The worklet does so by itself. `cw_beat()` points to seven numbers for the quantum that was rendered last
  (`Beat::to_words`: beats a minute, place, whether it runs, the frame of a turn and the same three from there on), or is 0 if no song gives a beat.
- A song made ahead by a worker brings its beat along with its chunks.

A patch whose notes follow the tempo is never played from memory (`PatchDoc::notes_follow_tempo`): the recording would be of another one.

## Game sounds

`cubed_dsp::game_sounds` has 110 finished patches for a game: vehicles, weapons, struck things by material,
footsteps, weather, creatures (beasts, birds, monsters, a crowd), signals, interface sounds and magic (spells of fire, ice, storm, light and dark, shields, items). `GAME_SOUNDS` lists them and `find(name)` looks one up; a
`GameSound` holds the patch as JSON (no samples), the note to play, what its macros do, and whether it is held or a
one-shot. It is a table in the program and nothing else: nothing runs until a synth is built from a patch.

The velocity is how hard a thing is struck: a soft hit is quieter and duller. A one-shot ends by itself, however short
its note, and its voice is free after `seconds` at the latest. A held sound goes on without a loop until its note is
let go (`machine_gun` fires for as long; `plasma_cannon` and `arcane_charge` charge, and fire when they are let go). The macros go from 0 to
1 and may be set once a frame: the engine smooths them. No two hits are alike, but for the signals and the interface
sounds. A held sound takes one voice (the cannon two); most hits take four, so that they may overlap.

```rust
use cubed_dsp::{game_sounds, live::ParamEdit};
use cubed_mixer::{Command, SourceEvent, SynthSource};

let sound = game_sounds::find("v8_muscle").unwrap();
// Off the audio thread; then PrepareSource and PlaySource, as any source.
let source = SynthSource::from_patch(sound.patch, sample_rate)?;
// The voice's events: a note, and macro 0 ("Revs") as the car speeds up.
let start = SourceEvent::NoteOn { note: sound.note, velocity: 1.0, duration: 0 };
let revs = SourceEvent::Param(ParamEdit::macro_value(0, 0.8));
mixer.apply(Command::SourceEvent { voice, event: start });
mixer.apply(Command::SourceEvent { voice, event: revs });
```

Without the mixer it is a patch as any other: `AudioEngine::init_with_patch(sound.patch)`, a frame with the voice's
gate, pitch and velocity, `set_macro_value`, and `process_with_frame_instrument` for each block
(`examples/game_sounds/player.rs` does it).

| Sound | Macros | Plays | % of a core |
|---|---|---|---|
| `v8_muscle` | Revs, Load, Muffling, Overrun pops | held | 0.4 |
| `motorbike_vtwin` | Revs, Load, Muffling, Overrun pops | held | 0.4 |
| `diesel_truck` | Revs, Load, Muffling, Turbo whistle | held | 0.6 |
| `electric_car` | Speed, Load, Tyres and wind | held | 0.6 |
| `chainsaw` | Revs, Bite, Chips | held | 0.6 |
| `propeller_plane` | Revs, Load, Distance | held | 0.7 |
| `helicopter` | Rotor speed, Blade slap, Distance | held | 0.6 |
| `jet_turbine` | Throttle, Afterburner, Front to rear, Distance | held | 0.6 |
| `rocket` | Thrust, Crackle, Distance | held | 0.8 |
| `explosion` | Distance, Size, Debris | one-shot | 1.0 |
| `artillery` | Intensity, Distance | held | 0.8 |
| `gunshot` | Distance, Calibre | one-shot | 0.8 |
| `machine_gun` | Rate of fire, Distance | held | **1.3** |
| `laser` | Pitch, Length, Grit | one-shot | 0.9 |
| `plasma_cannon` | Charge pitch, Instability | held | **1.5** |
| `sword_swing` | Whistle, Weight | one-shot | 0.4 |
| `sword_clash` | Weight, Scrape, Ring | one-shot | 1.0 |
| `impact_wood` | Size, Splinter, Hollow | one-shot | 0.6 |
| `impact_metal` | Size, Damping, Rattle | one-shot | 0.6 |
| `impact_stone` | Size, Crumble | one-shot | 0.6 |
| `impact_ceramic` | Size, Break | one-shot | 0.6 |
| `impact_plastic` | Size, Hollow, Rattle | one-shot | 0.6 |
| `glass_break` | Size, Shards | one-shot | 0.7 |
| `body_thud` | Weight, Armour | one-shot | 0.5 |
| `footstep_gravel` | Weight, Scuff | one-shot | 0.6 |
| `footstep_wood` | Weight, Hollow | one-shot | 0.6 |
| `footstep_stone` | Weight, Heel, Wet | one-shot | 1.0 |
| `footstep_snow` | Weight, Frost | one-shot | 0.6 |
| `footstep_water` | Depth, Splash | one-shot | 0.4 |
| `campfire` | Size, Crackle, Wet wood | held | 0.4 |
| `rain` | Intensity, Tin roof, Drops nearby | held | 0.5 |
| `thunder` | Distance, Length | one-shot | 0.8 |
| `wind` | Strength, Howl, Gusts | held | 0.4 |
| `sea` | Swell, Distance | held | 0.5 |
| `brook` | Flow, Size | held | 0.5 |
| `wolf_howl` | Size, Mournful to eager, Distance | one-shot | 0.5 |
| `dog_bark` | Size, Anger | one-shot | 0.1 |
| `lion_roar` | Size, Rage, Distance | one-shot | 0.4 |
| `bear_growl` | Size, Rage | held | 0.4 |
| `horse_neigh` | Size, Fear | one-shot | 0.4 |
| `frog_croak` | Size, Wetness | one-shot | 0.1 |
| `snake_hiss` | Size, Anger | held | 0.4 |
| `rat_squeak` | Size, Fear | one-shot | 0.3 |
| `whale_song` | Size, Sorrow to joy, Distance | one-shot | 0.9 |
| `crow_caw` | Size, Hoarseness, Distance | one-shot | 0.4 |
| `songbird` | Size, Calm to lively, Distance | held | 0.4 |
| `owl_hoot` | Size, Tremble, Distance | one-shot | 0.4 |
| `seagulls` | Size, Quarrel, Distance | held | 0.8 |
| `ogre_grunt` | Size, Effort, Pain | one-shot | 0.3 |
| `goblin_chatter` | Size, Mood, Malice | held | 0.4 |
| `zombie_moan` | Size, Rot, Hunger | one-shot | 0.5 |
| `dragon_roar` | Size, Rage, Fire | one-shot | 0.7 |
| `giant_asleep` | Size, Depth of sleep | held | 0.4 |
| `crowd_murmur` | Calm to uproar, Distance | held | **1.5** |
| `creature_baby` | Sad to happy, Size | one-shot | 0.4 |
| `siren` | Speed, Distance | held | 0.7 |
| `sonar` | Range of the echo, Echo | one-shot | 0.8 |
| `car_horn` | Muffling | held | 0.6 |
| `ship_horn` | Distance | held | 0.9 |
| `coin` | Pitch, Sparkle | one-shot | 0.5 |
| `menu_click` | Pitch | one-shot | 0.3 |
| `menu_confirm` | Pitch | one-shot | 0.7 |
| `power_up` | Pitch, Sparkle | one-shot | **1.4** |
| `fail` | Pitch | one-shot | 0.5 |
| `force_field` | Strain, Pitch | held | 0.9 |
| `portal` | Opening, Instability | held | **1.5** |
| `magic_spell` | Power, Dark to light | one-shot | **1.7** |
| `electric_arc` | Power, Flicker | held | 0.6 |
| `fireball` | Size, Crackle, ,  | one-shot | **1.3** |
| `fire_burst` | Size, Embers, ,  | one-shot | **1.4** |
| `fire_breath` | Power, Dragon, Crackle | held | **1.4** |
| `ice_spear` | Size, Crackle, ,  | one-shot | **1.5** |
| `frost_nova` | Size, Crackle, ,  | one-shot | **1.4** |
| `ice_shatter` | Size, Bits, ,  | one-shot | 0.8 |
| `lightning_strike` | Power, Sparks, ,  | one-shot | **1.6** |
| `chain_lightning` | Jumps, Power, ,  | one-shot | **1.2** |
| `wind_blast` | Force, Leaves, ,  | one-shot | **1.4** |
| `stone_spikes` | Size, Rubble, ,  | one-shot | **1.4** |
| `water_surge` | Size, Spray, ,  | one-shot | **1.4** |
| `poison_cloud` | Bubbling, Acid, Sickness | held | **1.4** |
| `vines` | Thickness, Leaves, ,  | one-shot | **1.5** |
| `arcane_missile` | Power, Flight time, Fizz | one-shot | **1.3** |
| `magic_beam` | Power, Churn, Sparks | held | **1.6** |
| `arcane_charge` | Power, Tension, Sparkle | held | **1.5** |
| `teleport` | Size, Sparkle, Length | one-shot | **1.5** |
| `levitate` | Height, Weight, Wobble | held | **1.5** |
| `slow_time` | Duration, Depth, Clock | one-shot | **1.3** |
| `dispel` | Size, Dust, ,  | one-shot | **1.5** |
| `spell_fizzle` | Pitch, Sputter, Sparks | one-shot | **1.5** |
| `heal` | Power, Sparkle, ,  | one-shot | **1.5** |
| `holy_smite` | Power, Radiance, Distance | one-shot | **1.6** |
| `blessing` | Power, Bells, ,  | one-shot | **1.4** |
| `resurrection` | Power, Sparkle, Heartbeat | one-shot | **1.5** |
| `shield_raise` | Power, Size, Ring | one-shot | **1.2** |
| `shield_hit` | Wear, Size, ,  | one-shot | **1.2** |
| `shield_break` | Shards, Size, ,  | one-shot | **1.5** |
| `curse` | Depth, Whispers, ,  | one-shot | **1.8** |
| `shadow_bolt` | Power, Gather, ,  | one-shot | **1.5** |
| `life_drain` | Heartbeat, Thirst, Moan | held | **1.8** |
| `summon_demon` | Size, Rage, Rift | one-shot | **1.5** |
| `ghost_wail` | Pitch, Torment, ,  | one-shot | **1.5** |
| `raise_dead` | Bones, Size, Breath | one-shot | **1.5** |
| `dark_ritual` | Voices, Whispers, Scrapes | held | **1.7** |
| `enchant` | Power, Burn, Weight | one-shot | **1.4** |
| `rune_activate` | Power, Size, Glow | one-shot | **1.4** |
| `magic_pickup` | Rarity, Pitch, ,  | one-shot | **1.3** |
| `potion` | Strength, Foul to good, Bottle size | one-shot | **1.4** |
| `level_up` | Grandeur, Light, ,  | one-shot | **1.4** |
| `secret_found` | Wonder, Pitch, ,  | one-shot | **1.4** |
| `wand_flick` | Power, Embers to glass, ,  | one-shot | **1.1** |

The last column is one voice at 48 kHz while it sounds, its macros at 0.7, on a busy desktop machine; bold is over 1 %.
At full strength a sound peaks under 0.95, but for a rare pile-up of chance in one hit out of some hundreds: leave
some room on the bus.

The patches are written by an example, which also plays them. Change them there; a test compares
(`cargo test --release -p cubed-dsp --test game_sounds`):

```sh
cargo run --release -p cubed-dsp --example game_sounds -- patches         # crates/dsp/game_sounds/*.json
cargo run --release -p cubed-dsp --example game_sounds -- listen <folder> # a WAV of each, as a game plays it
cargo run --release -p cubed-dsp --example game_sounds -- cost
```

## Samples and wavetables in patches

A sampler node plays a sample and a wavetable oscillator plays a table of frames; both live in the
patch's `audioAssets`, in the DAW's own encoding, so the DAW reads a patch back. `PatchDoc` edits them
(`cubed_dsp::patch_edit`, with `wav` and `wavetable_edit` for the decoding and the DAW's wavetable
generation). Everything is `apply(op)` (a change) or `query(question)` (a read: `apply` refuses one
by name, because a host would take it for a change and rebuild the synth).

**Encoding.** `audioAssets["sample_<node id>"]` is `{id, type: "sample", base64Data, sampleRate,
channels, rootNote, fileName?, duration}`: `base64Data` is the base64 text of a **16-bit PCM WAV**
(the DAW's `float32ArrayToWav`: `round(x * 32768)`, clamped; a 16-bit file goes through unchanged;
a 24-bit or float source is rounded to it). The node's state (`synthState.samplers[id]`) keeps
`sampleLength` (frames), `sampleRate`, `channels`, `fileName`. `audioAssets["wavetable_<node id>"]`
is `{id, type: "wavetable", base64Data, sampleRate: 44100, channels: 1, fileName?, duration}`,
`base64Data` a **mono 32-bit float WAV**, 44-byte header, `frames * 2048` samples (the DAW's
`encodeWavFile`; its engine cuts the file into frames of 2048, `import_wavetable(node, bytes, 2048)`),
at most 256 frames. The oscillator's `wave_index` (0 to 1, an ordinary parameter, live) morphs along
the frames. A wavetable node without the asset plays the built-in table: sine, triangle, saw and
square as four frames; editing a frame of it makes the asset from those four. The frames are the
whole truth (the DAW's editor does not keep its keyframes either): a frame is edited as samples or as
harmonics (`wavetable_harmonics` reads a frame's harmonics back, so the editor needs no recipe). The
native loader now imports `wavetable_*` assets (it skipped them), and applies a sampler's state
again after its sample so the root note holds (the sample's own data had lost it).

**Sampler operations** (`apply`; `node` is the sampler's id):

- `load_sample`: `data` (base64 of a WAV file, 8/16/24/32-bit PCM or float, mono or stereo; or of
  raw PCM when `format` is `i16`/`u8`/`i24`/`i32`/`f32` or `rate` is given) or `samples` (numbers,
  interleaved, with `rate`, `channels`); `mix` (to mono), `normalize` (`true` or a peak above 0 up
  to 1), `root_note` (0 to 127; else the node's), `name`, `peaks` (buckets of a waveform to answer
  with). At most 16 Mi numbers; more than 2 channels needs `mix`. The loop points go back to the
  whole sample. Answers `{asset, frames, rate, channels, duration, peak, root_note, name, bytes,
  mixed, peaks?}`.
- `clear_sample` (`{cleared}`): the node plays its built-in tone again.
- `set_sample`: `root_note`, `loop_mode` (`off`/`loop`/`pingpong`/`attackloop`, the start
  of the sample and then its loop), `loop_start`, `loop_end` (0 to 1 of
  the sample, or frames with `unit: "frames"`; moving the start past the end pushes the end on and the
  end stays 0.0005 after the start, as the DAW's sliders do), `gain` (0 to 1.5), `octave`,
  `semitones`, `cents`, `trigger` (`free`/`gate`/`oneshot`), `active`. All are checked before any
  is set. Answers `{state, edits}`: `edits` has a `{node, param, value}` (a `ParamEdit`) for each
  thing that changed, which a host can send to a playing synth instead of rebuilding it (the
  same fields are ordinary parameters for `set_param`).

Sampler loop points are now **fractions** of the sample's length in the node, as the patch, the
catalogue and the DAW's panel say (the node read them as frame numbers, so a looping sampler with
the default loop end of 1 looped one frame).

**Wavetable operations** (`node` is the oscillator's id; an answer is `{asset, frames, size: 2048,
bytes, peak}` unless it says otherwise):

- `set_wavetable`: `frames` (lists of numbers; `format: "i16"` for 16-bit integers) or `wav` (base64 of
  a WAV file, cut into frames of `size` samples, 2048 by default); `size` is the length of the frames
  given, 4 or more, equal for all, stored at 2048 (band-limited resampling, so a smooth cycle stays
  smooth); `normalize`, `remove_dc` (per frame, as `processWaveform`), `name`. More than 256 frames
  are cut (`truncated: true`).
- `wavetable_preset`: `preset` is one of the editor's twelve (`analogPWM`, `pulsePWM`, `sine`,
  `harmonicSeries`, `square`, `sawtooth`, `triangle`, `brightBrass`, `warmPad`, `vocalFormant`,
  `metallicBell`, `evolvingTexture`; any case, `_`/`-`/space allowed, `saw`, `pwm`), `pulse`, `organ`,
  or `default` (the built-in four). `harmonics` (1 to 1024, default 32), `frames` (default 256 for a
  preset that moves, else 1), `remove_dc` (false), `normalize` (true): the editor's Apply.
- `wavetable_from_keyframes`: `keyframes` `[{time 0..100, harmonics: [amplitude | {amplitude, phase}]}]`,
  `warps` `[{time, x_amount, y_amount, asymmetric}]` (-4 to 50), `frames` (256), `remove_dc`,
  `normalize`: `generateWavetableWav`.
- `wavetable_from_harmonics`: `harmonics` (amplitudes, with `phases`, or objects), `frame` (default 0,
  or `"all"`), `normalize` (true), `remove_dc`; with no table yet it makes one of `frames` (1) copies.
- `set_frame` (`frame`, `values`, `size`, `format`, `normalize`, `remove_dc`), `insert_frame` (`at`,
  `source`), `copy_frame` (`from`, `to`), `delete_frame` (the last stays), `interpolate_frames` (`from`,
  `to`), `wavetable_warp` (`frame` or all, `x_amount`, `y_amount`, `asymmetric`), `normalize_wavetable`,
  `clear_wavetable` (`{cleared}`), `set_frame_position` (`frame`: sets `wave_index` so the oscillator
  plays that frame; answers as `set_param` does, with its `edit`).

The generation is the DAW's `WavetableUtils.ts` in `f64` (harmonic sums, warp, keyframe and warp
interpolation, `processWaveform` with its peak taken before the DC is removed, the presets as the
editor's `handlePresetChange`); `tests/wavetable_reference.rs` compares it with numbers the
TypeScript produces (`tests/fixtures/make_wavetable_reference.py` makes them from the DAW's own files).

**Queries** (`{"query": name, ...}`): `sample_info` (`{loaded, asset, name, frames, rate, channels,
duration, peak, bytes, root_note, loop_mode, loop_start, loop_end` (fractions)`, loop_start_frame,
loop_end_frame, gain, trigger, octave, semitones, cents, active}`), `sample_peaks` (`buckets` up to 8192,
default 256, `from`, `to` in frames: `{from, to, frames, buckets, min: [..], max: [..]}`, for drawing),
`sample_wav` (`{data` (the asset's WAV, base64)`, name, rate, channels, frames, bytes}`),
`wavetable_info` (`{loaded, builtin, frames, size, peak, position, name?, bytes?}`), `wavetable`
(`from`, `count`, `size` points a frame: `{frames, size, from, data: [[..]]}`), `wavetable_preview`
(`frame`, or `position` (0 to 1, blended as `wave_index` does), or the node's own; `points` 2 to 4096,
default 256: `{points, data, peak}`), `wavetable_harmonics` (`frame`, `count`: `{amplitudes,
phases}` in the editor's convention, `sin(2 pi h i / n + phase)`), `wavetable_presets`, `history`.
The decoded asset is kept (a few at a time), so a read after the first is cheap.

**Undo.** `PatchDoc` had none (the Synth Studio editor keeps whole-JSON snapshots, which would copy
megabytes per step). `{"op": "set_history", "steps": 100}` switches an opt-in history on (0 switches it
off); then `undo` and `redo` ops, `history` query (`{enabled, steps, undo, redo, next_undo, next_redo,
asset_bytes}`). A step is the document without its assets and its `editor` key as it was before (tens of
kilobytes), and the asset entries the operation put in, took out or replaced, *moved* into the step
(never copied): undoing swaps the step with the document, which makes it the redo step. An asset
change is one step. At most `steps` steps and 128 MiB of replaced assets are kept, oldest dropped
first. An operation with `"group": "<key>"` equal to the one before it joins that step and the assets
it replaced are dropped at once (a drag over a wavetable holds one old table). `set_editor` is never a
step and an undo leaves the `editor` as it is. `apply` is what records; the Rust methods
(`add_node`, ...) do not. A clone has no history, and `set_json`-style replacement starts without it.

**Automation.** Each parameter of the catalogue says whether a lane may move it while it sounds: `automation` is `"smooth"`, `"step"` or absent
(`catalog::automation`, decided by a measurement of every node: `cargo test -p cubed-dsp --test automation`), and `catalog::automation_speed` is the most
of its range it may move in a block. `AudioEngine::automate_param(node, param, value)` sets a value every block without the short duck of `set_param`.

**Live.** A sample load or a wavetable edit is a structural change for a playing synth: the host builds
a new `SynthSource` from `to_json()` and swaps it in (the `classify` of a host that does not know the
operation rebuilds, which is right for all of these; `set_sample`'s `edits` and `set_frame_position`'s
`edit` can be sent as `SourceEvent::Param` instead, and so can `set_param` on `wave_index`, `loopStart`,
`rootNote` and the rest: a parameter, never a rebuild). A frame's mip levels are built once and shared
between engines (`morph_wavetable::mipmapped_frame`, a cache of up to 96 MiB, 24 on `wasm32`), so
a rebuild after one frame changed builds that frame only. Measured (release, native, this
machine): a rebuild of a patch with a 256-frame table: 47 ms the first time, 13 ms after
(15 ms after one frame was edited); `wavetable_preset` of 256 frames 55 ms, `set_frame` 5 ms, a
harmonics frame 3 ms, a preview 0.1 ms; `load_sample` of 10 s stereo 19 ms (2.3 MB of base64),
`sample_peaks` 2 ms (17 ms for the first read of a loaded patch); `set_param` with the history on
34 microseconds. A patch of 5 MB (12 s stereo sample, 256-frame table) builds in 59 ms the first
time and 30 ms after. On the web the page's wasm edits the document and sends `to_json()` in a
`'swap'` message: the worklet's `cw_file_buffer` takes any size (the swap test in `cubed-worklet`
sends 5 MB), but the build runs in the message handler, on the audio thread, so a wasm build is
a stall of about 2 to 3 times the native one (tens of milliseconds for a big patch): keep tables to
the frames they need (32 frames builds in a few milliseconds), and the host's 30 ms debounce of
structural edits matters. The render path allocates nothing with a sample and a table
(`cubed-rt-check`, `synth_with_a_sample_and_a_wavetable`); `cargo check --target wasm32-unknown-unknown
-p cubed-dsp` passes.

**Not done:** a wavetable edit is a rebuild, not an in-place swap (that wants a command that carries
the table to the audio thread, in the wire protocol and the worklet); a sample has no cut, fade,
reverse or crop operations (`load_sample` takes the audio already prepared); no resampling of samples;
a sample is stored as 16-bit.

## The mixer's effects and the equaliser

A bus's inserts are `cubed_mixer::EffectKind`s, plain data (a kind and its parameters in
the order of `kind.params()`) that `Effect::build` turns into an insert off the audio thread and
`Command::SetInsertParam` changes while it runs: `reverb`, `delay`, `low_pass`, `high_pass`,
`compressor`, `limiter`, `chorus`, `saturation`, `bitcrusher`, `eq`, and five of the synth's effect
modules: `space` (rooms, halls, plates and vast spaces), `motion` (chorus, string ensemble, dimension,
flanger, phaser), `tape_delay`, `rotary` (an organ's speaker) and `amp` (a guitar amplifier and its
cabinet). Their parameters are the module's own (all but `active`), a choice counted from 0. A kind's number in the byte
protocol (`EffectKind::index`) is its place in `EffectKind::ALL`, so new kinds go last. `MAX_PARAMS`
is the most parameters any has, 52 (the equaliser). `params()` lists each parameter's
`name`, range, default and unit. The last parameter of the compressor, the limiter and the chorus is
their `mode`, 0 for the sound they have always had: 1 is the smooth compressor and the clean chorus,
and for the limiter 1 is a brick wall and 2 one that holds between the samples too (true peak). The reverb
(1: the same decay at any sample rate), the saturation (1: oversampled) and the bitcrusher (1: silence stays
silent) have one too.

An insert goes in and out of the sound in 11 ms: `SetInsertBypass`, and an insert that is added while the bus
plays, are crossfades. Taking one away or replacing it cuts; bypass it first where that would be heard.

**The equaliser** (`EffectKind::Eq`, `"eq"`; `cubed_mixer::eq`) is the DAW's post-fx equaliser
(another_synth's `eq-math.ts` / `eq-stage.ts`) as an insert: ten bands in series, stereo, with the
DAW's layout as its defaults: a low shelf at 31 Hz, peaking bands at 62, 125, 250, 500 Hz and 1, 2,
4, 8 kHz (Q 0.7) and a high shelf at 16 kHz, all flat.

| Parameter | Range | Default | |
|---|---|---|---|
| `bypass` | 0 or 1 | 0 | 1 crossfades to the dry signal in 5 ms (the filters keep running, so switching back is seamless) |
| `graphic` | 0 or 1 | 0 | 1: the gains are the *curve you see* (below) |
| `band1_freq_hz` .. `band10_freq_hz` | 20 - 20,000 Hz | 31, 62, 125, 250, 500, 1k, 2k, 4k, 8k, 16k | the centre of a peaking band, the corner of a shelf (held below 0.49 of the sample rate) |
| `bandN_gain_db` | -24 - 24 dB | 0 | in graphic mode limited to +-12 dB, as in the DAW |
| `bandN_q` | 0.1 - 10 | 0.7 (bands 1 and 10: 0.7071) | 0.7071 is a shelf of slope 1, the one Web Audio's `BiquadFilterNode` always makes |
| `bandN_enabled` | 0 or 1 | 1 | a disabled band is flat (and costs nothing) |
| `bandN_type` | 0 low shelf, 1 peaking, 2 high shelf | 0 for band 1, 2 for band 10, else 1 | changing it is not smoothed |

The filters are the RBJ cookbook biquads the DAW computes, in transposed direct form II in `f64`.
A band's gain, frequency and Q glide to a new value (time constant 6.7 ms, the DAW's) and the
coefficients ramp sample by sample between designs made every 32 frames, so editing a parameter
live does not click, even a fast sweep of several bands; a band at 0 dB is skipped and a flat
equaliser passes the signal through unchanged. States that decay to nothing are flushed, so a
tail does not end in denormals. Nothing allocates after `build`: `set_param` records the value,
and the next block retargets the bands once for however many changed.

**Graphic mode** is the DAW's curve editor. Octave-spaced bands overlap, so applying the gains as
they are stacks neighbours (a flat +6 on every band comes out near +9, with scallops between the
centres). With `graphic` = 1 the band gains are targets of a smooth curve through the band
centres, and the gains that are applied are the DAW's `eqEffectiveGains`: a weighted least-squares
fit of the combined response to that curve, nodes weighted heavily, four Gauss-Newton steps, the
solved gains limited to +-24 dB. It works for any frequencies, Qs and types (the enabled bands,
sorted by frequency, are the nodes). The fit is solved on the audio thread when a parameter
changed (a block that solves it takes about 40 us in release, 70 us at worst, where a block
with ten active bands and nothing to solve takes about 6 us), allocates nothing and is rebuilt only when a frequency, Q, type or
switch changed, not for a gain. `cubed_mixer::eq::response_db(params, sample_rate, hz, out)`
gives the combined response in dB for a curve display (it allocates).

From the worklet the page sends `{type: 'effect', bus, slot, kind: 9, params: Float32Array}` with
the parameters in the order above (`bypass`, `graphic`, then for each band `freq_hz`, `gain_db`,
`q`, `enabled`, `type`); any it leaves off are the defaults (`cw_effect_defaults`), and
`cw_effect_param_count()` is how many a message can carry (the processor reads that many; a
wasm built before it carried 6). Changes after that are `SetInsertParam` commands (the wire is
unchanged: its parameter number is a `u8`).

Checks: `tests/eq/main.rs` compares the response and the fitted gains with what the DAW's
TypeScript computes (`tests/eq/daw_reference.mjs` runs `eq-math.ts` under Node and writes
`tests/eq/reference.rs`; the fitted gains agree to 1e-6 dB, the responses to 2e-6 dB), plays sines
through the real filters at the band centres and in between, at 22.05 to 96 kHz, and checks the
flat, live-change, bypass and denormal behaviour; `rt-check`'s `mixer_eq` moves every kind of
parameter every block and counts allocations; and the worklet page test renders the equaliser
in a real browser against a chain of the browser's own `BiquadFilterNode`s set up as the DAW's
`EqStage` is (relative error 4e-5, -88 dB).

## Analysis: taps, spectrum, levels

What an editor shows of the sound (a scope, a spectrum, level meters) comes from
`cubed-mixer`, the same API natively and on the web.

**Taps** (`cubed_mixer::Tap`). A bus can keep its latest frames, after its fader (what its
meter reads), in a single-writer ring of atomics: written once per block on the audio thread
(a copy, no allocation, no lock), read from any thread by copying out and checking the writer
did not lap the read. A bus has no tap until the host gives it one with `Command::SetTap(bus,
Some(tap))`, so a bus nobody looks at costs nothing; `SetTap(bus, None)` takes it away. A tap
replaced, removed or on a removed bus comes back as `Returned::Tap`, to be freed off the audio
thread. `Tap::new(frames)` makes one (4,096 frames is the default, `TAP_FRAMES`); `TapSet` is the
host's table of them.

**Reading** (`cubed_mixer::Analysis`), from the main thread, once per frame:

```rust
trait Analysis {
    fn sample_rate(&self) -> f32;
    fn scope(&self, bus: BusId, left: &mut [f32], right: &mut [f32]) -> usize; // latest frames, oldest first
    fn scope_position(&self, bus: BusId) -> u64;       // frames seen so far: changes when there is new data
    fn levels(&self, bus: BusId) -> Option<BusMeter>;  // peak and RMS per channel, linear
}
```

`scope` fills as many frames as fit in the shorter slice and returns that many (0 for a bus
without a tap, fewer while a tap fills up). Natively `NativeHost` implements it (4,096 frames
after `NativeHost::enable_tap(bus, true)`, which needs the bus to exist). On the web the worklet
posts a `'taps'` message about 40 times a second (init's `tapHz`) while any tap is on, with the
latest 2,048 frames of each (a transferable `Float32Array`: messages, not a `SharedArrayBuffer`,
which would need cross-origin isolation); `WebAnalysis` parses it (`update_taps(buses, written,
frames, data)`, and `update_meters(meters)` for the telemetry message's meters) and implements
the same trait over the latest message. Switch a tap on with the processor's `{type: 'tap',
bus, enable}` message (`cw_set_tap`); call `WebAnalysis::forget(bus)` when switching one off.
A page that is hidden sends `{type: 'quiet', on: true}` (and `false` when it is shown): the worklet
then posts no taps, song positions or scopes and telemetry only with events or about once a second,
so a background tab the browser freezes does not wake to a backlog of messages.
`levels` is the existing bus meter (peak falling 24 dB a second, RMS over 300 ms): the UI does
its own peak hold.

**Load** (for a CPU meter). `NativeHost::work()` is the audio thread's total so far, `HostWork {frames,
busy_ns, late}`; two readings give the share of its time it was busy between them
(`now.load_since(&before, sample_rate)`, 1 = all of it), and `late` counts the callbacks that took longer
than the audio they rendered. The worklet's telemetry carries the same as `load` (the last quarter of a
second, messages included) and `dropouts`: a browser may render what it missed afterwards, all at once, so a
dropout there is a wait between two bursts of quanta that is clearly longer than usual while something
sounds (`node crates/worklet/test/load.mjs`). That `load` is not what a benchmark says: a benchmark renders block after block, and an audio callback wakes
every 2.7 ms to cold caches and a slower clock, which makes the same block cost half as much again or more. Compare it with `PACED=4 cargo run
--release -p cubed-worklet --example native_cost -- song.mid`, which waits as a sound card does, and with nothing else.

**Spectrum** (`cubed_mixer::Spectrum`). `Spectrum::new(2048)` (a radix-2 FFT of its own, nothing
to depend on); `log_bins(&mut self, left, right, rate, bins: &mut [f32], min_hz, max_hz,
floor_db)` sums the ends of the two channels to mono, applies a Hann window, and fills the bars
logarithmically spaced between the two frequencies with 0 to 1 (the bar's loudest frequency in
dBFS, `floor_db` at 0, a full-scale sine at 1; silence is 0; a bar narrower than an FFT bin reads
between its two nearest bins). It does not allocate. `smooth_bins(bins, &mut state, rise, fall)` is
the usual fast-rise slow-fall smoothing for a display.

## The computer's input: a voice or a guitar through a patch

A patch with an `audio_input` node plays what comes in at the computer's input, through the rest of the patch: an
amplifier, a compressor, a reverb, a vocoder with a keyboard. The host hands the mixer the input of the block that is
rendered next, `Mixer::set_input(&left, &right)` (at most `max_block` frames, so it calls that and `process` in turn), and the mixer
hands it to every source (`Source::hear`). Without it, or in silence, nothing is called. `Mixer::listens()` says whether anybody would
hear it now.

- A synth (`SynthSource`) listens after `SourceEvent::Monitor(true)`: it holds a voice open, at 440 Hz and velocity 1, and
  the input sounds through it with a fade of 10 ms at either end. Keys played meanwhile give that voice their pitch and
  velocity, and letting go of them does not close it. `SynthBuild::monitor` is the same from the first block on, for a
  synth that takes over from one that is heard (`swap_commands`): the input stays as loud while the two change over. A patch without
  the node plays as it always did.
- The engine works in steps of 128 frames. In blocks of 128 that begin where the steps do (the web, and natively any
  buffer that is a multiple of 128) the input is heard in the block it came in; otherwise it is late by up to 127 frames more.

Fourteen patches for it are written by a program (`crates/mixer/examples/audio_patches/`), which the Studio lists as "Audio": clean, voices, guitars and
basses, each with four macros that move their effects, and as loud as "Clean" where they are set. It can play them too, a sung phrase, a guitar and a bass
made by program, and says how loud, how noisy, how late and how dear each is; `tests/audio_patches.rs` holds them to it.

```
cargo run --release -p cubed-mixer --features songs --example audio_patches -- audio.bank.json --measure --sweep --wav DIR
```

**Natively** the input and the output are two devices with a clock each, and callbacks that come when they like:

```rust
let mut input = host.connect_input(48_000.0, 1)?;     // frames a second by the input's clock, 1 or 2 channels
// on the thread (or in the callback) that captures; allocates nothing, takes no lock:
input.push(&frames);                                   // or push_iter(..) of any format
// and for whoever wants to know:
host.input_latency();                                  // Some(seconds) once it plays
host.disconnect_input()?;
```

`cubed_mixer::input` finds out how the two clocks run against each other and reads the input that much faster or slower
(a windowed sinc between the frames, bent by at most a thousandth, under two cents). It keeps the delay at the least that never ran
dry lately: with one clock (one sound card) a block and what lies between the two callbacks; with two, whose callbacks drift
past each other, a block, a lump of the input and about 1.8 ms. If a thread is late all the same there is one gap, with a fade at both sides, and more
delay from then on; that is tried without again after half a minute, and if it was needed after longer and longer, up to a quarter of an hour. Another input takes over with a fade too. `input_latency()` is the time from a frame
at the input to the callback that plays it, and the 127 frames that a synth or a song can add if the callback is no multiple of 128, so that and `output_latency()` are the way from in to out, but for the input's own converters.
Simulated, with callbacks that come up to 0.3 ms late (`tests/input.rs`), in ms:

| frames in a block, in and out | one clock | 48,000.7 against 47,999.1 Hz |
|---:|---:|---:|
| 64 | 3.2 to 3.8 | 4.5 |
| 128 | 5.9 to 6.9 | 7.2 |
| 256 | 7.8 to 11.2 | 12.5 |
| 512 | 15.0 to 21.7 | 23.2 |
| 1,024 | 29.4 to 42.9 | 44.5 |

**On the web** the browser does all that: create the node with `numberOfInputs: 1` and connect the microphone to it.

```js
const node = new AudioWorkletNode(context, 'cubed-mixer', { numberOfInputs: 1, outputChannelCount: [2] });
const stream = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: false, noiseSuppression: false, autoGainControl: false } });
context.createMediaStreamSource(stream).connect(node);
```

A synth is told to listen by its command (wire tag 24, kind 3) or by `monitor: true` in its `'synth'` or `'swap'` message, a track of a song by
`LiveControl::Monitor` (wire tag 36, kind 13). While nobody listens, or nothing
is connected, the input costs nothing. A song that a worker plays (`ahead`) hears nothing.

**Recorded sound in a song** goes to the worklet beside the song, once: `{type: 'recording', key, rate, channels, gain, samples, frames, at}`,
in parts of about a second, before the `'song'`, `'songUpdate'` or commands that name it by its key, and `{type:
'forget-recordings', keep}` frees the others. A clip whose sound has not arrived is silent and comes in at the right place when it has. Ten minutes of stereo
took 0.07 ms a part in node, 1.2 ms the longest (`node crates/worklet/test/recordings.mjs`). `js/cubed-worklet.js` has the messages in
full, `wire/audio.rs` the clips' bytes.

## Live control of a playing module (a tracker editor's transport)

A pattern editor plays a MOD, S3M or XM while the user works on it: it starts and stops the song
from any row, loops a pattern or a few rows, mutes and solos channels, plays a note of an
instrument on the side, follows the playhead, and shows each channel's level and waveform. All of
it is in `cubed-tracker`'s `Player` and `cubed-mixer`, natively and in the worklet.

**The player** (`cubed_tracker::Player`; plain Rust, nothing allocates after `Player::new`).

| Call | What it does |
|---|---|
| `stop()` / `play()` | Stops where it is (notes die away in 3 ms, the position stays, a preview goes on) and starts again from that row. A song that has played to its end starts from the top. A new player is playing. |
| `seek(order, row)` | Starts again from there in a clean state; speed and tempo are those the song reaches there. Works while stopped: the position moves, `play()` starts there. A live seek fades the notes. Sustained notes of earlier rows are not carried over (as in the DAW). |
| `set_loop(Loop::{None, Pattern(order), Range{order,row0,row1}})` | Repeats a pattern, or rows `row0..=row1`, of the pattern at `order`. It does not move the playhead: seek first. The song plays on until it reaches the loop's pattern, then wraps there; a row sought to beyond the range plays once first. While a loop covers the pattern a position jump (`Bxx`) is ignored and a break (`Dxx`) goes to its row inside the loop (or the loop's first row); E6x and pattern delays work as usual. |
| `set_mute(ch, bool)`, `set_solo(ch, bool)`, `set_mute_mask(u32)`, `set_solo_mask(u32)` | A muted channel keeps running unheard (an AdLib channel's note stops). With any solo, only soloed channels are heard, muted or not (the DAW's rule). Channels an S3M file switches off start muted (`mute_mask()`). |
| `preview_on(instrument, midi, velocity, duration) -> bool` / `preview_off()` | Plays an instrument (a cell's 1-based number: a MOD or S3M sample, an XM instrument, whose keymap picks the sample by the note) at a MIDI note on a spare channel, over the song or alone while it is stopped, whatever is muted. `velocity` 0-1 scales the sample's own default volume (1 plays as in a song); `duration` frames after it starts it lets go (0 holds until `preview_off`); XM envelopes and fadeout run, other formats fade in 10 ms; a new preview cuts the last. AdLib instruments play on a free chip channel (none is free when a song uses all nine). Returns false when the instrument has no sample for the note. |
| `set_cell(pattern, row, channel, Cell) -> bool` | A live edit of what the song will play when it reaches the cell. Shape changes (a pattern's rows, the order list, samples) need a new player. |
| `status() -> Status` | `{playing, preview, order, pattern, row, tick, speed, tempo, rows, frames, version}`: the row playing (or the stopped song's), the tick of the row, ticks per row, BPM, rows started so far (a follower that polls slower than the song counts the rows it missed), frames rendered. |
| `attach_probe(Arc<Probe>)` | Shares the state with other threads (below). |

Notes are MIDI numbers in the player's API: a MOD plays the period its table has for the note (ProTracker's
C-1 to B-3, or seven octaves when the file is not limited to them), an S3M C-0 to B-7, an XM C-0 to B-7.

**The probe** (`cubed_tracker::Probe`, made with `Probe::new(channels)` off the audio thread, attached
with `attach_probe`): every field is an atomic, so any thread reads it without waiting, and the position
is one packed word, so a row, a tick and a tempo always belong together. `status()` is published at every
tick; `levels(&mut [f32])` gives each channel's peak (the loudest frame of the latest block after the
master volume and trim, falling 24 dB a second after it, 0 below -60 dB; a muted channel reads 0; an
AdLib channel's is an estimate from its key and volume) and then the preview's; `scope(channel, &mut
[f32])` gives the latest `SCOPE_FRAMES` = 512 frames of a channel (mono, oldest first, before the master
volume; an AdLib channel's is flat) and `scope_position(channel)` how many it has written. The scope
rings are written (one copy per channel per block) only while `set_scopes(true)`. `status().version`
changes whenever anything shown has moved and stays put while everything is still.

**In the mixer** (`cubed_mixer`, feature `songs`): `songs::open_module_song(format, bytes, rate,
options, stopped)` (or `open_module(module, ...)` for a module the host holds) makes a source that
takes `SourceEvent::Song(SongControl)`. With `stopped` it opens under transport control: silent until
`Play`, and its voice never ends by itself (at the end of a song that does not repeat, the transport
stops at the top). `open_song` is unchanged: it plays at once and ends with the song. The host asks the
source for its reader before handing it over: `let reader: Arc<dyn SongReader> =
source.song_reader().unwrap();`, then `PrepareSource` and `PlaySource` as for any source.

```rust
enum SongControl {
    Play, Stop, Seek { order: u16, row: u16 },
    SeekVoice { voice: u8, order: u16, row: u16 },    // SID: a seek by one voice's own place (wire kind 18)
    VoiceLoop { voice: u8, range: Option<(u16, u16)> }, // SID: orderlist entries first..=last of one voice looped alone, None clears (wire kind 19)
    Loop(SongLoop),                                   // None | Pattern { order } | Range { order, row0, row1 }
    Mute { channel: u8, on: bool }, Solo { channel: u8, on: bool },
    MuteMask(u32), SoloMask(u32),                     // every channel at once, a bit each
    PreviewOn { instrument: u8, note: u8, velocity: f32, duration: u32 }, PreviewOff,
    Looped(bool),                                     // restart at the end of the song
    Scopes(bool),                                     // fill the channel scope rings
    SetCell(SongCell),                                // a live cell edit
    SetInstrument(SongInstrument),                    // Adlib: a live instrument edit
    Timing { tempo: u8, speed: u8 },                  // Adlib and native: tempo and speed now
    SetOrder { order, channel, pattern, transpose },  // AHX/HVL: a position's track and transpose for a channel
    SetRestart(u16),                                  // AHX/HVL: where the song starts over
    SetTableRow { table, row, left, right },          // SID: a row of a step table (wire kind 17)
    SidChip { model: u8, revision: u8 },              // SID and PSID: play on another chip now (wire kind 20)
    SendEffects(bool),                                // MIDI files: with the reverb and the chorus they ask for, or dry (wire kind 21)
    SetPatchParam { instrument: u8, edit: ParamEdit }, // native: a parameter of an instrument's synth patch now (wire tag 33)
}
trait SongReader: Send + Sync {                       // natively: the song's probe; on the web: WebSong
    fn status(&self) -> SongStatus;                   // as Player::status, plus `version` and `voices` (SID: each voice's own order, pattern, row)
    fn channels(&self) -> usize;
    fn levels(&self, out: &mut [f32]) -> usize;       // the channels' peaks, then the preview's
    fn scope(&self, channel: usize, out: &mut [f32]) -> usize;   // mono frames, oldest first, <= 512
    fn scope_position(&self, channel: usize) -> u64;
    fn scopes_enabled(&self) -> bool;
    fn alive(&self) -> bool;                          // false once the song's voice has been freed
}
```

**Wire** (every control is an ordinary `Command::SourceEvent`, so a worklet takes it in a `'commands'`
batch): tag 30, 24 bytes, little endian: `u8 tag, u64 voice, u8 kind, u16 a, u16 b, u16 c, f32 value,
u32 frames`. Kinds: 0 Play, 1 Stop, 2 Seek (a order, b row), 3 Loop none, 4 Loop pattern (a order), 5 Loop
range (a order, b row0, c row1), 6 Mute (a channel, b on), 7 Solo (a, b), 8 MuteMask (frames), 9 SoloMask
(frames), 10 PreviewOn (a instrument, b note, value velocity, frames duration), 11 PreviewOff, 12 Looped
(b on), 13 Scopes (b on), 14 Timing (a tempo, b speed), 15 SetOrder (a order, b channel | pattern << 8, c transpose as a byte), 16 SetRestart (a order), 17 SetTableRow (a table | row << 8, b left | right << 8), 18 SeekVoice (a order, b row, c voice), 19 VoiceLoop (a first, b last, c voice | 0x100 when a range is set), 20 SidChip (a model, b revision), 21 SendEffects (b on), 22 Meters (b on). Tag 32, 24 bytes, SetInstrument: `u8 tag, u64 voice, u8
number, u8 fm[11], u8 panning, i8 finetune, u8 voice_type`. Tag 31, 21 bytes: `u8 tag, u64 voice, u16 pattern, u16 row, u8 channel, u8 note
(0 none, 255 key off, else MIDI; Adlib: the file's note byte), u16 period (Adlib: `effect2 << 8 | param2`), u8
instrument, u8 volume, u8 effect, u8 param` (SetCell). Tag 33, 32 bytes, SetPatchParam: `u8 tag, u64 voice, u8 instrument, u128 node, u16 param,
f32 value` (a `cubed_dsp::live::ParamEdit` for a native song's instrument). An
unknown kind stops the batch at it (`WireError::UnknownTag(30)`); the other tags are unchanged.

**The worklet.** The page opens a song with the processor's existing `'song'` message plus `stopped:
true` (open it stopped and under control) or `follow: true` (follow it while it plays), for any format
under control (`format` 0 AHX/HVL, 1 A2M, 2 SID, 3 MOD, 4 S3M, 5 XM, 6 a native synth song, a `.cmod`); the reply is the usual
`{type: 'song', source, ok, error?}`. Then it plays the source and steers it
with `'commands'`. A native song (format 6) also takes wire tag 33 and is **built in the message handler, on the audio thread**: one
synth engine per instrument the song plays, which is a stall of the render callback as long as the build (2 to 8 ms an engine in wasm
for a plain patch, 0.2 to 0.4 s for a song with big wavetable patches: see "On the web" under "Native synth tracker"), so send it before
it is needed and not while something that matters plays. It builds with `NativeBuild::default()`: the instruments the song plays (the DAW's old pitch model, `daw_pitch`, is not reachable from the message), plus the message's `extraSlots` (an array of 1-based
instrument slots, 1 to 130): an engine for each instrument no cell names, so a note of it can be previewed (`cw_prepare_extra_slot(slot)`, called once
for each slot before `cw_prepare_module` / `cw_prepare_song`, which takes the list: it is for that one build). The worklet posts, about 60 times a second (init's `songHz`) and only for the followed
songs that moved:

- `{type: 'songpos', frame, sources: Uint32Array, status: Uint32Array, levels: Float32Array, voices:
  Uint32Array}`: for song i its source slot, 12 status words (flags playing/preview/alive/scopes on, order,
  pattern, row, tick, speed, tempo, rows, frames low and high, version, channels; `SongStatus::to_words`),
  33 levels and 6 voice words (`SongStatus::voice_words`: the order, pattern and row each of up to
  `SONG_MAX_VOICES` = 3 voices is at, two words a voice, `pattern << 16 | order` then `valid << 16 | row`;
  all 0 for a format whose voices share one position; a separate array, so a page that predates it reads
  the message as before, and a worklet that predates it posts none: no voice is then reported). (The
  type is not `'song'`, which is the reply to a prepare and has an `ok`.) A song gone is reported once
  more with alive 0: its voice was freed by the first message handler after it ended; a page that tracks
  its voices sees `Ended` sooner.
- `{type: 'songscope', frame, frames: 512, sources, channels: Uint32Array, written: Float64Array, data:
  Float32Array}`, with each `'songpos'` for the songs whose scopes are on: per song its channel count, in
  `data` each channel's 512 latest frames, in `written` how many each ring has seen.
- `{type: 'songmeters', frame, sources: Uint32Array, meters: Uint32Array, watchedSources: Uint32Array, written: Float64Array, watched:
  Float32Array}`, with each `'songpos'` while a native song's meters or a watched effect are on: 73 words a song in `meters`
  (`SongMeters::from_words`), and 2048 frames of the watched effect for each of `watchedSources`. `WebSongs::update_meters` takes the five arrays.

The effects of a track or of the song are exchanged by `{type: 'songChain', source, voice, bytes}` (`songs::chain_bytes`), answered by
`{type: 'songChain', source, ok, error?}`; the worklet frees by itself what has faded out.

On the page, `WebSongs` (one `WebSong` per source slot; `update_positions(sources, status, levels)` or, with the
message's `voices`, `update_positions_voices(sources, status, levels, voices)`,
`update_scopes(frames, sources, channels, written, data)`, `get(source) -> Option<&WebSong>`, `forget`)
parses them, and a `WebSong` is a `SongReader`, so the editor reads natively and on the web the same
way. Exports for hosts that drive the wasm themselves: `cw_prepare_module(source, format, subsong,
looped, separation, flags)` (`format` 0 to 6 as above; flags bit 0 = stopped, bit 1 = AHX on the replayer's own oscillators), `cw_songs_prepare()` (call it in the render
callback's thread: allocation-free) with `cw_song_sources`, `cw_song_status`, `cw_song_levels` and
`cw_song_scope_*` pointers, `cw_song_count`, and the size getters `cw_song_status_words`,
`cw_song_level_slots`, `cw_song_scope_frames`. As everywhere in the processor, every pointer is
taken before a view of `memory.buffer` is built.

**A song made ahead of the sound, by a worker.** A page's sound is made in one thread, in blocks of 2.7 ms, and a block that takes longer is
heard as a crack. A song need not be made there: with `ahead: seconds` in its `'song'` message a worker renders it that much before it is heard,
with the same wasm and the same processor, and the audio thread only mixes what comes. Nothing changes for a page that does not ask.

```js
import { connectAhead } from './ahead-page.js';
await context.audioWorklet.addModule('cubed-worklet.js');
await context.audioWorklet.addModule('ahead-worklet.js');
const node = new AudioWorkletNode(context, 'cubed-mixer', { numberOfInputs: 0, outputChannelCount: [2] });
const ahead = connectAhead(node, wasm);          // before 'init' transfers the bytes away; ahead.close() ends the workers
node.port.postMessage({ type: 'init', wasm }, [wasm]);
node.port.postMessage({ type: 'song', source, format: 7, bytes, stopped: true, ahead: 0.683 }, [bytes]);
```

- *What a host must do.* Serve `cubed-worklet.js`, `ahead-worklet.js`, `ahead-worker.js` and `ahead-page.js` of `crates/worklet/js` in one folder (a build
  script that copies only the first must copy all four), start the workers as above (or without `ahead-page.js`: make them, send each `{type: 'init', wasm,
  port}` and the processor `{type: 'worker', port}` with the other end) and put `ahead` into the message. No shared memory is used, so no cross-origin
  headers are needed. The rest is as for any song: `PlaySource`, the bus, inserts, ducking, meters, taps, the `SongControl` commands, `'songpos'`,
  `'songscope'`.
- *Wait for the reply* before `PlaySource`. Its `ahead` is what the song got: 0 when it plays in the audio thread after all, because there is no worker, the
  context is offline or it is format 8, a synth played by hand; also when the workers turn out not to run (one of the files is not served, say), of which
  `failed(error)` tells. `ok` is false if a worker that ran has gone before the song was built, or a voice waited already: asked for once more, the song plays
  in the audio thread.
- *How far.* 0.683 s for a song that is listened to, 0.171 s where somebody works its mutes and levels by hand and the computer has little else to do: see the
  measurement below. A longer lead does not make a start or a seek slower. Under 0.064 and over 4 s the song is refused.
- *What acts at once*: everything the mixer does (gain, pan, bus, inserts, ducking, fades), Stop, Play and Seek. **Seek** and a first Play wait
  for three chunks (5 to 35 ms in a browser), and for up to half of the queue, 0.171 s at most, while the worker needs more than half of its time for them.
- *What sounds different.* **Stop** fades out in 40 ms and keeps what is made, so Play goes on from the very frame; a song in the audio thread lets its notes and its
  reverb ring on after a Stop (one with much reverb was 20 dB down after 0.6 s and 60 dB after 2.4 s). After a **Seek** what sounded fades out in 20 ms, and
  beneath the new place rings what the worker had reached, `ahead` later than what was heard.
- *What is late by `ahead`*: whatever changes the song itself (mute, solo, a channel's level, tempo, a loop). A loop set shortly before its end may come after the
  song passed it; seek if it must hold now. A song whose voice ends with it (opened without `stopped`) cannot be moved any more in its last `ahead` seconds: a seek ends it.
- *What needs a song without `ahead`*: one that is edited while it plays (`'songUpdate'`, `SetCell`, `SetPatchParam`), previews of its
  instruments, keys played by hand and the computer's input, since they would sound late, and one whose recorded sounds came by `'recording'` (a complete `.cmod` has them inside). Edits are ignored, and what is struck while the song is stopped is dropped.
- *When the worker is late* and nothing is left, the song fades out in 2 ms, one miss is counted, and it goes on, from where it was, as after a start: a gap.
  A busy computer holds a worker up like any other program. The telemetry's `ahead` has a line for each such song, `{source, queued, least, misses, load}`: seconds made and not yet
  heard, the least of that since the last message, the misses so far, and the worker's share of its time.
- *When the workers go* (`ahead.close()`, or an error in one of them, which ends all), what they played fades out in 40 ms and its voices end, a stopped song's without a
  sound.
- *Two workers* are started, and a song goes to the one with fewer: building the next song takes up to half a second, and the one that plays must not wait for it.
  Each song has a wasm instance of its own in its worker, about 3 MB and what the song needs, given back when it ends; the audio thread's
  own stays at 3 MB.

Measured 2026-12-26 in headless Brave on a Ryzen 9 5950X that had other work, three MIDI songs of many General MIDI sounds, turn about, two runs of 25 s
of each (`AHEAD="0 0.171 0.683 none" node crates/worklet/test/ahead_browser.mjs`): the load the telemetry gives, mean and least to most of the runs; the processor
time of the thread itself, in which the browser's own work around the callback counts too; the most the telemetry gave for a quarter of a second:

| | load | the thread | most | sound lost in 150 s |
|---|---:|---:|---:|---:|
| the song in the audio thread | 32 % (17 to 47) | 32 % | 94 % | 5 times |
| `ahead: 0.171` | 2.4 % (0.7 to 5.6) | 2.9 % | 12 % | never |
| `ahead: 0.683` | 2.5 % (0.8 to 5.0) | 3.0 % | 18 % | never |
| no song at all | 0.9 % (0.2 to 2.0) | 1.5 % | 8 % | never |

The worker needs the time the audio thread needed, and the lead is how long it can be held up. The same songs, 15 s of each, with the browser on two cores
(four hardware threads) that sixteen threads of another program took for themselves again and again; how often sound was lost, or the queue was dry:

| | taken for 0.3 s of every 2 s | for 0.8 s of every 2.5 s |
|---|---:|---:|
| the song in the audio thread | 20 | 20 |
| `ahead: 0.171` | 2 | 17 |
| `ahead: 0.341` | 0 | 3 |
| `ahead: 0.683` | 0 | 1 |
| `ahead: 1.365` | not tried | 0 |

On the whole computer, with nearly as many programs at work as it has hardware threads, 0.171 s was too little in 4 runs of 18, 0.683 s in none of 6.
An instance with a MIDI song in it takes 25 to 38 MB.

**Editing while it plays.** A cell edit is a `SetCell`. Anything that changes the module's shape is
a new song: build the edited module (`open_module(.., stopped = true)`), `PrepareSource` it in another
slot, and send one batch: `swap_commands(old, PlaySource{..}, fade)` followed by `Seek` to the old
song's position, the same `Loop`, mute and solo masks and `Play` for the new voice. The old voice
fades out under the new one, which starts the row from a clean state.

## Song formats under live control, and adding one

Every format an editor can drive plays as the same kind of voice: a source that takes `SourceEvent::Song(SongControl)`
and gives a `SongReader` (above). Modules are `songs::open_module` / `open_module_song`; every other format is a
`songs::SongPlayer` and `songs::PlayerSong<P>` makes it the voice. `songs::open_controlled_song(format, bytes, rate,
options, stopped)` opens whatever has an arm in it from a file (the worklet's `'song'` message does), so a host that
holds the song as bytes needs nothing per format:

| format | opened by | under control |
|---|---|---|
| MOD, S3M, XM | `open_module(module, ..)`, `open_module_song(format, bytes, ..)` | everything above |
| Adlib Tracker II (`.a2m`) | `open_a2m(song, ..)` (an `A2mSong` the host holds), `open_controlled_song(SongFormat::A2m, bytes, ..)` | everything above; see below |
| AHX, HVL (`.ahx`, `.hvl`) | `open_ahx(song, ..)` (a `cubed_ahx::format::Song` the host holds), `open_controlled_song(SongFormat::Ahx, bytes, ..)` | everything above except scopes; see below |
| SID (`.asid`) | `open_sid(song, ..)` (a `cubed_sid::song::SidSong` the host holds), `open_controlled_song(SongFormat::Sid, bytes, ..)` | everything above; see below |
| PSID, RSID (`.sid`) | `open_psid_at(bytes, rate, subsong, seconds, stopped)`; `open_controlled_song(SongFormat::Sid, bytes, ..)` and `open_controlled_song_at(.., start)` tell a `.sid` from a `.asid` by its magic | play-only: play, stop, mute and solo by voice, position in seconds, levels, scopes; see below |
| Native synth song (`.cmod`, the DAW's tracker) | `open_native(song, ..)` (a `cubed_tracker::native::NativeSong` the host holds), `open_native_with(song, .., &NativeBuild)`, `open_native_bytes(bytes, .., &NativeBuild)`, `open_controlled_song(SongFormat::Native, bytes, ..)` (the default build) | everything above, scopes included (one per track), plus `SetPatchParam`; see below |

**Adlib.** The channels are the song's tracks. `Play`/`Stop`, `Seek` (the song replays silently to the row: a far row costs
a few thousand ticks of register writes on the audio thread, no allocation), `Loop`, `Mute`/`Solo` and their masks map
to `A2Player`. `levels` are each track's OPL channel scaled to the output (the taps read one operator's full swing as 1,
a quarter of the chip's full scale) and a scope is the same channel's frames (the chip's channels are separable here, unlike
S3M's AdLib). `SetCell` carries the file's cell (note byte, instrument, effect and parameter in `effect`/`param`, the second
effect and parameter in `period`); `SetInstrument` the 11 FM bytes, panning, fine-tune and voice type, for the notes that
load the instrument from then on; `Timing` the tempo and speed (`status().tempo` is the timer tempo, the Hz of the timer at a
macro speed-up of 1, not a BPM). Macro tables (255 entries) and everything that changes the song's shape are a new song:
`open_a2m` the edited one, `swap_commands`, and the same `Seek`, `Loop`, masks and `Play` for the new voice, as for a module.
The **preview** (`PreviewOn { instrument, note, velocity, duration }`, `PreviewOff`) is an `OplAudition` beside the song, a
chip of its own clocked only while a note sounds, loaded with the song's instrument `instrument` (1-255; a note is MIDI,
60 is middle C) and re-loaded by `SetInstrument` of the same number, so a slider moved under a held note is heard at
once. `status().preview` says a note sounds or releases; the preview's level is the last slot of `levels`.
`songs::open_opl_audition(&instrument, rate, voices)` is the same audition as a voice of its own, for an instrument with no
song (`OplInstrumentDoc`): `SourceEvent::NoteOn`/`NoteOff`/`AllNotesOff` play it and `SongControl::SetInstrument` changes the
instrument under the notes that sound.

**AHX and HVL.** The channels are the song's (4, or the HVL header's up to 16). The transport is `AhxPlayer`'s (a seek that
replays silently to the row, loops of a position or of rows, mute and solo by channel). The preview is the player's own audition on
a voice of its own (`PreviewOn { instrument, note: MIDI, velocity 0-1, duration }`, 24 is C-1 and 83 B-5). `levels` are the player's
bound on each channel's loudest sample (falling 24 dB a second), then the audition's. `status().pattern` is the position (AHX has no
patterns), `speed` the ticks per row, `tempo` the timer's Hz (50 x the speed multiplier); a stopped song shows the row it resumes at.
Live edits on the wire: `SetCell` (a step: `pattern` is the *track*, `note` the file's 0-63, `effect`/`param` the first effect column,
the second in `period` as `fxb << 8 | fxb_param`), `SetOrder` (a position's track and transpose for a channel) and `SetRestart`.
An instrument is bigger than a wire message (its PList is up to 255 rows): an instrument edit, and everything that changes the
song's shape (the track length, positions inserted, deleted or moved, the speed multiplier), is a new song swapped in
(`open_ahx` of the edited `Song`, then the usual `Seek`, `Loop`, masks and `Play`). No scopes: the engine's per-voice capture
allocates when it is switched on, which an audio thread may not do.

**SID.** Three voices (the channels), an orderlist each over one pool of patterns. `SidSongPlayer` has no pause, so **stopped is
its preview mode** (the sequencer is off, the notes die away, the position stays, auditions play on any voice) and `Play` leaves
it; a song opens stopped. The voices run on orderlists of their own, so each has its own place at any time:
`status().voices[v]` is voice `v`'s orderlist position, pattern and row (`VoicePos`, the row it started last; right after a seek, the
row it will start; `valid` is true for the three voices). `Seek { order, row }`, `Loop` and the status's plain `order`, `pattern`,
`row` and `tick` stay **voice 0**'s: voice 0 reads row `row` of the pattern at its orderlist position `order`, a range loop repeats
rows of voice 0's entry. `SeekVoice { voice, order, row }` is the same for any voice (`Seek` is `voice: 0`): the song is replayed to
the moment that voice reads that row, so the other voices stand where the song has them then (voices that keep step with it show the
same row), not where they were; stopped or playing, and a place the song does not have moves nothing.
`VoiceLoop { voice, range: Some((first, last)) }` repeats orderlist entries `first..=last` (0-based, all their repeats) of that
voice alone while the other voices play on (`None` clears it; a range the voice does not have changes nothing); each voice has a
loop of its own, beside the song's `Loop`, which sends every voice back. It is `SidSongPlayer::set_voice_loop`: the voice's own
state (its row and repeat, tempo, note, effects, and its wave, pulse and vibrato tables) is copied when it first reads the range's
first row and put back at every end, so the repeats are that moment again, register for register (**exact**), without
replaying anything; a loop set after the voice has gone past the range replays the song silently up to the range's start once (the
cost of a seek). What the voices share is **not** put back and plays on (**approximate** where a song uses it inside the range):
the filter (program, cutoff and routing, which any voice's instrument starts), funktempo's two row lengths, and a tempo command
(F `$01`-`$7F`) another voice sets for all, which the looped voice, put back to the tempo it had, no longer follows. A voice loop
does not keep the song alive: a transport that is not looped (`Looped(false)`) still stops at the first wrap of **any** voice's
orderlist (a voice with a one-row pattern wraps at once), so play a song whose voice is looped with `Looped(true)`; and the
song's own `Loop` controls (`Loop(None)` included) leave the voices' loops alone. (`pattern` is the pattern
number, `speed` the frames per row, `tempo` the timer's Hz, 50 x the speed multiplier, `rows` the song row of the reference voice;
`SONG_MAX_VOICES` is the voices a status can carry.) The preview is the player's audition on voice 0 (held until
`PreviewOff`, or for `duration` frames; over a playing song voice 0 is taken for it; a note is MIDI, 12 is C-0). `levels` are the
voices' peaks (the taps), then 0; the scopes are the voices' own signals before the filter. Live edits on the wire: `SetCell` (a
row: `pattern` is the pattern number, `note` 1-93 / 126 off / 127 on, `effect` the command), `SetInstrument` (the ten bytes in
`fm`: attack/decay, sustain/release, first wave, gate timer, flags (bit 0 hard restart, bit 1 no gate off), vibrato delay, the
wave, pulse, filter and speed pointers) and `SetTableRow`; a pattern's length, the orderlists, the instrument list, a table's
length, the start tempo, the speed multiplier and the song's own chip model are a new song. The chip's output carries a constant offset
while its volume register is up, silence included.

**Another chip.** `SidChip { model, revision }` plays a SID song or a PSID tune on another chip from the next block on, its
notes sounding on and its place kept (it allocates nothing): `model` is `SID_CHIP_OWN` (0, the chip the song names; a tune
that names none plays on a 6581), `SID_CHIP_6581` (1) or `SID_CHIP_8580` (2), and `revision` which 6581 plays, an index of
`SID_REVISIONS` (`["", "gt", "r2", "r3", "r4", "r4ar"]`: 0 is the default, R3; `gt` is GoatTracker's reSID filter, not a chip;
`sid_revision_code(name)` gives the index). An 8580 has no revision. `SongOptions::sid_model` and `sid_revision` choose the
chip a song opens on (every SID path: `open_song`, `open_controlled_song`, `open_sid`), and the worklet's `'song'` message
takes `sidModel` and `sidRevision` (`cw_prepare_chip`), kept for the songs after. Underneath: `SidSongPlayer::set_chip` and
`PsidPlayer::set_chip` (every chip of a tune; `PsidOptions::revision` at the start; kept across a restart).

**PSID and RSID.** A tune is a program (`cubed_sid::psid::PsidPlayer` runs its 6510 code in step with the audio), so it plays
and stops and that is all: `Play`, `Stop` (silent, the CPU does not run, the position stays), `Mute`/`Solo` by voice (bit `i`
silences voice `i` of every chip), the position, levels and scopes (the voices of the first SID; up to three SIDs play, mixed as
their average). **`Seek`, `Loop`, the previews and the live edits are ignored on the audio thread**: a start runs the tune's init
routine (up to 60 million cycles) and a seek runs its code from the start up to the target (a seek back starts it again), neither
of which belongs on an audio thread. A host that wants a tune at a place **builds it there**: `open_psid_at(bytes, rate, Some(subsong),
seconds, stopped)` (or `open_controlled_song_at(.., start)`) off the audio thread; the worklet's `'song'` message takes `start`
(seconds) with the subsong and runs it in its message handler (`cw_prepare_start`), so a big tune can glitch the sound once. The
position: `status().order` is the subsong (0-based), `row` the whole seconds, `tick` the hundredths after them (`rows` the whole
seconds, `frames` the samples), `speed` 1 and `tempo` 50; a tune whose code stops the CPU reads stopped and `pattern` is 1 (0
otherwise). A BASIC RSID, and a file the player cannot run, is an error that says why.

**Native synth tracker (`.cmod`).** The another_synth DAW's own tracker song: a ZIP with one `song.json`, patterns of tracks of text cells
(`C-4 01 80 A40`: note, instrument, volume, two effect columns, macros `M..P`), 130 instrument slots each naming a full synth patch.
`cubed_tracker::native` reads and writes it and its sequencer (`NativePlayer`) walks it as the DAW's engine does; `cubed_mixer::songs::VoiceBank`
plays what the sequencer says, one synth engine (`cubed_dsp::AudioEngine`, up to 8 voices) per instrument the song uses, the voices handed out to
the tracks as the DAW's song bank hands them out; `NativeSongPlayer` runs the two in step with the audio and puts the song under live control.
`open_native` and `open_native_bytes` build the program and the engines (about 6 to 7 ms and 6.5 MB an engine, a wavetable patch more: **build
off the audio thread**, and on the web before the song must sound) and drop the `NativeSong`; `NativeBuild { daw_pitch, seed, voice_limit,
build_unused_slots, extra_slots }` chooses the build (only the instruments a cell names are built, plus `extra_slots`; every engine is built
inside a seeded scope, so one song at one sample rate renders the same bits).

* **Channels** are the song's tracks, at most 32: a song with more plays the first 32 (`native_warnings(&song)` and `NativeSongPlayer::warnings()` say
  so; the mixer has no other way to report it). `levels` are each track's loudest voice in the last block (after the voice's gain, the slot volume
  and the mute fade, before the engine's effects, falling 24 dB a second; a muted track reads 0), then the preview's.
* **Scopes** (`SongControl::Scopes(true)`, read through the probe as every format's are: `reader.scope(track, ..)`, the worklet's `'songscope'`,
  the engine's `song:scope`): one per **track**, 512 frames, mono. A track's scope is the mix of the voices that play for it,
  `(l + r) / 2` of each after its level, the slot volume, the mute fade and the song's volume (`Gxx`), **before the instrument's effects**
  (which act on all of an instrument's voices together, so a track has no share of a reverb; and the engine's output limiter, on in every
  patch, looks 1.5 ms ahead, so a scope is 72 frames ahead of the same sound in the mix at 48 kHz), summed over every instrument's engine.
  Tested: the tracks' scopes summed are the mix to 1e-6 (patches with no compressor, below the limiter), the audio is the same bits with
  the scopes on or off (all 76 fixture songs), nothing allocates (`native_song_alloc`, `native_bank_alloc`, rt-check `no_alloc`
  and `worklet_songs`, with the scope data asserted non-zero), and they cost 0.1 points of real time on a 16-track, 6-engine song. A voice
  belongs to **the track whose note it is sounding, from that note's first frame** (the bank's own `Voice::track`, which changes at the note's frame,
  in the middle of a block if need be): when the pool **steals** a held voice the old track's scope ends at the steal, and the old note's release,
  which the gate pulse lets sound for a moment, is on the new track; a track that frees its voice first (its key-off, or the 5 ms gate-low before
  a retrigger) keeps that release on its own scope until the new note's frame. The DAW's **stale-owner quirk** (the pool keeps `owner[track]` of
  the track a voice was stolen from, so that track's next note or key-off releases the voice while it plays another's note, reproduced on purpose)
  moves no sound between scopes: the release shows on the track that has the voice. A sleeping engine adds silence (a track whose engine sleeps is
  flat); the preview has no scope; frames rendered before the scopes were switched on read flat. The player keeps four blocks of each track
  (`scope` returns at most 384 frames: the newest ones ending where the audio is).
* **Position.** The sequencer runs about 20 ms ahead of the audio and the bank places each event on its sample; `status()` is read from a log of the
  rows it started, at the frame the audio is at, so it is the row being heard (`order`, `pattern` = the pattern's index, `row`, `tick` 0, `speed`,
  `tempo` = the bpm, `rows` = rows started, repeats included). **Stop** rewinds to that row (not to the row the sequencer has reached), so `Play`
  resumes there and no note of the look-ahead is lost; the voices are released and ring out, a preview goes on. **Seek** works playing or
  stopped and clamps; `Play` and `Seek` start the macros from the patch's own values. `Loop` is the module formats' (`Pattern`, `Range`).
* **The end.** The sequencer follows `Looped` (`SongOptions::looped`, then `SongControl::Looped`): a song that is not looped ends where the DAW's
  loop-off ends it (the end of the order list, `Dxx` out of the last pattern, `Bxx` out of the last pattern to itself or earlier), and a `Bxx` past
  the end stops a looped song too. The notes are released there, `status().playing` turns false, and a song under control (`stopped` when it was
  opened) stops at the top with its voice kept, looped or not. A song opened to play at once ends after its tails ring out, up to 4 s (or the longest
  release plus effect tail of its instruments, if that is shorter), looped or not (`SongPlayer::finished`). Turning `Looped` off just before the
  song wraps, in any round, ends it at that wrap: the next round was already scheduled and is dropped; turning `Looped` on again does not bring
  it back.
* **Preview.** `PreviewOn { instrument, note, velocity, duration }` plays on a voice of its own on that instrument's engine (a note is MIDI, 69 is A4
  at 440 Hz; `duration` frames, 0 holds until `PreviewOff`), over a stopped or a playing song and whatever is muted. An instrument with no engine
  (nothing plays it and the build was not asked for it) is ignored: the host adds the slot to the `extra_slots` of an update or a build (on the
  web: `extraSlots` of the message).
* **Live and rebuild.** Live, allocating nothing (decoded from the wire on the audio thread): `SetCell` (`pattern` is the pattern's index, `channel`
  the track; the packing is `cubed_tracker::native::pack`, in the `SongCell` docs; a cell the song reaches after the edit plays as edited, one
  inside the 20 ms look-ahead as it was; a song whose order list is longer than `LIVE_CELL_MAX_ORDER_ROWS` = 262,144 rows, every row of every
  order position, ignores the edit, because it re-walks them: 0.25 ms in a release build at that size, so the host rebuilds), `SetPatchParam
  { instrument, edit }` (`PATCH_GAIN` is the slot's **volume** in the song, 0 to 2; `PATCH_MACRO0 + i` macro `i` on every voice; any other node
  and parameter is the engine's own edit, which glides or ducks), `Timing` (the next
  row's tempo and speed, a "set now" override that the next `Seek` or `Stop` replaces with the song's own), mute and solo (a 64-sample fade of the
  voice, the note keeps playing underneath), loops, preview, the transport. An update of the playing song ("Edited while it plays", below) or a rebuild (open the edited song stopped in another slot, `swap_commands`,
  `Seek`, `Loop`, the masks, `Play`): a pattern's rows, the order or pattern list, tracks added or removed, interpolation ranges, a patch's structure,
  slot assignments, a fractional tempo, a cell that names an instrument with no engine yet, and any cell edit of a song past
  `LIVE_CELL_MAX_ORDER_ROWS`.
* **Clips and automation.** A song may hold, beside the cells, a **clip** of free notes per track and pattern (`tracker::native::clip`: start and length
  in ticks of 1/240 row, velocity, mute) and **lanes** of points that move one thing each: the track's `volume`, `pan` and sends, `pitch`, `macro1` to
  `macro4`, or a parameter of its patch (`slot/node/param`). They are the keys `clip` and `lanes` of a track, `meter` of a pattern, `studio` of the song
  (meter, faders, shared effects, output) and `playing` and `kit` of a patch; a file without them is written back byte for byte, and what this version cannot read is kept and not used. The operations beside the
  old ones: `edit_notes`, `transform_notes` (quantise, transpose, legato, ...), `set_clip`, `clear_clip`, `convert_track` (cells to notes and back; `dry`
  only reports what would be lost), `edit_lane`, `clear_lane`, `set_strip`, `set_returns` (the reverb and chorus all tracks share), `set_output`, `set_meter`, `set_playing`, `set_ui`, `cancel_group`, and for whole
  tracks, through every pattern and with all that is theirs, `move_track`, `duplicate_track`, `remove_track` (`Changes::tracks` says where each was). A clip's
  `touch` (0 to 1) is how much of its velocities the patch is told; the rest of them moves the level alone. The reads
  are methods of `NativeDoc` (`edit/reads.rs`, `edit/overview.rs`): flat data with a revision each, so an editor asks only for what changed.
* **Effects of a track and of the song.** `studio.chains` (`tracker::native::chain`) gives each track and the end of the song a chain of up to 8 effects, 48 in
  a song: what there is, with names, ranges and defaults, is in `cubed_dsp::chain_effects`. A compressor or a gate may listen to another track (`key`). The
  operations are `add_effect`, `set_effect`, `move_effect` (or a copy), `remove_effect`, `set_chain` (all of a chain at once) and `edit_chain` (its input and its
  switch); an effect goes by an id that is unique in the song, and `mix` says what there is. A chain names its track by number and by id, so it finds it
  again after an older version, which keeps `chains` as it is, has moved the tracks. Nothing in it can make the faders unreadable: an effect that is not
  known passes the sound through and is written back, and `problem` says so.
  *Where they are.* A track's chain is before its fader, pan and sends; the song's is after `Gxx` and the song's fader and before the metronome
  (`songs::native_chain` draws it). With effects on the song its soft limiter comes after them, but before a `loudness` that is the last of them. Nothing
  makes up for the few frames that some effects are late. A song without effects plays the same to the bit as before there were any.
  *While it plays.* A setting, a switch, and the input and switch of a chain are controls: `LiveControl::{Effect, EffectOff, ChainHead}`. For the rest,
  `SongFollow::chain(place, chain)` builds blocks with the effects that are new, one a block; those that stay keep what rings in them, and what comes, goes
  or changes its place fades. `SongReach::takes_chain` says which of the two an edit is, `SongFollow::update` brings the chains of a song edited in many ways.
  *Tracks that move.* In a song with effects on a track, an update that takes tracks out, puts some in or moves them finds them by their ids, and the block of the
  notes says where each went (`SongProgram::moves`): the player takes engines, notes that sound, effects with what rings in them, strip and loudness there at once
  (`songs::native_moves`). A new track has its effects before its notes. What was a gone track's fades out in 5 to 10 ms through the effects it had. The engine of an
  instrument that plays through a track's effects stays with that track, and others who play it get engines of their own. So no track is heard through the
  effects of another, or without its own; `crates/mixer/tests/native_moves.rs` holds it to that. The one exception: with 32 tracks, one that comes in the same edit
  as another goes has no free place to wait in. A song without effects on tracks is brought to an edit as it always was.
  An effect that is fed silence sleeps when nothing is left in it. What would ring for ever (a frozen `space`) is let go of from 4 s after the track falls
  silent, over 1 s.
  *What they do.* With `SongControl::Meters(true)` a `SongReader` (natively from the mixer's probe) and `WebSong` give `SongMeters`: loudness, true peak and
  range of the song, and of each track how loud it is where it plays (`loud`: the 95th percentile of its peaks, before its effects, once 5 s of it were heard).
  `LiveControl::Watch` names one effect whose sound can be read (`watched`, for a spectrum), and adds input, level and reduction of all the effects of its chain;
  `Listen` lets an effect be heard as it hears its key, `Compare` plays the song without the effects on it, as many dB lower as it is told, `MeterReset`
  begins the loudness anew. `songs::SongRow` runs the song's effects over a sound that is there already, to measure it.
* **How a patch is played.** `playing` in a patch (`cubed_tracker::native::Playing`: gain, dynamics, polyphony, transpose, vibrato, sends) is read by cells,
  MIDI parts and `SynthSource` in the same way; a patch without it sounds as it always did. A track with a volume, pan or send in `studio.tracks` plays
  through a strip (`songs::native_strips`): on an instrument of its own that costs no engine more.
* **Edited while it plays.** A clip or the lanes of a track are exchanged as one block (`Command::SongData`: built by the host, the old one comes back to be
  freed there), faders, keys, wheel, pedal, metronome, count-in and limits are set (`Command::SongLive`), and `songs::SongReach` tells an editor whether an
  edit is one of those (`takes_clip`, `takes_lanes`, `takes_strip`, `takes_cell`; a yes is never wrong). For everything else there is `songs::SongFollow`
  instead of a rebuild: it is told the edited song (`update`), compares it with what the player has, and gives a list of steps, each of which builds
  one thing off the audio thread (`take`): the sequencer's program with the place kept, an engine of a track or a slot, the sends. What sounds goes on,
  and an engine whose patch changed fades out and is fetched 50 ms later. The update names the slots whose patch differs only by parameters the
  player was told as they changed (`heard`: their engines stay), and those that got another patch after some (`turned`: theirs are built anew,
  also for the patch they were first built of). A minute of notes dragged in a song of twelve tracks: nothing allocated or
  freed on the audio thread, no gap, no click (`rt-check/tests/native_edit.rs`). In the worklet the same is the message `'songUpdate'`, then `'songStep'`
  until none is left, one engine a message (`js/cubed-worklet.js`); a patch the worklet has is a number in it (`songs::PatchShelf`). Wire tags 35 and
  36 carry the blocks and the settings (`wire/song.rs` has the layout: a clip is 22 bytes and 12 a note). `cargo run --release -p cubed-mixer --features songs
  --example clip_song -- song.cmod edited.cmod` writes a song of twelve tracks of notes on an engine each, and the same with a track and an instrument more;
  `EDITED=edited.cmod node crates/worklet/test/native_cost.mjs song.cmod` measures them (next but one).
* **Recordings.** A song may hold recorded sound and clips of it on its tracks (`NativeSong::audio`). They are heard through the track's instrument for
  audio, a patch with an `audio_input` node, so the patch, the strip and the lanes act on them as on notes. `songs::AudioPlay::new(&song, &times, rate)`
  lays them out off the audio thread (`SongTimes` says when each tick is), and `SongData::Audio` exchanges the whole of it while the song plays: a clip that
  is the same as before goes on without a break, one that is not is faded over. `SongFollow` does that by itself, and `with_recordings` puts sound in that
  arrives later: until then a clip is silent, and it comes in at the right place.
  - A clip begins at the frame at which a note on its tick would, and from there runs by the clock, not by the tempo. A recording at the output's
    rate is copied frame by frame; any other goes through a windowed sinc (`cubed_dsp::resample`, 64 points, within -83 dB of the tone up to 9.5 kHz).
    Each edge has a seam of 2 ms, which also is how a stop, a seek and the return of a loop let go. A start in the middle sounds as the same stretch
    of a play from the beginning does. Up to 16 clips sound at once on a track; with more the oldest lets go.
  - `LiveControl::Monitor { track, mode }` lets a track hear the computer's input (`Source::hear`) with its clips or in their place, also if the
    track is muted, another is solo or the song stands still. In blocks of 128 that adds no delay, in others up to 127 frames.
  - One track with a clip costs 2 us a block on a Ryzen 9 5950X at the output's rate, 5 us resampled and 10 us resampled in stereo (of 2667 us);
    a track with nothing to play 0.2 us. Nothing allocates (`rt-check/tests/native_audio.rs`), and a song without recordings plays the same bits as before.
* **Recordings in the file.** The key `audio` of the song has the tracks that play recordings, the clips and what each recording is; the sound is beside
  `song.json` as `audio/<id>.flac`. A song without it is written byte for byte as before. `Recording::from_frames` makes 16 bits of what came in, as large as
  they allow, with a `gain` that says how loud it was. `cubed_dsp::flac` packs them without loss (16 bits, one or two channels): what was tried took 18 to 44 % of
  its size, within 0.2 % of `flac -8`, and a minute takes some 40 ms in mono, 110 in stereo. `Recording::packed` keeps the result, so a song is packed once,
  and a host may ask for it on another thread, or without one do it in parts: `pack_some(frames)` (a block of 4096 frames at a time; in
  wasm32 with SIMD a second of mono takes 1.1 ms, one of stereo 3). `flac::Encoder` is what takes sound in parts. A recording whose sound is not there or cannot be read `is_missing`: its clips stay and are silent, and the bytes
  the file had go into the next one. So do those of recordings past the 1 GiB of samples a song may have in memory (512 MiB in a browser), and an `audio` that a
  later version wrote is kept whole, with its sounds. A recording no clip has is not written. `write_cmod_snapshot` has the `key`s of the
  recordings in place of their sound, for a player that has them.
* **Recordings in the document.** `NativeDoc` has `set_audio_track`, `add_recording` (a WAV file in base64, or `add_recording(Recording)`), `rename_recording`,
  `drop_recordings`, `edit_audio`, `move_audio`, `trim_audio`, `split_audio`, `join_audio` and the read `audio`. A clip starts at a place of the order list and a tick there,
  and lasts seconds, so it can run on over the ends of patterns and through changes of tempo; moving goes along the whole song. A trim leaves the sound where it is, a split
  gives each piece all takes, and `cut` trims, splits or removes what lies under the clips that were put there. New starts are on ticks (0.5 ms at 125 bpm) that the song gets to.
  Edits of the order list, and moving, doubling and removing tracks, take the clips along; a pattern made shorter keeps them, silent, until it is longer again.
  All of it is one block behind an `Arc` with a `rev` of its own (`audio_rev`), and an undo step shares the recordings: it counts only the sound that nothing else has.
  `NativeDoc::step(label, group, f)` gives edits by the methods, as a typed `add_recording`, the name and the `group` that operations have.
* **Tabs in the document.** A note of a clip may say how it is played on a string (`tracker::native::Play`: the string, how it is reached, a bend of up to eight points,
  slides, vibrato, dampings, harmonics, ringing, ...), and a track may have a fretboard (tuning, capo, frets) in all patterns. The fret is not kept: it is the pitch less the
  open string's, so a tab is a view of the notes there are and no edit has to keep the two in step. In the file they are the keys `play` of a clip, beside `notes`, and `tab` of the song;
  nothing puts them there unasked, and a song without them is written byte for byte as before, also after edits. What cannot be read of one note's `play` is left out and
  named by `validate`; the notes stay. A version from before tabs plays the notes plainly and writes both keys back.
  - `edit_notes` takes `play` with a note (in `set` only what is named changes, null takes it away), `set_fretboard` tunes a track (`keep`: the pitches of its notes, or their frets),
    `finger_note` puts a note on another string or fret, and `track_notes`, `fretboard` and `tab_revs` read them. All that moves, copies, splits and joins notes takes
    `play` along. A note that gets a pitch its string does not have goes to another string, or has none; no edit is refused for it. Two notes of one pitch may sound at once on two strings.
  - `suggest_strings` finds strings for notes without one: the cheapest way for a hand through the whole clip (`edit/fingering.rs`), around the notes that have theirs. Common chords
    come out as chord books have them, scales in their box. 4,000 notes take about 0.1 s in a debug build. The cheapest way moves the hand least, and need not be the one a player took: of 34,000 notes in Guitar Pro files 72 % came to the string
    that is written there. With `all` it also looks for those that have a string, and takes none away.
  - `convert_track` to cells writes hammered and slid notes as `3xx` and vibrato as `4xy`, and counts by name what a cell cannot say.
* **Tabs as they are played.** The deck gives each string of a clip that says how it is played a voice of its own (`songs/native_deck/fingers.rs`): a note on a string ends the one before
  it there, a hammered or slid note goes on with that voice, and a slide is on its fret at the note's tick. Bends, slides and vibrato (about 5.5 Hz) are worked out for that voice alone,
  every 32 frames. A ringing note lasts until its string is played again, at most two bars. How the string is struck or damped reaches the patch's nodes as a `dsp::Touch`, which `fretted`
  and `plucked` make sound: palm, dead note, harmonics, tap, slap, pop, and a finger that comes down or leaves. Another patch plays such a note with what every patch has: pitch, length and level.
  A clip without `play` sounds the same to the bit as before there were tabs. `cargo run --release -p cubed-mixer --features songs --example tab_sounds -- <folder> <sheet.txt>..` writes what small
  text files say (`crates/mixer/examples/tab_sounds/`) as WAV files, all as loud, and `tests/tab_guitars.rs` measures the guitars and basses of the General MIDI bank beside the same notes picked.
* **MIDI files in and out.** `songs::import_midi(bytes, name, &ImportOptions)` makes a native song of a MIDI file: a clip a channel, controllers and bends as lanes, tempo
  changes as `Fxx` cells, and for each program and kit its patch of the General MIDI bank, with its `playing`, as an instrument one can edit. `import_midi_into(song, ..)`
  makes one `batch` for `NativeDoc::apply` that puts it into an open song from a row on, `midi_notes` gives the bare notes, and `midi_song_info` says what is in a file before that.
  `export_midi(&song, &ExportOptions)` writes what is heard, once through: 960 ticks a quarter note at 4 rows, clips and cells as notes, the lanes MIDI has a word for as
  controllers. The notes of a tab are as long as its strings ring, a trill or a tremolo is written stroke by stroke, and a bend or a slide moves the wheel where nothing else sounds on
  the track (a chord that slides as one does too); the others are counted. With `strings` each string has a track and a channel of its own, and all of them bend. All of them come with a report of what was split, shortened, guessed or has no place there.
* **Guitar tabs in.** `tabs::import_tab(bytes, &ImportOptions)` (feature `songs`) makes a native song of a Guitar Pro file (3 to 8) or of a tab in text: tracks with their
  fretboards, how every note is played, repeats in the order list, tempo, volume and place, and sounds of the General MIDI bank. `import_tab_into(song, ..)` makes one `batch`
  for an open song, on new tracks or one that is there, and `tab_info` says before that what is in it: tracks, tunings, what will be lost, and of a text what was guessed.
  - The report counts what has no place in a song (wah-wah, fades, fermatas, lyrics, notes past the end of a bar ..), with the first bar it is in. It does not tell that drums lose
    how they are played.
  - A drawn tab rarely says its lengths. A rhythm line or a count is taken where there is one; else they are guessed from the spaces, with a figure for each bar of how sure
    that is. `crates/tab/FORMAT.md` says how often the guess is right, measured on Guitar Pro files typed as tabs by a program, not on tabs of the web.
  - Files are taken for damaged until read: every reader is fuzzed, and what a small archive may unpack to is bounded.
  - A bass that is mixed more than 3 dB over the guitars comes down to that (`TabReport::softer`; many files have it at full volume), judged by the notes and by a table of
    how loud programs 24 to 39 are, which a test holds to the bank. A bass that hardly ever plays in its lowest octave is `TabTrackInfo::high`, and
    `ImportOptions::octave_down` puts a track an octave lower wherever its strings have the note.
* **DAW compatibility.** The `.cmod` the DAW writes is read, and what this writes loads in the DAW. The sequencer reproduces the DAW's event
  streams to the bit and the bank its voice pool and automation (`tests/native_bank.rs`, 86 songs). Pitch is equal temperament: the DAW played
  MIDI 59 (B-3) and every higher note at 245.22 Hz (its Amiga period model clamped them; fixed in the DAW since), and `NativeBuild::daw_pitch`
  plays the old numbers for comparison. On purpose different: events land on the sample (the DAW's on 128-frame quanta), a volume ramp starts at its
  row (the DAW's glides from the last event, however old), mute is a fade not a dropped note, and there is no master limiter or Amiga filter, so a
  loud song can pass 0 dBFS.
* **On the web** (`cubed-worklet`, format 6; measured 2026-12-25 in node 24 on the release wasm and `js/cubed-worklet.js`, the real processor, on a Ryzen 9 5950X that had
  other work: `node crates/worklet/test/native_cost.mjs`). *Size:* the module is 6,068,934 bytes, 1,748,620 gzipped, with the General MIDI bank and every song format in it.
  A quantum of 128 frames is 2667 us.

  | song | engines | the `'song'` message, first and later | mean of a quantum | 99th percentile | worst in 14 s | memory after it |
  |---|---:|---:|---:|---:|---:|---:|
  | the tracker's n56 fixture | 2 | 10 and 5 ms | 85 us, 3.3 % | 6 % | 25 % | 8 MiB |
  | the demo of the worklet's tests (16 tracks, two wavetables) | 6 | 19 and 10 ms | 220 us, 8.3 % | 14 % | 41 % | 15 MiB |
  | `clip_song`: twelve tracks of notes, General MIDI sounds | 12 | 93 and 70 ms | 656 us, 24.6 % | 39 % | 52 to 78 % | 37 MiB |
  | two real songs of 4.3 and 7.5 MB, big wavetables | 6 and 5 | 218 and 363 ms | 7.8 and 6.4 % | 12 % | 30 % | 90 and 143 MiB |

  *Effects* (measured 2026-12-30 in the same way, each block at its fastest of several rounds, on the wasm of that day; `clip_song --effects`):

  | `clip_song` with | mean of a quantum |
  |---|---:|
  | no effects | 407 us, 15.3 % |
  | a usual mix: 30 effects on tracks and song | 476 us, 17.9 % |
  | 48 `equalizer` | 564 us, 21.2 % |
  | 48 `rotary` | 752 us, 28.2 % |
  | 48 `tape_delay` | 781 us, 29.3 % |
  | 48 `space`, the dearest: as many as a song can have | 1064 us, 39.9 % |

  The worst quantum was 28 % without effects and 57 % with 48 `space`. On a core half as fast the usual mix takes about 36 %, and 48 `space` about 80 % on average and more than there is at worst. The first effect of a kind takes
  0.2 to 2.6 ms to build in the message that brings it, every later one less than 0.1 ms as a rule and 0.8 at most.

  The message is a stall of the render callback as long as it takes. The edit of `clip_song` as it plays (one engine) is 6.8 + 3.1 + 0.2 ms of messages, with no silent block.
  The render path allocates and frees nothing (`cubed-rt-check`: `native_voice_bank`, `native_voice_bank_plays_every_patch`
  (the DAW's 8 bank patches and the 52 of the engine's factory bank, each as the only instrument of a bank), `mixer_native_song_control`
  and the native songs of `worklet_songs`, from the very first block, in debug and release builds). A whole song is built on the audio thread only while nothing important plays;
  an edit of a song that plays goes through `'songUpdate'`, one engine a message.

* **What it costs** (release, a Ryzen 9 5950X, `nice`d; `cargo run --release -p cubed-mixer --features songs --example native_bench -- [--seconds N]
  [--scopes] [--synthetic] <dir|file.cmod ...>` renders each song in a process of its own, 128-frame blocks as a callback asks for them, and prints the
  table below; `CUBED_DAW_CMODS` names the folder when none is given). A block is 2.667 ms of audio at 48 kHz.

  | 20 s of each song | tracks | engines | build ms | RSS MB (build) | % of real time | worst block, % of 2.667 ms | peak | clipped samples |
  |---|---:|---:|---:|---:|---:|---:|---:|---:|
  | 17 songs people made (one of them empty) | 1 to 10 | 0 to 6 | 0 to 118 (mean 29) | 0.5 to 120 (mean 29) | 0 to 5.4 (mean 2.2 of the 16) | 1 to 89 | 0 to 2.5 | 0 to 119,458 |
  | the worklet's demo (16 tracks, 6 engines) | 16 | 6 | 12 | 8.5 | 5.2 | 13 | 1.78 | 1,308 |
  | the DAW's six instruments, 16 tracks, a note every other row | 16 | 6 | 13 | 8.5 | 6.7 | 28 | 3.33 | 470,668 |
  | twelve tracks of notes on General MIDI sounds (`clip_song`) | 12 | 12 | 66 | 36 | 16.2 | 46 | 0.93 | 0 |
  | **worst case:** six 8-voice pads with chorus and reverb, 16 tracks | 16 | 6 | 15 | 10 | 9.3 | 33 | 3.19 | 462,526 |
  | **worst case:** one 8-voice pad with reverb | 16 | 1 | 8 | 4 | 2.4 | 7 | 0.88 | 0 |
  | **worst case:** 32 tracks on 32 one-voice engines, a note every row at 255 bpm, speed 3 | 32 | 32 | 23 | 21 | 13.7 | 53 | 15.9 | 1,587,757 |

  Measured 2026-12-25 on a machine that had other work, so the worst blocks are upper bounds (one of `clip_song`'s, in one of two runs, took 108 %). The table is at 48 kHz;
  a device at 96 kHz costs about twice as much for the same audio.
  The synthetic songs are written in `crates/mixer/tests/common/native_songs.rs` (shared by the example and
  by `tests/native_budget.rs`, which holds them to limits in a release build: a 16-track, 6-engine song under **50 %** of real time, 32 engines under
  **70 %** and built in under **1 s**; a debug build only checks they sound).
  *Memory* is 0.7 to 3 MB an engine without tables; those of a wavetable patch come on top once (about 24 MB for a patch of 2.7 MB), shared by all engines that have the same data.
  A convolver's impulse response is made only when it is switched on: natively off the audio thread, the sound passing dry until then, in wasm at once.
  *Build policy:* an engine is built for each instrument the song plays (and for `extra_slots`); `NativeBuild::build_unused_slots` stays `false`. An instrument that nothing
  plays yet gets its engine by an update when it is previewed.
  *The engine's sleep rule* (`render_block`): an engine sleeps only with **no gate high** and its output under 1e-5 for its whole tail (the longest
  release plus effect memory of its patch, and 4 blocks). A rule on silence alone, which would also let an engine sleep with a gate held, was measured and
  **not adopted**: it saved at most 0.8 points of real time when an engine cost more than twice what it does now, and it changed
  the audio of 2 of 20 songs, and it cuts any sound that starts without a command after a silence longer than the tail:
  an LFO that opens the voice half a second after the note (`a_held_note_keeps_its_engine_awake...` in `native_bank_audio.rs`), a drum that decayed
  to nothing with its key still down and sounds again at the next command, and anything the engine times by itself (an arpeggiator, a slow envelope).
  The engine's clock stands still while it sleeps, so a cut note is not late, it is gone.
  *Levels* (`native_bench --levels <bank.json | library folder>`: one A-4 held for a second on the Synth tab's path, `SynthSource` at velocity 1 and 0,
  and on a one-instrument bank at the slot volume `instrumentGain` gives it): the DAW's 8 patches, the Studio's 22 starter patches and the 52 factory
  patches (many are the same patches; they all have an `instrumentGain` of 1) are within **-0.9 and +0.9 dB** of the Synth tab in peak and within 0.7 dB at the same velocity
  (the song path never feeds a patch a velocity: the DAW's note-on sets only the voice's gain), so there is no double-applied or missing gain; the voice
  before the effects is far louder than what leaves them (SawBass1 8.3 against 1.3: the compressor at -12 dB and the limiter at -0.5 dB that every patch
  has on its output), as in the DAW. A song's master is the sum of its engines, **no limiter**: the user's songs peak at 0.66 to 2.58 and 11 of the
  15 have samples over 1.0 (one 4.5 % of its samples, one 6.4 %), where the DAW's own post-fx rack puts a limiter (ceiling -1.5 dB) on the master; the mixer's
  `EffectKind::Limiter` insert on the music bus does the same for a game. The 76 fixture songs peak at 1.46 (median) and up to 2.39: they play patches at full level
  to prove the DAW's behaviour, not to be mixed.

**Adding a song format** (the next one is one more of these):

1. Make the format's player a `songs::SongPlayer` (a small struct in `crates/mixer/src/songs/<format>.rs`, so the format crate
   needs no mixer): `channels()`; `render(left, right)` (silence while stopped; at most `PLAYER_CHUNK` = 256 frames);
   `ended()` (the song came to its end, or round once: with `Looped(false)` the transport then stops at the top; reset by a
   seek), and optionally `finished()` (the song stopped for good whatever `looped` says, as a native song does after a `Bxx` past
   its end: the adapter then ends an uncontrolled voice and stops a controlled song at the top even when looped); `control(SongControl)` (Play, Stop, Seek, Loop, Mute, Solo and the masks, PreviewOn/Off, and the live edits the
   format has; ignore the rest. `Looped` and `Scopes` never arrive: the adapter keeps the first (and tells a player that cares through
   `set_looped`) and calls `set_scopes`);
   `status()` (`SongStatus`: order, pattern, row, tick, speed, tempo, rows, frames; the adapter fills `version`);
   `levels(&mut [f32]) -> f32` (each channel's recent peak, then the preview's); optionally `set_scopes` and `scope(channel,
   out)` (the frames a channel made in the block just rendered; a format that cannot separate its channels returns 0).
   Nothing in these may allocate: build and warm the player up where it is made (`A2mPlayer::new` plays 170 ms and resets).
2. Open it: `PlayerSong::new(player, controlled, looped)` is the `Source`; add an arm to `open_controlled_song` and, for a
   host that holds the song as data, an `open_<format>(data, ..)` like `open_a2m` or `open_ahx`.
3. Edits that are small and fixed in size ride the wire as `SongControl` variants (a cell is tag 31, an Adlib instrument tag 32,
   a native patch parameter tag 33, timing kind 14: add a variant, `song_fields`/`song_control` or a tag in `wire.rs`, and a round trip in its test); anything
   bigger or that changes the song's shape is a new song swapped in (`swap_commands`), which the editor does for every format.
4. The worklet needs three small edits for a format that is in `open_controlled_song`: its page already sends `{type: 'song', format,
   stopped: true}` and reads `'songpos'`/`'songscope'`, but the format has a number there. In `crates/worklet/src/lib.rs` give `prepare_module`
   and `prepare_song` an arm (`6 => SongFormat::Native`) and the list in `prepare_module`'s error text, and in `cubed-worklet.js` raise the
   limit of `module` (`message.format <= 6`), and the formats listed in its header. Tests: a rig like `tests/a2m_song.rs`, `tests/ahx_song.rs`, `tests/sid_song.rs`,
   `tests/psid_song.rs` or `tests/native_song.rs`, an allocation test in `rt-check` (`mixer_a2m_song_control`, `mixer_ahx_song_control`,
   `mixer_sid_song_control`, `mixer_native_song_control`, and the format added to `names` in `tests/worklet_songs.rs`), the worklet's own export test (`a_native_song_is_built_followed_steered_and_heard`
   in `crates/worklet/src/lib.rs`) and the worklet page's (`crates/worklet/test/index.html`, `adlibControlled`, `ahxControlled`,
   `sidControlled`, `nativeControlled`).

## MIDI: a sixteen-channel synth, songs and sound banks

`cubed_mixer::midi` (feature `songs`) plays MIDI on synth patches: a `.mid`, `.kar` or `.rmi` file as a song like any other, or
messages from a keyboard or a game on a synth that is already running. `cubed-midi` reads the files and knows what the messages
mean (General MIDI 1 and 2, the parts of GS and XG that songs use); `midi::MidiSynth` makes the sound; a **bank**, one JSON file,
says which patch plays which program and drum.

A synth builds one engine for each program on each channel and each drum that will be played, and nothing else. A song's list
is in the file (`Sequence::patches()`); a live synth is given one. Everything is built before it plays: from then on the audio
path allocates nothing, takes no lock and cannot panic, whatever the messages hold (`tests/midi_song_alloc.rs`, and `worklet_songs`
in `cubed-rt-check`). The same file, bank and seed give the same samples.

**Songs.** `open_song(SongFormat::Midi, ..)` and `open_controlled_song(SongFormat::Midi, ..)` play a file on the bank of the crate;
`open_midi(bytes, &bank, rate, options, stopped, &SynthOptions)` on another. For the title, the instruments and what the bank lacks,
make the player and wrap it yourself:

```rust
let bank = MidiBank::parse(&json)?;                      // or MidiBank::general_midi()
let mut player = MidiSongPlayer::open(&bytes, &bank, rate, 0, &SynthOptions::default())?;
let names: Vec<_> = player.instruments().map(|i| (i.channel, i.name.clone())).collect();
let song = Box::new(PlayerSong::new(player, true, false)); // stopped, under SongControl; not looped
```

Of the transport (see "Live control of a playing module"): an `order` and a `pattern` are a **bar**, a `row` a **sixteenth** in
it, a channel a MIDI channel (0 to 15). `Seek` puts every controller, program and pedal where playing up to there would have, and
does not start notes that began before it. `Looped(true)` goes round by the file's loop points (controller 111, markers
`loopStart` and `loopEnd`) or the whole song; `Loop` a bar or a range of sixteenths. `Timing { tempo }` sets the tempo of the
bar the song is in, and the rest of the song keeps its proportions to it; 0 is as written. A song that does not loop ends when its last notes
and the reverb have died away. A preview's `instrument` is an index into `instruments()`, from 1. `subsong` is the bar to start at, or the piece in a file of several (format 2).

**Live.** `MidiSynthSource` is a voice of the mixer like `SynthSource`:

```rust
let sounds = LiveSounds::new()
    .program(0, (0, 0), 4)                               // channel, bank (msb, lsb), program
    .kit(9, 0, 1 << 36 | 1 << 38 | 1 << 42);             // channel, kit, a bit for each key
let synth = MidiSynthSource::build(&bank, &sounds, rate, &SynthOptions::default())?;
let missing = synth.player().missing().clone();          // read it from any thread
// Command::PrepareSource and PlaySource, then:
Command::SourceEvent { voice, event: SourceEvent::Midi([0x90, 60, 100]) }
```

A message takes effect with the block it reaches the audio thread in; the mixer has no times within a block. `NoteOn`, `NoteOff`
and `AllNotesOff` play channel 0, as on any synth. A program that was not built is played by the nearest thing the channel has (another
bank's version of it, one of its family, what played before) and a drum by nothing; both are noted in `missing()`, whose `list()` is what to build the next
synth with. Name the keys of a kit: each different drum is an engine. Without the mixer, `MidiSynth` itself takes messages at a frame
of the next 128-frame block (`message(frame, ..)`, `sysex`, then `render`).

**In the worklet** a MIDI file is song format **7** (`{type: 'song', format: 7, bytes, ..}`, everything else as for other songs), and format
**8** is a live synth: its `bytes` are the sounds as JSON, `{"programs": [{"channel": 0, "program": 4, "bank": 0}], "kits": [{"channel": 9,
"program": 0, "keys": [36, 38, 42]}]}`, and it takes messages by wire tag 34 (12 bytes: the tag, the voice id as a `u64`, the three bytes of the message). Both use the bank of
the crate, and both are built on the audio thread, in the message handler: send them before anything important plays.

### The bank

One JSON document. A misspelt key, a node that is not there or a value out of range is an error that names the entry.

```json
{
  "name": "My bank",
  "level": 1.4,
  "patches": {
    "strings": {"synthState": {"effectChain": [], "...": "a patch as the DAW saves it"}},
    "metal": {"synthState": {"effectChain": [], "...": "..."}}
  },
  "programs": [
    {"program": 48, "patch": "strings", "gain": 0.9, "polyphony": 12, "vibrato": {"depth": 8, "delay": 0.4}},
    {"program": 48, "bank": 8, "name": "Slow strings", "patch": "strings", "set": [["Amp", "attack", 0.6]]}
  ],
  "kits": [
    {"program": 0, "name": "Standard", "keys": [
      {"key": 42, "patch": "metal", "note": 60, "gain": 0.4, "pan": -0.2, "set": [["Amp", "decay", 0.05]]},
      {"key": 46, "patch": "metal", "note": 60, "gain": 0.4, "pan": -0.2, "set": [["Amp", "decay", 0.5]]}
    ]},
    {"program": 25, "name": "Machine", "base": 0, "keys": [{"key": 42, "patch": "metal", "note": 72}]}
  ],
  "reverb": {"effect": "reverb", "params": {"room_size": 0.8}, "level": 1.0}
}
```

| key | in | default | |
|---|---|---|---|
| `program` | both | required; a kit's 0 | 0 to 127 |
| `bank`, `also` | program | 0, none | a number (the most significant byte) or `[msb, lsb]`; `also` lists more banks with the same sound |
| `key` | drum | required | the MIDI key that strikes it |
| `name` | all | General MIDI's | |
| `patch` | both | required | the name of a patch in `patches` |
| `set` | both | none | parameters this use of the patch changes: `[node, key, value]`, the node by its name (if one node has it) or its id, an effect by its type too (`"amp"`); an option by its name or number |
| `wheel` | program | none | settings of the patch's **effects** that the modulation wheel moves: `[effect, key, at rest, all the way up]`. Only settings that change without a click (`glides` in the catalogue); one without values in between, as `["rotary", "speed", "Slow", "Fast"]`, changes halfway |
| `gain` | both | 1 | linear |
| `dynamics` | both | 1 | how much of the velocity goes to the level: 1 is General MIDI's `(velocity / 127)²`, 0 none of it |
| `polyphony` | both | 10; drums 2 | 1 to 32 |
| `one_shot` | both | false; drums true | the note plays to its end however soon the key comes up |
| `reverb`, `chorus` | both | 1 | what the channel's sends are multiplied by |
| `transpose` | program | 0 | semitones; a fraction tunes |
| `mono`, `legato`, `glide` | program | false, true, 0 | one note at a time; a note struck while one is held takes it over without a new attack; seconds to glide there |
| `glides` | program | `"mono"` | which notes glide, if there is a time for it: `"mono"` those of a sound with one note at a time, `"held"` of those only the ones struck while another is held, `"all"` every note, from the key before it |
| `line` | program | 0 | for what is blown: notes that follow each other go on from one another on one voice, and the breath gives way by so many dB between them (0: every note has a voice of its own). A file is looked through before it plays, so that the breath can give way before the next note; live, keys that overlap are joined once the hands play a line. Chords, second voices, detached notes and what a pedal holds stay as they are. Such a program is always played by its model, not from recordings of its notes. A song's own patch says it in its `playing`: there the notes of a clip are joined, over the border of a pattern too, and keys by hand |
| `bend` | program | the channel's, 2 | how many semitones the pitch wheel bends it by, 0 to 48, until a song sets the channel's own range |
| `vibrato` | program | rate 5.5, depth 0, delay 0.3, wheel 1 | Hz, cents, seconds, and how much of the modulation wheel's vibrato is made |
| `note` | drum | the key | the note the patch plays; a fraction tunes |
| `pan` | drum | 0 | -1 to 1, before the channel's own pan |
| `group` | drum | General MIDI's | drums of one group cut each other off; 0 is none |
| `base` | kit | none | a kit above this one whose drums it has where it does not name its own |
| `level` | bank | 1 | everything, before the output stage |
| `reverb`, `chorus` | bank | the mixer's effects | `effect` (an `EffectKind` or an effect module of `cubed-dsp`, by name; a module's `mix` is 1 here unless `params` has it), `params`, `level` |

What a bank does not have falls back as on a real module: a variation to bank 0, a program to the nearest of its family, a kit to
kit 0; a drum that is not in the kit is silent. Drums with the same patch, `set`, pan and sends share an engine, so toms that
differ in `note` and `gain` cost one.

### What a patch in a bank must do

It plays single notes, one voice each. The rest of a MIDI channel is done around it:

| from the channel | reaches the patch as |
|---|---|
| key, `transpose`, tuning, pitch wheel, portamento, vibrato | the voice's frequency, per sample |
| velocity | the velocity node, for the **tone** (brightness, attack); the level follows the velocity outside, by `dynamics` |
| modulation wheel, aftertouch of the channel or the key, whichever is most | **macro 0**, 0 at rest |
| brightness, controller 74 | **macro 1**, 0.5 at rest |
| resonance, controller 71 | **macro 2**, 0.5 at rest |
| breath, controller 2 | **macro 3**, 0 at rest |
| volume, expression, pan, reverb, chorus | nothing: it is done after the patch |

* A patch whose velocity node already sets its level has `"dynamics": 0`, or the velocity counts twice.
* The macros' own values in the patch are for the editor; the synth sets all four. For a macro that rests at 0.5 use the modulation
  type `vca` with amount 2 (a factor of 0 to 2, 1 at rest), or `bipolar`/`additive` against a base that allows for it.
* The wheel's vibrato is made in the frequency already. A patch that does something else with macro 0 sets `"vibrato": {"wheel": 0}`.
* The macros reach the voices, and effects by `macros.effects` in the patch. For the wheel on an effect there is also `wheel`.
* The program's `gain` comes before the patch's effects: with an amplifier in the chain it is how hard that is driven, and the amplifier's `level` how loud it is.
* `effectChain` must be there, and is `[]` unless the sound needs an effect of its own. A patch without the key would get the
  DAW's fixed chain of eight, several megabytes and milliseconds an engine, so the bank refuses it.
* **Levels:** with its `gain`, one note at velocity 127 on key 60 is about -25 LUFS (a peak of -20 to -12 dB), a bass -22, a pad -28; a bass
  drum or a snare peaks at about -8 dB. `midi_render --levels --bank bank.json` prints them all, with what a voice costs.
* A note starts on a voice that has been reset, at any frame of a block. An oscillator that must begin its wave with the
  note, so that every attack is the same, has `hard_sync` on.
* A sound that is over gives its voice back: after its release, or once it has been under -90 dB for a quarter of a second (`one_shot`) or
  for three seconds (a key still down, a `one_shot` on a muted channel). A patch cannot be silent for longer than that and come back, unless a
  module in it says that there is more to come (`particles` with a `delay`).

### How it plays

* Notes start and end on their sample. A note whose on and off fall together still opens its gate for a millisecond.
* A note past the program's `polyphony`, or past `SynthOptions::max_voices` (64; 48 in a browser) for the whole synth, takes the voice that is missed least:
  one that was let go, then one only the pedal holds, then the quietest; the lowest key and notes under 30 ms old come last. The taken
  voice fades out over 2 ms on its own while the new note starts on a spare one. Of one key two notes sound at most: the one struck and the one before it, dying away. A
  patch with a `piano` or a `tines` node has one string to a key: the last note gives way at once in the treble, over a quarter of a second in the bass.
* A note that was let go can be given up over 10 ms once it has died away far under the rest of the music (`SynthOptions::unheard_db`, `--unheard` of
  `midi_render` and `midi_costs`). It is off, so every voice rings to its end: what it saves is little. 72 dB under the mix, where a model of masking says that nobody hears
  what is gone (music at 80 dB SPL), it is 2 % of the instructions; 66 dB, 3 %, with tails that may just be heard missing in the pauses of a few songs; 54 dB, 6 to 9 %, with tails that
  are missed. One-shots ring to their end in any case, as some begin softly and swell, and so does a synth that is played live.
* Volume and expression follow the MMA's curve (`40 log10(value / 127)` dB), pan its equal-power law; all of them, the sends and the macros glide in 4 ms, the pitch wheel in 2 ms.
* The channels are added up and pass one gentle stage: above half of full scale the level gives way by 4 to 1 (2 ms, back in
  250 ms), and what still peaks is rounded off under 1. A song that stays under that is not touched.
* Reverb (controller 91, 40 at the start as in GM2) and chorus (93, 0 at the start) are one effect each for all channels. They sleep when nothing rings in them.
* A synth is built with at most 192 engines, each channel being sure of 8, whatever a file asks for. What is left out is in
  `missing()`: a program is played by the nearest that was built, a drum is silent.

**What it costs** (release, a Ryzen 9 5950X shared with other work, 48 kHz):

| | voices, most and mean | engines | built in | of real time | worst block of 2667 us |
|---|---:|---:|---:|---:|---:|
| the middle one of 496 songs, their first 30 s | 14, 8 | 4 | 8 ms | 2.5 % | 0.3 ms |
| one that nine in ten cost less than | 42, 27 | 16 | 26 ms | 5.5 % | 1.1 ms |
| the dearest | 56, 38 | 10 | 15 ms | 8.8 % | 1.3 ms |
| all sixteen channels at once, more than songs ask for (`--dense`) | 64, 55 | 22 | 38 ms | 13.5 % | 1.2 ms |
| the same with `max_voices` 32 | 32, 30 | 22 | 38 ms | 8.2 % | 0.9 ms |
| the dearest in wasm (node, `test/native_cost.mjs`) | | | 64 ms | 10 % | 0.8 ms |
| one a little over the middle, in wasm | | | 70 ms | 3.6 % | 0.6 ms |

At 96 kHz the shares double: `--dense` takes 26 %, with a worst block of 1.2 ms out of 1.33, so give a synth fewer voices there.

The shares are by the clock, which other work on the computer moves (the songs ran six at a time). `midi_costs` counts instructions instead, which it does not: the 496 songs
take 342 million for a second of sound on average, the dearest 995 million, and eleven dear ones of 27 voices, their first 15 s, 696 million.

A voice of the bank that sounds alone in its engine takes 6 to 13 us of a 2667 us block (10 for the middle program, 6 for the middle drum), an engine with nothing to play none. The
chorus of the mixer (oversampled) takes 150 us a block while a channel sends to it. An engine takes 1 to 4 MB (strings 2.7, an
organ 1.9, a trumpet 0.8) and 1 to 4 ms to build at the default polyphony; the 47 drums of General MIDI are 27 MB together, the ten a song strikes some 7.
The bank itself is read once, at the first song or synth, in about 20 ms (it is part of the wasm module's 7.6 MB, 2.2 MB gzipped).

**Limits.** Attack, decay and release time (controllers 72, 73, 75) are read and not played: changing an envelope of a sounding engine
makes a dip in the sound. The reverb and chorus *types* a GS, XG or GM2 file asks for are ignored, as are poly and mono aftertouch destinations (GM2's
controller routing), GS drum-map edits by NRPN and XG's effect kits. Channel 10 (9 here) plays drums unless the file says otherwise by GS or XG. A file for more than
one MIDI port has sixteen channels here: what plays on a second port moves to channels nothing else uses, while there are any. A live synth in the mixer takes three-byte messages, no system exclusives.

### Notes played from memory

A song plays most of its notes more than once. With `SynthOptions::recordings` a synth keeps what its voices play and plays it from
memory when the note comes again. It is **off** unless you turn it on, and meant for a song that goes round:

```rust
let options = SynthOptions { recordings: Recordings::On { megabytes: 64 }, ..SynthOptions::default() };
let player = MidiSongPlayer::new(sequence, &bank, rate, &options)?;
let saved = player.synth().recordings();               // notes played from memory, made into takes, live; bytes used
```

Of all the instructions the songs take without it, this is saved (the median of 21 songs, eleven of the dearest and ten from the middle, and the least and the most of a song):

| | first time through | second | third |
|---|---:|---:|---:|
| 64 MB | 15 % (-1 to 52) | 30 % (6 to 77) | 32 % (8 to 84) |
| 32 MB | 12 % (0 to 51) | 21 % (3 to 76) | 25 % (6 to 81) |

Songs with few long notes that vary gain the most, slow music for a full string section next to nothing.

* **It is no cure for peaks.** The dearest block of a round is 8 % cheaper the first time and 19 % the second in the middle one of these songs, and in the worst 4 % dearer the first time and
  no cheaper the second: most notes of a first round are recorded, which takes a little more than to play them. What a machine can only just play, it still can only just.
* **Memory** is taken once, when the song is loaded, by every song that has the option: 64 MB is good in a program of its own, 32 MB in a browser, where a
  module never gives memory back and the song is built on the audio thread (it takes 20 to 35 ms more). Who builds the next song while the last one plays needs it twice there, 64 MB in all.
  When it is full, notes that come often make room for themselves, and the others are made as always.
* **`songs::open_song` and the worklet** build their synths with the defaults: they have no recordings until somebody gives them a switch. (A worklet that was built with 32 MB as the default saved the same share.)
* **What a recording is.** The voice as it leaves its patch, for one key, bend, position of the wheel and of the macros the patch uses, and the velocities that are within 1.4 dB of each other
  (109 to 127, 50 to 57; half of that where the tone follows them closely). Within them the level is corrected by what was measured of the patch, and a test holds each sound to within 1 dB of that.
  Level, pan, volume, sends, the patch's effects, the pitch wheel and which voice gives way to which stay live.
* **A note may be shorter than its recording.** It goes over to the recorded release in 8 to 48 ms, longer the slower that is. A bar of wood, a bell or a drum rings on as if nothing were, and the noise of the
  hand on an upright bass is as loud after a long note as after a short one. What a patch does was measured, too.
* **It is not the same sound twice.** Patches that vary from note to note have two or four recordings of a note, which take turns, and notes that are struck together never share one: two trombones on one note stay two. Still,
  the same file, bank and seed give other samples than without the option (and the same ones each time). Of 441 channels of these songs, in the first and the second round, 438 are as near to the live ones as
  two live performances with different seeds are to each other (0.3 dB in the mean spectrum, 0.5 dB in the level); the others are up to 0.4 dB further away in the spectrum or 0.6 dB in the level. Nobody has listened to them yet.
* **What stays live**: whatever is played by hand (messages on top of the song, previews, `MidiSynthSource`), notes that glide, are bent on their way or get aftertouch, programs that play one note at a time, patches
  with an LFO that runs on between the notes (50, 51, 80, 81, 86 to 90, 93 to 95), oversampled ones, a part from the moment its engine is edited, and what comes after the first 65,536 notes of a song. A held note whose patch or
  controllers are moved by hand goes over to its patch in 60 ms, which begins the note again beside it: strings and choirs are 2 to 3 dB softer for 50 ms, an organ 3 dB louder for 25. (With every voice of the part taken it is a gap of 6 ms.)

**The measured laws** are in `midi/recordings/laws.rs`, one line for each sound of the crate's bank, by the hash of its patch. A patch that is not in it (another bank, a DX7's voice, a sound you changed) is recorded for each velocity by
itself, so it sounds right and saves less. Whoever changes a patch or a node of the bank has a test that fails, `the_laws_are_those_of_the_bank`, until the table is written again:

```
LAWS_WRITE=1 cargo test --release -p cubed-mixer --features songs --lib the_laws_are      # a minute and a half
```

`cargo run --release -p cubed-mixer --features songs --example midi_recordings -- --megabytes 64 --rounds 3 song.mid ..` says what it saves of your songs, round by round.

### The bank of the crate

`MidiBank::general_midi()` has all 128 programs, 102 variations (those of GS and GM2, and electric guitars, basses, lutes, harps and zithers that these do not know) and 166 drums in nine kits (Standard, Room, Power, Electronic,
Analog, Dance, Jazz, Brush, Orchestra), all synthesised: there is not a sample in it.
It is written by a program, one module for each group of instruments (`crates/mixer/examples/gm_bank/`), and a test holds the file to it: change
the source and run

```
cargo run --release -p cubed-mixer --features songs --example gm_bank            # writes src/midi/general_midi.json
cargo run --release -p cubed-mixer --features songs --example gm_bank -- out.json --only keys
```

The sounds were fitted by measurement, note by note, to a free sampled set (FluidR3, used for comparison only), and every program's level to its part in a
mix (`BALANCE` in `main.rs`). Nobody's ears have been over them all. The furthest from the reference are the telephone, bird, helicopter and gunshot (124, 123, 125, 127), the glockenspiel, music box, clarinet and tubular bells.
The acoustic pianos (0, 1, 3) use `bloom` to let low partials build under the hammer. A shared `sympathetic` effect
lets other strings answer through the bridge. Set its `damper` above zero to make MIDI CC64 lift those dampers.
Intermediate pedal values change the resonance continuously. The usual threshold of 64 still decides which released keys stay held.
The effect's own `pedal` holds the dampers up without a foot: the one that is further down counts, and `damper` may change while it plays
(`AudioEngine::set_pedal` tells the effects where the foot is).
The acoustic guitars (24, 25) and harp (46) leave their sympathetic strings open.
The string ensembles (48, 49) and the tremolo strings (44) use `bow_pressure` to soften the high partials as the bow settles and to let friction die before the string on release.

The guitar harmonics (31) sound two octaves above what is written, as those of the old modules do.
The wheel of the organs (16 to 18) is the lever of their rotary speaker. An organ's percussion sounds on every note, not only on the first of a phrase.

`cargo run --release -p cubed-mixer --features songs --example midi_render -- song.mid out.wav [--bank bank.json]` renders a file and
prints its instruments, levels, voices and cost; `--dense` plays a synthetic song on all sixteen channels. The tests play folders of real files if `CUBED_MIDI_FILES` names one.

`midi::presets(source)` lists the sounds for an editor (programs and variations, kits, their single drums, the game sounds, the voices of the DX7's factory cartridges, and the classic synths; `None` for all) and `midi::preset_json(id)` gives one
as a patch document that stands alone, with its `playing`; a kit is one patch with a `kit` in it.

A DX7's sounds are a bank too: `Dx7Voice::read(&file)` reads what the instrument sends (`.syx`: cartridges of 32 voices, single
voices, several in one file), and `dx7_bank(name, &voices, &gains)` makes a `MidiBank` of up to 128 of them, whose program 0 is
the first. Next to msfa, the open engine that was measured on the instrument, the 256 factory voices are 0.6 to 0.7 dB apart
at the median over 24 bands and all of a note's time, at soft, usual and hard keys, and nine in ten under 2.3 dB. What differs on
purpose: no sidebands that come back as noise, no constant offset, and a voice whose last level is not silence fades in eight
seconds and does not sound for ever.

### The classic synths

Other synthesizers are done in the way of the DX7, from the settings of the instrument: each is a source of its own for `midi::presets` (`PresetSource::title` is
its name for a person, `is_ready` says whether it is in the lists) with original sounds in its style. `midi::voice_bank(name, &file)` reads the voices of a
file as the instrument sends them, a DX7's too, whichever it is; `midi::classic_bank("juno106")` is a synth's own sounds as a bank, a program each, and
`midi_render song.mid out.wav --bank juno106` plays a file on them (or on `--bank voices.syx`).

An editor that keeps such files has `midi::VoiceFile`: `VoiceFile::read(&bytes)` lists the sounds of a file, however many (a bank ends at 128), and `patch(&FileSound { index, name, db, unison })` makes
the patch of one, as `preset_json` does, under a name and as loud as you say. The bytes may be anybody's: what is damaged, foreign, empty or larger than 4 MB gives an error in plain words.

Eight of the sounds are arpeggios, the last in the lists of four of the synths (none of the instruments had an arpeggiator): Rain Ladder, Carousel
Lamps and Scattered Stars (Juno-106), Stair Runner and Octave Engine (Prophet-5), Glass Escalator (CZ-101), Loom of Wood and Night Gallop (TX81Z). A sound of
any of them becomes one with an `arpeggio` in its `sounds.json`.

**General MIDI on one of them.** `MidiSet` names what a MIDI song is played on: `Studio` (the bank of the crate) or all 128 programs on one synth, as if it were the sound card:
`AdLib`, `Sid`, `Dx7`, `Tx81z`, `Cz101`, `Juno106`, `Prophet5`. `MidiSet::bank()` is its bank; `SongOptions::midi_set` plays a song on it. The lists are `crates/mixer/src/midi/general/<name>.json`
(`general.rs` describes them): for each program a sound of the synth, its octave, what is changed of its envelope and brightness, and its level. The sounds were chosen by their kind, then measured against our own program over the keyboard, so that a song's mix holds; the drums are the synth's own kits, or the TR-808's. `tests/midi_sets.rs` holds every program to its
note and its level.

A song goes from one set to another **while it plays**, keeping its place, its keys, its pedals and its volumes: ask the source for `song_sounds()` before the mixer has it, build the synth off the
audio thread (`SongSounds::build(bank)`, or `begin_on(set)` and `SynthBuild::step`, an engine at a time) and send `SongData::Synth`. It takes over at the next block; the one before dies away in 0.4 s and comes back with
a later `SongData::Nothing`, to be freed. Struck and plucked notes that have sounded for a quarter of a second are not struck again. In the worklet that is the message `songSounds` (and `midiSet` on `'song'`): a song gets
its engines one at a time between two quanta, with a rest after each that is twice as long as it took, or between two chunks of sound if a worker plays it ahead, and nothing breaks off. `begin_on`
reads no more of a set than the song needs (2 to 8 ms in node; the whole of one took up to 34). Over 99 songs the longest piece of a change, reading or engine, was 15 ms, and a dense song had its new
sounds after 0.1 to 0.3 s.

A MIDI file asks for a reverb and a chorus channel by channel (controllers 91 and 93; 40 of 127 of the reverb where it says nothing). `SongControl::SendEffects(false)` takes both away while it plays, in a
fade of 20 ms, and `SongOptions::midi_effects` from the start (`midiEffects` on `'song'`): it is then the song that asks for none, to the sample.

Each has a folder in `crates/mixer/src/midi/classics`, whose `mod.rs` describes the files. Its patches are written by
`cargo run --release -p cubed-mixer --features songs --example classics` (a file for each synth), its list by the test `presets_table` with `PRESETS_WRITE=1`.

What a voice costs for a second of sound at 48 kHz, all of them measured alike: the MIDI player on a desktop processor, less the same song without its notes; and in the worklet's module in node, as a share of the time there is.
A held voice, or a drum struck twice a second, with what still rings of the stroke before:

| | million instructions | million cycles | worklet |
|---|---|---|---|
| DX7, `fm6` | 28 to 31 | 12 to 13 | 0.4 % |
| General MIDI's saw lead, three oscillators | 35 | 14 | 0.4 % |
| Juno-106 | 25 to 37 | 11 to 24 | 0.2 to 0.5 % |
| CZ-101 | 30 to 34 | 11 to 12 | 0.3 % |
| Prophet-5 | 46 to 50 | 27 to 34 | 0.8 to 1.0 % |
| SID: one oscillator; two or three; three through the filter | 14 to 22; 21 to 34; 39 to 50 | 5 to 10; 7 to 10; 13 to 19 | not measured |
| SID at twice the rate: one oscillator, two, three | 28 to 34, 34 to 47, 60 | 10 to 11, 11 to 14, 16 | not measured |
| TX81Z, one voice; two together | 26 to 33; 61 | 11 to 17; 33 | 0.5; 0.9 % |
| AdLib: two operators; four; two voices in the middle; on two sides | 17 to 20; 20 to 23; 20; 27 | 4 to 6; 6; 6; 8 | not measured |
| AdLib: hat and snare of either kit; crash | 17 to 35; 80 to 104 | 5 to 11; 28 to 33 | not measured |
| TB-303, its only voice | 51 to 87 | 29 to 42 | 0.8 % |
| TR-808: closed hat, snare, bass drum | 19, 36, 42 | 11, 20, 30 | 0.4, 0.7, 0.9 % |
| TR-808: open hat, cymbal | 61, 206 | 39, 98 | 1.0, 3.5 % |
| the kit "Analog": bass drum, cymbal | 29, 54 | 12, 20 | cymbal 0.6 % |

#### CZ-101

The Casio CZ-101 and its kin (CZ-1000, 3000, 5000, 1 and 230S) have one format. 48 sounds of our own: basses, leads, brass, strings, pads, keys, bells, plucked strings and effects. All of it is one
node, `phase_distortion`, whose settings are the numbers of the instrument's panel. The arithmetic of the waves, the envelopes, the vibrato and the noise is that of its sound chip (NEC's µPD933, as MAME's
model describes it, and the firmware's annotated listing for what the keys do), corrected in two places where recordings of a CZ-1 say otherwise. A number of a level is 0.5 dB, 64 dB from the loudest to
silence, where MAME has 78. A resonance goes `(depth + 8) / 64` times through the cosine in a cycle, at most `limit / 64` (the limit is where the chip stops bending on that key), where MAME has one turn more.
Next to those recordings the partials up to 13 kHz are 0.1 to 0.3 dB apart in the mean for each wave, the noise 0.7 and a ring modulation, held note against note, 0.1 to 0.2 dB (from one pair of voices to another the instrument itself is 25 µs apart, which is up to 1 dB); next to a model of the
chip that counts as it does, 260 tones of the factory are 0.05 to 0.07 dB apart at the median over 24 bands and all of a note's time, on three keys. `midi::voice_bank` reads the tones as the instruments send them, with a CZ-1's names and what
its velocity does to the level and to the wave (not to the pitch; how much a step of it is has no source).

What differs on purpose: the waves are worked out at twice the chip's 40 kHz and without its 2048 steps a cycle, which leaves the partials and takes 20 to 50 dB off what lies between them (the switch `grain` has the chip's way); each note has
its own vibrato; and the velocity, which a CZ-101 does not know, can open the wave (`vel_wave`, 4 octaves from the softest to the hardest at 1). Brightness (`bright`, controller 74: 3 octaves up or down) moves the top of any wave's spectrum as a filter's cutoff would, as far up as the chip
bends on that key; resonance (71) is how much one line does to the other where they are modulated, and `width` puts the two lines to the sides. A voice of a sound is a tone in hexadecimal or an object of settings: `classics/cz101/mod.rs`.

#### Juno-106

A voice is the 18 bytes the instrument stores and sends for a patch: sixteen sliders and two bytes of switches. `midi::voice_bank` reads its dumps (`F0 41 30 ..`, one patch each, any number
in a file, and `F0 41 31 ..`, the panel), calls them by their places (A11 to B88: the format has no names) and plays them on the patch `juno`: a `dco_voice`, whose parameters are those sliders,
and a `bbd_chorus` behind the voices. The instrument's unison is on no patch: `{"patch": "..", "unison": true}` is a voice with all six on one key (the patch `juno-unison`). There are 37 sounds of our own, in the same form. The factory's patches are not here: they are Roland's.

The laws from slider to hertz and seconds are in `crates/dsp/src/modules/juno106_voice/laws.rs`, each with where it is from: Roland's Service Notes (July 1984: specification, adjustments, circuit
diagrams); how the voice processor's program goes about it, by the unofficial listing in [ErroneousBosh/j106roms](https://github.com/ErroneousBosh/j106roms) (fits of our own to what comes out of it;
the program is Roland's and nothing of it is here); figures that the notes of the [KR-106](https://github.com/kayrockscreenprinting/ultramaster_kr106) (GPL-3.0, no code taken) have measured on an instrument;
and measurements of our own on [SynthMania](https://www.synthmania.com)'s public recordings of factory patches. For the chorus there are the measured Juno-60s of
[pendragon-andyh/Juno60](https://github.com/pendragon-andyh/Juno60) and [jpcima/rc-effect-playground](https://github.com/jpcima/rc-effect-playground) too.

The filter sings within 2 cents of the adjustment's 248 and 992 Hz, its open slope is within 0.4 dB of four equal poles, the high-pass and the bass boost within 0.1 dB of the diagram's parts, and what
is not in tune with a note is 72 dB and more under it. Against the recordings, some of which also set it: of fifteen notes of nine patches the middle one has its harmonics within 1.3 dB (rms), a few
at full resonance miss by 5 to 14; the chorus's copies rise and fall by the same 0.42 and 0.71 % as the recorded ones; the noise is between 4.5 dB too loud and 9 too soft in the four patches it was
read from; a filter that sings under a loud sub does so at the recorded pitch within 0.6 semitones, but still 8 dB too loud against the sub. Six voices, as the instrument has, and no more unless a
program says so.

What differs on purpose: the velocity goes to the level by half of General MIDI's law (the instrument ignores it; `dynamics` of a program); the wheel is the bank's vibrato and not the LFO's; the
LFO's delay starts with every note and not only with the first after a rest; a key is heard at once and not up to 4 ms later. The chorus's hiss is there and turned off. A filter that sings above hearing
stops at 25 kHz.

A voice whose filter has resonance takes some 60 % more instructions than one without: each sample of it waits for the one before, and here each of its stages bends. The chorus costs 18 million instructions and 6 million cycles for each part that has one.

#### Prophet-5

After the instrument of Sequential Circuits (1978), with 44 sounds of our own. A voice is one node, `polymod`, because in this instrument
the parts act on each other within a cycle: oscillator B starts A anew, bends its pitch and width and opens the filter at audio rate. The node runs at twice
the rate, draws every corner of a wave band-limited at its place between two samples, also the ones that sync and poly mod make, and solves the filter with
its resonance in the same sample. The strongest false tone with a synchronised saw at 1 kHz is 91 dB under the loudest true one, with oscillator B's saw full
on the pitch 81 dB, its pulse 74 dB, its saw on the filter 69 dB. The main make of the filter is revision 3's (CEM 3320, `filter_kind` 0), since its circuit, the
maker's programs and the recordings that it was measured against belong together. The first two revisions' (SSM 2040, straight envelopes) is `filter_kind` 1:
four of our sounds have it, there was no recording to hold it against, and it costs a third more cycles.

The panel is in the instrument's own steps: a sound in `classics/prophet5/sounds.json` is an object of settings by name, 0 to 127, where 120 is a knob at 10
(`{"a_saw": 1, "mix_a": 112, "cutoff": 32, "sweep": 54, "f_attack": 54, ...}`; the names are in `panel.rs`), and what it does not name is at rest.
`voice_bank` reads the SysEx dumps of the instrument of 2020 and files of the 24 bytes a program took in 1978 (40 or 120 of them, as the memory held
them), so the maker's own programs play when you have their file; none of them are in this repository. What a knob does was worked out from
the service manual and the chips' data sheets, and what these leave open was measured in recordings of a revision 3
(`polymod`'s `circuit.rs` says which). Not from any source are the laws of the wheel, the spread between the voices at a given `vintage`, and the detuning of unison.

A program in unison is mono, legato and glides if its knob says so; of two keys the last one sounds, where the first instruments played the lowest. In the others
each voice glides from the note it played before. The modulation wheel does what the panel routes it to and nothing else, as far as the
instrument's does (a vibrato of an octave and a half at its end) or, in our own sounds, as far as their `reach` says; the shorter the reach, the straighter
the way there. Brightness and resonance follow controllers 74 and 71. The two switches of 2020 that send the keys' pressure to the filter and to the LFO are
read and not played: pressure is the wheel here, as with every other sound. Five voices on a key cost as much as five keys.

#### SID

The node `sid` is the chip of the Commodore 64 (1982), and every note has a whole one: three oscillators, the envelope and the filter. A chord of six is six chips. The chip is the one that plays the songs of `cubed-sid`; its settings are the numbers of its registers.
`chip` is a 6581 in five makes, three of them measured on a chip each, or an 8580, whose filter is even and opens to 12 kHz here (songs keep the ceiling of 4 kHz that GoatTracker plays them with).

A sound of that computer is a small program, run once a frame. The **wave table** says row by row which waveform sounds, at which note (from the key, a fixed one, or as before), for how many frames, and how far the pitch slides in each: an arpeggio is three rows and a loop, a drum
a frame of noise and then a pulse that falls. The **pulse table** and the **filter table** are lines from value to value beside the knobs, so a knob, a macro or a lane of a song moves the whole curve. With a vibrato, a first frame of its own and the three ways to begin a note on a voice that
still sounds (`restart`), that is what an instrument of GoatTracker has, and it comes out alike: the same registers in every frame as the song player's, and the same samples, for fourteen instruments on both chips (`crates/sid/src/instrument/tests.rs`).
The second and the third oscillator follow the first one's table at an interval, have a wave of their own, or only modulate: ring modulation and sync go round as they are wired in the chip, 3 to 1, 1 to 2, 2 to 3, and ParamMod2 sweeps the third.

A note begins with its frame, not with the next one of a clock. Its pitch is there from the first sample on, within half a step of the register (0.06 Hz). The register ends at 3849 Hz, a little under the highest B of its table; higher keys sound an octave or two lower. Glide, bend and vibrato
reach the pitch once a frame, as they had to, or smoothly (`pitch_steps` off). A key that comes up is heard at once.

What is the chip's and not a fault: a 6581 thumps where a note begins and ends, because its waves are not centred, and the thump dies away in some 50 ms; an envelope may wait up to 33 ms before it falls, when a slow rate was being counted (that is why a hard restart has two silent frames).
A note on a silent voice begins with an envelope that has nothing left to count, so it never comes late. In a sound of one voice every note is struck on the same chip, held or let go, and `restart` says how (the AdLib's go on alike). What is left out: the noise of the rest of the chip that comes through the filter, and the sound of the volume register.

Something can be played into the filter (`AudioInput0`), as into the chip's EXT IN: with `osc1` off the node is a SID's filter for any sound.

The chip goes from event to event (an envelope step, a shift of the noise, a register that is written) and not cycle by cycle, which is what makes a chip for every note possible: its counters are the same to the bit, its samples but for the last digit of what is all but silence.
A second of a held note takes 11 million instructions with a pulse wave, 16 to 17 with a saw or a triangle, 13 for a pulse through the filter, 33 with three saws and 36 with three of them through the filter (`fm6`, measured alike: 9.4); cycle by cycle one note was 350 to 410.

A sample is the mean of the chip's output over its time, as in the songs, so highs fold back: at 48 kHz the strongest false tone under 16 kHz is 51 dB under a saw at A3, 39 dB at A5, 34 at A6. A patch that is oversampled twice has 65, 53 and 49.

A sound in `classics/sid/sounds.json` is this in a short form, whose words are described in `classics/sid/mod.rs`:

```json
{"adsr": [0, 9, 6, 4], "wave": "noise@C5 |: pulse+0/4/7 :|", "pulse": "768 |: 1792*64 768*64 :|", "filter": "Low", "resonance": 10, "cutoff": "896 128*48", "osc2": "with +12 ~5"}
```

A word of `wave` is a step: a waveform or several (`tri`, `saw&sync`, in brackets with the key up), then `+7` semitones from the key, `@C5` a note whatever the key, `~40` a slide in steps of the register,
`*3` frames; `|: :|` goes round. `pulse` and `cutoff` begin at a number and go to others in so many frames.

There are 169 of our own: 21 basses, 20 leads, 19 arpeggios, 10 chords, 11 pads, 10 keys, 9 bells, 8 plucked strings, 9 of brass and strings, 18 drums, 20 effects, and 14 "modern" ones, which that computer could not have played as one of its voices:
chords of nine saws, filters and gates that go with the song's tempo, a synchronised oscillator that the velocity or an LFO sweeps, an echo behind the filter. 61 of them are the ones of this project's tracker, register for register, without the
silent frame that each of those began with. Those past the 128th are in bank 1 (controller 0). `sid/kit/0` is a drum kit with one oscillator to a drum on the 61 keys from 27 to 87, `sid/kit/1` the same with two or three where they make it fuller.
Clean keys, chords and bells are on the 8580, which has no thump. What is played high and has corners in its waves, 21 sounds, most of them leads, runs at twice the rate (`"fine": true`):
the strongest false tone of a pulse or saw lead at A5 is about 50 dB under the strongest true one, where it would be 30 to 45.
A sound is as loud as those of the other synths (-26 LUFS for a note at velocity 100; a short one is softer, so that its peak stays under -11 dBFS), a drum lies between the same key of the TR-808 and of the standard kit. Controllers 74 and 71 turn the
cutoff and the resonance where a sound has the filter on, and an equalizer behind the chip where not. Breath is what suits the sound: the pulse width, the pitch of the third oscillator where that is heard by sync or ring modulation, the
chip's own vibrato, or an echo. The wheel is a vibrato, of an arpeggio too.

`midi::voice_bank` reads the instruments of GoatTracker: single ones (`.ins`, versions 2 to 5 of the format), and all of a song (`.sng`; `.asid` too, this project's own). The reader plays an instrument's tables frame by frame and writes them as a voice. Against
the song player playing the same instrument the registers are equal in each of 1200 frames on three keys, or the voice says what it is without (`VoiceFile::left_out`): of the 226 instruments of fourteen songs that come with the program, 171 are equal.
The others mostly have a pulse table that drifts for ever or is longer than eight lines, a filter that changes its kind or its resonance within a note, or something that the song sets elsewhere, as a pulse width or the volume. A hard restart is read as a
note that begins from nothing, and does not come two frames late. None of those instruments are in this repository, and no sound of ours is out of a song.

What is known of the chip, and what in it is inferred, is in `crates/sid/src/revision.rs`, `voice.rs` and `filter.rs`, with the sources.

#### TB-303

The instrument stores no sounds, only patterns, and has no way to send them. So a voice here is its panel, the knobs from 0 to 10, and a pattern as a line of text:

```json
{"wave": "square", "cutoff": 3, "resonance": 8, "env_mod": 6, "decay": 4, "accent": 7, "tempo": 128, "pattern": "0 0! 12~ - = 3!~"}
```

A step is a note in semitones from the key that is held, `!` an accent, `~` a slide into the next, `=` a tie, `-` a rest. Without a pattern the keys play it, one at a time: a key struck at velocity 110 or
harder is an accent (`accent_from`; softer ones are all alike, as the instrument knows an accent or none), and a key pressed before the last is let go is reached by a slide of 60 ms, whatever the interval, with no new start of the envelopes.
An accent is louder, its envelope is short, and it charges a capacitor that opens the filter: the second and third in a row open it further, and the plain note after them is still bright.
For that a part of the MIDI player keeps the one voice from note to note where the patch has an `acid` node.

There are 32 sounds of our own: by keys, with a pedal, an amplifier or an echo behind them, and twelve patterns. Controllers 74 (brightness) and 71 turn the cutoff and the resonance from one end of the instrument's
knobs to the other, from wherever a sound has them at rest (`cutoff_hand`, `resonance_hand`: a sound that is set beyond the instrument stays there); the wheel makes the envelope deeper, breath the decay up to four times as long.
The sounds are levelled by a line with accents (-25.5 LUFS, no peak over -7 dBFS on one channel), as an accent stands 9 to 11 dB over a plain note.
The twelve go at the song's tempo, from the key on, and the filter's moves beside them go with it: `"follows": "key"` in their voice. `"beat"` lets a pattern stand on the song's beat instead, so that a key joins it
where the song is. A pattern that says nothing of it, as those that are read from a file, keeps its own `tempo`.
`midi::voice_bank` reads patterns for a close copy of the instrument (Behringer's TD-3), as system exclusive messages and as `.seq` files, with the knobs in the middle.

The parts are those of Roland's service notes of 1982. The filter was held against a simulation of its circuit, transistor by transistor (the partials of a saw within 50 dB of the loudest are 0.1 to 0.8 dB apart in the root mean square, 2.3 at worst, near the resonance), and the accents' voltages against the same.
The whole was then held against a recording of an instrument ("The Sound of Roland TB-303 for Wikipedia" on Wikimedia Commons, measured only): with nothing but the knobs fitted, the first twelve to sixteen partials over the first 0.3 to 0.4 s of a note are 0.8 to 2.1 dB apart, saw and square, plain and accented.
The simulation had the square a twentieth of a period too narrow; its width is the recording's (0.52 of a period at 76 Hz, 0.50 at 109, 0.45 at 215).
What is a choice: the resonance stops just short of singing (beyond 1 it sings), and the instrument's delay of 4 ms before each note is left out.
Nearly all that the voice costs is its filter, which runs at twice the rate.

#### TR-808

Roland's drum machine of 1980 has no recordings in it and no presets: a pulse strikes a few resonators or opens a few
transistors, and that is each sound. So the node `tr808` works out the circuits, from the values in Roland's service notes: bass drum, snare,
three toms, three congas, rim shot, claves, clap, maracas, cowbell, cymbal and two hats. `crates/dsp/src/modules/tr808/net.rs` turns a list of
resistors, capacitors and amplifiers into a filter; the transistors and diodes between them are solved for each sample. The velocity is the accent: 64 is a
trigger of 4 volts, the machine without one, 127 one of 14, and what it does to a sound follows from that: a tom starts up to 20 % higher, the maracas swell for longer.
(Under 64 the sound is only turned down; the machine has nothing there.) Beside recordings of one real machine half of the third-octave bands are within 1.4 dB and nine in ten
within about 5; a dozen values that no document gives were fitted to the same recordings. The metal runs at twice the rate and is dear: a cymbal costs as much as seven voices of `fm6`.

`midi::classic_bank("tr808")` has 32 sounds and three kits for the drum channel (`tr808/kit/0` and up): 0 is the machine with its knobs near the middle, 1 has long
drums that are driven, 2 is an early machine, with the snare and the clap of the first lots and parts that are a little off. The three hats cut each other. Each kit answers the 61 keys from 27 to 87, each at velocity 100 as loud as the
same key of the kit "Analog"; where General MIDI asks for what the machine does not have (a splash, bongos, wood blocks) one of its circuits is tuned to stand in.
"Boom Bass" and "Cowbell Keys" play melodies; every key of the bass starts and falls alike. Controllers 74 and 71 turn the tone and the decay of whatever a channel plays.
The kit "Analog" of General MIDI (program 25) is another, older one, and stays what it was.

#### TX81Z

The Yamaha TX81Z of 1987: FM with four operators, each with one of eight waves. All of it is in the node `fm4`, which runs at the rate of the chip
(55,930 Hz, a YM2414) and turns that into the host's, so that what folds back does so where it does in the instrument; `clean` runs it at twice the
rate. With `converter`, as here, it counts as coarsely as the chip and its converter (a YM3012) do, and its treble falls as at the instrument's outputs. A voice in
`classics/tx81z/sounds.json` has the numbers of the instrument's panel, how far the pitch wheel bends it and which of its notes glide among them, and two
voices may sound together, one on each side (`"both"`, `"apart"` in cents).

A file of the instrument is read whether it is a bulk dump of 32 voices (`VMEM`) or single ones (`ACED` and `VCED`); a DX21's, DX27's or DX100's is one too,
all sines. A dump of its performances (`PMEM`) is read if their voices are in the same file, the first 32 as its own bank, the ones after them as the
instrument's A to D: up to eight voices with their keys, detuning, volumes and outputs, together or in turns.

Next to a model of the chip that counts in its whole numbers, 128 voices of the instrument at three keys and three velocities are 0.11 dB apart at the median
over third octaves and all of a note's time (0.4 dB for a bank of effects, whose LFO is noise). Next to two recordings of the real one, the first 0.2 s are
0.2 to 0.3 dB apart at the median, and so is the brighter one to its half second. The other is a tone that darkens: from 0.2 s on its partials above the first
few are under the noise of its recording, some 68 dB below the peak, and there the two are 11 dB apart. What differs: that noise is left out; every note has
an LFO of its own, where the instrument has one for all notes of a voice, which a new key begins anew; a voice that still sounds is not cut to begin again;
and the breath controller is taken to be blown. Of a performance its effects (echo, panning, chords, whose settings are in a separate dump that is not read), the tuning tables and the
number of notes of each voice are left out, and the first voice says for all how notes glide and bend.

What is known of it is from the owner's manual, ymfm (Aaron Giles), nukeykt's study of the chip's die, raybellis' disassembly of the instrument's program
(github.com/raybellis/TX81Z) and the two recordings by cesaref (github.com/cesaref/TX81Z). Facts only: no code and no sample of these is here, no table
but one row in a test (the chip's detuning up the keyboard, which Yamaha's manual of the YM2151 prints), and none of Yamaha's voices.

#### AdLib

The node `opl` is a voice of Yamaha's YM3812 (OPL2: AdLib, Sound Blaster) or YMF262 (OPL3: Sound Blaster Pro 2 and 16), and every note has one of its own. Its settings are the numbers of the chip's registers,
except that a `level` of 63 and a `sustain` of 15 are the loudest. What it makes is what the whole emulated chip of `cubed-opl` makes of the same registers, sample by sample and to the bit: two operators, the four ways to connect
four, two voices with a side each (`mode`), the five drums (`drum`), with all waves, feedback, tremolo, vibrato and key scaling (`crates/opl/src/voice/tests.rs` plays both, with registers and keys that change at random). The chip itself is a port of ymfm.

A pitch goes to the chip as a player of the time sent it, as an octave from C to B and an F-number, so a note is up to 2.5 cents off at a C and 1.3 at a B; higher than G flat 8 (MIDI 114, 5.9 kHz) the chip does not go. What moves a note is written to it every 32 frames.
Tremolo, vibrato and the clock of the envelopes run on between the notes, as if one chip played them all: a chord trembles in step. The noise goes on where the voice last played it. A repeated note starts its waves anew and its envelopes from where they are.

An operator with `ksr` has faster envelopes up the keys, in two steps an octave, and `note_select` (register 0x08) says which half of the octave is ahead: off, G to B, as with Creative's and AdLib's players and Scream Tracker 3; on, C to F sharp, as with Adlib Tracker II, whose instruments then
have the speed on every key that they have there.

What a player did is here too, and is not the chip's: `velocity` and `vel_mod` take whole steps of 0.75 dB off the operators that are heard and off those that bend them, `modulation` moves the latter while a note sounds (ParamMod1), and a `table` of up to sixteen rows
gives each its note (from the key, fixed, or as before), its length and its modulation: an arpeggio is three rows and a loop. A note ends when the operators that are heard are silent, under a held key too. One that has no release would sound for ever; it is let go with a release of 8, some 0.3 s.

An OPL2 (`chip`) has four waves, one output and no voices of four. Two things more are different in it, and they are small. Its second operator hears the first one a sample late, which moved the partials of five voices by up to 0.6 dB up to C5, 2 dB at C6 and 5 dB at C7.
Its converter (YM3014) keeps ten bits of a number, which leaves a noise 57 to 60 dB under the note.

The chip runs at 49,716 Hz. The way to the host's rate is a filter of 24 taps: up to 20 kHz it is flat within 0.1 dB, and what is under 20 kHz folds back 70 dB down or lower. What the chip has above that, up to its own limit of 24.9 kHz,
comes back high up if at all: at 48 kHz a partial at 22 kHz is back at 20.3 kHz, 35 dB down, and one at 24 kHz at 22.3 kHz, 14 dB down; at 44.1 kHz one at 24 kHz is back at 20.1 kHz, 8 dB down, and at 18.4 kHz, 26 dB down. The chip's own aliasing, which is part of its sound, is left as it is.

A second of a held note takes 7.5 million instructions with two operators, 10 with four, 9.6 for two voices in the middle and 14 for two on two sides (`fm6` with its six operators, measured alike: 7.0). The filter is more than half of it.

`classics/opl/sounds.json` has the sounds. The first 128 are the programs of General MIDI, in their order, made for this chip, and kit 0 is their percussion (61 keys): `--bank opl` plays a MIDI file as a game of the time would have,
on a set that is free. Kit 25 is the chip's own five drums, tuned for 27 keys. After them come 93 more sounds: basses with feedback, leads, keys, organs, bells, brass, pads of four operators, plucks, chords in one key, arpeggios (rows of notes in the song's tempo, or as
fast as a player's clock), drums and effects. The macros do much the same on each: the wheel is vibrato, brightness how far the operators bend each other (where all of them are heard, the feedback), resonance the feedback and a little of the bending, and breath bends further, takes two voices apart or raises a drum. A drum has one note for all keys, and the wheel does nothing to it.

A voice is written as the registers are, an operator to a line (`{"op1": {"mult": 1, "level": 45, "env": [15, 6, 9, 7]}, "op2": {"env": [15, 3, 12, 8]}, "feedback": 6}`), or as the eleven bytes of the registers in hexadecimal. `classics/opl/mod.rs` has the form.

`midi::voice_bank("opl", &file)` and `midi::VoiceFile` read the instruments of the time, known by what is in the file:

| file | what the node does not do |
|---|---|
| `.sbi`, `.ibk`, also with two and four operators (`2OP`, `4OP`) | the echo and chorus some name |
| `.op2` (DMX, the `GENMIDI` of Doom), with double voices, fixed notes and fine tuning | |
| `.wopl`, `.opli` | the offset of the velocity; how its driver counts volume |
| Adlib Tracker II: `.a2i`, `.a2b`, `.a2w`, `.a2f`, and the instruments of an `.a2m`, with their macros | of a macro: the level of a heard operator, waves, envelopes and sides after its first row, notes struck again, what comes after the key is up, more than 16 rows |
| `.bnk`, `.ins` of AdLib | |
| the AdLib instruments of an `.s3m` | the drum kinds, which Scream Tracker did not play itself |

An instrument from a file is the same tone in the node as in `cubed_opl::audition`, which plays it as the songs do: every partial within 1 dB, the envelope within 2 dB over time (`classics/opl/tests.rs`). One thing differs: the node is in tune with 440 Hz, the
table of Adlib Tracker II is 9 cents under it. The reader sets `note_select` for that tracker's instruments. Doom's have it only where they play a fixed note from G to B. On its other notes an envelope with `ksr` is a step or two faster or slower than Doom's driver has it, 14 to 25 % of the time for each step,
because that driver splits a pitch at another note; so are those of `.wopl` and `.s3m` from C to F sharp, by one step.

**Where the sounds are from.** All of them were made here and are under this repository's licence. None is from a game, a tracker or a bank that came with a card or a driver. The free sets that exist were looked at and not taken: the README of DMXOPL (MIT) says that a few voices of
the set it replaces were kept and others made after sounds of games, Freedoom's (BSD) is made from it, and the set of the BSD systems names neither author nor licence. Any of them can be opened as a file. The 128 programs and the percussion were found by a search instead: a structure written by hand for each (which operator bends which, held or struck), whose numbers were then fitted to this crate's own General MIDI bank, itself synthesised, with the chip's emulation. The other 93 were written by hand.
Their levels and pitches were measured; nobody's ears have been over them all.

## Editing and writing tracker modules (a pattern editor's data layer)

`cubed_tracker::edit::ModuleDoc` holds a `Module` (MOD, S3M or XM) and edits it the way the original
trackers did, in the style of `PatchDoc`: typed methods and one JSON entry point, `apply(&Value) ->
Result<Value, String>`. Every change is checked against the format's limits and a change that does not
fit is refused with a message and leaves the module as it was (a failed `batch` leaves none of its
operations). `to_bytes(format)` writes the module (the module's own format only: nothing converts
between formats), `from_bytes` reads one, `ModuleDoc::new(format)` makes an empty one, `module()`
borrows the `Module` to play (`cubed_mixer::songs::open_module(doc.module().clone(), ...)`).

**Numbers.** Patterns, rows, channels, orders count from 0; instruments and samples as a cell names them
from 1 (0 is none); inside an XM instrument its samples count from 0. Ranges (`row0..row1`,
`channel0..channel1`) include both ends. **A cell** is `[note, instrument, volume, effect, param]`:

| field | meaning |
|---|---|
| `note` | 0 none, 255 key off, else a MIDI number (60 is middle C) in every format. MOD: C-1 (24) to B-3 (59), or seven octaves down to 1 when the module is not limited to ProTracker's periods. S3M: C-0 (24) to B-7 (119). XM: C-0 (12) to B-7 (107). Trackers count octaves differently: `info().note.octave_offset` is what to take from `note / 12` (MOD, XM 1: 60 is `C-4`; S3M 2: 72 is `C-4`, as ST3 shows it). `note_name`/`parse_note` do the text. MIDI 0 cannot be told from an empty note: a 7-octave MOD's lowest note is 1. |
| `instrument` | MOD, S3M: the sample number; XM: the instrument. Must exist. |
| `volume` | The volume column byte as the file holds it, 0 for none: 0x10-0x50 is volume 0-64; an XM's 0x60-0xFF are its volume-column commands. A MOD has none (use `C`). |
| `effect`, `param` | The command number as the file holds it: MOD and XM `0`-`9`, `A`=10 .. (XM: `G`=16, `H`=17, `K`=20, `L`=21, `P`=25, `R`=27, `T`=29, `X`=33), S3M `A`=1 .. `Z`=26. Operations also take the letter as text. A MOD's are 0-F; an S3M's `C` takes two decimal digits (ST3 drops others). |

A MOD cell also keeps the Amiga period; it follows the note (ProTracker's table) and `copy_range` adds the exact
period as a sixth number when a cell's is not the table's. Reads: `info()` (format, title, sizes, speed and tempo,
flags, note range, limits, history state), `rows(pattern, row0, count, flat)` (`cells[row][channel]`, or one flat
array), `order()`, `samples()`, `instruments()` (a MOD's or S3M's sample slots are instruments of one sample),
`sample_peaks` (min/max buckets for a waveform), `sample_wav`, `validate()` (what the format cannot hold, and what
the writer refuses). Every JSON edit returns `{"changed": {"patterns": [{pattern, row0, row1}], "layout",
"orders", "header", "channels", "instruments": [n], "instrument_list"}}` and its own fields.

**Operations** (`{"op": ..., fields}`):

| group | ops |
|---|---|
| cells | `set_cell` (`pattern`, `row`, `channel`, `cell: [..]` or any of `note`, `instrument`, `volume`, `effect`, `param`; notes may be `"C-4"`, `"off"`, effects letters), `clear_range` (+ `columns`), `insert_row` / `delete_row` (`row`, `count`, optional channel range; rows pushed off the end are lost), `transpose` (range, `semitones`, `clamp`, `instrument`; a note out of the format's range refuses the edit unless `clamp`), `copy_range` -> clip, `paste` (`cells`, `mode`: `overwrite` or `mix` which fills only empty fields; a cell the format cannot hold refuses the paste, one running past the pattern is cut and `clipped` says so) |
| patterns | `set_pattern_rows` (XM 1-256; MOD and S3M are 64; shortening over data needs `force`), `new_pattern` (appends), `duplicate_pattern`, `delete_pattern` (its orders go, later numbers shift) |
| orders | `set_order`, `insert_order`, `delete_order`, `move_order`, `set_restart` (XM; a MOD or S3M has none: use `Bxx`) |
| song | `set_speed`, `set_tempo` (a MOD has no header field: they become `Fxx` on the first row), `set_title`, `set_global_volume` (S3M), `set_flag` (`linear_frequency` XM; `amiga_limits`, `fast_volume_slides` S3M; `amiga_limits`, `vblank_timing` MOD), `set_channels` (MOD 1-32 by signature, 4 in the Soundtracker layouts; S3M, XM 1-32; dropping channels with data needs `force`), `set_channel` (S3M pan 0-15, mute), `set_mod_flavor` |
| samples | `set_sample` (`name`, `volume`, `finetune` MOD -8..7 / XM -128..127, `relative_note`, `pan`, `c2spd` S3M, `loop_kind` `off`/`forward`/`pingpong` (XM only), `loop_start`, `loop_len`, `adlib` registers; loops are fitted into the data, to whole words in a MOD), `import_sample`, `normalize_sample`, `reverse_sample`, `clear_sample`, `halve_sample` (every other frame: half the length, an octave up; the loop halves with it), `generate_wave` (sine, triangle, saw, square, pulse, noise), `generate_pulse` (a pulse whose width moves through the sample, baked into `cycles` cycles of `cycle_length` frames: `duty_start`, `duty_end` 1-99 %, `sweep` `up` or `pingpong`; the DAW's `generatePulse`) |
| instruments | `add_instrument` (XM with one empty sample, S3M an empty slot; a MOD's 31 are fixed), `remove_instrument` (cells that play it are cleared and later ones renumbered; refused while any does unless `force`), XM: `add_sample`, `remove_sample`, `set_instrument` (`name`, `fadeout` 0-4095, `vibrato_*`), `set_envelope` (`kind`, `enabled`, `points` as [tick, value] at most 12 from tick 0, `sustain`, `loop`), `set_keymap` (`from`..`to` as MIDI notes, `sample`, or all 96) |
| history | `begin_group`, `end_group`, `undo`, `redo`, `batch` (`ops`: one undo step, all or none) |

**Loading audio** (`import_sample`, Rust `import_sample(SampleRef, bytes, &ImportOptions)`): the audio is a WAV file
(PCM 8/16/24/32-bit, float; any channels, mixed down or one side via `mix`; the `smpl` loop is kept) or raw PCM
(`pcm8`, `pcm8u`, `pcm16`, with `rate` and `channels`); `data` is base64 in JSON. A MOD sample is resampled
(windowed sinc, or `linear` as the DAW does) to the Paula rate of the note it should sound at its own pitch
at (`note`, default C-2, 8287 Hz), 8-bit, whole words. An S3M keeps the rate as `c2spd` (or resamples to
`target_rate`; 8-bit by default, 16 with `bits`). An XM keeps the rate too, in the relative note and finetune
exactly as the DAW's `fromPcm` does (16-bit by default). Audio longer than the format holds is refused
(`truncate` cuts it); `normalize` scales to the grid's full scale.

**Undo and redo.** An inverse-change log (`edit/history.rs`): before an edit overwrites anything it records the
change that puts it back (a rectangle of cells, one pattern, the order list, a sample's fields, its data moved
out rather than copied), so typing a note costs one cell and a volume tweak on a 2 MB sample costs nothing for
its data. Applying a change returns its own inverse, which is how redo comes for free. `begin_group` /
`end_group` nest: one user action is one step; `undo()` / `redo()` return a `Changes` (pattern and rows,
`orders`, `header`, `instruments` ..., and the exact `cells`) to redraw, and do nothing while a group is open. The log is bounded by steps
(1000) and bytes (128 MiB), the oldest dropped first (`set_history_limits`); `revision()` counts every change.

**Live edits.** A song playing the module takes cell edits without reopening: after an edit,
`doc.live_edits() -> Option<Vec<CellEdit>>` is `Some` with the current content of each cell that changed when the
edit changed nothing but cell content (typing, clear, paste, transpose, insert or delete rows, a MOD's speed, and
undo or redo of those) and `None` for anything that moves the module's shape (patterns, orders, header, channels,
samples, instruments, or more than 1024 cells): open the edited module as a new song. `CellEdit` is field for field
`cubed_mixer::SongCell` (`pattern` number, `row`, `channel`, `note` 0/255/MIDI, `period`, `instrument`, `volume`,
`effect`, `param`), and `CellEdit::cell()` is what `Player::set_cell` takes. `{"op": "live_edits"}` returns the same
as `{"cells": [..] | null}`. A test keeps a `Player` in step with a `ModuleDoc` through an edit session and its
undo this way.

**Writers** (`write_mod`, `write_s3m`, `write_xm`, `write(&Module)`) are the inverses of the parsers:
`load(write(m)) == m` for every module a parser produced and every state an operation can reach (up to the
MOD's flags the file cannot hold, below). What a file cannot hold is an error naming the cell or sample: a
note outside a MOD's periods, effects over F in a MOD, a MOD pattern that is not 64 rows, a ping-pong loop in a
MOD or S3M, an odd-length MOD sample, more channels or patterns than the format, envelopes on an XM instrument
with no sample. Choices: samples are written at the narrowest width that keeps every value (S3M, XM: 8-bit on the
8-bit grid, else 16; a MOD's are 8-bit, which parsing guarantees); text is Latin-1 cut to the field; a MOD gets
`M.K.` (4 channels, limited to ProTracker's octaves), `N.T.`, `4CHN`, `6CHN`, `8CHN`, `10CH` ..., or its
Soundtracker layout (15 samples, 600-byte header; the file cannot say Soundtracker from Ultimate Soundtracker
or ProTracker-shaped, so the writer refuses a flavor that would load back as another: `set_mod_flavor` converts
to 31 samples first); its restart byte is 0x7F and a pattern past the last one played is kept by an order-table
entry beyond the song's end. An S3M is written with unsigned samples (format 2), its channel settings, pan table
and master volume rebuilt from the channel pans, mutes and AdLib channels, its order list from `orders` and
`jump_targets` (separators as 254, ended by 255; the first order edit folds the map into the `Bxx` jumps). ST3 plays
channels that share a hardware channel as one: a channel merged away on load stays empty and writes fine, one
with notes is refused. An XM is version 1.04, tracker name `FastTracker v2.00`, patterns packed as the DAW packs
them. `Module::differences(&other)` lists how two modules differ (it is how the writers are checked), and
`restart` is new in `Module` (the XM restart position, which `Player` now loops back to).

*Checked* (`tests/write.rs`, `tests/edit.rs`): `load(write(load(x)))` equals `load(x)` on the three synthetic fixtures
(their written bytes are pinned by hashes) and on 330 real songs (`CUBED_MODULES=<dir>`, searched recursively:
ProTracker, both Soundtracker layouts, S3M with separators and AdLib, XM); a random-operation soak (every operation
kind, grouped and not, on the fixtures, on empty modules, and with `CUBED_MODULES` on every real song) saves and
reloads after every step, undoes everything to the start and redoes to the end. `cargo run --example tracker_write`
writes a directory back, `tracker_diff` compares two directories by content, `tracker_edit` applies an operation list.

*Against the DAW's exporters* (`mod-writer.ts`, `xm-writer.ts`; the DAW's S3M exporter is a placeholder, so
`write_s3m` follows the format and the OpenMPT/ST3 files above): on 135 MODs 106 are byte-identical and 115 load to
the same module; the others differ where the DAW changes the song (it writes a Soundtracker module in the
31-sample layout, so the flavor and the sample count differ; it re-derives a few loops and periods; it keeps the
order table beyond the song's end and a truncated sample's header length where this writes what is there). On 113
XMs none is byte-identical and all 113 load to the same module: the DAW keeps the source's tracker name, each
sample's bit depth (this writes the narrowest exact width) and the points of a *disabled* envelope, which
`Module` does not hold (an envelope is `None` when off, so loading an XM drops them: a known limit).

*Not covered*: converting between formats (a MOD to an XM; `to_bytes` writes the module's own format);
S3M drum channels (channel settings 25-29 load as plain channels); the points of a disabled XM envelope; a MOD's
`vblank_timing` and `amiga_limits` are not in the file (loading derives them from the song, so an edit can make a
reload differ in those flags; `info().flags` and `set_flag` show and set them); an S3M pan that is not on the
pan table's 16 steps (or ST3's default left/right) is written as the nearest step.

## Editing Adlib Tracker II songs and OPL instruments (an Adlib editor's data layer)

`cubed_opl::edit::A2mDoc` holds an `A2mSong` (an `.a2m` file's song: 250 or 255 instruments, FM/arpeggio/vibrato
macro tables from version 9, patterns, the order list, the header) and edits it the way Adlib Tracker II does, in
the style of `ModuleDoc`: typed methods and one JSON entry point, `apply(&Value) -> Result<Value, String>`. Every
change is checked against what the song's *version* holds and a change that does not fit is refused with a message
and leaves the song as it was (a failed `batch` leaves none of its operations). `A2mDoc::new(opl3)` makes an empty
version-14 song (9 or 18 tracks), `from_bytes` reads one, `to_bytes()` writes it (the document converts nothing between
versions), `song()` borrows the `A2mSong` to play (`A2Player::new(&doc.to_bytes()?, rate)`).

**Numbers.** Patterns, rows, tracks (`channel`) and order positions count from 0; instruments, macros and macro
entries from 1 (0 is none in a cell). Every pattern of an A2M song has the same length (`pattern_len`, 64 before
version 9) and `tracks` tracks (9 in versions 1-4, 18 in 5-8, 1-20 from 9). **A cell** is `[note, instrument, effect,
param, effect2, param2]`: `note` 0 none, 255 key off, else a MIDI number from 12 (C-0, AT2's note 1) to 108 (C-8, note
97, which real songs use and AT2 plays as block 7's top), `60` is `C-4` (`info().note.octave_offset` is 1, as for
XM). A fixed note (version 9 up) is the number plus 128 (`set_cell` takes `fixed: true`; they are not transposed);
a note byte the format does not define reads as 256 plus the byte, so nothing is lost. `effect` is the command number
as the file holds it (0-9, then `A`=10 .. `Z`=35, then ``&%!@=#$~^`><``=36-47; versions 1-4 stop at `F`; the operations also
take the letter) in the song's own version's numbering, with its parameter byte; the second column is version 9 up.

Reads: `info()` (version, title, tracks, patterns, orders, restart, tempo, speed, timer rate, flags, limits, history
state, `playable`), `rows(pattern, row0, count, flat)` (`cells[row][track]`), `order()` (the pattern numbers before the
first jump marker, where that marker jumps to as `restart`, the `tail`), `instruments()` (every slot in brief),
`instrument(n)` (name, the eleven FM bytes, `voice` with both operators' fields, panning, fine-tune, voice type, the
FM macro summary), `macros()`, `macro(kind, n)`, `validate()` (what the version cannot hold; `validate_content()` skips
the writer), `copy_range`, `live_edits()`.

**Operations** (`{"op": ..., fields}`):

| group | ops |
|---|---|
| cells | `set_cell` (`pattern`, `row`, `channel`, `cell: [..]` or any of `note`, `instrument`, `effect`, `param`, `effect2`, `param2`; notes may be `"C-4"`, `"###"`, effects letters), `clear_range` (+ `columns`), `insert_row` / `delete_row`, `transpose` (range, `semitones`, `clamp`, `instrument`), `copy_range` -> clip, `paste` (`cells`, `mode`: `overwrite` or `mix`) |
| patterns | `set_pattern_len` (alias `set_pattern_rows`: the song's length, 1-256 from version 9; shortening over data needs `force`), `new_pattern`, `duplicate_pattern`, `delete_pattern` (its orders go, later numbers shift), `set_pattern_name` (version 11 up) |
| orders | `set_order`, `insert_order`, `delete_order`, `move_order`, `set_restart` (the first jump marker's target), `set_orders` (`orders`, `restart`) |
| song | `set_title`, `set_composer`, `set_tempo`, `set_speed`, `set_flag` (`update_speed`, `track_volume_lock`, `volume_peak_lock`, `tremolo_depth`, `vibrato_depth`, `track_panning_lock`, `percussion`, `volume_scaling`; version 5 up), `set_tracks` (version 9 up; dropping tracks with data needs `force`), `set_macro_speedup`, `set_four_op_tracks` (`mask` or `pair` + `on`; version 10 up), `set_lock_flags`, `set_four_op_instrument` (version 12 up), `set_rows_per_beat`, `set_tempo_finetune` (version 14) |
| instruments | `set_instrument` (`name`, `panning`, `finetune`, `voice_type`, `fm`, and the voice: `modulator` / `carrier` objects of `tremolo`, `vibrato`, `sustain`, `ksr`, `multiplier`, `key_scale_level` (`ksl`), `total_level` or `level` (63 loudest, as the DAW's slider), `attack`, `decay`, `sustain_level`, `release`, `waveform`, plus `feedback` and `connection`: `fm` or `additive`), `set_operator` (`operator` and the fields flat), `swap_operators`, `reset_instrument` (the plain sine voice), `clear_instrument`, `copy_instrument` (with its FM macro), `set_disabled_columns` (version 11 up) |
| macros | `set_fm_macro` (header fields and `steps: [{step, fm or voice fields, freq_slide, panning, duration}]`), `set_arpeggio_macro`, `set_vibrato_macro` (header fields and `data: [..]` from entry 1 or `entries: [{entry, value}]`), `clear_macro` |
| history | `begin_group`, `end_group`, `undo`, `redo`, `batch` (`ops`: one undo step, all or none) |

Every JSON edit returns `{"changed": {"patterns": [{pattern, row0, row1}], "layout", "orders", "header", "timing", "song",
"names", "instruments": [n], "macros": [{kind, macro}]}}` and its own fields. Every operation is checked: a range
(attack 0-15, level 0-63, key scale 0-3, multiplier 0-15, waveform 0-7, feedback 0-7), a version's own limits
(250 instruments and one effect column before 9, no panning before 5, no voice types before 9, macros from 9, pattern
names and disabled columns from 11, 4-op instruments from 12, rows per beat in 14), the 128 order positions, 64 or 128
patterns, a macro's loop and key-off positions against its length.

**Undo and redo.** The inverse-change log of `ModuleDoc` (`edit/history.rs`): an edit records the change that puts
back what it overwrites (a rectangle of cells, the order list, an instrument, one macro table, the header, the
names), so typing a note costs one cell and not the 1 MB songdata. `begin_group` / `end_group` nest; `undo()` / `redo()`
return a `Changes`; bounded by steps (1000) and bytes (128 MiB); `revision()` counts every change.

**Writer.** `to_bytes()` is `a2::write::write`: versions 9-11 aPLib, 12-14 LZH, 4 and 8 stored; versions 1 and 5
(SIXPACK) are written as the stored 4 and 8. *Checked* (`tests/a2m_doc.rs`): on all 266 fixtures (and every `.a2m` in
`CUBED_A2M=<dir>`) `A2mDoc::from_bytes(x).to_bytes()` loads back to the same song and saving that gives the same
bytes; a random-operation soak on one song of each version (1, 5, 9, 10, 11, 12, 13, 14) and on new ones saves and
reloads after every few steps, undoes everything to the start and redoes to the end; the bytes of two songs built by
operations are pinned by hashes (`cargo run -p cubed-opl --release --example a2m_edit -- in.a2m ops.json out.a2m` applies an operation list to a file or to `new`/`new3`). 19 fixtures have an order list that names patterns past the file's pattern count (Adlib
Tracker II plays them as empty, or from the rest of the file's last block): the document shows them, so such a song
saves with the larger count; no other song changes.

**Live edits.** (The mixer plays a document's song with `songs::open_a2m` and takes these as `SongControl`s: see "Song formats
under live control".) A playing `A2Player` takes what a document's `live_edits()` returns after an edit
(`Option<Vec<LiveEdit>>`) with `A2Player::apply_edit(&edit)`, in place and without allocating: cells (read when the row
comes), instrument data (a track that holds the edited instrument loads it again at its next instrument cell), FM,
arpeggio and vibrato macro tables (read as they run) and the tempo and speed. `None` means the shape moved (the
pattern list, the order list, the pattern length, the track count, the flags, the macro speed-up, lock flags, 4-op
pairs, or more than 1024 cells): open the edited song as a new player, seek it to where the old one is and swap them.
A note sounding now goes on with what it loaded; `OplAudition` is how an edit is *heard* at once.

**The instrument alone.** `OplInstrumentDoc` is the DAW's Adlib instrument editor without a song:
`OplInstrumentDoc::from_s3m(&Adlib::registers)` (or `new`, `from_a2m`) takes the same `set_instrument`, `set_operator`,
`swap_operators`, `reset`, `clear`, `undo`, `batch` operations; `s3m_registers()` is what to give
`cubed_tracker::edit::ModuleDoc`'s `set_sample` (`adlib.registers`) and `patch()` what the audition plays. An S3M's
OPL2 has the waveforms 0-3 and no name, panning, fine-tune or voice type: those are refused. `cubed_opl::fm` has the
shared types (`Voice`, `Operator`, `FmPatch`: the eleven FM bytes are the same in A2M and S3M).

**Audition.** `audition::OplAudition` plays an instrument with no song: a chip of its own with up to 18 voices, notes
loaded the way the song player loads them (same register order, the AT2 note table and fine-tune, the empty-envelope
workaround). `note_on(note, velocity, duration)`, `note_off(note)`, `all_notes_off()`, `set_patch(&FmPatch)` (a live
edit: sounding notes are rewritten at once), `render(&mut left, &mut right)` (writes over the buffers, allocates nothing),
`peak()`. It maps one to one onto `cubed_mixer::Source` (`render` -> true) and `SourceEvent::{NoteOn, NoteOff,
AllNotesOff}`; a patch edit needs a message of 11 FM bytes, panning and fine-tune. Percussion voice types and 4-op
pairs play as plain 2-op voices.

**Playback control** (`A2Player`, beside `seek`, `set_mute_solo`, taps): `status()` (order, pattern, row, tick, speed, tempo,
timer rate, a rows counter that a seek bumps, frames, loops, ended), `set_loop(A2Loop::{None, Pattern, Range})`,
`set_mute(track, on)` / `set_solo(track, on)`, `set_levels_enabled` + `track_levels(&mut out)` (each track's peak,
falling 24 dB a second, as the tracker `Probe`'s), `apply_edit`. `seek` and everything above allocate nothing now
(`Chip::reset`, `Resampler::reset`, `A2Engine::restart` reset in place): `cubed-rt-check` runs them on the audio-thread
path.

## Editing and writing AHX / HVL songs (a tracker editor's data layer)

`cubed_ahx::edit::AhxDoc` holds a `format::Song` (AHX `THX` or HivelyTracker `HVL`) and edits it the way the trackers
do, in the style of `ModuleDoc`: typed methods and one JSON entry point, `apply(&Value) -> Result<Value, String>`.
Every change is checked against the format's limits and a change that does not fit is refused with a message and
leaves the song as it was (a failed `batch` leaves none of its operations). `to_bytes()` writes the song,
`from_bytes` reads one, `AhxDoc::new(format)` / `create(&json)` make an empty one, `song()` borrows the `Song` to play
(`AhxPlayer::from_song(doc.song().clone(), rate, stereo)`).

**The model.** A song is a list of *positions*; each names, for every channel (AHX 4, HVL 4 to 16), a *track* and a
*transpose* (-128..127 semitones). A track is `track_length` (1-64) rows of steps; tracks are shared, so two positions
can play one and editing it edits both (`make_unique`, or `"unique": true` on an edit, gives a cell a track of its
own). Track 0 is the track every empty cell points at: while it is blank it takes no writes. *Instruments* (1 to 63,
numbered without gaps) have a volume, wave length, envelope (attack, decay, sustain, release as frames and levels),
filter sweep limits and speed, square sweep limits and speed, vibrato, hard cut, and a *PList* (up to 255 rows, one
program of rows that picks pitch, waveform and two commands per tick, with its own speed). Limits: 1000 positions, 256
tracks, 63 instruments, 255 subsongs and the file's 16-bit string table offset, which caps the whole song at 65,535
bytes before its names (`info().size`; growth past it is refused, shrinking never is).

Positions, tracks, rows, channels and PList rows count from 0; instruments from 1 (0 is none). Ranges include both
ends. **A step** is `[note, instrument, fx, param, fxb, fxb_param]`, always six numbers (`fxb`, HVL's second effect
column, is 0 in AHX, which refuses anything else): `note` 0 none, 1-60 C-1 to B-5 (MIDI is `note + 23`), 61-63 C-6 to
D-6 (the engine plays them as 60; an HVL step cannot hold 63, that byte marks a blank step in the file); `fx` 0-F,
`param` 0-255. Operations take `"C-3"`, `"C#2"`, `"---"` as well as numbers (`note_name`, `parse_note`). **A PList row**
is `[note, waveform, fixed, fx0, param0, fx1, param1]`: waveform 0 (keep) to 4 (triangle, sawtooth, square, noise),
commands 0-5, C, F in AHX and 0-F in HVL (a version-0 AHX file keeps only the low nibble of command 4's parameter).

Reads: `info()` (format, version, name, channels, counts, speed multiplier, `limits`, `size`, history state),
`rows(track, row0, count, flat)`, `position_rows(position, row0, count, flat)` (`cells[row][channel]` plus the tracks and
transposes: what the pattern grid draws), `positions(first, count)`, `tracks()` (usage and blank flags),
`instruments()` (with how many steps play each), `instrument(n)`, `plist(n, row0, count, flat)`, `validate()`,
`instrument_bytes(n)` (the wire form `AhxPlayer::replace_instrument` takes). What an instrument's controls draw is
simulated with the replayer's own code, so a drawing cannot drift from what plays: `envelope_curve(n)` (the level
per tick and where each stage ends), `waveform_shape(waveform, wave_length, square_pos)` (one cycle before any filter),
`sweep_trace(n, kind, frames, sign, start)` (the filter's or the square's position per tick) and `vibrato_curve(n,
frames)`. Every JSON edit returns `{"changed":
{"tracks": [{track, row0, row1}], "positions": {first, last}, "position_list", "layout", "header", "restart",
"instruments": [n], "plists": [{instrument, row0, row1}], "instrument_list"}}` and its own fields.

**Operations** (`{"op": ..., fields}`; `<track>` is `"track": n` or `"position": p, "channel": c`, optionally with
`"unique": true`):

| group | ops |
|---|---|
| steps | `set_step` (`<track>`, `row`, `cell` or any of `note`, `instrument`, `fx`, `param`, `fxb`, `fxb_param`), `clear_range` (+ `columns`), `insert_row` / `delete_row` (rows pushed off the end are lost), `transpose` (range, `semitones`, `clamp`, `instrument`; a note outside C-1 to B-5 refuses the edit unless `clamp`), `copy_range` -> clip, `paste` (`cells`, `mode` `overwrite` or `mix`; a step the format cannot hold refuses the paste, rows past the end are cut and `clipped` says so) |
| tracks | `set_track_length` (shortening over steps needs `force`), `alloc_track` (`copy_of`, `append`: reuses an unused blank track unless `append`), `compact_tracks` (drops the unused ones and renumbers) |
| positions | `assign_track`, `set_transpose`, `make_unique`, `insert_position` (`blank`, `duplicate`, `duplicate_unique`) / `delete_position` / `move_position` (each returns `map`: how old positions moved, and the restart and subsong starts follow), `set_restart`, `set_subsongs` |
| song | `set_name` (Latin-1: NUL removed, anything above U+00FF becomes `?`), `set_speed_multiplier` (1-4), `set_mix` (HVL: `mixgain`, `defstereo`) |
| instruments | `add_instrument` (fields over the DAW's default saw note), `set_instrument` (`n` and any fields, the envelope as an object), `copy_instrument` (`from`, `to` or a new one), `clear_instrument`, `rename_instrument` |
| PList | `set_plist_row`, `insert_plist_row` / `delete_plist_row` / `duplicate_plist_row`, `clear_plist_range`, `copy_plist` / `paste_plist` (rows past the end are appended), `transpose_plist`, and the editor's shortcuts `set_start_waveform` (row 0's waveform is "the instrument's waveform"), `set_start_filter`, `enable_sweep` (PList command 4 on row 0, and the square wave for a square sweep) |
| history | `begin_group`, `end_group`, `undo`, `redo`, `batch` (one undo step, all or none; a multi-channel selection is a batch of one op per channel) |

**Undo and redo** are an inverse-change log (`edit/history.rs`), as in `ModuleDoc`: before an edit overwrites anything it
records the change that puts it back (rows of a track, a position's entry, the header, an instrument's fields,
rows of a PList), so typing a note costs one step, not the song. `begin_group` / `end_group` nest; `undo()` /
`redo()` return a `Changes` to redraw; the log is bounded by steps (1000) and bytes (128 MiB), the oldest dropped first
(`set_history_limits`).

**Live edits.** After an edit, `doc.live_edits() -> Option<LiveEdits>` says whether a player that holds the song as it
was can follow without being reopened, and `doc.apply_live(&mut player, &edits)` does it (call it from a message
handler: it allocates what it appends):

| what changed | live? | what the player does |
|---|---|---|
| a step (typed, cleared, pasted, transposed, rows inserted or deleted) | yes | `AhxPlayer::set_step`: read when the song reaches the row (the row playing now is not retriggered) |
| a position's track or transpose | yes | `set_position_entry`: refreshed at the next row |
| the restart position | yes | `set_restart` |
| an instrument's fields, envelope, sweeps, vibrato, PList | yes | `replace_instrument`: a voice holding it takes the PList rows and the envelope's stage lengths and levels at once, what a trigger copies (volume, wave length, vibrato, hard cut, PList speed, sweep set-up) at its next trigger |
| a track or an instrument added at the end (a cell given its own track), and their undo | yes | `push_track` / `pop_track`, `push_instrument` / `pop_instrument` (room for 256 tracks and 64 instruments is reserved when the engine is made) |
| a rename, the song's name | yes, nothing to do | names make no sound |
| the track length, `compact_tracks`, positions inserted, deleted or moved, the speed multiplier, the HVL mix, the subsong list, or more than 1024 steps at once | no (`None`) | `AhxPlayer::reload_song(doc.song().clone(), place)` swaps the edited song in place and carries the playhead through `PositionMap::apply`; or open a new player |

A test keeps a player level with the document through an edit session (every kind of edit, its undo and redo) and checks
that after a seek it renders what a fresh player of the edited song renders.

**Writers** (`write::write(&song, base)`, `write_with(&song, &Origin)`, `write_instrument`, `convert_hvl_to_ahx`) are
the parser read in reverse, and port another_synth's `serializeAhx` and `convertHvlToAhx`. HVL is read and written by
the same model as AHX (`Song::format`), so `AhxDoc` edits both and `to_bytes()` writes the song's own format;
`to_ahx_bytes()` converts an HVL song to AHX when it fits (4 tracks, one effect column, notes and instruments up to 63,
AHX-writable instruments, no `EF1` in a version-1 song) and says why when not. `Origin` holds what the parse forgets
(the blank-first-track flag, the loader-ignored instrument bits) and is read from the file a song came from
(`AhxDoc::from_bytes` does it); without one the writer guesses. A parse normalisation is not undone: a restart at or past
the position count is stored as the last position, an AHX subsong start past the end as 0, a version-0 filter-toggle
parameter loses its high nibble, an HVL step written out in full but all zero becomes the one-byte blank escape. Names
are Latin-1 (the parser used `from_utf8_lossy` before, which turned every byte over 0x7f into U+FFFD and read the next
instrument names from the wrong place).

*Checked* (`tests/ahx_write.rs`, `tests/ahx_edit.rs`): `parse(write(parse(x))) == parse(x)` on all 127 fixtures with and
without the file, and 124 of 127 come back byte for byte (the rest differ in a trailing byte, a missing final NUL, and a
version-0 filter nibble); a random-operation soak (every operation kind, grouped and not, refused ones included) on a new
AHX, a new HVL, `karma.ahx` and an HVL fixture saves and reads back as itself after every step, undoes to the start and
redoes to the end. Against the DAW's `ahx-writer.ts` (`examples/ahx_write_check` writes a directory; the DAW's writer was
run over the same files with its own esbuild bundle and `cmp`): all 127 outputs are byte-identical, both with the base
file and without it, and the conversion refuses the same 22 HVL songs with the same words. `CUBED_AHX_SONGS=<dir>` adds
your songs to the round-trip tests.

*Not covered*: the DAW's instrument presets (`ahx-presets.ts`; a host adds one with `add_instrument` and its fields);
removing or swapping instruments (they would renumber every step: clear the slot instead); changing an HVL song's
channel count; HVL songs wider than 16 channels have no document (the engine never plays past 16; they still parse and
write); subsongs are a list of start positions only.

## Live control of a playing AHX / HVL song

Everything below is in `cubed-ahx` (`AhxPlayer`, `AhxEngine`); `cubed-mixer` (`songs::open_ahx`, `AhxSongPlayer`) and the worklet forward it ("Song formats under live control").
Nothing allocates after the first block of a size (`tests/ahx_control.rs` in `cubed-rt-check` runs every control
through blocks, with and without hi-fi, and counts).

| Call | What it does |
|---|---|
| `play()` / `pause()` / `resume()` | `resume` starts a song that has played to its end from the top. A paused song is silent apart from an audition |
| `seek(position, row)` | (existing) replays the subsong to there without mixing, now in place: no allocation |
| `loop_positions(first, last)`, `loop_rows(position, row0, row1)`, `loop_off()`; `set_loop(Loop::{None, Position, Positions, Rows})` | Repeats a position, a run of positions (the last wraps to the first) or rows of one position. It does not move the playhead: seek first. The song plays on until it reaches the loop. A `Bxx` out of the loop wraps to its start, one inside it is kept, `Dxx` keeps its row inside a rows loop, and a looping song never reaches its end. Kept across seeks and rewinds. (The old `set_loop_position(true)`, loop whatever position is playing, is unchanged.) |
| `set_mute(ch, on)`, `set_solo(ch, on)` (and the existing mask call) | A muted channel keeps running unheard; with any solo only soloed channels are heard |
| `play_position()`, `play_row()`, `play_tick()`, `rows_started()`, `status() -> AhxStatus` | Where the tick rendered last was (the transport itself has already moved on at a row's last tick). `status`: playing, audition, song end, position, row, tick, speed (ticks per row), speed multiplier, rows started, frames, version |
| `set_levels(true)`, `levels(&mut [f32])` | Each channel's peak, linear (1.0 full scale), then the audition's: the loudest wave sample the channel could make of its volume, pan and the mix gain at the latest tick (a bound), falling 24 dB a second; a muted channel reads 0 |
| `audition_on(instrument, midi, velocity, duration_frames) -> bool`, `audition_off()`, `audition_active()`, `audition_plist_row()` | Plays an instrument (1-based) at a MIDI note (24 is C-1, 83 is B-5) on a voice of its own, mixed over the song or alone while it is stopped, whatever is muted. It has its own tick clock, plays through the plain oscillators (hi-fi or not), is centred, runs the envelope, sweeps, vibrato and PList, and ends after its release; `duration_frames` 0 holds it until `audition_off`; a new note cuts the last |
| `attach_probe(Arc<AhxProbe>)` | `render` publishes the status and levels at the end of every block into atomics (`AhxProbe::status()`, `levels()`, `alive()`), readable from any thread; the position is one packed word so a row, tick and speed always belong together |
| `set_step`, `set_position_entry`, `set_restart`, `push_track`, `pop_track`, `push_instrument`, `pop_instrument`, `replace_instrument` | The live edits above |
| `reload_song(song, place)` | The rebuild: a new engine for an edited song, keeping mute and solo, loop, levels, hi-fi and the transport state, put at `place` |

## Editing and writing SID songs (a GoatTracker-style editor's data layer)

`cubed_sid::edit::SidDoc` holds a `SidSong` (the DAW's `.asid` document) and edits it in GoatTracker's
own model, in the style of `ModuleDoc`: typed methods and one JSON entry point, `apply(&Value) ->
Result<Value, String>`. A song is **three orderlists per subsong over one pool of patterns**: an
orderlist entry is `(pattern, transpose, repeat)`, the voices run independently, patterns are shared by
number, and **instruments point into four shared step tables** (wave, pulse, filter, speed). Every change
is checked against GoatTracker's limits (1-128 rows in a pattern, 208 patterns, 63 instruments, 255 rows
per table, 254 orderlist entries, 32 subsongs, repeat 1-16, commands 0-F, envelope nibbles 0-15, gate
timer 0-63) and a change that does not fit is refused with a message and leaves the song as it was (a
failed `batch` leaves none of its operations). Three voices only: the crate does not play GoatTracker's
six-channel (dual SID) songs and refuses to read them. `from_bytes` reads a `.asid` or a GoatTracker
`.sng` (GTS5, GTS!) by its magic (`from_sng` takes the chip and speed a `.sng` cannot say),
`to_asid_bytes()` and `to_sng_bytes()` write them, `SidDoc::new()` / `with_options` make GoatTracker's new
song (one subsong, a blank 64-row pattern per voice, instrument 1 a plain pulse), `song()` borrows the
`SidSong` to play (`SidSongPlayer::new(doc.song().clone(), rate)`).

**Numbers.** Patterns, rows, voices (0-2), subsongs, orderlist entries and **table rows count from 0**;
instruments count from 1, as a pattern row names them (0 is none). **Table pointers are GoatTracker's, 1-based
with 0 meaning none** (instruments' `wave_ptr`/`pulse_ptr`/`filter_ptr`/`speed_ptr`, the parameter of commands
8/9/A and 1-4/E, wave-table commands, `FF xx` jumps): table row 0 is what a pointer calls 1. Ranges include
both ends. **A pattern row** is `[note, instrument, command, param]`: `note` 0 none, 1-93 C-0 to G#7 (the note
table index plus one), 126 key off, 127 key on (a MIDI number is `note + 11`, `info().note.midi_offset`;
operations also take `"C-4"`, `"off"`, `"on"` or `midi`); `command` 0-15 (`info().commands` names them and says
what the parameter means; operations also take the hex digit as text); `param` 0-255.

Reads: `info()` (texts, chip, speed multiplier, tempo, counts, the note numbering, limits, command names,
history state), `rows(pattern, row0, count, flat)`, `patterns()` (length and how many entries play each),
`orderlist(subsong, voice)` / `orderlists(subsong)` (entries, restart and the rows each plays),
`instruments()` / `instrument(n)` (every field, and `uses`, the rows that name it), `tables()` /
`table(kind, row0, count)` (the tables belong to the song, not to a subsong), `validate()` (what the writers
refuse, and warnings for what plays oddly: a command naming a table row past the table, a volume above F),
`copy_range`. Every JSON edit returns `{"changed": {"patterns": [{pattern, row0, row1}], "layout", "orders":
[{subsong, voice}], "subsongs", "header", "instruments": [n], "instrument_list", "tables": [{table, row0, row1}],
"table_layout"}}` and its own fields.

**Operations** (`{"op": ..., fields}`; `subsong` defaults to the one shown, `select_subsong`; `voice` is 0-2
or `"all"`, and with `"all"` a `pattern` list gives one per voice):

| group | ops |
|---|---|
| cells | `set_cell` (`pattern`, `row`, `cell: [n,i,c,p]` or any of `note`, `midi`, `instrument`, `command`, `param`), `clear_range` (+ `columns`: `note`, `instrument`, `command`), `insert_row` / `delete_row` (`row`, `count`; rows shift inside the pattern and fall off the end, or with `grow` / `shrink` the pattern gets longer or shorter), `transpose` (range, `semitones`, `clamp`, `instrument`; a note that would leave C-0..G#7 refuses the edit unless `clamp`), `copy_range` -> clip, `paste` (`cells`, `mode`: `overwrite` or `mix` which fills only what is empty; cut at the pattern's end, `clipped` says so) |
| patterns | `set_pattern_rows` (1-128; cutting rows that hold data needs `force`), `new_pattern` (appends), `duplicate_pattern`, `delete_pattern` (later patterns shift down and every orderlist entry follows; refused while an orderlist plays it unless `force`, which removes those entries) |
| orderlists | `set_order` (`index`, any of `pattern`, `transpose` -64..63, `repeat`), `insert_order`, `delete_order`, `move_order` (`from`, `to`), `set_restart` (the entry a voice loops back to: GoatTracker's `RST`); the restart stays on its entry when entries come and go |
| subsongs | `add_subsong` (a copy of `copy_of`, or a new one with three blank patterns), `remove_subsong`, `select_subsong` (not an edit) |
| instruments | `set_instrument` (`name`, `attack`, `decay`, `sustain`, `release`, `first_wave`, `gate_timer`, `hard_restart`, `no_gate_off`, `vibrato_delay`, the four pointers), `rename_instrument`, `clear_instrument` (GoatTracker's new instrument, no tables), `add_instrument` (with a plain pulse's wave and pulse rows appended for it, or `tables: false`), `clone_instrument` (appended, or over `to`; its table rows are copied too, jumps inside the copy moved with it, so editing the copy never changes the original), `delete_instrument` (rows naming it refuse the delete unless `clear_uses`; later ones are renumbered in every pattern) |
| tables | `set_table_row` (`row` = the length appends), `insert_table_row` / `delete_table_row` (every instrument pointer, `FF xx` jump, wave-table command ($F1-F4, $F8-$FA, $FE) and pattern command (8/9/A, 1-4, E) that names a later row follows its data, as GoatTracker's table editor and the DAW's do; a reference to a deleted row names the row that took its place), `clear_table_row`, `remove_unused_table_rows` (rows nothing reaches go, the rest is renumbered) |
| header | `set_title` / `set_author` / `set_copyright` / `set_texts` (latin-1, 32 characters), `set_model` (`"6581"`, `"8580"`), `set_speed_multiplier` (1-16), `set_tempo` (1-127), `bake_tempo` (below) |
| history | `begin_group`, `end_group`, `undo`, `redo`, `clear_history`, `batch` (`ops`: one undo step, all or none) |

**Undo and redo** are an inverse-change log (`edit/history.rs`, as `ModuleDoc`'s): before an edit overwrites
anything it records the change that puts it back (a run of rows, one pattern, one orderlist, one instrument,
one table, the header), so typing a note stores one row and a table row insert the tables, instruments and
patterns it moved. Applying a change returns its own inverse, which is how redo comes for free. `begin_group` /
`end_group` nest; `undo()` / `redo()` return a `Changes` to redraw and do nothing while a group is open. Bounded
by steps (1000) and bytes (128 MiB); `revision()` counts every change. Choosing the subsong shown is not undone.

**Live edits.** A song that is playing the document takes some edits in place and needs a new player for the
rest. After an edit, `doc.live_edits() -> Option<Vec<LiveEdit>>` is `Some` when the change was one of these:

| live (give each to `SidSongPlayer::apply_live`) | needs a new player (`None`) |
|---|---|
| a pattern row (typing, clear, paste, transpose, insert or delete rows that keep the pattern's length, and their undos), heard when the voice next reads it | a pattern's length (`set_pattern_rows`, `grow`, `shrink`), the pattern count, an orderlist (entries, repeats, transposes, restart), a subsong |
| an instrument's fields (not its name), heard from the next note that starts (envelope, tables, vibrato) | the instrument list (an instrument added or deleted, which also moves rows) |
| the content of a table row, heard where the table next reads it | a table's length (rows inserted, deleted, appended, removed) |
| the chip model (switched in place) | the start tempo or the speed multiplier (read when the player is made) |
| the texts (nothing is played: `Some(vec![])`) | more than 1024 changed rows |

To rebuild: `SidSongPlayer::new(doc.song().clone(), rate)`, `seek(subsong, voice, order, row)` to the old player's
`status()` and swap it in (the old voice fades out under it, as with modules). `{"op": "live_edits"}` returns the
same as `{"edits": [..] | null}`. A test keeps a player in step with a document through 300 random edits this way.

**The `.sng` writer** (`goattracker::export(&SidSong) -> Result<GtExport {bytes, notes}, SongError>`,
`SidDoc::to_sng_bytes()`; GTS5, a port of the DAW's `gt-sng-write.ts`). A `.sng` is GoatTracker's memory image, so
nothing is repacked: the tables are written whole (count, left column, right column) and every pointer is written
as it is; patterns shared by number with a pattern-end row; instruments in number order (25 bytes: AD, SR, the
four pointers, vibrato delay, gate timer with its two flags, first-frame wave, name); orderlists compiled to
GoatTracker's byte stream, where a transpose is written when it changes (and at the restart entry, when the end of
the list would otherwise leave another transpose running into the loop: GoatTracker keeps it), a repeat when above 1,
then the pattern, the end mark and the restart byte. **What is lost or refused**, relative to the `.asid`: the chip
model and the speed multiplier have no field (written anyway; `notes` says so: GoatTracker takes them from `-E` and
`-S`); a start tempo other than 6 is refused (GoatTracker starts every song at 6), and `bake_tempo` moves it into
an `F` command on row 0 of voice 1's first pattern of every subsong (frames per row = tempo x multiplier, as the player starts it;
refused if that row has a command or the value does not fit 3-127; the first pass plays as before, and where a voice wraps the command sets the tempo again, as GoatTracker plays it); a transpose beyond -16..+14 is refused (the
document holds -64..63); an orderlist that needs more than 254 bytes with its repeats and transposes is refused; a
NUL in a text is refused; a text of the full 32 characters is written with no terminator (`notes`); a song that
breaks the model is refused first. Nothing else is lost: `import(export(song)) == song` given the two hints.

*Checked* (`tests/sng_write.rs`, `tests/ops_oracle.rs`, `tests/edit.rs`, `tests/edit_soak.rs`): the written bytes
are **byte-identical to the DAW's writer on every one of its 194 demo and fixture songs** and on the synthetic
fixtures and `.asid` songs here (`fixtures/goattracker/oracle_write.ts`, `expected_sng.json`;
`CUBED_SNG_WRITE_ORACLE=<json>` runs a corpus the same way), with the DAW's refusals; `load(write(load(x)))`
equals `load(x)` on the fixtures and on a corpus (`CUBED_GT_SONGS=<dir>`: 194 songs) and the bytes are pinned by
hashes; the table and instrument edits (insert/delete rows, clone, delete, new instrument, remove unused rows) save
the same `.asid` as the DAW's own edits on 24 cases x 194 songs (`oracle_ops.ts`, `ops_cases.json`,
`CUBED_OPS_ORACLE=<json>`): 4644 byte-identical, and 12 differ for two reasons that are fixes, not gaps: the DAW
remaps `FF xx` in the *speed* table as if it were a jump (there it is data: a fast slide), and on deleting a row it
clamps a pattern command that names a row past the table's end to the last row, which would give it a meaning
it did not have; a random-operation soak (every operation kind, grouped and not, valid and not, on the fixtures, on
empty songs and, with `CUBED_GT_SONGS`, on every song) checks after every step that the song saves as a `.asid` and
a `.sng` and loads back equal (or is refused for a reason a `.sng` really has), that a refused operation changed
nothing, and that undoing everything lands on every state between and redoing lands on the end.

**Playing it, and controlling the player** (`SidSongPlayer`, plain Rust, nothing allocates after
`SidSongPlayer::new`: `crates/rt-check/tests/sid_controls.rs` counts every audio block of a run that calls each of
these):

| Call | What it does |
|---|---|
| `seek(subsong, voice, order, row) -> Result<(), SeekError>` | Moves to the moment `voice` is about to read `row` of the pattern at orderlist position `order` (its first play): the song is replayed silently from the top, so the tempo, the other voices (they are where the song has them at that moment), the tables and the filter are right; the chip keeps running, so sounding notes carry on until a row retriggers them. About 0.02 us a frame replayed (a 5-minute song's end in 0.4 ms, release); `SEEK_MAX_FRAMES` bounds it. A place that does not exist, or is too far, moves nothing. `seek_row(song_row)` is the same by song row; both keep loops, masks and auditions |
| `set_loop(SidLoop {voice, start, end})`, `loop_orders(voice, first, last)`, `set_loop_rows`, `set_loop(None)` | Repeats a range of one voice's rows (`SidSong::order_rows` gives the rows of orderlist entries): at `end` every voice goes back to where it was when `voice` reached `start`, from a copy of the sequencer taken when the player first passes `start`, so a repeat is free and exact, tempo and tables included. A loop set inside or past its range replays to its start once. It does not move the playhead: seek first |
| `set_voice_loop(voice, Some((first, last)))`, `set_voice_loop(voice, None)`, `voice_loop(voice)` | Repeats orderlist entries `first..=last` of ONE voice while the others play on; each voice has its own, and `set_loop` works beside them. The voice's own state (row, repeat, tempo, note, effects, wave, pulse and vibrato tables) is copied when it first reads the range's first row and put back at its end: exact. The filter, funktempo and a tempo command another voice sets for all are shared and not put back: approximate where a song uses them inside the range. A loop set inside or past the range jumps back at the end of the voice's next row (one silent replay of the song's start to the range's, once). `frame()` takes the loops' jumps as `render` does |
| `set_mute_solo(mute, solo)` | Masks of the three voices, a bit each; with any solo only soloed voices are heard (a voice both soloed and muted is not); muted voices read 0 in the taps and peaks; the song keeps playing all three |
| `audition_on(voice, instrument, note)` / `audition_off(voice)`, `set_preview(bool)` | Plays instrument `instrument` (1-based) at note table index `note` (0 = C-0 .. 92 = G#7) on a voice, as a song note: envelope, first-frame wave and its wave, pulse, filter and speed tables running, vibrato after its delay, then released by `audition_off`. In preview mode the sequencer is off and any voices can be auditioned at once (a chord): no song needed. Over a playing song the voice is taken (its rows are not read, its counter runs on) until `audition_off` |
| `status() -> SidStatus` | Per voice the orderlist position, pattern, row and tick (frames played of the row, 0 on its first) of the row it started last; the tempo (frames per row of the reference voice), `song_row` / `song_rows` (counted for the reference voice, `ref_voice()`), subsong, loop / preview / audition / mute / solo, frames played |
| `peaks() -> [f32; 3]` | Per voice the loudest recent sample of its own signal (the tap: after its gain, before the filter), falling 24 dB a second after it; the mix's scale (`chip().tap_full_scale()` is a full voice's) |
| `attach_probe(Arc<SidProbe>)` | Shares the status and peaks with other threads: `SidProbe::new()` (off the audio thread), then `probe.status()` and `probe.levels()` from anywhere; atomics, no lock; a sequence counter keeps a frame's three voices together; `status().version` changes whenever anything shown moved |
| `apply_live(&LiveEdit) -> bool` | One live edit (above) in place; `false` when the place does not exist or the change is not valid for the song |

`render_taps` hands the voices' taps to the caller (the channel scopes): the player always renders with taps,
which costs nothing measurable (47.9 against 47.8 us a block). The mixer and the worklet call these through `songs::SidPlayer` ("Song formats under live control").

*Not covered*: dual SID (six orderlists per subsong); GoatTracker 1 (`GTS!`) is read but not written; the
`.sng` of a song with a start tempo other than 6 (refused, `bake_tempo`); the DAW's flat "song-wide pattern"
view of a GoatTracker song (`flat.ts`, a UI projection that the DAW compiles back to orderlists): this layer is
GoatTracker's own orderlists, which a Lua editor can show per voice (PSID/C64 playback is `cubed_sid::psid`, below).

## Playing PSID and RSID tunes (C64 `.sid` files)

A C64 `.sid` is not a song but a program: 6502 code that, called once per video frame (PSID) or from
its own interrupts (RSID), writes the SID's registers. `cubed_sid::psid` runs that code on an emulated
C64 and plays the writes on the crate's SID chip. It is a port of another_synth's
`src/audio/tracker/psid/` (`mos6510.ts`, `c64.ts`, `psid-file.ts`, `psid-runner.ts`), which was tuned
against real tunes, so what it plays is what the DAW plays. Plain Rust, no allocation while it renders,
native and `wasm32`.

```rust
use cubed_sid::psid::{PsidOptions, PsidPlayer};

// Build off the audio thread: the tune's init routine runs here.
let mut player = PsidPlayer::new(&bytes, 48_000.0, PsidOptions::default())?;   // the start song
// On the audio thread, any block size:
player.render(&mut out);                                // mono, the chips' mix
player.render_taps(&mut out, [&mut v0, &mut v1, &mut v2]); // and the first chip's three voices
player.render_stereo(&mut left, &mut right);            // the mono signal in both
```

| | |
|---|---|
| `PsidFile::parse(bytes)` | The header of PSID and RSID, versions 1-4: load, init and play addresses, songs, start song, per-song speed bits (`uses_cia(song)`), PAL/NTSC, the SID model(s), the second and third SID's address, name/author/released. A file this cannot run is refused with a reason (`PsidError`, the DAW's words): no magic, bad header, Compute!'s Sidplayer data (MUS), an RSID that is a BASIC program, an init that jams, hits a BRK or runs past 60 million cycles |
| `PsidPlayer::new / from_file` | Options: `subsong` (0-based; the header's start song when `None`), `model` (`Sid6581`/`Sid8580`; the file's tag, else a 6581, as HVSC's players do) and `kernal` (`Kernal::Extended`, the default, or `Kernal::Daw`: below). The chip runs at the file's clock (985 248 Hz PAL, 1 022 727 NTSC), so pitch and speed are the machine's |
| `render`, `render_taps`, `render_stereo` | Mono mix of the chips (taps: the first chip's voices); `render_taps` gives the mix `render` does, sample for sample |
| `ended() -> Option<EndReason>`, `song_end_reached()` | A tune has no length (nearly all loop for ever); the only end is a play routine or an RSID that jams the CPU, hits a BRK, or does not return from a play call in 2 million cycles. The chips keep sounding what they hold |
| `position_seconds()`, `frames()`, `subsong()`, `subsongs()`, `file()`, `sid_count()`, `chip(i)`, `chip_mut(i)` | Reading it; `chip_mut` is for a settings change (`set_revision`, `set_model`), not for clocking |
| `set_gain`, `set_mute_solo(mute, solo)`, `set_model` | Cheap controls, fine between blocks (rule of `SidChipPlayer::set_mute_solo`: bit `i` is voice `i` of every chip) |
| `restart(subsong)`, `seek(seconds)` | They run the tune again, so not for the audio thread. A seek runs the code to the target as fast as it goes, applies the writes of all but the last second to the chips at once and plays that second for real; a seek back restarts. Up to 1200 s |

**Design: the CPU runs live, inside `render`.** The alternative is to capture the tune's writes offline into
a register stream and play that (`stream`, which the worklet already uses for the DAW's TypeScript runner).
Running live wins: a 6510 costs about a million cycles a second of audio (the whole player, chip included, runs
35-60x real time on the 6510-heavy tunes of the corpus, `examples/psid_play`), a tune has no length so there is
nothing to capture to the end of and no limit to choose, a subsong change or a seek only runs the code again,
and an RSID that sets up its own interrupts works the same way. The price is that a tune's init routine (up to
60 M cycles, a fraction of a second at worst) runs in `new`: build the player on a loading thread.

**How a block is played.** The audio is cut into stretches of at most 600 chip cycles (a few dozen samples).
For each, `PsidRunner` runs the tune up to the stretch's last cycle, the SID writes it made come out stamped
with the cycle they were made on, `Chip::write_after` schedules them at those cycles, and the chip renders the
stretch (`Chip::cycles_in_next` tells how many cycles it will clock). Every write lands on its own cycle, so the
envelope's rate counter keeps running between two writes (the ADSR delay bug) as on a real C64, and the queues
in between never hold more than a stretch's worth: a main loop that stores to the SID every 5 cycles renders
without one allocation (`cubed-rt-check --test psid_alloc`). A host-driven play call that straddles the end of
a stretch is stopped where the cycle falls and goes on in the next (the DAW's runner runs it to its end; the
writes are the same).

**How a tune is driven** (as HVSC's SID file environment says, and the DAW does): a PSID with a play address
gets `init` called with the subsong in A and `play` once per tick, per video frame (19 656 cycles PAL) or per
CIA 1 timer A period when the header's speed bit says so (the period is read again after every call: Rubicon
reprograms the timer in its first play call), with `$01` set for the call address as libsidplayfp does and
interrupts off. An RSID, or a PSID with play address 0, is left to its own interrupts after init: the stand-in
KERNAL's IRQ entry (`$FF48`, `JMP ($0314)`), CIA 1 and 2 timers (timer B may count timer A), the VIC raster
interrupt, an NMI from CIA 2. **The machine** (`psid::c64`) is 64 KB of RAM with the 6510's `$01` banking, the
SID (voice 3's `$D41B`/`$D41C` modelled, since players use them as random numbers), CIA 1/2, the VIC's raster
(PAL 312 x 63, NTSC 263 x 65) and a small KERNAL of our own (no ROM images): its vectors and exits return, every
other routine is an `RTS`. The DAW's stand-in (`Kernal::Daw`) leaves two places of the real IRQ handler as `RTS`,
`$EA34` (after the clock update) and `$EA7B` (the keyboard scan), which many RSID tunes' handlers end by
jumping to; the default `Kernal::Extended` has them lead on to the acknowledge at `$EA7E` and the exit, and a
tune that does not use them runs exactly as in the DAW. **The CPU** (`psid::cpu`) is every NMOS opcode, decimal-mode ADC/SBC included, the
undocumented ones tunes use (SLO RLA SRE RRA SAX LAX DCP ISC ANC ALR ARR SBX, the NOPs, LAS, SHA/SHX/SHY/TAS,
ANE/LXA with `$EE`), the twelve JAMs, and the documented cycle counts with page-crossing and branch penalties.
A write is stamped with the cycle its instruction started on.

**More than one SID.** A v3/v4 file names a second and a third SID (`$D420`-`$D7F0`, `$DE00`-`$DFE0`); each gets
a chip of its own, the model from the header (else the first's), and the player plays their sum divided by the
number of chips (mono, so three chips never clip where one would not). Writes to a SID the file does not name are
mirrors of the first.

**What is checked.**

- The CPU, `src/psid/tests_cpu.rs`: ADC and SBC for every input in binary and decimal (decimal against Bruce
  Clark's sequences for the NMOS 6502), flags of every group, the documented cycle table of all 151 official
  opcodes plus page-crossing and branch penalties, the undocumented read-modify-write opcodes against their two
  official instructions, interrupts, JAM.
- The machine and runner, `src/psid/tests_runner.rs` (the DAW's own tests, ported, and more): banking, CIA timers
  (continuous, one-shot, B counting A), NMI, the raster counter and interrupt, the KERNAL IRQ and BRK paths, the
  runner's modes, retiming, overruns, jams, and the header parser.
- End to end, `tests/psid.rs`, on synthetic tunes written by `tests/fixtures/psid/make_fixtures.py` (a few lines of
  6502 each; **no real tune is ever committed**): the register writes with the cycles their instructions take
  (hand-counted), the CIA and raster interrupt tunes' periods, two chips, and the audio: the player in any block
  size equals a bare chip fed the same writes sample for sample, the notes sound at their pitches.
- Against the DAW: `tests/fixtures/psid/oracle.ts` runs the DAW's own `PsidRunner` over a list of tunes and records
  the first N seconds of writes to the first SID (cycle, register, value) as a count and a hash. `CUBED_PSID_ORACLE`
  makes `tests/psid.rs` compare. On HVSC 85 (61 157 `.sid` files, 10 seconds of the start song of each) **every
  tune's write stream is identical to the DAW's** (`Kernal::Daw`): the same files refused, the same failures, the same
  writes at the same cycles; and identical on the extended KERNAL for every tune the DAW plays, bar one that the
  DAW plays by luck (`3_Oversample.sid`, a sample player: its handler jumps into `$EA7B`, the DAW's run returns to
  stack garbage and writes the volume register 7 500 times in ten seconds, the extended one 73 700, a 7.4 kHz
  sample).

```sh
cargo test -p cubed-sid --test psid                       # the synthetic tunes
cargo test -p cubed-rt-check --test psid_alloc            # render, taps, controls: no allocation
DAW=~/src/rust/another_synth; cd crates/sid/tests/fixtures/psid
$DAW/node_modules/.bin/esbuild oracle.ts --bundle --platform=node --format=esm \
    --alias:another_synth=$DAW --outfile=$SCRATCH/psid-oracle.mjs
find ~/hvsc -iname '*.sid' | sort > list.txt
node $SCRATCH/psid-oracle.mjs oracle.json 10 list.txt     # the DAW's writes, 10 s of each
CUBED_PSID_ORACLE=oracle.json cargo test --release -p cubed-sid --test psid oracle
CUBED_PSID=~/hvsc CUBED_PSID_STRIDE=3 cargo test --release -p cubed-sid --test psid corpus_smoke -- --nocapture
cargo run --release -p cubed-sid --example psid_play -- tune.sid 1 30 out.wav   # speed and a WAV
```

`corpus_smoke` runs every tune of a folder (`CUBED_PSID_SECONDS`, `CUBED_PSID_STRIDE`, `CUBED_PSID_AUDIO` render
every n-th for real) and prints the tunes that do not play, grouped; `CUBED_PSID_STRICT=1` makes it fail on any
but a refused file. Both tests skip when their variable is unset.

**Known gaps.** HVSC 85, 61 157 tunes: 589 (1.0%) are RSID BASIC programs and are refused (they need the C64's
BASIC ROM, which is not ours to ship). The DAW's runner stops 444 others in their first ten seconds (0.7%: 362 hit a
BRK, 79 stop the CPU, 3 never return from a play call), 441 of them RSIDs, and 353 of those play on with the extended
KERNAL (the handler ends in the real handler at `$EA34`/`$EA7B`); 91 (0.15%) still stop or write nothing: a tune that
calls into the real KERNAL or BASIC (here every routine is an `RTS`), reads ROM contents, jumps into a loader's
address, or leans on timing the model does not have. Not modelled: sample playback through NMI handlers in a PSID
that has a play address (the host-driven call runs with interrupts off, as the DAW's does; a PSID with play address 0
and every RSID run their interrupts and do play samples written to `$D418`), PlaySID's own sample registers, the
VIC's bad lines and sprite DMA (a write is where the instruction count puts it, not where the cycles stolen from
the CPU would), CIA TOD, serial and ports, the keyboard and joysticks. The unstable opcodes use their common
behaviour. A tune has no stored length (HVSC's Songlengths database is not read): it loops until stopped.

## Importing PSID tunes as editable songs

A `.sid` is a program, not a score, but the DAW can turn one into a GoatTracker-style song the tracker edits, plays
and exports like any other, and `cubed_sid::psid::import` does the same here: a port of another_synth's
`src/audio/tracker/psid/` importer (`plan-psid-import.md`). The result is a `SidSong`, the crate's document, so
`SidDoc` edits it and writes it as `.sng` or `.asid`.

```rust
use cubed_sid::psid::import::{import, ImportOptions};
use cubed_sid::edit::SidDoc;

// Off the audio thread (and the UI's): it runs the tune.
let r = import(&bytes, &ImportOptions::default())?;       // Err(String): the true reason it cannot be one
r.song;                       // a SidSong
r.report.fidelity;            // how close the start song sounds to the original (None: not measured, or unpacked exactly)
r.report.notes;               // for the user: the speed, cut songs, subsongs left out, a second SID...
r.report.used_gt_unpack;      // GoatTracker's own song data read back, not transcribed
let (doc, report) = SidDoc::from_psid(&bytes, &ImportOptions::default())?;   // the same as a document
```

`ImportOptions { subsongs, max_seconds, measure, gt_unpack, kernal, cancel, progress }`: the subsongs to import (0-based, default the start song
first, then the rest, up to GoatTracker's 32), the capture cap per subsong (default 600 s of emulated time, as the
DAW), whether to measure the fidelity (default yes), whether to recognise GoatTracker's tunes (default yes), the stand-in KERNAL
(below), a cancel flag (`Arc<AtomicBool>`, read between a capture's ticks: the import ends with `"the import was cancelled"`) and a progress counter
(`Arc<AtomicU32>`, which the import raises and never lowers, in ten thousandths: `capture::PROGRESS_DONE` when it is done). The progress is an
estimate that a host shows as a bar, not a measure: a capture counts its emulated time over its cap, so a tune that repeats sooner (the
capture stops when the machine is in a state it was in before, which is most tunes) steps ahead to the next stage; the captures are the
first 85% (an equal share per subsong), building the song the next 3%, the fidelity measure (one step, from 88%) the rest; an unpacked
GoatTracker tune only counts the capture it makes to check the unpack. Unset, it costs nothing and the import is the same one
(`ImportResult` is `Send`, so a host runs `import` on a thread and reads the counter from another).
`ImportReport { fidelity, notes, warnings, used_gt_unpack, exact, subsong, frames, subsongs }`: `subsongs` has one
`SubsongReport` per PSID subsong (where it went, why it was left out, its rows, loop, grid, capture).

**Two ways.** A tune GoatTracker made (its code is `player.s`, V2.73, as `gt2reloc` relocates it) is **unpacked**
(`gt_unpack`): the player's source is matched against the file's bytes statement by statement, as an assembler would
lay it out with the defines unknown (a backtracking search over its `.IF`s, the bytes deciding nearly all at once),
which recovers the build the relocator chose and the address of every table; the song data is then read back through
each of the packer's steps (repeats, packed rests, renumbered instruments and tables) into the song it was packed from,
and checked by packing it again (`export`: `report.exact` when that gives the file's bytes; otherwise it is kept only if
it plays like the file, fidelity 0.98 or more). Any other tune is **transcribed**: every subsong is run on the emulated
C64 (`capture`, the runner's machine with the DAW's Zobrist state hash, so a capture ends where the music repeats), its
register trace is cut into frames, a row grid, notes (with their glides, ties, bends and vibrato as pattern commands),
instruments grouped by timbre with wave, pulse and filter tables fitted to GoatTracker's 255 rows, folded where one
instrument plus a command plays as another, and compiled into patterns and orderlists within GoatTracker's limits
(63 instruments, 208 patterns, 254-byte orderlists; a subsong that does not fit is cut, then left out, with a note).
The fidelity (`fidelity`) is the DAW's measure: the transcription is exported (`export`: GoatTracker's packer, a 6502
assembler for `player.s` and the PSID wrapper, so `export::export_sid(&song, &SID_EXPORT_DEFAULTS)` writes any
`SidSong` as a `.sid`) and the exported player is run on the same C64 as the original; the two register traces are
aligned per voice and compared (pitch, gate, waveform, envelope level, onsets, pulse, filter).

**Limits and safety.** It runs the tune: at most 600 emulated seconds per subsong (ticks and cycles capped as the DAW's
capture is, an init that runs 60 M cycles is refused), at most 32 subsongs, memory in proportion (25 bytes a tick,
about 1 MB for ten minutes at 50 Hz). A median tune takes 100 ms, the slowest percent a few seconds (a 5 s worst case
of 400, with eight imports running at once on a 5950X): call it from a loading thread. A tune the machine cannot run
is refused with a message, never a panic; `wasm32` builds it (it uses no threads, clocks or files).

**What is checked.**

- Against the DAW, tune by tune: `tests/fixtures/psid/import_oracle.ts` runs the DAW's own `importPsid` over a list and
  writes the song as the DAW's `.asid` file (which `SidSong::to_bytes` writes byte for byte), the notes, the fidelity
  and a report per subsong; `examples/psid_import.rs` writes the same JSON from this crate, and `CUBED_PSID_IMPORT_ORACLE`
  makes `tests/psid_import.rs` compare. HVSC 85, `gt` mode (only the unpack) over all 61 157 files: **3 123 are
  GoatTracker's, and every one unpacks to the DAW's song byte for byte with the same `exact` (608 pack again to the
  file's bytes)**; the same files are refused for the same reasons. The whole import (all subsongs, the DAW's options) on 1 000 tunes chosen at random and
  on 180 of GoatTracker's:

  | HVSC 85 sample | tunes | same song, notes, reports and fidelity (the fidelity bit for bit) | both refuse | the DAW refuses, this imports |
  |---|---|---|---|---|
  | 1 000 at random | 1 000 | 968 (925 transcribed, 43 GoatTracker's unpacked) | 27 (20 for the same reason, 7 BASIC programs worded differently) | 5 (the KERNAL, below) |
  | 180 GoatTracker's (70 exact, 110 not) | 180 | 180 (169 unpacked, 11 where the unpack plays too unlike the file and is transcribed) | 0 | 0 |

  Speed on the 400 of them: median 103 ms a tune against the DAW's 217, 99th percentile 2.9 s (5.5 s), longest 5.8 s (12.8 s).
- `tests/psid_import.rs`, on synthetic tunes (`make_fixtures.py`'s `tune.sid`, and two GoatTracker-packed songs made by
  the DAW's exporter from the repository's own `.asid` fixtures; **no real tune is ever committed**): the notes of a
  tune come out, the song is a document that writes as `.sng` and `.asid`, the unpack packs to the file it came from, the
  DAW's song for each fixture (`expected_import.json`) is reproduced byte for byte with its fidelity to the last bit.

```sh
cargo test -p cubed-sid --test psid_import
DAW=~/src/rust/another_synth; cd crates/sid/tests/fixtures/psid
node build_import_oracle.mjs $DAW $SCRATCH/psid-import-oracle.mjs          # bundles import_oracle.ts with the DAW's esbuild
find ~/hvsc -iname '*.sid' | sort > list.txt
node $SCRATCH/psid-import-oracle.mjs oracle.json list.txt [import|start|capture|gt] [max_seconds]
CUBED_PSID_IMPORT_ORACLE=oracle.json cargo test --release -p cubed-sid --test psid_import oracle -- --nocapture
CUBED_PSID=~/hvsc CUBED_PSID_IMPORT_STRIDE=200 cargo test --release -p cubed-sid --test psid_import corpus_smoke -- --nocapture
cargo run --release -p cubed-sid --example psid_import -- list.txt out.json [import|start|capture|gt]   # the same JSON from this crate
```

**Where it differs from the DAW.** In what a tune becomes: nowhere seen, on 1 180 tunes. In what runs: `Kernal::Extended`, the
default, also runs the RSID tunes whose interrupt handler ends in the middle of the real KERNAL's (`$EA34`, `$EA7B`),
which the DAW's stand-in leaves as `RTS`s and refuses ("the tune set up no interrupt that plays music..."): 5 of the 1 000.
With `ImportOptions { kernal: Kernal::Daw, .. }` they are refused with the DAW's words and everything else is the same.
The two messages that name the program (a BASIC RSID) say "player" where the DAW says "importer". The DAW's
`Math.log2`/`pow` and Rust's `log2`/`powf` can differ in the last bit of a result; no case of it showed in the song or
the fidelity. **Known gaps**, the DAW's too: the song is GoatTracker's model, so what it cannot say is left out (samples
played through the volume register, more than one SID, a player's own tuning, a subsong at another speed than the start
song's), each said in `report.notes`; a transcription approximates the original and can sound noticeably different (the
fidelity compares registers frame by frame, not what the ear hears); `ImportOptions::cancel` (an `Arc<AtomicBool>`) stops an import from another thread, but there is no progress callback.

## Building, testing, benchmarks

```sh
cargo test --workspace
cargo test -p cubed-dsp --no-default-features --features wasm   # another_synth's configuration
cargo bench -p cubed-sid --bench sid_render
cargo test -p cubed-sid --test edit_soak            # CUBED_GT_SONGS=<dir> soaks a corpus too
cargo test -p cubed-sid --test sng_write            # CUBED_SNG_WRITE_ORACLE=<json>, CUBED_GT_SONGS=<dir>
cargo test -p cubed-rt-check --test sid_controls    # the controls allocate nothing
cargo test -p cubed-sid --test psid                 # PSID/RSID: CUBED_PSID=<dir>, CUBED_PSID_ORACLE=<json>
cargo test -p cubed-sid --test psid_import          # .sid -> song: CUBED_PSID=<dir>, CUBED_PSID_IMPORT_ORACLE=<json>
cargo test -p cubed-rt-check --test psid_alloc      # the PSID player allocates nothing
cargo test -p cubed-mixer --test eq                 # the equaliser against the DAW's numbers
node crates/mixer/tests/eq/daw_reference.mjs <another_synth checkout> > crates/mixer/tests/eq/reference.rs
cargo bench -p cubed-opl --bench opl_render
cargo bench -p cubed-ahx --bench ahx_render
cargo bench -p cubed-dsp --bench patch_render
cargo run --release -p cubed-dsp --example native_cost  # build time, memory and render cost of every patch as a song
                                                     # instrument: --starter FILE (the Studio's bank), --library DIR,
                                                     # --songs DIR (default CUBED_DAW_CMODS, else ~/Downloads); markdown out
cargo run --release -p cubed-mixer --features songs --example native_bench -- --synthetic [--seconds 20] [dir|file.cmod ...]  # a song's cost: build, RSS, block times, levels
cargo run --release -p cubed-mixer --features songs --example native_bench -- --levels <bank.json | library folder>  # a patch on the Synth tab against the bank
cargo test --release -p cubed-mixer --features songs --test native_budget  # the limits above (a debug build only checks the songs play)
cargo bench -p cubed-tracker --bench module_render   # CUBED_MODULES=<dir> adds yours
cargo test -p cubed-tracker --test native_cmod      # the .cmod: CUBED_DAW_CMODS=<dir> (walked recursively) adds your songs,
                                                     # CUBED_CMOD_OUT=<dir> writes Rust-made files for the DAW check
cargo test -p cubed-tracker --test native_program   # cells, steps, live edits; with CUBED_DAW_CMODS=<dir> and
                                                     # CUBED_DAW_STEPS=<dir of the DAW's <name>.steps.json> your songs' steps
                                                     # are compared with what the DAW builds
cargo test -p cubed-tracker --test native_player    # the sequencer against the DAW's event streams (every fixture, in both
                                                     # pitch modes) and the transport; CUBED_DAW_STREAMS=<dir of <name>.cmod +
                                                     # <name>.events.json (+ .ratio.events.json) from the DAW harness> holds
                                                     # your own songs against the DAW
cargo test --release -p cubed-mixer --features songs --test midi_synth --test midi_song --test midi_bank --test midi_song_alloc  # MIDI; CUBED_MIDI_FILES=<dir> plays yours
cargo run --release -p cubed-mixer --features songs --example midi_render -- --levels   # every sound of the bank: level, cost of a voice, build
cargo run -p cubed-tracker --example native_log -- song.cmod --seconds 20   # what the sequencer does with a song, as JSON lines
cargo test -p cubed-tracker --features native-edit --test native_doc   # the native song's edit layer: cells, patterns,
                                                     # instruments, undo, live edits, random sessions; CUBED_DAW_CMODS=<dir>
                                                     # edits your songs and undoes them to the byte, CUBED_CMOD_OUT=<dir>
                                                     # (test write_files_for_the_daw_check) writes files for the DAW check
cargo test -p cubed-mixer --features songs --test native_bank        # the native song's voice bank against the DAW's own
                                                     # song bank (86 songs); CUBED_DAW_CMODS=<dir> plays your songs
cargo test -p cubed-mixer --features songs --test native_song        # the native song as a mixer voice: transport, position,
                                                     # levels, preview, live edits (cell, patch parameter), ends, files
cargo test -p cubed-mixer --features songs --test native_song_alloc --test native_bank_alloc   # its audio path allocates nothing
cargo test -p cubed-tracker --features native-edit --test native_clips --test native_rows --test native_swap --test native_fuzz --test damaged  # clips, lanes, mix
cargo test -p cubed-tracker --features native-edit --test native_audio --test native_audio_file --test native_pack --test native_times  # recordings: their operations, by what is
                                                     # heard before and after; the file, damaged ones too; when each place of a song is played
cargo test -p cubed-dsp --lib flac                  # the FLAC codec; against the `flac` program where it is installed
cargo run --release -p cubed-dsp --example flac_size -- take.wav ...   # how small and how fast, next to `flac`
cargo test -p cubed-tracker --test native_bytes     # songs from before clips are written back byte for byte
cargo test -p cubed-tracker --features native-edit --test native_edited   # songs without tabs through 60 edits each: answers and bytes as before there were tabs
cargo test --release -p cubed-mixer --features songs --test native_deck --test native_deck_live --test native_deck_clicks --test native_strips  # how they sound,
                                                     # and that no edit of a playing song clicks; --test native_deck_budget: what twelve tracks of notes cost
cargo test --release -p cubed-mixer --features songs --test native_tab --test tab_guitars --test tab_midi  # a tab as it is played: its strings, the General MIDI
                                                     # guitars and basses beside the same notes picked, and what a MIDI file says of it
cargo test --release -p cubed-mixer --features songs --test native_follow --test native_reach   # an edited song brought to the one that plays
cargo test --release -p cubed-mixer --features songs --test native_chain                        # effects on tracks and song: order, edits, tails, keys, meters
cargo test --release -p cubed-mixer --features songs --test midi_files                          # MIDI files in and out; MIDI_FOLDER=<dir> takes yours
cargo test -p cubed-dsp --test automation           # what a lane may move, measured
cargo test -p cubed-rt-check --test native_deck --test native_edit --test worklet_live          # playing and editing them allocates nothing (ten minutes)
cargo test --release -p cubed-mixer --features songs --test native_moves                        # tracks that come, go and move while the song plays, with their effects
cargo test -p cubed-rt-check --test native_chain    # its effects edited, set, watched, asleep and woken: nothing allocated or freed
cargo test -p cubed-rt-check --test no_alloc native             # the voice bank and the song as a mixer voice, from the first block;
                                                     # WGPU_CUBE_LIBRARY=<asset library> also plays its 52 factory patches through the bank
cargo test -p cubed-rt-check --test worklet_songs               # every song format through the worklet's exports, native songs included
python3 -I crates/worklet/test/fixtures/make_native_demo.py     # rewrites native_demo.cmod (16 tracks, 6 instruments) and native_cold.cmod (a 7th no cell names), byte for byte

# The computer's input: two sound cards that do not agree, simulated (delay, gaps, clicks); through a synth; without an allocation:
cargo test --release -p cubed-mixer --features native --test input -- --nocapture
cargo test -p cubed-mixer --test monitor
cargo test --release -p cubed-rt-check --test input --test worklet_audio

# The worklet in a real browser (headless Brave or Chromium). `.cargo/config.toml` turns SIMD on for wasm32:
cargo build -p cubed-worklet --target wasm32-unknown-unknown --release
node crates/worklet/test/run.mjs
node crates/worklet/test/input.mjs                   # the node's input through a patch (in node)
node crates/worklet/test/recordings.mjs              # recorded sounds: parts, refusals, ten minutes of stereo (in node)
node crates/worklet/test/audio_song.mjs              # a song that plays them, whenever they come, and the input on its track (in node)
# Songs made ahead by a worker: the same samples as in the audio thread, seeks, stops, a queue that runs dry (in node; with files: those songs both ways);
# what they cost in a real browser; and that the audio thread's side allocates nothing:
node crates/worklet/test/ahead.mjs [song.mid ...]
node crates/worklet/test/ahead_browser.mjs song.mid ...
cargo test --release -p cubed-rt-check --test worklet_ahead
# What a native song or a MIDI file costs in the worklet (build stall, render share), in node, on the same wasm (default: two fixtures):
node crates/worklet/test/native_cost.mjs [song.cmod or song.mid ...]
node crates/worklet/test/effect_cost.mjs [name or name:param=value ...]   # what each effect costs there: to build, to run
node crates/worklet/test/chain_song.mjs                                   # the effects of a song that plays, through the page's messages
```

**SIMD on the web.** wasm32 has no vectors unless it is told to (`-C target-feature=+simd128`), and without
them a native song takes 15 to 25 % more of a block and twice as long to build. `.cargo/config.toml` here sets it for builds in this
repository; cargo reads neither that file for a host with a workspace of its own nor any config when `RUSTFLAGS` is in the
environment, so such a host sets the flag itself. Every current browser runs it (Safari since 16.4). A host also keeps
`opt-level = 3` for the worklet's wasm, whatever the rest of its page is built with: at `opt-level = "s"` a song costs five and a half times as much
(a profile belongs to the workspace that builds, so the one here does not reach a host).

The benches render in 128-frame blocks (an AudioWorklet quantum) and report the cost
of a block against its deadline. On a Ryzen 9 5950X, AHX/HVL songs take 1–3.3 µs per
block (800–2600× realtime), and 8 held voices of a two-oscillator unison/FM patch
through a 24 dB filter take about 44 µs dry and 67 µs with chorus, delay and
reverb (1.6% and 2.5% of the 2.67 ms block; 213 and 304 µs before the engine was reworked, with the same samples out). The stable SIMD fallback matches
`std::simd` on the synth. On AHX it is about 30% slower, which is 0.01% of a block.
Modules take about 10 µs a block for 4 channels and 20–70 µs for 8–32 (an S3M with
AdLib channels 14–21 µs).

Test fixtures live under each crate's `tests/fixtures`: AHX/HVL songs (`cubed-ahx`),
Adlib Tracker II modules (`cubed-opl`), SID song files plus the instrument-visuals
parity fixture another_synth's TypeScript tests share and synthetic GoatTracker songs
with the DAW's import of them (`cubed-sid`, `tests/fixtures/goattracker`: its
`oracle.ts` reruns the DAW's importer over any corpus), and synthetic
MOD, S3M and XM modules with the scripts that write them (`cubed-tracker`), and the native `.cmod` songs
(`cubed-tracker/tests/fixtures/native`, 76 synthetic songs plus container, version and refusal variants, each with what
the DAW itself did with it: its event stream, its re-save and its step list; see the README there).

One test fails, as it does in another_synth:
`cubed-ahx engine::tests::the_bounded_hold_builds_every_table_the_full_hold_does`
finds that the bounded live-prewarm hold misses tables for instrument 23 of
`shattered_crystal_drops.ahx`.

## History

Extracted from another_synth's `rust-wasm` crate (`audio_processor`) at commit
`f88f9962` (v0.4.77) on 2026-10-17. Each top-level module became a crate. Changes
beyond paths and the stable SIMD fallback:

- `cubed-dsp`: the native engine no longer prints every voice's parameters on every
  block (it cost 20% of the render time); a test module that had lost its
  `use super::*` (never built under the DAW's default `wasm` feature) builds again;
  the `native_demo` and `composition` binaries, which no longer built, were left out.

Paths of the form `.ai/...` in comments refer to design notes in the another_synth
repository.

## Licences

MIT. The OPL chip derives from ymfm (BSD-3-Clause, notice in `crates/opl/src/lib.rs`).

`crates/mixer/src/midi/dx7/factory.syx` is not covered by that: it holds the settings of the 256 voices that Yamaha delivered with
the DX7 (cartridges 1A to 4B). They have been passed around freely since the eighties and are called public domain where
[this copy](https://homepages.abdn.ac.uk/d.j.benson/pages/html/dx7.html) is from; no statement of Yamaha's is known here.
