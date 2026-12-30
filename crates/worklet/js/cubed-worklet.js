// The cubed-mixer AudioWorkletProcessor: runs cubed_worklet.wasm (the page
// sends its bytes in the 'init' message) and plays the mix it renders.
//
// Register it with `audioWorklet.addModule(<this file>)`, then create
// `new AudioWorkletNode(context, 'cubed-mixer', {numberOfInputs: 1,
// outputChannelCount: [2]})` and talk to its port.
//
// Its input is what the computer hears: connect a microphone's or a guitar's MediaStreamAudioSourceNode to the
// node (one channel or two), and disconnect it again. Nothing of it is heard until a synth or a song is told to
// monitor it: a synth by its SourceEvent 'Monitor' (wire tag 24, kind 3, the note byte 1 or 0) or `monitor` in the
// message it is built by, for a patch that has an `audio_input` node. Without a connection, or while nobody
// listens, it costs nothing, and a page that never records can say `numberOfInputs: 0`. What comes in is heard in
// the same quantum, so the delay is the browser's own, in and out. A song that a worker plays ahead of the sound
// ('song' with `ahead`) hears nothing: what comes in now belongs to sound that was made some time ago.
//
// From the page, in order (messages before 'ready' are queued):
//   {type: 'init', wasm: ArrayBuffer, maxVoices, maxBuses, maxClips, seedLo, seedHi, tapHz?, songHz?, offline?}
//    `offline`: the context is an OfflineAudioContext, which renders as fast as it can. There is no clock to fall
//    behind there, so no message waits after a long build (LONG_BUILD_MS).
//   {type: 'commands', bytes: ArrayBuffer}  cubed_mixer::wire commands
//   {type: 'clip', id, sampleRate, left: Float32Array, right?: Float32Array}
//   {type: 'song', source, format (0 AHX/HVL, 1 A2M, 2 SID, 3 MOD, 4 S3M, 5 XM, 6 native synth song, a .cmod, 7 MIDI file, 8 MIDI synth), bytes: ArrayBuffer,
//    subsong, looped, separation?, stopped?, follow?, start?, sidModel?, sidRevision?, midiSet?, midiEffects?,
//    extraSlots?, armed?, engineLimit?, noteLimit?}  prepares source
//    slot `source` for a PlaySource command; separation (0-1) is a module's stereo width; sidModel
//    (0 the song's own, 1 6581, 2 8580) and sidRevision (0 the default 6581, R3; 1 gt, 2 r2, 3 r3, 4 r4,
//    5 r4ar) the chip a SID song or PSID tune plays on (kept for the songs after, until a message
//    names them again; a playing song changes chip with SongControl::SidChip); midiSet the sounds a MIDI file
//    plays on (`MidiSet::code`: 0 our own; kept for the songs after as well, and a playing song changes them
//    with 'songSounds'); midiEffects (a boolean, true at first, kept too) whether it has the reverb and the
//    chorus that it asks for, which a playing song is told with SongControl::SendEffects. For a module
//    (3, 4, 5), an Adlib song (1), a SID song (2), an AHX/HVL song (0) or a native synth song (6), `stopped` opens it under live control and stopped (silent until a
//    SongControl 'Play' command, its voice never ends by itself) and `follow` (also
//    implied by `stopped`) makes the worklet post its position, levels and channel
//    scopes ('songpos', 'songscope'). The controls are ordinary 'commands': wire tag 30
//    (`cubed_mixer::SongControl`: play, stop, seek, loop, mute, solo, note preview, scopes);
//    live edits are wire tags 31 (a cell), 32 (an Adlib instrument) and 33 (a native song's
//    patch parameter: its instrument's volume, a macro or any node parameter). A native song is
//    built here, in the message handler, on the audio thread: one synth engine per instrument its
//    cells use (about 20 ms an engine for a plain patch in wasm, half a second for a song with big
//    wavetable patches; the cubed-synth README has the numbers), a stall of the render callback as
//    long as the build, so send it before it is needed and not while something that matters plays.
//    `extraSlots` (a native song only: an array of 1-based instrument slots, 1-130) builds an engine for
//    each of those slots as well as for the instruments the cells use, so a note of an instrument no cell
//    names can be previewed (`SongControl::PreviewOn`); without it that preview is silent. It is used by
//    this message only; a preview of a slot the song was not built with needs a 'songUpdate'. `armed`
//    ([[track from 0, slot from 1], ...]) builds an engine for keys on those tracks (wire tag 36), and
//    `engineLimit` and `noteLimit` say how much the song may ask for (0 or left out: the build's own, 96
//    engines and 48 notes). `ahead` (seconds; formats 0 to 7) has a worker play the song that far ahead of the
//    sound, so that this thread only copies it: see 'worker' and ahead-worklet.js. 0 or left out: played here.
//    A MIDI file (7: .mid, .kar, .rmi) is a song like the others: a channel is a MIDI channel, an order a
//    bar, a row a sixteenth of it. It is built here as well, one synth engine for each program and drum
//    it uses. Format 8 is no song but a MIDI synth to play: `bytes` is JSON (UTF-8), the sounds to build,
//    {"programs": [{"channel": 0, "program": 4, "bank": 0}], "kits": [{"channel": 9, "program": 0,
//    "keys": [36, 38, 42]}]} (channels from 0; `bank` and a kit's `program` and `keys` can be left out:
//    without `keys` it builds every drum). It plays the MIDI messages it is sent, wire tag 34: 12 bytes, the
//    tag, the voice id (u64) and the message's three bytes.
//   {type: 'songUpdate', source, voice, bytes: ArrayBuffer, armed?, extraSlots?, heard?, turned?}  a native song
//    that was opened `stopped` and plays on `voice`, after an edit no command carries (a pattern, the
//    order list, a track, an instrument that has no engine yet): the whole song again, but each patch
//    that an earlier message had may be a number (`cubed_mixer::songs::PatchShelf`). The player is
//    brought to it, and what sounds goes on. `heard` ([slot, ...]) names the instruments whose patch
//    differs only by parameters the song was told as they changed (wire tag 33), and `turned` those that got
//    another patch after they were told some: they are built anew, whatever the patch. Answered by a
//    'songUpdate'; one synth engine at most is built in this message, if one is needed, and one more in each
//   {type: 'songStep', source, all?}  which is to be sent, one at a time, until the answer says none is left.
//    `all` builds everything at once: for a page that is about to seek to a place the update brings.
//    (Notes, lanes, strips and keys are 'commands': wire tags 35 and 36.)
//   {type: 'songChain', source, voice, bytes}  the native song that plays on `voice` gets other effects on one of
//    its tracks or on itself: `bytes` (Uint8Array or ArrayBuffer) says where and which (`songs::chain_bytes`), all of
//    them in their order. An effect it has already (the same id) keeps what sounds in it. A new one is built in
//    this message, in one to three milliseconds the first time and less afterwards, so send several in as many
//    messages, a frame apart. Answered by a 'songChain'. Numbers and switches of an effect are 'commands' (wire
//    tag 33).
//   {type: 'songSounds', source, voice, set}  the MIDI song in that slot, which plays on `voice`, goes on on other
//    sounds (`MidiSet::code`): the keys that are down, the pedals, the volumes and the place in the song stay as they
//    are. Not answered; an 'error' says why it stays as it was. It has them a moment later (half a second to two), and
//    nothing breaks off: the synth is built an engine at a time between two quanta, or by the worker that plays the
//    song. The songs after it are played on what their message says.
//   {type: 'recording', key, rate, channels, gain, samples: Int16Array (transferred), frames?, at?}  a recorded sound
//    of native songs, as the song's document has it: 1 or 2 channels, interleaved. `key` is its name
//    (`Recording::key`), a BigInt or a string of hex digits, as in the `song.json` of a snapshot. `rate` and `gain`
//    are for whoever reads the message: what the song says of them counts. A long one comes in parts, in their
//    order: `frames` in all, `at` the first frame of this one. Send parts of about a second: each is copied here, on
//    the audio thread. A part or a sound that is there already is ignored; a gap is an 'error', and the parts go on
//    from where it was.
//    The order for a page: the sounds first, each in its parts, then the 'song' or 'songUpdate' (a snapshot,
//    `write_cmod_snapshot`) or the 'commands' with its recorded clips (wire tag 35, kind 3) that name them. It works
//    the other way round as well, and nothing waits: a clip whose sound is not whole yet is silent, and comes in
//    where the song is by then when the last part arrives. A complete .cmod has its sounds in it and needs none of
//    this, but they are unpacked here, which takes long: play it with `ahead`. (A worker is not given the sounds of
//    these messages, so a snapshot with recordings is played without `ahead`.)
//   {type: 'forget-recordings', keep: [key, ...]}  lets go of all others, those that are still arriving too. What a
//    song plays it keeps until it is told of an edit without it. There is room for a gigabyte in all, an hour and a
//    half of stereo; what is over that is refused.
//   {type: 'effect', bus, slot, kind (EffectKind index; -1 empties the slot),
//    params: Float32Array}  the effect's parameters in the order of
//    `EffectKind::params()`, as many as cw_effect_param_count() (52 since the equaliser,
//    kind 9; the other effects have at most 15); those left out are the effect's defaults
//   {type: 'worker', port: MessagePort}  the other end is with a worker that runs ahead-worker.js: it plays the
//    songs that say `ahead`. (ahead-worklet.js must be loaded as well; ahead-page.js does all this.) `port` null:
//    the workers are gone, and what they played ends.
//   {type: 'quiet', on}  the page is hidden (on) or shown again (off): while quiet the worklet posts no
//    'taps', 'songpos' or 'songscope' (nothing draws them), and 'telemetry' only with events or about once a
//    second, so a hidden page that the browser freezes does not wake to a backlog of messages. Songs keep
//    playing; the first 'songpos' after it reports every song that moved meanwhile.
//   {type: 'tap', bus, enable}  switches the analysis tap of a bus on or off
//    (the bus must exist); answered by {type: 'tap', bus, enable, ok}
//   {type: 'synth', source, bytes: ArrayBuffer (the patch JSON, UTF-8), oneShot,
//    held?: [[note, velocity], ...], warmBlocks?, monitor?}
//    prepares source slot `source` with a synth patch, played by
//    SourceEvent commands. To swap a rebuilt synth in for a playing one, give
//    the notes the old one holds as `held` and a few `warmBlocks` (each costs a
//    block's render time, here on the audio thread: at most 32 are used), then
//    send one 'commands' batch with PlaySource (gain 0), FadeVoice and Stop for
//    the old voice. Parameter edits are SourceEvent commands too (wire tag 29).
//    `monitor` true: it hears the node's input from its first block, as after a
//    SourceEvent 'Monitor'; say it for a synth that takes over from one that does.
//   {type: 'swap', source, bytes (patch JSON), play: ArrayBuffer (the wire-encoded
//    PlaySource command of the voice that takes over: its voice id, `source`, bus,
//    gain, pan), oldVoice (the voice to replace), fadeFrames, held: [[note, velocity],
//    ...], warmBlocks, sliceBlocks?, monitor?}  swaps a rebuilt synth in for a playing one
//    without stalling the render: the synth is built now, warmed up `sliceBlocks`
//    (default 4, at most 32) blocks of 128 frames per render quantum while the old
//    voice plays on, and takes over with a crossfade when it has caught up with the
//    clock, as if its notes had been held `warmBlocks` blocks longer than the old
//    synth's were when this message came. Commands for the old voice keep working
//    meanwhile (a pending swap hears its events) and, afterwards, reach the new voice
//    under the old id. A newer 'swap' replaces a pending one; stopping the old voice
//    gives it up.
// To the page:
//   {type: 'ready'}
//   {type: 'song', source, ok, error?, ahead?}  after each 'song' or 'synth' message. A song that said `ahead` gets
//    the seconds it is played ahead of the sound, or 0: it is played here, for want of a worker
//   {type: 'songUpdate', source, ok, left, done, error?}  after each 'songUpdate' and 'songStep': how
//    many steps are left at least. `done`: the song is as the update has it, and what is left only gets
//    engines back that were replaced, 50 ms later. `ok` false with `left` 0: the song is as it was. An
//    `error` with `ok` true: an engine could not be built, and its notes are silent; the rest is done.
//   {type: 'songChain', source, ok, error?}  after each 'songChain'
//   {type: 'telemetry', frame, voices, rejected, badBatches,
//    load, dropouts,  the share of its time this thread was busy (1: all of it) in the last quarter
//    of a second, and how often sound was lost since the start
//    ahead?,  if a worker plays songs, of each: {source, queued, least (the seconds that are made and not heard
//    yet, now and at least since the last message), misses (how often there were none), load (of the worker)}
//    events: ArrayBuffer (wire events), meters: Float32Array (5 per bus)}
//   {type: 'swap', phase: 'started' | 'failed' | 'done' | 'cancelled', error?, old?,
//    new?, frame?}  'started' (the synth is built, warming begins) or 'failed' answers
//    a 'swap' message at once; 'done' (with the voices) comes when the new voice took
//    over, 'cancelled' if the old voice ended first
//   {type: 'taps', frame, frames: 2048, buses: Uint32Array, written: Float64Array,
//    data: Float32Array}  about 40 times a second (init's `tapHz`) while a tap is
//    on: for each bus in `buses`, its latest `frames` frames, left then right,
//    in `data`; `written` is how many frames each tap had seen
//   {type: 'songpos', frame, sources: Uint32Array, status: Uint32Array, levels: Float32Array,
//    voices: Uint32Array}
//    about 60 times a second (init's `songHz`) for the followed module songs that moved since
//    the last one (and once more when one is gone): for song i, its source slot
//    `sources[i]`, its status words `status[i * 12 ..]` (see `cubed_mixer::SongStatus::to_words`:
//    flags playing/preview/alive/scopes, order, pattern, row, tick, speed, tempo, rows,
//    frames lo and hi, version, channels) and its levels `levels[i * 33 ..]` (the channels'
//    peaks, then the preview's). `voices[i * 6 ..]` holds the song's voices' own positions, for a
//    format whose voices have them (SID: each voice runs its own order list), two words per voice
//    (`cubed_mixer::SongStatus::voice_words`: `pattern << 16 | order`, then `valid << 16 | row`;
//    a voice that is not reported reads 0); a page that predates `voices` ignores it, a worklet
//    that predates it posts none. Not a reply to a 'song' message: that one has `ok`.
//   {type: 'songscope', frame, frames: 512, sources: Uint32Array, channels: Uint32Array,
//    written: Float64Array, data: Float32Array}  with each 'songpos', for the songs that
//    have their scopes on (SongControl 'Scopes'): per song its channel count, then in `data`
//    each channel's latest 512 mono frames, oldest first (`written` is how many frames each
//    channel's ring had seen, for each channel of each song in order)
//   {type: 'songmeters', frame, sources: Uint32Array, meters: Uint32Array, watchedSources: Uint32Array,
//    written: Float64Array, watched: Float32Array}
//    as often as 'songpos', while a song's meters are on (SongControl 'Meters') or an effect of one is watched
//    (LiveControl 'Watch'): the words of each song in `sources` (`cubed_mixer::SongMeters::to_words`: its loudness,
//    what each effect of the watched chain did since the last message, how loud each track is); and for each
//    song in `watchedSources` the latest 2048 frames behind the effect, mono, oldest first, and how many there
//    have been (`written`). `WebSongs::update_meters` reads it.
//   {type: 'error', message}  a message that could not be followed; a 'recording' that was refused is named by its key

