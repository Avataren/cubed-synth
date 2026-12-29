// The audio thread's side of songs that a worker plays ahead of the sound. Load it into the worklet beside
// cubed-worklet.js (`audioWorklet.addModule`, in either order): it defines `CubedAhead`, which the processor
// makes when the page sends it the first
//   {type: 'worker', port: MessagePort}
// the other end of which the page gave to a worker that runs ahead-worker.js (ahead-page.js does both). From
// then on a 'song' message may say
//   ahead: seconds   how far ahead of the sound the song is made: LEAST to MOST. README.md says which suits what
// and everything else stays as it is for a song: the source slot, PlaySource, the SongControl commands,
// 'songpos' and 'songscope'. The song's sound comes in chunks and is a source of the mixer here (see
// src/ahead/queue.rs), so its bus, inserts, ducking, meters and taps are as for any other voice and act at
// once. What the song itself is told goes to the worker and is heard when the queue has been played up to
// there: `ahead` seconds later. Stop, Play after it, and a seek act at once.
//
// With several workers, a song goes to the one that has the fewest: while one builds a song, which takes up to
// half a second, the song that plays in the other goes on.
//
// The messages to a worker, all with the stream's `id`:
//   {type: 'song', id, song (the page's message), start (commands), rate, frames, buffers, seedLo, seedHi, songHz}
//   {type: 'commands', id, epoch, drain, bytes, buffers}  `drain`: throw away what still rings
//   {type: 'sounds', id, set}  a MIDI song goes on on other sounds
//   {type: 'empty', id, buffer}  room for one more chunk
//   {type: 'close', id}
// and from it:
//   {type: 'chunk', id, epoch, flags, took (ms), buffer, notes: [{at (frame in the chunk), message}, ...], beats}
//     `beats`: a Float64Array with what cw_beat said of each quantum, or null
//   {type: 'notes', id, epoch, notes}  what the page should know, without sound
//   {type: 'song', id, ok, error?}
//   {type: 'ended', id}  the song was moved, but its voice has ended there
//   {type: 'error', message}

// Frames in a chunk: four quanta.
const CHUNK = 512;
// Chunks that must be there before a song starts, or goes on after its queue ran dry: one alone may be played
// before the next is made.
const PRIME = 3;
// The longest a chunk of 10.7 ms took to make on a busy computer was 24 ms: under this a song breaks off now and then.
const LEAST = 0.064;
const MOST = 4;
const GONE = 0xffffffff;
// Words of a song's status in 'songpos' (SongStatus::to_words), and the flags in the first.
const STATUS_VERSION = 10;
const PLAYING = 1;

const now = typeof performance === 'object' && performance?.now ? () => performance.now() : () => Date.now();

class CubedAhead {
  /** `mixer`: the CubedMixerProcessor. */
  constructor(mixer) {
    this.mixer = mixer;
    this.workers = [];
    // Those that have said something: they run.
    this.alive = new Set();
    this.streams = [];
  }

  // ---- messages ----

  addWorker(port) {
    this.workers.push(port);
    port.onmessage = (event) => {
      const from = now();
      this.alive.add(port);
      this.receive(event.data);
      this.mixer.meter.worked(from);
    };
  }

  /** Whether the page's 'song' message is for a worker: not a synth that hands play (format 8), nor an offline
   *  context, which does not wait for anybody. */
  takes(message) {
    return message.ahead > 0 && message.format <= 7 && this.workers.length > 0 && !this.mixer.offline;
  }

