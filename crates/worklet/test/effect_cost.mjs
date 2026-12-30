// What the effects of a bus (and of a song's chains) cost in the worklet, measured in node on the release wasm module:
//  * to build: the 'effect' message, which runs in the message handler on the audio thread. The first of a kind in a
//    fresh module instance (memory grows, the code is cold), and the median and the most of 30 after it;
//  * to run: a quantum of 128 frames with the effect on a bus that plays noise, less the same quantum without it. The
//    median of the quanta, in us; a quantum is 2667 us at 48 kHz.
//
//   cargo build -p cubed-worklet --target wasm32-unknown-unknown --release
//   node crates/worklet/test/effect_cost.mjs [name or name:param=value,param=value ...]        (from the repository root)
//
// Without names: every kind with its defaults. A parameter is given by its number (`compressor:6=1`).
import { readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, '..', '..', '..');
const wasm = await WebAssembly.compile(readFileSync(process.env.WASM || join(root, 'target', 'wasm32-unknown-unknown', 'release', 'cubed_worklet.wasm')));
const RATE = 48000;

// In the order of `EffectKind::ALL`.
const NAMES = ['reverb', 'delay', 'low_pass', 'high_pass', 'compressor', 'limiter', 'chorus', 'saturation', 'bitcrusher',
  'eq', 'space', 'motion', 'tape_delay', 'rotary', 'amp', 'equalizer', 'stereo_width', 'filter', 'gate', 'de_esser',
  'transients', 'drive', 'tremolo', 'bands', 'loudness'];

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

const median = (xs) => [...xs].sort((a, b) => a - b)[Math.floor(xs.length / 2)];
const out = [new Float32Array(128), new Float32Array(128)];
const quantum = (p) => p.process([], [out]);

async function instance() {
  const p = new Processor();
  p.receive({ type: 'init', wasm, maxVoices: 0, maxBuses: 0, maxClips: 0, seedLo: 1, seedHi: 0 });
  while (!p.exports) await new Promise((r) => setTimeout(r, 1));
  // A bus with a second of noise that goes round.
  const noise = () => Float32Array.from({ length: RATE }, () => Math.random() * 0.5 - 0.25);
  p.receive({ type: 'clip', id: 1, sampleRate: RATE, left: noise(), right: noise() });
  const v = new DataView(new ArrayBuffer(17 + 39));
  v.setUint8(0, 1); v.setUint16(1, 1, true); v.setUint8(16, 0); v.setUint16(14, 0xffff, true);
  let at = 17;
  v.setUint8(at, 11); v.setBigUint64(at + 1, 5n, true); v.setUint32(at + 9, 1, true); v.setUint16(at + 13, 1, true);
  v.setFloat32(at + 15, 1, true); v.setFloat32(at + 19, 1, true); v.setFloat32(at + 23, 0, true);
  v.setUint8(at + 27, 1); v.setUint8(at + 28, 128);
  p.receive({ type: 'commands', bytes: v.buffer });
  for (let i = 0; i < 400; i++) quantum(p);
  if (!out[0].some((x) => x !== 0)) throw new Error('the bus is silent');
  return p;
}

function set(p, kind, settings) {
  const x = p.exports;
  let params;
  if (kind >= 0) {
    x.cw_effect_defaults(kind);
    params = new Float32Array(x.memory.buffer, x.cw_effect_params(), x.cw_effect_param_count()).slice();
    for (const [i, value] of settings) params[i] = value;
  }
  const from = performance.now();
  p.receive({ type: 'effect', bus: 1, slot: 0, kind, params });
  return (performance.now() - from) * 1000;
}

function run(p, quanta) {
  const times = [];
  for (let i = 0; i < quanta; i++) {
    const from = performance.now();
    quantum(p);
    times.push((performance.now() - from) * 1000);
  }
  return median(times);
}

const asked = process.argv.slice(2);
console.log('| effect | first build us | build us, median | most | a quantum us | memory MB |\n|---|---:|---:|---:|---:|---:|');
for (const what of asked.length ? asked : NAMES) {
  const [name, given = ''] = what.split(':');
  const kind = NAMES.indexOf(name);
  const settings = given.split(',').filter(Boolean).map((s) => s.split('=').map(Number));
  const p = await instance();
  if (kind < 0 || p.exports.cw_effect_defaults(kind) !== 1) {
    console.log(`| ${what} | not in this build |`);
    continue;
  }
  const memory = p.exports.memory.buffer.byteLength;
  const first = set(p, kind, settings);
  const grown = (p.exports.memory.buffer.byteLength - memory) / 1e6;
  const builds = [];
  for (let i = 0; i < 30; i++) {
    for (let q = 0; q < 8; q++) quantum(p);
    builds.push(set(p, kind, settings));
  }
  run(p, 3000);
  const costs = [];
  for (let round = 0; round < 5; round++) {
    set(p, kind, settings);
    run(p, 200);
    const on = run(p, 1500);
    set(p, -1, []);
    run(p, 200);
    costs.push(on - run(p, 1500));
  }
  console.log(`| ${what} | ${first.toFixed(0)} | ${median(builds).toFixed(0)} | ${Math.max(...builds).toFixed(0)} | ${median(costs).toFixed(1)} | ${grown.toFixed(1)} |`);
}