// Telemetry goes out every this many render quanta (about 21 ms at 48 kHz),
// and at once when there are events.
const TELEMETRY_BLOCKS = 8;
// While the page is hidden ('quiet'): about once a second.
const QUIET_TELEMETRY_BLOCKS = 375;
const METER_FIELDS = 5;
const TAP_FRAMES = 2048;
const TAP_HZ = 40;
const SONG_HZ = 60;
// A song, a synth or an engine of a song that is edited is built on this thread, which renders nothing
// meanwhile. If that took this long (ms), the browser may run the quanta it missed in one go and drop what
// they make: the messages after it (the song's Play) wait until a stretch of quanta came at the clock's pace.
const LONG_BUILD_MS = 6;
// An edited song that took this long to read (ms) has the first engine it needs built by the next message.
const READ_MS = 2;
const BUILDS = new Set(['song', 'synth', 'songUpdate', 'songStep']);
// How often it is seen to effects that have faded out (quanta).
const TIDY_BLOCKS = 16;
// So long (seconds of sound) after a MIDI song got other sounds, the synth it was played on before is silent and is freed.
const SOUNDS_GONE = 0.6;
// After an engine of those sounds was built, so many times as long as that took goes by before the next one is.
const SOUNDS_REST = 2;
const SETTLE_BLOCKS = 12;
const SETTLE_TRIES = 25;
// The load is measured over this many quanta (about a quarter of a second at 48 kHz). The clock may count whole
// milliseconds only; over that many quanta the rounding evens out to a percent or two.
const LOAD_BLOCKS = 94;
// Quanta come in bursts (a device buffer at a time), so how far the wall clock is ahead of the audio swings all the time,
// by about a burst. A thread that was held up swings further: sound was lost, whether the browser leaves it out or renders
// it afterwards all at once. This many ms (or another burst, if that is more) over the usual swing is a dropout; more than
// `PAUSE_MS` is none: the context was suspended, or the computer asleep.
const DROPOUT_MS = 25;
const PAUSE_MS = 2000;
const USUAL_OF = 8;

