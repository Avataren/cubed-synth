// What a native synth song (the DAW's .cmod, format 6) or a MIDI file (format 7) costs in the worklet, measured in node: the real
// AudioWorkletProcessor (js/cubed-worklet.js) on the release wasm module, driven by hand the way a browser drives it.
// V8 runs the wasm there as a browser's audio thread does, so the numbers are the right order; a browser's audio
// thread has a deadline and a node process does not, so read the maxima as "what a block can cost", not as glitches.
//
//   cargo build -p cubed-worklet --target wasm32-unknown-unknown --release
//   node crates/worklet/test/native_cost.mjs [song.cmod or song.mid ...]          (from the repository root)
//
// (SIMD for wasm32 comes from .cargo/config.toml; a RUSTFLAGS in the environment turns that off.)
//
// With no files: the tracker's n56 fixture (2 instruments) and the worklet's demo (16 tracks on 6 instruments; two
// of its patches carry wavetables). WASM=<file> measures another build of the module. SECONDS=<n> (default 15) is how
// much of each song is rendered. ROUNDS=<n> (default 1) plays it so many times and takes the shortest time of each block, which
// is what the song costs where the rest of the computer is quiet. EDITED=<file> is the (one) song after an edit: it is given to the song while that plays,
// as the page does after an edit that needs an engine, and each message of that is a stall of the render callback, too.
//   cargo run --release -p cubed-mixer --features songs --example clip_song -- song.cmod edited.cmod
// writes such a pair, of twelve tracks of notes on an instrument each. (BUDGET=1 fails if that song takes over 500 ms to
// build or 35 % of a quantum to play.)
//
// For each song, two things:
//  * the 'song' message handler, which builds the song (one synth engine per instrument its cells use) on the audio
//    thread, between two render quanta: that is a stall of the render callback as long as the build. Cold: the first
//    build in a fresh module instance (wasm memory grows, nothing is warm; the median of 3 fresh instances); warm: the
//    median of 5 builds after it into other source slots, and a rebuild into the slot a song already holds (what an
//    editor's structural edit does: the handler also frees the song it replaces, which the render callback must not).
//  * the render callback (`process`, one 128-frame quantum = 2667 us at 48 kHz) while the song plays: the first
//    second (the compiler is still tiering the module up, the first notes allocate nothing but touch cold code),
//    then the rest: mean, 99th percentile and the worst block, as a share of the quantum.
import { readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, '..', '..', '..');
const wasm = readFileSync(process.env.WASM || join(root, 'target', 'wasm32-unknown-unknown', 'release', 'cubed_worklet.wasm'));
const RATE = 48000;
const QUANTUM_US = (128 / RATE) * 1e6;
const SECONDS = Number(process.env.SECONDS || 15);
const ROUNDS = Number(process.env.ROUNDS || 1);
const files = process.argv.slice(2);
if (files.length === 0) {
  files.push(
    join(root, 'crates', 'tracker', 'tests', 'fixtures', 'native', 'n56_pattern_shapes.cmod'),
    join(here, 'fixtures', 'native_demo.cmod'),
  );
}

// The globals an AudioWorkletGlobalScope has, as far as the processor uses them.
let Processor;
globalThis.sampleRate = RATE;
globalThis.AudioWorkletProcessor = class {
  constructor() {
    this.sent = [];
    this.port = { postMessage: (message) => this.sent.push(message), onmessage: null };
  }
};
globalThis.registerProcessor = (_name, cls) => { Processor = cls; };
await import(pathToFileURL(join(here, '..', 'js', 'cubed-worklet.js')).href);

