// A native song whose recorded sounds come by message: before the song, after it, while it plays and with an edit; and the
// node's input on one of its tracks. The real processor and wasm module, in node:
//
//   cargo build -p cubed-worklet --target wasm32-unknown-unknown --release
//   node crates/worklet/test/audio_song.mjs
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { commands, monitorTrack, playSource, setBus, songMessage, songPlay, songSeek } from './wire.mjs';
import { RATE, WASM, loadWorklet, ready } from './worklet.mjs';

const Processor = await loadWorklet();
const wasm = await WebAssembly.compile(readFileSync(WASM));
const patch = JSON.parse(readFileSync(new URL('./fixtures/clean_input.json', import.meta.url)));
const QUANTUM = 128;
// A row is an eighth of a second at 120 and speed 6, and 240 ticks.
const ROW = RATE / 8;

/** A sound that tells its frames apart: two slow waves. Two seconds of it are never the same. */
const sound = (hz, seconds) => Int16Array.from({ length: seconds * RATE }, (_, i) => 9000 * Math.sin((2 * Math.PI * hz * i) / RATE) + 7000 * Math.sin((2 * Math.PI * 1.37 * i) / RATE));
const ONE = sound(31, 3), TWO = sound(53, 2);
const KEYS = { r1: 0xfedcba9876543210n, r2: 0x2n };
const SOUNDS = { r1: ONE, r2: TWO };

/** A song of a pattern of 64 rows played twice, as a snapshot has it: one track that plays `clips`. */
function song(clips) {
  const recordings = ['r1', 'r2'].filter((id) => clips.some((c) => c.takes[0][0] === id)).map((id) => ({
    id, name: id, rate: RATE, channels: 1, frames: SOUNDS[id].length, gain: 1, key: KEYS[id].toString(16).padStart(16, '0'),
  }));
  const slot = (i) => (i === 4 ? { slot: 5, bankName: 'Song', patchId: 'clean', patchName: 'Clean', instrumentName: 'Clean', source: 'song', instrumentType: 'synth', instrumentFormat: 'native' } : { slot: i + 1 });
  const data = {
    currentSong: { title: 'recorded', author: 'test', bpm: 120 }, moduleFormat: 'native', initialSpeed: 6, linearFrequency: true, patternRows: 64, stepSize: 1,
    patterns: [{ id: 'p0', name: 'P', rows: 64, tracks: [0, 1].map((t) => ({ id: `T0${t + 1}`, name: `Track ${t + 1}`, entries: [], interpolations: [] })) }],
    sequence: ['p0', 'p0'], currentPatternId: 'p0',
    instrumentSlots: Array.from({ length: 130 }, (_, i) => slot(i)), activeInstrumentId: '01', currentInstrumentPage: 0,
    songPatches: { clean: patch },
    audio: { tracks: [[0, 5]], recordings, clips },
  };
  return new TextEncoder().encode(JSON.stringify({ version: 5, data }));
}
const clip = (id, recording, row, seconds, from = 0) => ({ id, track: 0, order: 0, tick: row * 240, seconds, takes: [[recording, from]] });

class Side {
  static async open() {
    const side = new Side();
    side.p = await ready(Processor, wasm);
    return side;
  }
  /** A build has the messages behind it wait for the clock, which stands still here. */
  receive(message) { this.p.receive(message); this.p.settling = null; }
  /** Sends a sound in `parts` parts, or some of them. */
  give(id, parts = 3, from = 0, to = parts) {
    const all = SOUNDS[id], size = Math.ceil(all.length / parts);
    for (let i = from; i < to; i++) {
      this.receive({ type: 'recording', key: KEYS[id], rate: RATE, channels: 1, gain: 1, frames: all.length, at: i * size, samples: all.slice(i * size, (i + 1) * size) });
    }
  }
  open(clips) {
    this.receive({ ...songMessage(Buffer.from(song(clips))), format: 6, looped: false });
    const reply = this.p.sent.findLast((m) => m.type === 'song');
    assert.ok(reply?.ok, reply?.error);
  }
  play() { this.receive(commands(setBus(1, 0), playSource(1, 0, 1), songPlay(1))); }
  /** `frames` of sound (whole quanta), of an input if there is one: the left side. */
  run(frames, input) {
    const all = new Float32Array(Math.ceil(frames / QUANTUM) * QUANTUM);
    for (let at = 0; at < all.length; at += QUANTUM) {
      const out = [new Float32Array(QUANTUM), new Float32Array(QUANTUM)];
      this.p.process([input ? [new Float32Array(QUANTUM).fill(input)] : []], [out]);
      all.set(out[0], at);
    }
    assert.deepEqual(this.p.sent.filter((m) => m.type === 'error' || m.error), []);
    return all;
  }
}