  open(message) {
    const { exports: x, port } = this.mixer;
    const { source } = message;
    const refuse = (error) => port.postMessage({ type: 'song', source, ok: false, error });
    if (!(message.ahead >= LEAST && message.ahead <= MOST)) return refuse(`ahead: ${LEAST} to ${MOST} seconds`);
    const chunks = Math.max(PRIME + 1, Math.round((message.ahead * sampleRate) / CHUNK));
    this.forget(source);
    const id = x.cw_prepare_ahead(source >>> 0, CHUNK, chunks, PRIME);
    if (id === 0) return refuse('no such source slot');
    const songs = (worker) => this.streams.filter((s) => s.worker === worker && !s.gone).length;
    const worker = this.workers.reduce((a, b) => (songs(b) < songs(a) ? b : a));
    const stream = {
      id,
      source,
      worker,
      seconds: (chunks * CHUNK) / sampleRate,
      epoch: x.cw_ahead_epoch(id),
      // Frames that came for this epoch, and what the page is told when it hears them.
      came: 0,
      notes: [],
      // The buffers of the chunks in the queue: they go back to the worker as the chunks are played.
      buffers: [],
      // The last 'songpos' the page got, for the stop, which the worker does not know of.
      shown: null,
      held: false,
      // The page's message until it has its reply. (Of a worker that runs only that it was answered: the song's
      // bytes are the worker's then.)
      asked: message,
      // Whether the page still follows it: not when its slot holds another song.
      followed: true,
      // One that was not sent because the page is hidden.
      missed: null,
      gone: false,
      // The worker's time (ms) for the chunks since the last report.
      took: 0,
      made: 0,
    };
    this.streams.push(stream);
    // (A worker that may never run gets a copy: if it does not, the song is played here.)
    const { bytes } = message;
    const given = this.alive.has(worker) && bytes instanceof ArrayBuffer ? [bytes] : [];
    const buffers = Array.from({ length: chunks }, () => new ArrayBuffer(CHUNK * 8));
    const start = this.takeCommands(stream).bytes;
    worker.postMessage(
      { type: 'song', id, song: message, start, rate: sampleRate, frames: CHUNK, buffers, ...this.mixer.asked },
      [...buffers, ...given],
    );
  }

  /** The reply to the page's 'song' message, once. */
  answer(s, ok, error) {
    if (!s.asked) return;
    s.asked = null;
    this.mixer.port.postMessage({ type: 'song', source: s.source, ok, ...(ok ? { ahead: s.seconds } : { error }) });
  }

  /** The slot is about to hold something else: the page hears no more of the song it held, which may play on. */
  forget(source) {
    for (const s of this.streams) {
      if (s.source !== source) continue;
      s.followed = false;
      // Without a voice it ends here.
      if (this.mixer.exports.cw_ahead_started(s.id) === 0) this.answer(s, false, 'another song took its slot');
    }
  }

  /** The page's 'songSounds': whether a worker plays that song. */
  changeSounds({ source, set }) {
    const s = this.streams.find((stream) => stream.source === source && stream.followed && !stream.gone);
    if (!s) return false;
    // (What its worker has not built yet it is built on; and if it is played here after all, too.)
    if (s.asked) s.asked.midiSet = set;
    s.worker.postMessage({ type: 'sounds', id: s.id, set });
    return true;
  }

  takeCommands(s) {
    const x = this.mixer.exports;
    const at = x.cw_ahead_out(s.id);
    const bytes = new Uint8Array(x.memory.buffer, at, x.cw_ahead_out_len(s.id)).slice().buffer;
    return { bytes, drain: x.cw_ahead_sent(s.id) === 1 };
  }

  /** The mixer followed commands: those for songs that a worker plays go on to it. */
  sent() {
    const x = this.mixer.exports;
    this.sweep();
    for (const s of this.streams) {
      const held = x.cw_ahead_held(s.id) === 1;
      if (x.cw_ahead_out_len(s.id) > 0) {
        const epoch = x.cw_ahead_epoch(s.id);
        let buffers = [];
        if (epoch !== s.epoch) {
          // It was moved: the queue is empty.
          s.epoch = epoch;
          s.came = 0;
          s.notes = [];
          buffers = s.buffers;
          s.buffers = [];
        }
        s.worker.postMessage({ type: 'commands', id: s.id, epoch, buffers, ...this.takeCommands(s) }, buffers);
      }
      if (held !== s.held) {
        s.held = held;
        if (s.shown) this.show(s, this.asHeld(s.shown, held));
      }
    }
  }

  /** The song's last 'songpos', stopped or playing again: that is not the worker's to say. */
  asHeld(shown, held) {
    const status = shown.status.slice();
    status[0] = held ? status[0] & ~PLAYING : status[0] | PLAYING;
    status[STATUS_VERSION] += 1;
    return { ...shown, status, levels: new Float32Array(shown.levels.length) };
  }

  receive(message) {
    if (message.type === 'error') {
      this.mixer.port.postMessage(message);
      return;
    }
    const x = this.mixer.exports;
    const s = this.streams.find((stream) => stream.id === message.id);
    if (!s || s.gone) return;
    if (message.type === 'chunk') {
      this.takeChunk(x, s, message);
    } else if (message.type === 'notes') {
      if (message.epoch === s.epoch) for (const note of message.notes) this.show(s, note.message);
    } else if (message.type === 'song') {
      this.answer(s, message.ok, message.error);
      if (!message.ok) x.cw_ahead_finish(s.id);
    } else if (message.type === 'ended') {
      x.cw_ahead_finish(s.id);
    }
  }

