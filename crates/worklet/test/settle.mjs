// After a build that held the audio thread up, the messages behind it wait until quanta come at the clock's pace, and then
// run in their order (cubed-worklet.js, LONG_BUILD_MS). The processor alone, on a stand-in for the wasm:
//
//   node crates/worklet/test/settle.mjs
import assert from 'node:assert/strict';

let Processor;
globalThis.sampleRate = 48000;
globalThis.AudioWorkletProcessor = class {
  constructor() { this.port = { postMessage() {}, onmessage: null }; }
};
globalThis.registerProcessor = (_name, cls) => { Processor = cls; };
await import(new URL('../js/cubed-worklet.js', import.meta.url).href);

const clock = { now: 1000 };
Date.now = () => clock.now;
const QUANTUM_MS = 128000 / 48000;
const out = () => [[new Float32Array(128), new Float32Array(128)]];

/** A processor whose builds take `buildMs`, and the messages it applied, in order. */
function processor(buildMs) {
  const p = new Processor();
  const applied = [];
  p.exports = new Proxy({ memory: { buffer: new ArrayBuffer(4096) } }, {
    get: (x, name) => x[name] ?? (() => 0),
  });
  const apply = p.apply.bind(p);
  p.apply = (message) => {
    applied.push(message.name);
    if (['song', 'songUpdate', 'songStep'].includes(message.type)) clock.now += message.ms ?? buildMs;
    else apply({ type: 'nothing' });
  };
  return { p, applied };
}
const run = (p, quanta, msEach) => {
  for (let i = 0; i < quanta; i++) { p.process([], out()); clock.now += msEach; }
};

{ // A quick build holds nothing up.
  const { p, applied } = processor(1);
  p.receive({ type: 'song', name: 'song' });
  p.receive({ type: 'commands', name: 'play' });
  assert.deepEqual(applied, ['song', 'play']);
}
{ // A long one: what follows waits, through a burst of late quanta too, then comes in order.
  const { p, applied } = processor(300);
  p.receive({ type: 'song', name: 'song' });
  p.receive({ type: 'commands', name: 'seek' });
  p.receive({ type: 'commands', name: 'play' });
  run(p, 60, 0.1);
  assert.deepEqual(applied, ['song'], 'the browser is catching up');
  run(p, 30, QUANTUM_MS);
  assert.deepEqual(applied, ['song', 'seek', 'play']);
  p.receive({ type: 'commands', name: 'stop' });
  assert.equal(applied.at(-1), 'stop', 'nothing waits any more');
}
{ // A build among the waiting messages makes the ones behind it wait again.
  const { p, applied } = processor(300);
  for (const [type, name] of [['song', 'one'], ['commands', 'play one'], ['song', 'two'], ['commands', 'play two']]) p.receive({ type, name });
  run(p, 14, QUANTUM_MS);
  assert.deepEqual(applied, ['one', 'play one', 'two']);
  run(p, 14, QUANTUM_MS);
  assert.deepEqual(applied, ['one', 'play one', 'two', 'play two']);
}
{ // A browser whose quanta never come evenly plays all the same.
  const { p, applied } = processor(300);
  p.receive({ type: 'song', name: 'song' });
  p.receive({ type: 'commands', name: 'play' });
  run(p, 340, 0);
  assert.deepEqual(applied, ['song', 'play']);
}
{ // An engine built for an edit of the playing song waits like any other build: the next one, and the clip it is for.
  const { p, applied } = processor(30);
  for (const [type, name] of [['songUpdate', 'first'], ['songStep', 'second'], ['commands', 'clip']]) p.receive({ type, name });
  assert.deepEqual(applied, ['first']);
  run(p, 14, QUANTUM_MS);
  assert.deepEqual(applied, ['first', 'second']);
  run(p, 14, QUANTUM_MS);
  assert.deepEqual(applied, ['first', 'second', 'clip']);
}
{ // An offline context has no clock to fall behind: the start of what it renders is not left out.
  const instantiate = WebAssembly.instantiate;
  const p = new Processor();
  const applied = [];
  WebAssembly.instantiate = async () => ({ instance: { exports: new Proxy({ memory: { buffer: new ArrayBuffer(4096) } }, { get: (x, name) => x[name] ?? (() => 0) }) } });
  p.apply = (message) => { applied.push(message.name); clock.now += 300; };
  await p.init({ type: 'init', wasm: null, offline: true });
  WebAssembly.instantiate = instantiate;
  p.receive({ type: 'song', name: 'song' });
  p.receive({ type: 'commands', name: 'play' });
  assert.deepEqual(applied, ['song', 'play']);
}
console.log('settle: ok');