/** A recording's key, a BigInt or hex digits, as its low and its high 32 bits. */
function halves(key) {
  const n = BigInt.asUintN(64, typeof key === 'bigint' ? key : BigInt(`0x${key}`));
  return [Number(n & 0xffffffffn), Number(n >> 32n)];
}

const clock = typeof performance === 'object' && performance?.now ? () => performance.now() : () => Date.now();

/** How much of its time the audio thread is busy (1: all of it), and how often sound was lost. */
class LoadMeter {
  constructor() {
    this.load = 0;
    this.dropouts = 0;
    this.busy = 0;
    this.blocks = 0;
    // The audio rendered so far (ms); how far the wall clock was ahead of it: last, and the least and the most in this
    // measurement; the swings of the last measurements, and whether the last one was a dropout (its end may reach into this).
    this.audio = 0;
    this.last = NaN;
    this.least = Infinity;
    this.most = -Infinity;
    this.swings = new Float64Array(USUAL_OF).fill(Infinity);
    this.turn = 0;
    this.lost = false;
    // Whether anything sounded in this measurement, and in the last: a gap in silence is no dropout.
    this.sounds = false;
    this.sounded = false;
  }

  /** A message was handled since `from`: work too (a song's build is one, and the sound waits for it). */
  worked(from) {
    this.busy += clock() - from;
  }

