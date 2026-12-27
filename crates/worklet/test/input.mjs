// What comes in at the node's input is heard through a patch with an `audio_input` node, in the quantum it came in, while
// somebody monitors it, and costs nothing otherwise. The real processor and wasm module, in node:
//
//   cargo build -p cubed-worklet --target wasm32-unknown-unknown --release
//   node crates/worklet/test/input.mjs
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { commands, monitor, playSource, setBus, stopVoice } from './wire.mjs';
import { WASM, loadWorklet, ready } from './worklet.mjs';

const Processor = await loadWorklet();
const wasm = await WebAssembly.compile(readFileSync(WASM));
const patch = readFileSync(new URL('./fixtures/clean_input.json', import.meta.url));
// (The patch is the input, both sides as they are, through a mixer that has them in the middle.)
const CENTRE = Math.SQRT1_2;
const QUANTUM = 128;

const synth = (more) => ({ type: 'synth', source: 0, oneShot: false, bytes: new Uint8Array(patch).buffer, ...more });
const wave = (i, hz) => 0.4 * Math.sin((2 * Math.PI * hz * i) / 48000);

class Side {
  static async open(message) {
    const side = new Side();
    side.p = await ready(Processor, wasm);
    side.frame = 0;
    // How often the wasm module was given an input.
    side.handed = 0;
    const own = side.p.exports;
    side.p.exports = { ...own, memory: own.memory, cw_hear: (...a) => { side.handed += 1; own.cw_hear(...a); } };
    side.p.receive(message);
    side.p.settling = null;
    assert.deepEqual(side.p.sent.filter((m) => m.type === 'song').map((m) => m.ok), [true]);
    side.p.receive(commands(setBus(1, 0), playSource(1, 0, 1)));
    return side;
  }
  /** `n` quanta with an input of `channels` (null: the node has none); the largest sound, and how far it is from the
   *  input as it came in. */
  run(n, channels = 2) {
    let most = 0, off = 0;
    for (let q = 0; q < n; q++) {
      const input = Array.from({ length: channels ?? 0 }, (_, c) => Float32Array.from({ length: QUANTUM }, (_, i) => wave(this.frame + i, c ? 750 : 375)));
      const out = [new Float32Array(QUANTUM), new Float32Array(QUANTUM)];
      assert.equal(this.p.process(channels === null ? [] : [input], [out]), true);
      for (const side of [0, 1]) out[side].forEach((x, i) => {
        const came = input.length ? input[Math.min(side, input.length - 1)][i] : 0;
        most = Math.max(most, Math.abs(x));
        off = Math.max(off, Math.abs(x - came * CENTRE));
      });
      this.frame += QUANTUM;
    }
    assert.deepEqual(this.p.sent.filter((m) => m.type === 'error'), []);
    return { most, off };
  }
}

{ // Not before it is monitored, then at once, one channel on both sides, and off with a fade.
  const side = await Side.open(synth());
  assert.equal(side.run(20).most, 0);
  assert.equal(side.handed, 0, 'nobody listens: nothing is copied');
  side.p.receive(commands(monitor(1, true)));
  side.run(8);
  for (const channels of [2, 1, 2]) assert.ok(side.run(50, channels).off < 1e-3, `${channels} channels, in the same quantum`);
  // The microphone is taken away (a node without connections has an input without channels), or there never was one.
  const before = side.handed;
  side.run(1, 0);
  assert.equal(side.run(20, 0).most, 0);
  assert.equal(side.run(20, null).most, 0);
  assert.equal(side.handed, before);
  assert.ok(side.run(20).off < 1e-3);
  side.p.receive(commands(monitor(1, false)));
  side.run(8);
  const after = side.handed;
  assert.equal(side.run(20).most, 0);
  assert.equal(side.handed, after, 'and nothing is copied again');
}
{ // A synth built to be monitored, and one that takes over from it, also with more than two channels.
  const side = await Side.open(synth({ monitor: true }));
  side.run(8);
  assert.ok(side.run(20, 4).off < 1e-3);
  side.p.receive({ type: 'swap', source: 1, bytes: new Uint8Array(patch).buffer, play: playSource(2, 1, 1).buffer, oldVoice: 1, fadeFrames: 1000, held: [], warmBlocks: 20, monitor: true });
  const { most, off } = side.run(60);
  assert.ok(side.p.sent.some((m) => m.type === 'swap' && m.phase === 'done'));
  // (Linear fades, the new one some milliseconds behind: `swaps` have that, whatever they play.)
  assert.ok(most < 0.4 * CENTRE + 1e-3 && off < 0.12, `${most} ${off}`);
  assert.ok(side.run(20).off < 1e-3, 'the new one goes on');
  // `monitor` counts for one message.
  side.p.receive(commands(stopVoice(1, 0)));
  side.p.receive(synth());
  side.p.receive(commands(playSource(3, 0, 1)));
  side.run(1);
  assert.equal(side.run(20).most, 0);
}
console.log('input: ok');
