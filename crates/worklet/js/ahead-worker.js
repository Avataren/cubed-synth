// Plays songs ahead of the sound, in a worker of the page: the same processor and wasm module as the audio
// thread's (cubed-worklet.js, which has to lie beside this file), one of them for each song, driven as fast as there
// is room for its sound. The audio thread's side, and the messages between the two, are in ahead-worklet.js.
//
// The page starts it as a module worker and sends it one message:
//   {type: 'init', wasm: ArrayBuffer or WebAssembly.Module, port: MessagePort}
// and the other end of the port to the processor ({type: 'worker', port}). ahead-page.js does that.

// What a chunk says of the song (src/ahead/queue.rs).
const ENDED = 1;
const IDLE = 2;
const PLAYING = 4;
const SLOW = 8;
const QUANTUM = 128;
// Below this nothing sounds (-100 dB).
const SILENCE = 1e-5;
// Quanta (2.7 ms each at 48 kHz) in which what still rings of a song that was moved comes in. The notes of the new place
// begin after them, with all of their attack.
const LEAD_IN = 2;
// The most of a song that was stopped and moved that is made for nothing until it is silent (seconds).
const DRAIN = 4;
// A song gets the engines for other sounds while so much of its queue is full; then its chunks come first again.
const PLENTY = 0.6;
// Of the wasm module, the voice each worker's song plays on (WORKER_VOICE).
const VOICE = 1;
// So long (seconds of sound) after it got them, the synth it was played on before is silent and is freed.
const SOUNDS_GONE = 0.6;
// Of a song's status: that it plays, or a previewed note does.
const SOUNDING = 3;
const EVENT_SIZE = 9;
// What `cw_beat` says of a quantum (Beat::to_words).
const BEAT_WORDS = 7;

/** The songs of one worker. `Processor` is cubed-worklet.js's, `post(message, transfer)` goes to the audio thread. */
export class AheadSongs {
  constructor(Processor, wasm, post) {
    this.Processor = Processor;
    this.wasm = wasm;
    this.post = post;
    this.songs = new Map();
  }

  receive(message) {
    if (message.type === 'song') {
      this.open(message);
      return;
    }
    const song = this.songs.get(message.id);
    if (!song) return;
    if (message.type === 'empty') {
      song.buffers.push(message.buffer);
    } else if (message.type === 'commands') {
      const moved = message.epoch !== song.epoch;
      // (There is no way back from its end: the voice is gone.)
      if (moved && song.ended) this.post({ type: 'ended', id: song.id });
      song.moved ||= moved;
      song.epoch = message.epoch;
      song.buffers.push(...message.buffers);
      song.still = 0;
      song.idle = false;
      song.drain = message.drain ? Math.ceil((DRAIN * song.rate) / song.frames) : 0;
      song.commands.push(message.bytes);
      // While it sounds, a move waits for the next chunk (see `leadIn`).
      if (message.drain || !(song.moved && song.sounds)) this.follow(song);
    } else if (message.type === 'sounds') {
      song.wanted = message.set;
    } else if (message.type === 'close') {
      this.songs.delete(message.id);
    }
  }

  open({ id, song: asked, start, rate, frames, buffers, seedLo, seedHi, songHz }) {
    const processor = new this.Processor();
    const song = {
      id,
      processor,
      rate,
      frames,
      buffers,
      epoch: 0,
      // Built; and its voice ended.
      ready: false,
      ended: false,
      // A song under control says whether it plays; any other plays until it ends.
      follows: !!(asked.stopped || asked.follow),
      playing: !(asked.stopped || asked.follow),
      // Chunks in a row in which it neither played nor sounded; so many that no more are made.
      still: 0,
      idle: !!asked.stopped,
      drain: 0,
      // How many chunks its queue holds; the sounds it is to have, whether they are being built, and in how many
      // chunks the synth before can be freed.
      room: buffers.length,
      wanted: null,
      building: false,
      gone: 0,
      // It was moved, and no chunk was made since; the last one was not silent; commands it has not followed yet.
      moved: false,
      sounds: false,
      commands: [],
      // What the page is to know of the chunk that is being made, and the frame it is at.
      notes: [],
      at: 0,
      // Where the song's beat is in each of its quanta, if the song has one.
      beats: new Float64Array(Math.ceil(frames / QUANTUM) * BEAT_WORDS),
      hasBeat: false,
      scratch: new Float32Array(frames * 2),
    };
    this.songs.set(id, song);
    processor.port.postMessage = (message) => this.hear(song, message);
    // `offline`: nothing waits for a clock here. The messages wait until the module is there.
    processor.receive({ type: 'init', wasm: this.wasm, maxVoices: 0, maxBuses: 0, maxClips: 0, seedLo, seedHi, songHz, offline: true });
    processor.receive({ ...asked, source: 0, ahead: 0 });
    processor.receive({ type: 'commands', bytes: start });
  }