  /** A quantum was rendered since `from`: `left` is its left channel. */
  rendered(from, left) {
    const now = clock();
    const frames = left.length;
    for (let i = 0; i < frames && !this.sounds; i += 16) this.sounds = Math.abs(left[i]) > 1e-4;
    const length = (frames * 1000) / sampleRate;
    this.busy += now - from;
    this.audio += length;
    this.last = now - this.audio;
    this.least = Math.min(this.least, this.last);
    this.most = Math.max(this.most, this.last);
    this.blocks += 1;
    if (this.blocks < LOAD_BLOCKS) return;
    const swing = this.most - this.least;
    const usual = this.swings.reduce((a, b) => Math.min(a, b));
    const lost = swing > usual + Math.max(DROPOUT_MS, usual) && swing < PAUSE_MS;
    if (lost && !this.lost && (this.sounds || this.sounded)) this.dropouts += 1;
    this.lost = lost;
    this.sounded = this.sounds;
    this.sounds = false;
    this.swings[this.turn] = swing;
    this.turn = (this.turn + 1) % USUAL_OF;
    this.load = this.busy / (this.blocks * length);
    this.busy = 0;
    this.blocks = 0;
    this.least = this.last;
    this.most = this.last;
  }
}

class CubedMixerProcessor extends AudioWorkletProcessor {
  constructor() {
    super();
    this.exports = null;
    this.pending = [];
    this.blocks = 0;
    this.tapsOn = false;
    this.songsOn = false;
    this.warming = false;
    this.quiet = false;
    this.settling = null;
    this.offline = false;
    // The songs that are to have other sounds (the 'songSounds' of each source slot), and the quantum before which
    // nothing more is built for them; the songs that got them, and when what they were played on is freed.
    // What the last 'song' message said of MIDI files.
    this.kept = {};
    this.changes = new Map();
    // Effects were taken out of a song, and are freed once they have faded out.
    this.tidies = false;
    this.rested = 0;
    this.replaced = [];
    this.meter = new LoadMeter();
    this.tapEvery = 1;
    this.songEvery = 1;
    // The songs workers play (ahead-worklet.js), once the page has given one; and what their mixers are made like.
    this.ahead = null;
    this.asked = {};
    this.port.onmessage = (event) => this.receive(event.data);
  }

  receive(message) {
    if (message.type === 'quiet') {
      this.quiet = !!message.on;
      if (!this.quiet) this.ahead?.shown();
    } else if (message.type === 'init') {
      this.init(message);
    } else if (this.exports) {
      this.handle(message);
    } else {
      this.pending.push(message);
    }
  }

  async init(message) {
    try {
      // (Of a compiled module this is the instance, of its bytes both.)
      const made = await WebAssembly.instantiate(message.wasm, {});
      const x = (made.instance ?? made).exports;
      x.cw_init(
        sampleRate,
        message.maxVoices >>> 0,
        message.maxBuses >>> 0,
        message.maxClips >>> 0,
        message.seedLo >>> 0,
        message.seedHi >>> 0,
      );
      this.exports = x;
      this.offline = !!message.offline;
      this.asked = { seedLo: message.seedLo, seedHi: message.seedHi, songHz: message.songHz };
      // Taps go out about `tapHz` times a second (a render quantum is 128 frames).
      this.tapEvery = Math.max(1, Math.round(sampleRate / 128 / (message.tapHz > 0 ? message.tapHz : TAP_HZ)));
      this.songEvery = Math.max(1, Math.round(sampleRate / 128 / (message.songHz > 0 ? message.songHz : SONG_HZ)));
      for (const queued of this.pending) this.handle(queued);
      this.pending = [];
      this.port.postMessage({ type: 'ready' });
    } catch (error) {
      this.port.postMessage({ type: 'error', message: String(error) });
    }
  }