  takeChunk(x, s, { epoch, flags, took, buffer, notes, beats }) {
    s.took += took;
    s.made += 1;
    const room = x.cw_ahead_room(s.id, epoch);
    if (room === 0) {
      s.worker.postMessage({ type: 'empty', id: s.id, buffer }, [buffer]);
      return;
    }
    new Float32Array(x.memory.buffer, room, CHUNK * 2).set(new Float32Array(buffer));
    if (beats) new Float64Array(x.memory.buffer, x.cw_ahead_beats(s.id), beats.length).set(beats);
    x.cw_ahead_push(s.id, flags);
    s.buffers.push(buffer);
    for (const note of notes) {
      note.at += s.came;
      s.notes.push(note);
    }
    s.came += CHUNK;
  }

  /** Lets go of the songs whose voice is gone: in a message, as it frees memory. */
  sweep() {
    if (!this.streams.some((s) => s.gone)) return;
    for (const s of this.streams) if (s.gone) this.mixer.exports.cw_ahead_close(s.id);
    this.streams = this.streams.filter((s) => !s.gone);
  }

  /** The workers are gone: what they played fades out and ends. A song that waits for a worker which never ran is
   *  played here, unless a voice waits for it already. */
  dropWorkers() {
    const x = this.mixer.exports;
    const { alive } = this;
    this.workers = [];
    this.alive = new Set();
    for (const s of this.streams) {
      x.cw_ahead_finish(s.id);
      s.notes = [];
      s.shown = null;
      s.held = false;
      const { asked } = s;
      if (!asked || s.gone) continue;
      if (alive.has(s.worker) || x.cw_ahead_started(s.id) === 1) {
        this.answer(s, false, 'its worker is gone');
      } else {
        s.asked = null;
        this.mixer.receiveInOrder(asked);
      }
    }
  }

  // ---- the render callback ----

  /** After each quantum: the chunks that were played go back, and what the page should know of them goes out. */
  played(x) {
    for (let i = 0; i < this.streams.length; i++) {
      const s = this.streams[i];
      if (s.gone) continue;
      const played = x.cw_ahead_step(s.id);
      if (played >>> 0 === GONE) {
        s.gone = true;
        this.answer(s, false, 'it was stopped or replaced before it was built');
        s.worker.postMessage({ type: 'close', id: s.id });
        continue;
      }
      for (let k = 0; k < played; k++) {
        const buffer = s.buffers.shift();
        s.worker.postMessage({ type: 'empty', id: s.id, buffer }, [buffer]);
      }
      if (s.notes.length > 0) {
        const heard = x.cw_ahead_heard(s.id);
        while (s.notes.length > 0 && s.notes[0].at <= heard) this.show(s, s.notes.shift().message);
      }
    }
  }

  /** Tells the page where a song is ('songpos') or how its channels look ('songscope'). */
  show(s, message) {
    if (!s.followed) return;
    const position = message.type === 'songpos';
    if (position) s.shown = message;
    if (this.mixer.quiet) {
      if (position) s.missed = message;
      return;
    }
    if (position) s.missed = null;
    message.frame = this.mixer.exports.cw_frame();
    message.sources[0] = s.source;
    this.mixer.port.postMessage(message, position ? [] : [message.data.buffer]);
  }

  /** The page is shown again: where the songs are now. */
  shown() {
    for (const s of this.streams) if (s.missed) this.show(s, s.missed);
  }

  /** For the telemetry: of each song its slot, how much of it is made and not heard yet and the least of that since
   *  the last report (seconds), how often there was nothing, and how much of its time the worker needs for it. */
  report() {
    const x = this.mixer.exports;
    return this.streams.filter((s) => !s.gone).map((s) => {
      const load = s.made > 0 ? (s.took * sampleRate) / (s.made * CHUNK * 1000) : 0;
      s.took = 0;
      s.made = 0;
      return {
        source: s.source,
        queued: x.cw_ahead_queued(s.id) / sampleRate,
        least: x.cw_ahead_least(s.id) / sampleRate,
        misses: x.cw_ahead_misses(s.id),
        load,
      };
    });
  }
}

globalThis.CubedAhead = CubedAhead;
