// The effects of a native song's tracks, brought by message while it plays, and what it shows of them. The real processor and
// wasm module, in node:
//
//   cargo build -p cubed-worklet --target wasm32-unknown-unknown --release
//   node crates/worklet/test/chain_song.mjs
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { commands, playSource, setBus, songMessage, songMeters, songPlay, songSeek, songStop, watchEffect } from './wire.mjs';
import { RATE, WASM, loadWorklet, ready } from './worklet.mjs';

const Processor = await loadWorklet();
const wasm = await WebAssembly.compile(readFileSync(WASM));
const patch = JSON.parse(readFileSync(new URL('./fixtures/clean_input.json', import.meta.url)));
const QUANTUM = 128;
const LONG = 3 * RATE;
const SOUND = Int16Array.from({ length: LONG }, (_, i) => 9000 * Math.sin((2 * Math.PI * 220 * i) / RATE));

/** A song whose first track plays one recorded sound from its start on: `ids` are the tracks', that one's first. With `effects`
 *  on it, it stands behind the others. */
function song(ids = ['T01', 'T02'], effects = undefined) {
  const at = effects ? ids.length - 1 : 0;
  const order = effects ? [...ids.slice(1), ids[0]] : ids;
  const slot = (i) => (i === 4 ? { slot: 5, bankName: 'Song', patchId: 'clean', patchName: 'Clean', instrumentName: 'Clean', source: 'song', instrumentType: 'synth', instrumentFormat: 'native' } : { slot: i + 1 });
  const data = {
    currentSong: { title: 'effects', author: 'test', bpm: 120 }, moduleFormat: 'native', initialSpeed: 6, linearFrequency: true, patternRows: 64, stepSize: 1,
    patterns: [{ id: 'p0', name: 'P', rows: 64, tracks: order.map((id) => ({ id, name: id, entries: [], interpolations: [] })) }],
    sequence: ['p0'], currentPatternId: 'p0',
    instrumentSlots: Array.from({ length: 130 }, (_, i) => slot(i)), activeInstrumentId: '01', currentInstrumentPage: 0,
    songPatches: { clean: patch },
    ...(effects && { studio: { chains: [{ track: at, id: ids[0], effects }] } }),
    audio: {
      tracks: [[at, 5]],
      recordings: [{ id: 'r1', name: 'r1', rate: RATE, channels: 1, frames: LONG, gain: 1, key: '0000000000000001' }],
      clips: [{ id: 1, track: at, order: 0, tick: 0, seconds: 3, takes: [['r1', 0]] }],
    },
  };
  return new TextEncoder().encode(JSON.stringify({ version: 5, data }));
}

const p = await ready(Processor, wasm);
/** A build has the messages behind it wait for the clock, which stands still here. */
const receive = (message) => { p.receive(message); p.settling = null; };
const last = (type) => p.sent.findLast((m) => m.type === type);
function run(frames) {
  const all = new Float32Array(Math.ceil(frames / QUANTUM) * QUANTUM);
  for (let at = 0; at < all.length; at += QUANTUM) {
    const out = [new Float32Array(QUANTUM), new Float32Array(QUANTUM)];
    p.process([[]], [out]);
    all.set(out[0], at);
  }
  return all;
}
/** The effects of a place, as `songs::chain_bytes` has them. */
function give(place, effects) {
  receive({ type: 'songChain', source: 0, voice: 1, bytes: new TextEncoder().encode(JSON.stringify({ ...place, effects })) });
  return last('songChain');
}
const peak = (x) => x.reduce((a, b) => Math.max(a, Math.abs(b)), 0);
const bend = (x) => x.slice(2).reduce((a, b, i) => Math.max(a, Math.abs(b - 2 * x[i + 1] + x[i])), 0);