  handle(message) {
    const from = clock();
    this.receiveInOrder(message);
    this.meter.worked(from);
  }

  receiveInOrder(message) {
    if (this.settling) {
      this.settling.held.push(message);
      return;
    }
    const started = Date.now();
    this.apply(message);
    if (!this.offline && BUILDS.has(message.type) && Date.now() - started >= LONG_BUILD_MS) {
      this.settling = { held: [], blocks: 0, tries: 0, from: 0 };
    }
  }

  // Called each quantum while messages wait after a long build (LONG_BUILD_MS).
  settle() {
    const s = this.settling;
    if (s.blocks === 0) s.from = Date.now();
    if (s.blocks++ < SETTLE_BLOCKS) return;
    const paced = Date.now() - s.from >= (0.6 * SETTLE_BLOCKS * 128 * 1000) / sampleRate;
    if (!paced && ++s.tries < SETTLE_TRIES) {
      s.blocks = 0;
      return;
    }
    this.settling = null;
    // Another build among them starts the wait again, for what follows it.
    for (const message of s.held) this.receiveInOrder(message);
  }

  // Memory can grow on any call that allocates, which detaches old views,
  // so every view is made right before it is used.
  apply(message) {
    const x = this.exports;
    try {
      // (Another song comes with the sounds it is to have.)
      if (message.type === 'song' || message.type === 'synth') this.changes.delete(message.source);
      if (message.type === 'song') {
        // (Kept here: a worker that plays the song did not see the one before.)
        for (const key of ['midiSet', 'midiEffects']) this.kept[key] = message[key] ??= this.kept[key];
      }
      if (message.type === 'commands') {
        const bytes = new Uint8Array(message.bytes);
        const at = x.cw_inbox(bytes.length);
        new Uint8Array(x.memory.buffer, at, bytes.length).set(bytes);
        x.cw_apply(bytes.length);
        this.ahead?.sent();
      } else if (message.type === 'worker') {
        this.useWorker(message.port);
      } else if (message.type === 'song' && this.ahead?.takes(message)) {
        this.ahead.open(message);
      } else if (message.type === 'clip') {
        const { left, right } = message;
        const frames = left.length;
        const channels = right ? 2 : 1;
        const at = x.cw_clip_buffer(frames, channels);
        new Float32Array(x.memory.buffer, at, frames).set(left);
        if (right) {
          const rightAt = x.cw_clip_right();
          new Float32Array(x.memory.buffer, rightAt, frames).set(right.subarray(0, frames));
        }
        x.cw_add_clip(message.id >>> 0, message.sampleRate, frames, channels);
      } else if (message.type === 'song') {
        this.ahead?.forget(message.source);
        const bytes = new Uint8Array(message.bytes);
        const at = x.cw_file_buffer(bytes.length);
        new Uint8Array(x.memory.buffer, at, bytes.length).set(bytes);
        const separation = typeof message.separation === 'number' ? message.separation : -1;
        // The chip SID songs play on (a wasm built before the choice has no export).
        if (x.cw_prepare_chip && (typeof message.sidModel === 'number' || typeof message.sidRevision === 'number')) {
          x.cw_prepare_chip((message.sidModel ?? 0) >>> 0, (message.sidRevision ?? 0) >>> 0);
        }
        if (typeof message.midiSet === 'number') x.cw_prepare_midi_set?.(message.midiSet >>> 0);
        if (typeof message.midiEffects === 'boolean') x.cw_prepare_midi_effects?.(message.midiEffects ? 1 : 0);
        // A native song also builds an engine for each of these instrument slots (1-based), which no cell
        // of the song names, so a note of that instrument can be previewed (a wasm built before the export
        // has none, and the preview of such an instrument stays silent).
        if (message.format === 6 && x.cw_prepare_extra_slot && Array.isArray(message.extraSlots)) {
          for (const slot of message.extraSlots) {
            if (typeof slot === 'number') x.cw_prepare_extra_slot(slot >>> 0);
          }
        }
        if (message.format === 6 && x.cw_song_limits) {
          for (const [track, slot] of message.armed ?? []) x.cw_prepare_armed(track >>> 0, slot >>> 0);
          x.cw_song_limits((message.engineLimit ?? 0) >>> 0, (message.noteLimit ?? 0) >>> 0);
        }
        // The formats that can be put under live control: AHX/HVL, A2M, SID, MOD, S3M, XM, the native synth song, MIDI files and the MIDI synth (all of them).
        const module = message.format <= 8;
        let ok;
        if (module && (message.stopped || message.follow)) {
          // Where a PSID tune starts, in seconds: its code is run to there while it builds.
          x.cw_prepare_start(typeof message.start === 'number' ? message.start : 0);
          ok = x.cw_prepare_module(
            message.source >>> 0,
            message.format >>> 0,
            (message.subsong ?? 0) >>> 0,
            message.looped === false ? 0 : 1,
            separation,
            (message.stopped ? 1 : 0) | (message.hifi === false ? 2 : 0),
          ) === 1;
          this.songsOn = x.cw_song_count() > 0;
        } else {
          ok = x.cw_prepare_song(
            message.source >>> 0,
            message.format >>> 0,
            (message.subsong ?? 0) >>> 0,
            message.looped === false ? 0 : 1,
            separation,
          ) === 1;
          this.songsOn = x.cw_song_count() > 0;
        }
        const reply = { type: 'song', source: message.source, ok };
        if (message.ahead > 0) reply.ahead = 0;
        if (!ok) {
          // No TextDecoder in a worklet scope; the reason is ASCII.
          const why = new Uint8Array(x.memory.buffer, x.cw_error(), x.cw_error_len());
          reply.error = String.fromCharCode(...why);
        }
        this.port.postMessage(reply);
      } else if (message.type === 'songUpdate' || message.type === 'songStep') {
        const started = Date.now();
        let ok = true;
        if (message.type === 'songUpdate') {
          const bytes = new Uint8Array(message.bytes);
          const at = x.cw_file_buffer(bytes.length);
          new Uint8Array(x.memory.buffer, at, bytes.length).set(bytes);
          for (const [track, slot] of message.armed ?? []) x.cw_prepare_armed(track >>> 0, slot >>> 0);
          for (const slot of message.extraSlots ?? []) x.cw_prepare_extra_slot(slot >>> 0);
          for (const slot of message.heard ?? []) x.cw_prepare_heard(slot >>> 0);
          for (const slot of message.turned ?? []) x.cw_prepare_turned(slot >>> 0);
          ok = x.cw_song_update(message.source >>> 0, message.voice) === 1;
        }
        // (A long song took its time to read: what it needs is for the next messages.)
        const later = ok && message.type === 'songUpdate' && Date.now() - started >= READ_MS;
        let left = later ? 1 : 0;
        let done = !later;
        while (ok && !later) {
          left = x.cw_song_step(message.source >>> 0);
          done = left === 0 || x.cw_song_updated(message.source >>> 0) === 1;
          if (done || !message.all) break;
        }
        const reply = { type: 'songUpdate', source: message.source, ok, left, done };
        if (x.cw_error_len() > 0) {
          const why = new Uint8Array(x.memory.buffer, x.cw_error(), x.cw_error_len());
          reply.error = String.fromCharCode(...why);
        }
        this.port.postMessage(reply);
      } else if (message.type === 'songChain') {
        const bytes = new Uint8Array(message.bytes);
        const at = x.cw_file_buffer(bytes.length);
        new Uint8Array(x.memory.buffer, at, bytes.length).set(bytes);
        const ok = x.cw_song_chain(message.source >>> 0, message.voice) === 1;
        const reply = { type: 'songChain', source: message.source, ok };
        if (ok) {
          this.tidies = true;
        } else {
          const why = new Uint8Array(x.memory.buffer, x.cw_error(), x.cw_error_len());
          reply.error = String.fromCharCode(...why);
        }
        this.port.postMessage(reply);
      } else if (message.type === 'songSounds') {
        // (Of two in a hurry the last one is heard.)
        if (!this.ahead?.changeSounds(message)) this.changes.set(message.source, { ...message, begun: false });
      } else if (message.type === 'synth') {
        this.ahead?.forget(message.source);
        const bytes = new Uint8Array(message.bytes);
        const at = x.cw_file_buffer(bytes.length);
        new Uint8Array(x.memory.buffer, at, bytes.length).set(bytes);
        x.cw_prepare_monitor?.(message.monitor ? 1 : 0);
        let ok;
        if ((message.held && message.held.length > 0) || message.warmBlocks > 0) {
          const held = message.held ?? [];
          const room = x.cw_held_buffer(held.length);
          const view = new Float32Array(x.memory.buffer, room, held.length * 2);
          held.forEach(([note, velocity], i) => {
            view[i * 2] = note;
            view[i * 2 + 1] = velocity;
          });
          ok = x.cw_prepare_synth_held(
            message.source >>> 0,
            message.oneShot ? 1 : 0,
            Math.min(32, message.warmBlocks >>> 0),
            held.length,
          ) === 1;
        } else {
          ok = x.cw_prepare_synth(message.source >>> 0, message.oneShot ? 1 : 0) === 1;
        }
        const reply = { type: 'song', source: message.source, ok };
        if (!ok) {
          const why = new Uint8Array(x.memory.buffer, x.cw_error(), x.cw_error_len());
          reply.error = String.fromCharCode(...why);
        }
        this.port.postMessage(reply);
      } else if (message.type === 'swap') {
        const patch = new Uint8Array(message.bytes);
        // The pointer first: asking for room can grow the wasm memory, which
        // detaches `x.memory.buffer` as it was.
        const patchAt = x.cw_file_buffer(patch.length);
        new Uint8Array(x.memory.buffer, patchAt, patch.length).set(patch);
        const play = new Uint8Array(message.play);
        const playAt = x.cw_swap_play_buffer(play.length);
        new Uint8Array(x.memory.buffer, playAt, play.length).set(play);
        const held = message.held ?? [];
        const room = x.cw_held_buffer(held.length);
        const view = new Float32Array(x.memory.buffer, room, held.length * 2);
        held.forEach(([note, velocity], i) => {
          view[i * 2] = note;
          view[i * 2 + 1] = velocity;
        });
        x.cw_prepare_monitor?.(message.monitor ? 1 : 0);
        const ok = x.cw_swap_begin(
          message.source >>> 0,
          message.oneShot ? 1 : 0,
          message.oldVoice,
          message.fadeFrames >>> 0,
          message.warmBlocks >>> 0,
          message.sliceBlocks >>> 0,
          held.length,
        ) === 1;
        // A refused swap leaves one that is pending where it was.
        this.warming = x.cw_swap_pending() === 1;
        const reply = { type: 'swap', phase: ok ? 'started' : 'failed' };
        if (!ok) {
          const why = new Uint8Array(x.memory.buffer, x.cw_error(), x.cw_error_len());
          reply.error = String.fromCharCode(...why);
        }
        this.port.postMessage(reply);
      } else if (message.type === 'recording') {
        this.takeRecording(x, message);
      } else if (message.type === 'forget-recordings') {
        const keep = (message.keep ?? []).map(halves);
        for (const [low, high] of keep) x.cw_keep_recording(low, high);
        x.cw_forget_recordings();
      } else if (message.type === 'tap') {
        const ok = x.cw_set_tap(message.bus >>> 0, message.enable ? 1 : 0) === 1;
        this.tapsOn = x.cw_tap_count() > 0;
        this.port.postMessage({ type: 'tap', bus: message.bus, enable: !!message.enable, ok });
      } else if (message.type === 'effect') {
        const params = message.params ?? new Float32Array(0);
        // 6 floats before the equaliser; a wasm built then has no count.
        const count = x.cw_effect_param_count ? x.cw_effect_param_count() : 6;
        const kind = message.kind >= 0 ? message.kind >>> 0 : 0xffffffff;
        // The defaults first (a wasm built before the equaliser has none: zeros).
        const defaults = x.cw_effect_defaults ? x.cw_effect_defaults(kind) : 0;
        const room = new Float32Array(x.memory.buffer, x.cw_effect_params(), count);
        if (!defaults) room.fill(0);
        room.set(params.subarray(0, count));
        x.cw_set_effect(message.bus >>> 0, message.slot >>> 0, kind);
      }
    } catch (error) {
      this.port.postMessage({ type: 'error', message: String(error) });
    }
  }

