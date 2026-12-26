// The worklet in node, for the tests: the globals of an AudioWorkletGlobalScope, as far as the processor uses them.
import { fileURLToPath, pathToFileURL } from 'node:url';
import { dirname, join, resolve } from 'node:path';

export const RATE = 48000;
const here = dirname(fileURLToPath(import.meta.url));
export const root = resolve(here, '..', '..', '..');
export const WASM = process.env.WASM || join(root, 'target', 'wasm32-unknown-unknown', 'release', 'cubed_worklet.wasm');

/** Loads the processor's files into this process as a worklet would; returns the processor's class. */
export async function loadWorklet() {
  let Processor;
  globalThis.sampleRate = RATE;
  globalThis.AudioWorkletProcessor = class {
    constructor() {
      this.sent = [];
      this.port = { postMessage: (message) => this.sent.push(message), onmessage: null };
    }
  };
  globalThis.registerProcessor = (_name, cls) => { Processor = cls; };
  for (const file of ['cubed-worklet.js', 'ahead-worklet.js']) await import(pathToFileURL(join(here, '..', 'js', file)).href);
  return Processor;
}

/** A processor that is ready. */
export async function ready(Processor, wasm, more = {}) {
  const p = new Processor();
  p.receive({ type: 'init', wasm, maxVoices: 0, maxBuses: 0, maxClips: 0, seedLo: 1, seedHi: 0, ...more });
  while (!p.sent.some((m) => m.type === 'ready' || m.type === 'error')) await new Promise((r) => setTimeout(r, 1));
  const failed = p.sent.find((m) => m.type === 'error');
  if (failed) throw new Error(failed.message);
  p.sent.length = 0;
  return p;
}