  /** What the processor would tell its page. */
  hear(song, message) {
    const { id } = song;
    if (message.type === 'songpos') {
      song.playing = (message.status[0] & SOUNDING) !== 0;
      song.notes.push({ at: song.at, message });
    } else if (message.type === 'songscope') {
      song.notes.push({ at: song.at, message });
    } else if (message.type === 'telemetry') {
      // The song's voice is the only one, and only its end is an event.
      if (message.events.byteLength >= EVENT_SIZE) song.ended = true;
    } else if (message.type === 'song') {
      song.ready = message.ok;
      this.post({ type: 'song', id, ok: message.ok, error: message.error });
      if (!message.ok) {
        this.songs.delete(id);
        return;
      }
      // A stopped song makes no sound before it is told something, but the page may ask where it is.
      if (song.idle) song.processor.postSongs(song.processor.exports);
      this.tellNow(song);
      this.wake?.();
    } else if (message.type === 'error') {
      // (Of a song that is not built yet: it never will be.)
      if (song.ready) this.post(message);
      else this.hear(song, { type: 'song', ok: false, error: message.message });
    }
  }

  /** Whether there is a chunk to make for `song`. */
  wants(song) {
    return song.ready && !song.ended && !song.idle && (song.drain > 0 || song.buffers.length > 0);
  }

  /** Makes one chunk, of the song that has the most room. Returns whether there is more to do. */
  turn() {
    let next = null;
    for (const song of this.songs.values()) {
      if (this.wants(song) && (!next || song.buffers.length > next.buffers.length)) next = song;
    }
    const changing = this.changing();
    // (To begin takes the longest: the list of those sounds may have to be read. The queues are full for that.)
    if (changing && (!next || (changing.wanted === null && next.buffers.length <= (1 - PLENTY) * next.room))) {
      this.change(changing);
      return true;
    }
    if (!next) return false;
    if (next.drain > 0) this.drain(next);
    else this.make(next);
    return true;
  }

  /** A song that is to have other sounds, or is getting them. */
  changing() {
    for (const song of this.songs.values()) {
      if (song.ready && !song.ended && (song.building || song.wanted !== null)) return song;
    }
    return null;
  }

  /** Builds one more engine for a song's other sounds. The last one asked for is the one it gets. */
  change(song) {
    const { processor } = song;
    try {
      if (song.wanted !== null) {
        const set = song.wanted;
        song.wanted = null;
        song.building = false;
        processor.beginSounds(0, VOICE, set);
        song.building = true;
      } else if (!processor.stepSounds()) {
        song.building = false;
        song.gone = Math.ceil((SOUNDS_GONE * song.rate) / song.frames);
      }
    } catch (error) {
      song.building = false;
      this.post({ type: 'error', message: String(error) });
    }
  }

  follow(song) {
    for (const bytes of song.commands.splice(0)) song.processor.receive({ type: 'commands', bytes });
  }

  render(song, chunk, from = 0, to = song.frames) {
    const { processor, frames } = song;
    for (let at = from; at < to; at += QUANTUM) {
      // (What it posts after a quantum is for when that was heard.)
      song.at = at + QUANTUM;
      processor.process([], [[chunk.subarray(at, at + QUANTUM), chunk.subarray(frames + at, frames + at + QUANTUM)]]);
      const { exports } = processor;
      const beat = exports.cw_beat();
      song.hasBeat = beat !== 0;
      if (song.hasBeat) song.beats.set(new Float64Array(exports.memory.buffer, beat, BEAT_WORDS), (at / QUANTUM) * BEAT_WORDS);
    }
  }