  // The MIDI song in a slot is to have other sounds; `stepSounds` builds one engine of them at a time, until it says
  // false. (The worker's songs are changed with these as well: ahead-worker.js.)
  beginSounds(source, voice, set) {
    const x = this.exports;
    if (x.cw_song_sounds && x.cw_song_sounds(source >>> 0, voice, set >>> 0) !== 1) this.soundsFailed();
  }

  stepSounds() {
    const x = this.exports;
    if (!x.cw_song_sounds_step) return false;
    const more = x.cw_song_sounds_step() === 1;
    if (!more && x.cw_error_len() > 0) this.soundsFailed();
    return more;
  }

  // A piece of the first change that waits, ahead of a quantum: to begin it, one engine, or the end of it.
  change() {
    const [source, change] = this.changes.entries().next().value;
    const from = clock();
    try {
      if (!change.begun) {
        change.begun = true;
        this.beginSounds(source, change.voice, change.set);
      } else if (!this.stepSounds()) {
        this.changes.delete(source);
        this.replaced.push({ voice: change.voice, blocks: this.blocks + (SOUNDS_GONE * sampleRate) / 128 });
      }
    } catch (error) {
      this.changes.delete(source);
      this.port.postMessage({ type: 'error', message: String(error) });
    }
    // The sound that is ready before it is due (a device buffer or two of it) is made up for before the next piece.
    this.rested = this.blocks + 1 + Math.ceil((SOUNDS_REST * (clock() - from) * sampleRate) / 128_000);
  }

