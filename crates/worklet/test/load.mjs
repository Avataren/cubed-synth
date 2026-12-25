// The load and the dropouts the worklet reports (cubed-worklet.js, LoadMeter), on a clock the test moves:
//
//   node crates/worklet/test/load.mjs
import assert from 'node:assert/strict';

let Processor;
globalThis.sampleRate = 48000;
globalThis.AudioWorkletProcessor = class {
  constructor() { this.port = { postMessage() {}, onmessage: null }; }
};
globalThis.registerProcessor = (_name, cls) => { Processor = cls; };
const time = { now: 5000 };
Object.defineProperty(globalThis, 'performance', { value: { now: () => time.now }, configurable: true });
await import(new URL('../js/cubed-worklet.js', import.meta.url).href);

const QUANTUM = 128000 / 48000;
let sound = [[new Float32Array(128).fill(0.1), new Float32Array(128)]];
const near = (a, b, by, what) => assert.ok(Math.abs(a - b) <= by, `${what}: ${a}, not ${b}`);

let seed = 1;
const random = () => (seed = (seed * 16807) % 2147483647) / 2147483647;

/** Renders `seconds` in bursts of `burst` quanta, each quantum `work` of its time, the clock counting steps of `step` ms.
 *  A burst starts up to a millisecond late, as a thread is woken: exactly even starts would all fall on the same few
 *  places between a coarse clock's steps, which no computer does. */
function run(p, seconds, { burst = 1, work = 0, step = 0 } = {}) {
  let wall = p.wall ?? time.now;
  const set = (t) => { time.now = step ? Math.floor(t / step) * step : t; };
  for (let n = 0; n < (seconds * 1000) / QUANTUM; n += burst) {
    let t = wall + random();
    for (let i = 0; i < burst; i++) {
      set(t);
      p.render = () => { t += work * QUANTUM; set(t); };
      p.process([], sound);
    }
    wall += burst * QUANTUM;
  }
  p.wall = wall;
}
const processor = () => { const p = new Processor(); p.exports = {}; p.wall = time.now; return p; };

{ // The share of its time a quantum takes.
  const p = processor();
  run(p, 1, { work: 0.3 });
  near(p.meter.load, 0.3, 0.001, 'load');
  run(p, 1, { work: 0.05 });
  near(p.meter.load, 0.05, 0.001, 'load goes down again');
  assert.equal(p.meter.dropouts, 0);
}
{ // Bursts of a device buffer (3 to 85 ms) are no dropouts, on a clock of whole milliseconds too, and the load stays right.
  for (const burst of [1, 3, 8, 15, 32]) for (const step of [0, 1]) {
    const p = processor();
    const seen = [];
    for (let i = 0; i < 20; i++) { run(p, 0.5, { burst, work: 0.22, step }); seen.push(p.meter.load); }
    assert.equal(p.meter.dropouts, 0, `bursts of ${burst}, clock steps ${step}`);
    near(seen.slice(1).reduce((a, b) => a + b) / (seen.length - 1), 0.22, 0.03, `load in bursts of ${burst}, clock steps ${step}`);
  }
}
{ // Held up once is one dropout, wherever in a measurement; a context that was suspended for a while is none.
  for (const burst of [1, 8, 32]) for (const at of [0, 0.03, 0.11, 0.2, 0.249]) {
    const p = processor();
    run(p, 2 + at, { burst, work: 0.1 });
    p.wall += 120;
    run(p, 2, { burst, work: 0.1 });
    assert.equal(p.meter.dropouts, 1, `left out, bursts of ${burst}, at ${at}`);
    p.wall += 30000;
    run(p, 2, { burst, work: 0.1 });
    assert.equal(p.meter.dropouts, 1, 'suspended');
  }
}
{ // The same when the browser renders what it missed afterwards, all at once (Chromium does).
  for (const at of [0, 0.03, 0.11, 0.2, 0.249]) {
    const p = processor();
    run(p, 2 + at, { burst: 8, work: 0.1 });
    const wall = p.wall;
    time.now = wall + 120;
    for (let i = 0; i < 48; i++) { p.render = () => { time.now += 0.2; }; p.process([], sound); }
    p.wall = wall + 48 * QUANTUM;
    run(p, 2, { burst: 8, work: 0.1 });
    assert.equal(p.meter.dropouts, 1, `rendered afterwards, at ${at}`);
  }
}
{ // Held up while nothing sounds: nobody heard it.
  const p = processor();
  const loud = sound;
  sound = [[new Float32Array(128), new Float32Array(128)]];
  run(p, 2, { burst: 8 });
  p.wall += 120;
  run(p, 2, { burst: 8 });
  assert.equal(p.meter.dropouts, 0);
  sound = loud;
}
{ // A message that holds the thread up counts as work.
  const p = processor();
  p.apply = () => { time.now += 100; };
  p.receive({ type: 'commands' });
  p.wall = time.now;
  run(p, 0.25);
  assert.ok(p.meter.load > 0.35, `load ${p.meter.load}`);
}
console.log('load: ok');