  /** The first chunk after a move: if the song sounded, it goes on for LEAD_IN, fading in, and moves then. Its notes would
   *  lose their attack in a fade, and without one what rings of the old place would begin with a click. Returns the frames
   *  that were made. */
  leadIn(song, chunk) {
    const frames = song.moved && song.sounds ? LEAD_IN * QUANTUM : 0;
    if (frames > 0) {
      this.render(song, chunk, 0, frames);
      for (let i = 0; i < frames; i++) {
        const gain = 0.5 - 0.5 * Math.cos((Math.PI * i) / frames);
        chunk[i] *= gain;
        chunk[song.frames + i] *= gain;
      }
      // (Where that was is not for the page: it left there.)
      song.notes = [];
    }
    song.moved = false;
    this.follow(song);
    return frames;
  }

  make(song) {
    const from = performance.now();
    const buffer = song.buffers.pop();
    const chunk = new Float32Array(buffer);
    this.render(song, chunk, this.leadIn(song, chunk));
    song.sounds = !silent(chunk);
    if (song.gone > 0 && --song.gone === 0) song.processor.exports.cw_song_sounds_free(VOICE);
    if (song.playing || song.sounds) song.still = 0;
    // (A song says that it plays only every `songEvery` quanta.)
    else if (++song.still * (song.frames / QUANTUM) > song.processor.songEvery) song.idle = true;
    const took = performance.now() - from;
    const slow = took * sampleRate > 500 * song.frames;
    const flags = (song.ended ? ENDED : 0) | (song.idle ? IDLE : 0) | (song.playing ? PLAYING : 0) | (slow ? SLOW : 0);
    const { id, epoch, notes } = song;
    song.notes = [];
    const beats = song.hasBeat ? song.beats.slice() : null;
    this.post({ type: 'chunk', id, epoch, flags, took, buffer, notes, beats }, [buffer]);
  }

  /** The song was stopped, faded out there, and moved: what still rings here is made and thrown away. */
  drain(song) {
    this.render(song, song.scratch);
    song.sounds = !silent(song.scratch);
    song.drain = song.sounds ? song.drain - 1 : 0;
    this.tellNow(song);
  }

  /** What the page is to know without waiting for the sound. */
  tellNow(song) {
    if (song.notes.length === 0) return;
    this.post({ type: 'notes', id: song.id, epoch: song.epoch, notes: song.notes });
    song.notes = [];
  }
}

function silent(chunk) {
  for (let i = 0; i < chunk.length; i += 1) if (Math.abs(chunk[i]) > SILENCE) return false;
  return true;
}

/** Runs `songs` a chunk at a time, so that a command waits for one chunk at most. */
function run(songs) {
  const { port1, port2 } = new MessageChannel();
  let due = false;
  const wake = () => {
    if (due) return;
    due = true;
    port2.postMessage(0);
  };
  port1.onmessage = () => {
    due = false;
    if (songs.turn()) wake();
  };
  songs.wake = wake;
}

async function start({ wasm, port }) {
  const waiting = [];
  port.onmessage = ({ data }) => waiting.push(data);
  let Processor;
  globalThis.AudioWorkletProcessor = class {
    constructor() {
      this.port = { postMessage() {}, onmessage: null };
    }
  };
  globalThis.registerProcessor = (_name, processor) => { Processor = processor; };
  try {
    const module = wasm instanceof WebAssembly.Module ? wasm : await WebAssembly.compile(wasm);
    // (The rate is the context's, which the page knows only once it runs: the first song says it.)
    const songs = new AheadSongs(null, module, (message, transfer) => port.postMessage(message, transfer ?? []));
    run(songs);
    const receive = async (message) => {
      if (message.type === 'song' && !Processor) {
        globalThis.sampleRate = message.rate;
        await import(new URL('./cubed-worklet.js', import.meta.url).href);
        songs.Processor = Processor;
      }
      songs.receive(message);
      songs.wake();
    };
    const failed = (message) => (error) => {
      if (message.type === 'song') port.postMessage({ type: 'song', id: message.id, ok: false, error: String(error) });
      else port.postMessage({ type: 'error', message: `the song worker: ${error}` });
    };
    // One after another, those that came meanwhile first.
    let last = Promise.resolve();
    const take = (message) => { last = last.then(() => receive(message)).catch(failed(message)); };
    waiting.forEach(take);
    port.onmessage = ({ data }) => take(data);
  } catch (error) {
    port.postMessage({ type: 'error', message: `the song worker: ${error}` });
  }
}

// (Not where a test imports the class.)
if (typeof WorkerGlobalScope !== 'undefined' && globalThis instanceof WorkerGlobalScope) {
  globalThis.onmessage = ({ data }) => { if (data.type === 'init') start(data); };
}