  soundsFailed() {
    const x = this.exports;
    const why = new Uint8Array(x.memory.buffer, x.cw_error(), x.cw_error_len());
    throw new Error(`the sounds of a song: ${String.fromCharCode(...why)}`);
  }

  takeRecording(x, { key, channels, samples, frames, at = 0 }) {
    const [low, high] = halves(key);
    const count = Math.floor(samples.length / channels);
    const room = x.cw_recording_room(low, high, channels, frames ?? count, at, count) >>> 0;
    if (room !== 0) {
      new Int16Array(x.memory.buffer, room, count * channels).set(samples.subarray(0, count * channels));
      x.cw_recording_take();
    } else if (x.cw_error_len() > 0) {
      const why = new Uint8Array(x.memory.buffer, x.cw_error(), x.cw_error_len());
      throw new Error(`recording ${key.toString(16)}: ${String.fromCharCode(...why)}`);
    }
  }

  useWorker(port) {
    if (!port) {
      this.ahead?.dropWorkers();
      return;
    }
    if (!globalThis.CubedAhead) throw new Error('ahead-worklet.js is not loaded');
    this.ahead ??= new globalThis.CubedAhead(this);
    this.ahead.addWorker(port);
  }

  process(inputs, outputs) {
    const x = this.exports;
    const out = outputs[0];
    if (!x || !out || out.length === 0) return true;
    const frames = out[0].length;
    const from = clock();
    this.render(x, out, frames, inputs[0]);
    this.meter.rendered(from, out[0]);
    return true;
  }

  render(x, out, frames, input) {
    if (this.settling) this.settle();
    if (this.warming) this.warm(x, frames);
    if (this.changes.size > 0 && this.blocks >= this.rested) this.change();
    if (this.tidies && this.blocks % TIDY_BLOCKS === 0) this.tidies = x.cw_song_tidy() === 1;
    if (this.replaced.length > 0 && this.blocks >= this.replaced[0].blocks) x.cw_song_sounds_free(this.replaced.shift().voice);
    // (No channels: nothing is connected. A wasm built before the input has no such exports.)
    if (input?.length > 0 && x.cw_listens?.() === 1) this.hear(x, input);
    x.cw_process(frames);
    const memory = x.memory.buffer;
    out[0].set(new Float32Array(memory, x.cw_left(), frames));
    if (out.length > 1) out[1].set(new Float32Array(memory, x.cw_right(), frames));
    if (this.ahead) this.ahead.played(x);

    this.blocks += 1;
    const eventBytes = x.cw_events_len();
    if (eventBytes > 0 || this.blocks % (this.quiet ? QUIET_TELEMETRY_BLOCKS : TELEMETRY_BLOCKS) === 0) {
      const events = new Uint8Array(memory, x.cw_events(), eventBytes).slice();
      x.cw_clear_events();
      const meters = new Float32Array(memory, x.cw_meters(), x.cw_meter_count() * METER_FIELDS).slice();
      this.port.postMessage(
        {
          type: 'telemetry',
          frame: x.cw_frame(),
          voices: x.cw_voices(),
          rejected: x.cw_rejected(),
          badBatches: x.cw_bad_batches(),
          load: this.meter.load,
          dropouts: this.meter.dropouts,
          ...(this.ahead ? { ahead: this.ahead.report() } : null),
          events: events.buffer,
          meters,
        },
        [events.buffer, meters.buffer],
      );
    }
    if (this.quiet) return;
    if (this.tapsOn && this.blocks % this.tapEvery === 0) this.postTaps(x);
    if (this.songsOn && this.blocks % this.songEvery === 0) {
      this.postSongs(x);
      this.postMeters(x);
    }
  }