const peak = (x) => x.reduce((a, b) => Math.max(a, Math.abs(b)), 0);
const step = (x) => x.reduce((a, b, i) => Math.max(a, i ? Math.abs(b - x[i - 1]) : 0), 0);
/** How far `heard` is from `level` times the sound from frame `from` on. */
const off = (heard, all, from, level) => heard.reduce((a, x, i) => Math.max(a, Math.abs(x - (all[from + i] / 32768) * level)), 0);

const CLIPS = [clip(1, 'r1', 2, 2.5)];
const START = 2 * ROW;
let whole, level;

{ // As a page should do it: the sound, then the song.
  const side = await Side.open();
  side.give('r1');
  side.open(CLIPS);
  side.play();
  whole = side.run(4 * RATE);
  const first = whole.findIndex((x) => Math.abs(x) > 1e-4);
  assert.ok(first >= START && first < START + 300, `the clip starts at its tick: ${first}`);
  // (The song's own level and the patch's mixer: one number for all of it.)
  const at = 20_000;
  level = whole[START + at] / (ONE[at] / 32768);
  console.log(`the clip begins at frame ${first} of ${START}, level ${level.toFixed(4)}`);
  assert.ok(level > 0.1 && level < 1.5, `${level}`);
  assert.ok(off(whole.slice(START + 1000, START + 110_000), ONE, 1000, level) < 2e-3, 'it is the sound that was sent, in its place');
  assert.equal(peak(whole.slice(START + 2.6 * RATE)), 0, 'and it ends');
}
{ // The song first, and the sound before anybody plays it: the same.
  const side = await Side.open();
  side.open(CLIPS);
  side.give('r1');
  side.play();
  assert.deepEqual(side.run(4 * RATE), whole);
}
{ // The sound while it plays: silence until its last part, then it comes in where the song is, without a click.
  const side = await Side.open();
  side.open(CLIPS);
  side.play();
  side.give('r1', 3, 0, 2);
  const before = side.run(START + 40_000);
  assert.equal(peak(before), 0, 'nothing of a sound that is not whole');
  side.give('r1', 3, 2, 3);
  const after = side.run(RATE);
  assert.ok(off(after.slice(1000), ONE, before.length - START + 1000, level) < 2e-3, 'it is where it would have been');
  assert.ok(step(after) < 0.02, `${step(after)}`);
}
{ // An edit that brings another clip and its sound; what sounds goes on. What nobody needs any more is let go of.
  const side = await Side.open();
  side.give('r1');
  side.open(CLIPS);
  side.play();
  const first = side.run(START + 24_000);
  side.receive({ type: 'forget-recordings', keep: [] });
  side.give('r2');
  const edited = [CLIPS[0], clip(2, 'r2', 24, 1.5, 0.25)];
  side.receive({ type: 'songUpdate', source: 0, voice: 1, bytes: song(edited).buffer });
  for (;;) {
    const reply = side.p.sent.findLast((m) => m.type === 'songUpdate');
    assert.ok(reply.ok, reply.error);
    if (reply.done) break;
    side.receive({ type: 'songStep', source: 0 });
  }
  const rest = side.run(4 * RATE);
  const at = 24 * ROW - first.length;
  assert.ok(off(rest.slice(at + 1000, at + 60_000), TWO, 12_000 + 1000, level) < 2e-3, 'the new clip');
  // The first one's sound is not there any more, and the update names it: silent, but no click.
  assert.ok(step(rest) < 0.02, `${step(rest)}`);
  side.give('r1');
  side.receive(commands(songSeek(1, 0, 0)));
  const again = side.run(START + RATE);
  assert.ok(off(again.slice(START + 1000), ONE, 1000, level) < 2e-3, 'sent again it is there again');
}
{ // The input on the track: beside the clip, instead of it, and not at all.
  const side = await Side.open();
  side.give('r1');
  side.open(CLIPS);
  side.play();
  assert.equal(side.p.exports.cw_listens(), 0);
  side.receive(commands(monitorTrack(1, 0, 1)));
  assert.equal(side.p.exports.cw_listens(), 1);
  side.run(9600, 0.25);
  const alone = side.run(1280, 0.25);
  assert.ok(alone.every((x) => Math.abs(x - 0.25 * level) < 2e-3), 'the input alone, before the clip');
  const at = 9600 + 1280;
  const both = side.run(24_000, 0.25);
  const clipOnly = both.slice(START - at + 1000).map((x) => x - 0.25 * level);
  assert.ok(off(clipOnly, ONE, 1000, level) < 3e-3, 'both');
  side.receive(commands(monitorTrack(1, 0, 2)));
  side.run(4800, 0.25);
  assert.ok(side.run(1280, 0.25).every((x) => Math.abs(x - 0.25 * level) < 2e-3), 'the clip rests');
  side.receive(commands(monitorTrack(1, 0, 0)));
  side.run(4800, 0.25);
  assert.equal(side.p.exports.cw_listens(), 0);
}
console.log('audio song: ok');