receive({ type: 'recording', key: 1n, rate: RATE, channels: 1, gain: 1, frames: LONG, at: 0, samples: SOUND.slice() });
receive({ ...songMessage(Buffer.from(song())), format: 6, looped: false });
assert.ok(last('song')?.ok, last('song')?.error);
receive(commands(setBus(1, 0), playSource(1, 0, 1), songPlay(1)));
const bare = run(24_000);
const level = peak(bare.slice(4800));
assert.ok(level > 0.05, `${level}`);

const louder = { id: 1, kind: 'compressor', params: { threshold_db: 0, ratio: 1, makeup_db: 6, mode: 1 } };
assert.deepEqual(give({ track: 0 }, [louder]), { type: 'songChain', source: 0, ok: true });
const change = run(4800);
assert.ok(Math.abs(peak(change.slice(2400)) / level - 2) < 0.02, `6 dB more: ${peak(change.slice(2400)) / level}`);
assert.ok(bend(change) < 2.1 * bend(bare.slice(4800)), 'without a step');
assert.equal(last('songmeters'), undefined, 'nobody asked for meters');

receive(commands(songMeters(1, true), watchEffect(1, 0, 1)));
run(24_000);
const shown = last('songmeters');
assert.deepEqual([...shown.sources], [0]);
assert.deepEqual([...shown.watchedSources], [0]);
const numbers = new Float32Array(shown.meters.buffer);
// (`SongMeters::to_words`: eight of the master, the tracks', then how many effects and four of each.)
assert.equal(shown.meters.length, 73);
assert.ok(Math.abs(numbers[0] / (2 * level) - 1) < 0.05, `the master's peak: ${numbers[0]}`);
assert.ok(numbers[5] < -5 && numbers[5] > -40, `its loudness: ${numbers[5]}`);
assert.deepEqual([shown.meters[40], shown.meters[41]], [1, 1], 'one effect, number 1');
assert.ok(Math.abs(numbers[43] / numbers[42] - 2) < 0.02, 'what comes out is twice what comes in');
assert.equal(shown.watched.length, 2048);
assert.ok(peak(shown.watched) > 0);
receive(commands(songMeters(1, false), watchEffect(1, 0)));
run(4800);
const count = p.sent.filter((m) => m.type === 'songmeters').length;
run(4800);
assert.equal(p.sent.filter((m) => m.type === 'songmeters').length, count, 'they are off');

const wrong = give({ track: 'x' }, [louder]);
assert.ok(!wrong.ok && wrong.error, 'what cannot be read changes nothing');
// The track goes behind another one, and then that one goes: its sound and its effect with it, without a step.
for (const ids of [['T01', 'T02'], ['T01']]) {
  receive({ type: 'songUpdate', source: 0, voice: 1, bytes: new Uint8Array(song(ids, [louder])).buffer });
  const moving = [];
  for (;;) {
    const reply = last('songUpdate');
    assert.ok(reply.ok, reply.error);
    if (reply.done) break;
    moving.push(...run(QUANTUM));
    receive({ type: 'songStep', source: 0 });
  }
  moving.push(...run(9600));
  assert.ok(Math.abs(peak(moving) / level - 2) < 0.02, `6 dB more all the time: ${peak(moving) / level}`);
  for (let i = 0; i + 480 <= moving.length; i += 480) {
    assert.ok(peak(moving.slice(i, i + 480)) / level > 1.95, `and never less, from ${i} on`);
  }
  assert.ok(bend(moving) < 2.1 * bend(bare.slice(4800)), 'without a step');
}
assert.ok(give({ track: 0 }, []).ok);
run(9600);
assert.equal(p.tidies, false, 'the effect is freed');
receive(commands(songStop(1), songSeek(1, 0, 0)));
run(48_000);
receive(commands(songPlay(1)));
const again = run(24_000);
assert.ok(again.slice(4800).every((x, i) => Math.abs(x - bare[4800 + i]) < 1e-5), 'without effects it is as it was');
console.log('chain song: ok');