// The commands this needs, encoded as cubed_mixer::wire does (as the page test does).
function setBus(bus, gainDb) {
  const v = new DataView(new ArrayBuffer(17));
  v.setUint8(0, 1); v.setUint16(1, bus, true); v.setUint16(3, 0, true);
  v.setFloat32(5, gainDb, true); v.setFloat32(9, 0, true); v.setUint8(13, 0);
  v.setUint16(14, 0xffff, true); v.setUint8(16, 0);
  return new Uint8Array(v.buffer);
}
function playSource(voice, source, bus) {
  const v = new DataView(new ArrayBuffer(34));
  v.setUint8(0, 21); v.setBigUint64(1, BigInt(voice), true); v.setUint32(9, source, true);
  v.setUint16(13, bus, true); v.setFloat32(15, 1, true); v.setFloat32(19, 0, true);
  v.setUint8(23, 128); v.setUint8(24, 0); v.setBigUint64(25, 0n, true); v.setUint8(33, 0);
  return new Uint8Array(v.buffer);
}
function songPlay(voice) {
  const v = new DataView(new ArrayBuffer(24));
  v.setUint8(0, 30); v.setBigUint64(1, BigInt(voice), true); v.setUint8(9, 0);   // kind 0: Play
  return new Uint8Array(v.buffer);
}

async function instance() {
  const p = new Processor();
  p.receive({ type: 'init', wasm, maxVoices: 0, maxBuses: 0, maxClips: 0, seedLo: 1, seedHi: 0 });
  while (!p.sent.some((m) => m.type === 'ready' || m.type === 'error')) await new Promise((r) => setTimeout(r, 1));
  const failed = p.sent.find((m) => m.type === 'error');
  if (failed) throw new Error(failed.message);
  p.sent.length = 0;
  return p;
}

/** After a long build the processor holds messages back until its quanta come at the clock's pace: here they never do. */
function settle(p) {
  while (p.settling) p.process([], [[new Float32Array(128), new Float32Array(128)]]);
}

/** The 'song' message handler on `bytes`, in ms: the stall of the render callback. */
function build(p, bytes, source) {
  const format = String.fromCharCode(...bytes.subarray(0, 4)) === 'MThd' ? 7 : 6;
  const copy = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
  settle(p);
  p.sent.length = 0;
  const start = performance.now();
  p.receive({ type: 'song', source, format, bytes: copy, subsong: 0, looped: true, stopped: true });
  const ms = performance.now() - start;
  const reply = p.sent.find((m) => m.type === 'song');
  if (!reply || !reply.ok) throw new Error(`the worklet refused the song: ${reply ? reply.error : 'no reply'}`);
  return ms;
}

const median = (xs) => [...xs].sort((a, b) => a - b)[Math.floor(xs.length / 2)];
const percentile = (xs, q) => [...xs].sort((a, b) => a - b)[Math.min(xs.length - 1, Math.floor(xs.length * q))];
const mean = (xs) => xs.reduce((a, b) => a + b, 0) / Math.max(1, xs.length);
const pct = (us) => `${((100 * us) / QUANTUM_US).toFixed(1)}%`;
const us = (x) => `${x.toFixed(0)} us`;