  // What came in, one channel or two (of more, the first two), for the quantum that is rendered next.
  hear(x, input) {
    const memory = x.memory.buffer;
    const frames = input[0].length;
    new Float32Array(memory, x.cw_input_left(), frames).set(input[0]);
    if (input.length > 1) new Float32Array(memory, x.cw_input_right(), frames).set(input[1]);
    x.cw_hear(frames, Math.min(2, input.length));
  }

  // A pending swap's slice of warm-up, ahead of the quantum; tells the page how
  // it ended.
  warm(x, frames) {
    const step = x.cw_warm_step(frames);
    if (step === 1) return;
    this.warming = false;
    if (step === 2) {
      this.port.postMessage({ type: 'swap', phase: 'done', old: x.cw_swap_old(), new: x.cw_swap_new(), frame: x.cw_frame() });
    } else {
      this.port.postMessage({ type: 'swap', phase: 'cancelled' });
    }
  }

  // The followed module songs that moved: their position and levels, and the channel
  // scopes of those that have them on. Once a song is gone there is nothing left to follow.
  postSongs(x) {
    const count = x.cw_songs_prepare();
    if (count === 0) {
      this.songsOn = x.cw_song_count() > 0;
      return;
    }
    // Every pointer first, then the views (none of these calls allocates, but memory
    // can grow on any call that does).
    const words = x.cw_song_status_words();
    const slots = x.cw_song_level_slots();
    const voiceWords = x.cw_song_voice_words();
    const at = {
      sources: x.cw_song_sources(),
      status: x.cw_song_status(),
      voices: x.cw_song_voices(),
      levels: x.cw_song_levels(),
      scopeSources: x.cw_song_scope_sources(),
      channels: x.cw_song_scope_channels(),
      written: x.cw_song_scope_written(),
      data: x.cw_song_scope_data(),
    };
    const scoped = x.cw_song_scope_count();
    const dataLen = x.cw_song_scope_len();
    const frame = x.cw_frame();
    const frames = x.cw_song_scope_frames();
    const memory = x.memory.buffer;
    const sources = new Uint32Array(memory, at.sources, count).slice();
    const status = new Uint32Array(memory, at.status, count * words).slice();
    const levels = new Float32Array(memory, at.levels, count * slots).slice();
    const voices = new Uint32Array(memory, at.voices, count * voiceWords).slice();
    this.port.postMessage(
      { type: 'songpos', frame, sources, status, levels, voices },
      [sources.buffer, status.buffer, levels.buffer, voices.buffer],
    );
    if (scoped > 0) {
      const scopeSources = new Uint32Array(memory, at.scopeSources, scoped).slice();
      const channels = new Uint32Array(memory, at.channels, scoped).slice();
      const total = channels.reduce((a, b) => a + b, 0);
      const written = new Float64Array(memory, at.written, total).slice();
      const data = new Float32Array(memory, at.data, dataLen).slice();
      this.port.postMessage(
        {
          type: 'songscope',
          frame,
          frames,
          sources: scopeSources,
          channels,
          written,
          data,
        },
        [scopeSources.buffer, channels.buffer, written.buffer, data.buffer],
      );
    }
  }

  // What the songs with effects measure, while their meters are on.
  postMeters(x) {
    if (x.cw_song_meters_prepare() === 0) return;
    const count = x.cw_song_meter_count();
    const words = count * x.cw_song_meter_words();
    const watching = x.cw_song_watched_count();
    const frames = watching * x.cw_song_watched_frames();
    const at = {
      sources: x.cw_song_meter_sources(),
      meters: x.cw_song_meters(),
      watchedSources: x.cw_song_watched_sources(),
      written: x.cw_song_watched_written(),
      watched: x.cw_song_watched(),
    };
    const frame = x.cw_frame();
    const memory = x.memory.buffer;
    const sources = new Uint32Array(memory, at.sources, count).slice();
    const meters = new Uint32Array(memory, at.meters, words).slice();
    const watchedSources = new Uint32Array(memory, at.watchedSources, watching).slice();
    const written = new Float64Array(memory, at.written, watching).slice();
    const watched = new Float32Array(memory, at.watched, frames).slice();
    this.port.postMessage(
      { type: 'songmeters', frame, sources, meters, watchedSources, written, watched },
      [sources.buffer, meters.buffer, watchedSources.buffer, written.buffer, watched.buffer],
    );
  }

  postTaps(x) {
    const count = x.cw_taps_prepare(TAP_FRAMES);
    if (count === 0) return;
    const memory = x.memory.buffer;
    const buses = new Uint32Array(memory, x.cw_tap_buses(), count).slice();
    const written = new Float64Array(memory, x.cw_tap_written(), count).slice();
    const data = new Float32Array(memory, x.cw_tap_data(), count * 2 * TAP_FRAMES).slice();
    this.port.postMessage(
      { type: 'taps', frame: x.cw_frame(), frames: TAP_FRAMES, buses, written, data },
      [buses.buffer, written.buffer, data.buffer],
    );
  }
}

registerProcessor('cubed-mixer', CubedMixerProcessor);
