// The recorded sounds the page gives the worklet ('recording', 'forget-recordings'): what is taken, refused and freed,
// and how long the audio thread is held up by ten minutes of stereo. In node, on the real wasm module:
//
//   cargo build -p cubed-worklet --target wasm32-unknown-unknown --release
//   node crates/worklet/test/recordings.mjs
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { WASM, loadWorklet, ready } from './worklet.mjs';

const Processor = await loadWorklet();
const wasm = await WebAssembly.compile(readFileSync(WASM));
const KEY = 0xfedcba9876543210n;

/** The message for a part; the samples say where they belong. */
const part = (key, channels, frames, at, count) => ({
  type: 'recording', key, rate: 48000, channels, gain: 1, frames, at,
  samples: Int16Array.from({ length: count * channels }, (_, i) => (at * channels + i) % 30000),
});
const count = (p) => p.exports.cw_recording_count();
const errors = (p) => p.sent.splice(0).filter((m) => m.type === 'error').map((m) => m.message);

{ // Whole, in parts, again, and by either kind of name.
  const p = await ready(Processor, wasm);
  p.receive({ type: 'recording', key: 'ab', rate: 44100, channels: 2, gain: 1, samples: new Int16Array(200) });
  assert.equal(count(p), 1);
  for (const at of [0, 100, 100, 200]) {
    assert.equal(count(p), 1);
    p.receive(part(at ? KEY : 'fedcba9876543210', 1, 250, at, at === 200 ? 50 : 100));
  }
  assert.equal(count(p), 2);
  p.receive(part(KEY, 1, 250, 0, 100));
  assert.equal(count(p), 2);
  assert.deepEqual(errors(p), []);

  // What does not fit is said, and the parts go on where they were.
  p.receive(part(5n, 1, 250, 0, 100));
  p.receive(part(5n, 1, 250, 150, 100));
  p.receive(part(5n, 1, 999, 100, 100));
  p.receive(part(5n, 1, 250, 100, 151));
  p.receive(part(6n, 3, 250, 0, 10));
  p.receive(part(6n, 1, 0, 0, 0));
  p.receive({ type: 'recording', key: 'no key', channels: 1, samples: new Int16Array(5) });
  const said = errors(p);
  assert.equal(said.length, 6);
  assert.match(said[0], /recording 5: frame 150 came, and it is there up to 100/);
  p.receive(part(5n, 1, 250, 100, 150));
  assert.equal(count(p), 3);
  assert.deepEqual(errors(p), []);

  // Freed, also one that is half there: its parts begin again.
  p.receive(part(7n, 1, 200, 0, 100));
  p.receive({ type: 'forget-recordings', keep: [KEY, '5'] });
  assert.equal(count(p), 2);
  p.receive(part(7n, 1, 200, 100, 100));
  assert.equal(errors(p).length, 1);
  p.receive(part(7n, 1, 200, 0, 200));
  assert.equal(count(p), 3);
  p.receive({ type: 'forget-recordings' });
  assert.equal(count(p), 0);
}

{ // Ten minutes of stereo in parts of a second: 115 MB. What is freed is used again.
  const p = await ready(Processor, wasm);
  const seconds = 600, frames = seconds * 48000;
  const samples = new Int16Array(2 * 48000).fill(1000);
  const memory = () => p.exports.memory.buffer.byteLength / 2 ** 20;
  const before = memory();
  for (const key of [1n, 2n]) {
    const took = [];
    for (let s = 0; s < seconds; s++) {
      const from = performance.now();
      p.receive({ type: 'recording', key, rate: 48000, channels: 2, gain: 1, frames, at: s * 48000, samples });
      took.push(performance.now() - from);
    }
    assert.equal(count(p), 1);
    const [first, last] = [took[0], took.at(-1)];
    took.sort((a, b) => a - b);
    const ms = (x) => x.toFixed(2);
    console.log(`ten minutes in parts of a second: first ${ms(first)} ms, middle ${ms(took[300])}, last ${ms(last)}, longest ${ms(took.at(-1))}; ${memory().toFixed(0)} MB`);
    // (A quantum is 2.7 ms; a computer that does something else may take one away.)
    assert.ok(took[590] < 2, `${ms(took[590])} ms`);
    const from = performance.now();
    p.receive({ type: 'forget-recordings', keep: [] });
    console.log(`  forgotten in ${ms(performance.now() - from)} ms`);
  }
  assert.ok(memory() < before + 130, 'the second went where the first was');
  assert.deepEqual(errors(p), []);
  // More than there can be: said, and the worklet goes on.
  for (let key = 10n; key < 20n; key += 1n) p.receive(part(key, 2, 80_000_000, 0, 10));
  assert.match(errors(p)[0], /recording d: there is no room for its 80000000 frames/);
  p.receive({ type: 'forget-recordings' });
  p.receive(part(9n, 1, 10, 0, 10));
  assert.equal(count(p), 1);
}
console.log('recordings: ok');