let failed = false;
for (const file of files) {
  const bytes = readFileSync(file);
  const name = file.split(/[\\/]/).pop();
  const colds = [];
  for (let i = 0; i < 3; i++) colds.push(build(await instance(), bytes, 0));
  const p = await instance();
  build(p, bytes, 0);
  const memoryOne = p.exports.memory.buffer.byteLength / 2 ** 20;
  const warm = [1, 2, 3, 4, 5].map((slot) => build(p, bytes, slot));
  const rebuilt = Array.from({ length: 5 }, () => build(p, bytes, 0));
  const range = (xs) => `${Math.min(...xs).toFixed(1)} to ${Math.max(...xs).toFixed(1)}`;
  console.log(`${name} (${bytes.length} bytes)`);
  console.log(`  build, the message handler: cold ${median(colds).toFixed(1)} ms (${range(colds)}), wasm memory ${memoryOne.toFixed(0)} MiB after it;`
    + ` warm into an empty slot ${median(warm).toFixed(1)} ms (${range(warm)}); rebuilt into its own slot ${median(rebuilt).toFixed(1)} ms (${range(rebuilt)});`
    + ` wasm memory ${(p.exports.memory.buffer.byteLength / 2 ** 20).toFixed(0)} MiB after 11 builds`);

  // Play it: a bus, the voice, Play. (A fresh instance: the build above ran 6 times in this one.)
  const out = [new Float32Array(128), new Float32Array(128)];
  const blocks = Math.floor((SECONDS * RATE) / 128);
  const times = new Float64Array(blocks).fill(Infinity);
  let peak = 0;
  let q;
  for (let round = 0; round < ROUNDS; round++) {
    q = await instance();
    build(q, bytes, 0);
    q.receive({ type: 'commands', bytes: new Uint8Array([...setBus(1, 0), ...playSource(5, 0, 1), ...songPlay(5)]).buffer });
    settle(q);
    for (let i = 0; i < blocks; i++) {
      const start = performance.now();
      q.process([], [out]);
      times[i] = Math.min(times[i], (performance.now() - start) * 1000);
      for (let k = 0; k < 128; k += 16) peak = Math.max(peak, Math.abs(out[0][k]));
    }
  }
  const first = Array.from(times.subarray(0, Math.floor(RATE / 128)));
  const rest = Array.from(times.subarray(Math.floor(RATE / 128)));
  console.log(`  render, first second: mean ${us(mean(first))} (${pct(mean(first))} of a quantum), worst ${us(Math.max(...first))} (${pct(Math.max(...first))})`);
  console.log(`  render, next ${SECONDS - 1} s: mean ${us(mean(rest))} (${pct(mean(rest))}), 99th percentile ${us(percentile(rest, 0.99))} (${pct(percentile(rest, 0.99))}), worst ${us(Math.max(...rest))} (${pct(Math.max(...rest))}); peak sample ${peak.toFixed(2)}`);
  const worst = Array.from(times, (t, i) => [t, i]).slice(Math.floor(RATE / 128)).sort((a, b) => b[0] - a[0]).slice(0, 3);
  console.log(`  the worst blocks: ${worst.map(([t, i]) => `${us(t)} at ${((i * 128) / RATE).toFixed(2)} s`).join(', ')}`);
  if (process.env.BUDGET && (median(colds) > 500 || mean(rest) > 0.35 * QUANTUM_US)) { console.log('  OVER THE BUDGET'); failed = true; }
  if (process.env.EDITED) {
    const edited = readFileSync(process.env.EDITED);
    const messages = [];
    const ask = (message) => {
      settle(q);
      q.sent.length = 0;
      const start = performance.now();
      q.receive(message);
      messages.push(performance.now() - start);
      return q.sent.find((m) => m.type === 'songUpdate') ?? { ok: false, error: 'no reply' };
    };
    let reply = ask({ type: 'songUpdate', source: 0, voice: 5, bytes: edited.buffer.slice(edited.byteOffset, edited.byteOffset + edited.byteLength) });
    while (reply.ok && !reply.done) reply = ask({ type: 'songStep', source: 0 });
    let silent = 0;
    for (let i = 0; i < 2 * RATE / 128; i++) {
      q.process([], [out]);
      if (out[0].every((s) => s === 0)) silent++;
    }
    console.log(`  an edit of it as it plays (${edited.length} bytes): ${messages.map((ms) => ms.toFixed(1)).join(' + ')} ms of messages; ${silent} silent blocks in the 2 s after it`);
    if (!reply.ok || silent > 0) { console.log(`  THE EDIT FAILED ${reply.error ?? ''}`); failed = true; }
  }
  if (!(peak > 0.01)) { console.log('  NOTHING WAS HEARD'); failed = true; }
  const rejected = q.sent.filter((m) => m.type === 'telemetry').map((m) => m.badBatches + m.rejected);
  if (rejected.some((n) => n > 0)) { console.log('  the worklet rejected commands'); failed = true; }
}
process.exit(failed ? 1 : 0);
