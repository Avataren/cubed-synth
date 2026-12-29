// Songs that a worker plays ahead of the sound (js/ahead-worklet.js, js/ahead-worker.js) against the same songs in the audio
// thread, in node: the real processor, the real wasm module and the worker's own code, in one process, so that the test says when
// a message arrives.
//
//   cargo build -p cubed-worklet --target wasm32-unknown-unknown --release
//   node crates/worklet/test/ahead.mjs [song.mid or song.cmod ...]
//
// With files: only whether they sound the same both ways, SECONDS (default 20) of each.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { busGain, commands, playSource, setBus, songLoop, songMessage, songEffects, songMutes, songPlay, songScopes, songSeek, songStop, stopVoice } from './wire.mjs';
import { RATE, WASM, loadWorklet, ready, root } from './worklet.mjs';
import { AheadSongs } from '../js/ahead-worker.js';

const Processor = await loadWorklet();
const module = await WebAssembly.compile(readFileSync(WASM));
const LEAD = 0.171;
const QUANTUM = 128;

/** A song of a few bars, made here: a bass, chords and drums; `bars` long. */
function smallSong(bars) {
  const TICKS = 480;
  const events = [];
  const at = (tick, ...message) => events.push([tick, message]);
  at(0, 0xc0, 33); at(0, 0xc1, 4); at(0, 0xc2, 48);
  for (let bar = 0; bar < bars; bar++) {
    const top = bar * 4 * TICKS;
    for (let beat = 0; beat < 4; beat++) {
      const t = top + beat * TICKS;
      const note = 36 + ((bar * 5 + beat * 7) % 12);
      at(t, 0x90, note, 100); at(t + 400, 0x80, note, 0);
      at(t, 0x99, beat % 2 ? 38 : 36, 110); at(t + 60, 0x89, beat % 2 ? 38 : 36, 0);
      at(t + 240, 0x99, 42, 80); at(t + 300, 0x89, 42, 0);
    }
    for (const key of [60, 64, 67]) {
      at(top, 0x91, key + (bar % 3), 80); at(top + 1800, 0x81, key + (bar % 3), 0);
      at(top + 960, 0x92, key + 12, 60); at(top + 1900, 0x82, key + 12, 0);
    }
  }
  events.sort((a, b) => a[0] - b[0]);
  const track = [];
  const number = (n) => { const out = [n & 127]; while ((n >>= 7)) out.unshift((n & 127) | 128); return out; };
  let last = 0;
  for (const [tick, message] of events) { track.push(...number(tick - last), ...message); last = tick; }
  track.push(...number(bars * 4 * TICKS - last), 0xff, 0x2f, 0);
  const four = (n) => [n >>> 24, (n >> 16) & 255, (n >> 8) & 255, n & 255];
  const text = (s) => [...s].map((c) => c.charCodeAt(0));
  return new Uint8Array([...text('MThd'), ...four(6), 0, 0, 0, 1, TICKS >> 8, TICKS & 255, ...text('MTrk'), ...four(track.length), ...track]);
}

/** A processor with a worker that works when the test lets it, and what came out of it. */
class Side {
  static async open({ ahead = LEAD, ...init } = {}) {
    const side = new Side();
    side.p = await ready(Processor, module, init);
    side.ahead = ahead;
    side.heard = [[], []];
    // Where the song's beat was in each quantum (cw_beat).
    side.beats = [];
    side.frozen = false;
    if (ahead > 0) {
      const port = { postMessage: (message) => side.songs.receive(message), onmessage: null };
      side.port = port;
      side.toMain = [];
      side.songs = new AheadSongs(Processor, module, (message) => side.toMain.push(message));
      side.p.receive({ type: 'worker', port });
    }
    return side;
  }
  async song(file, more) {
    this.p.receive(songMessage(file, { ahead: this.ahead, ...more }));
    while (!this.sent('song').length) { await new Promise((r) => setTimeout(r, 1)); this.work(); }
    this.p.settling = null;
    return this.sent('song').at(-1);
  }
  /** Something that may be built in the audio thread. (The messages behind that wait by the clock, which stands still here.) */
  build(message) { this.p.receive(message); this.p.settling = null; }
  sent(type) { return this.p.sent.filter((m) => m.type === type); }
  tell(...list) { this.p.receive(commands(...list)); }
  /** The worker does what there is to do, and its messages arrive. */
  work() {
    if (!this.songs || this.frozen) return;
    while (this.songs.turn());
    this.arrive();
  }
  arrive() { for (const data of this.toMain.splice(0)) this.port.onmessage({ data }); }
  /** `n` quanta of sound. */
  run(n) {
    for (let i = 0; i < n; i++) {
      this.work();
      const out = [new Float32Array(QUANTUM), new Float32Array(QUANTUM)];
      this.p.process([], [out]);
      this.heard[0].push(out[0]); this.heard[1].push(out[1]);
      const { exports: x } = this.p, beat = x.cw_beat();
      this.beats.push(beat ? [...new Float64Array(x.memory.buffer, beat, 7)] : null);
    }
    return this;
  }
  /** What was heard from quantum `from` on: left, then right. */
  sound(from = 0, to = undefined) {
    return this.heard.map((side) => { const x = side.slice(from, to); const all = new Float32Array(x.length * QUANTUM); x.forEach((q, i) => all.set(q, i * QUANTUM)); return all; });
  }
}

const peak = (sound) => sound.reduce((a, side) => side.reduce((b, x) => Math.max(b, Math.abs(x)), a), 0);
/** The largest step from one frame to the next. */
const step = (sound) => Math.max(...sound.map((side) => { let most = 0; for (let i = 1; i < side.length; i++) most = Math.max(most, Math.abs(side[i] - side[i - 1])); return most; }));
function same(a, b, what) {
  for (const side of [0, 1]) {
    assert.equal(a[side].length, b[side].length);
    for (let i = 0; i < a[side].length; i++) {
      if (a[side][i] !== b[side][i]) assert.fail(`${what}: differs from frame ${i} on (${a[side][i]} and ${b[side][i]})`);
    }
  }
}
/** The song's beat, which synths and effects beside the song follow: where it is, how fast and whether it runs. */
function sameBeat(a, b, what) {
  assert.equal(a.length, b.length);
  // (Where it turns after the quantum is over is nothing to the quantum.)
  const own = (beat) => (beat[3] < QUANTUM ? beat : [...beat.slice(0, 3), 0, ...beat.slice(0, 3)]);
  a.forEach((beat, i) => {
    const [here, there] = [own(beat), own(b[i])];
    here.forEach((x, k) => assert.ok(Math.abs(x - there[k]) < 1e-6, `${what}: quantum ${i}: ${beat} and ${b[i]}`));
  });
  assert.ok(a.some((beat) => beat[2] === 1), 'it runs');
}
/** The same thing done to a song in the audio thread and to one that is made ahead. */
async function both(file, more, act) {
  const sides = [await Side.open({ ahead: 0 }), await Side.open()];
  for (const side of sides) { assert.ok((await side.song(file, more)).ok); act(side); }
  return sides;
}
const start = [setBus(1, 0), playSource(5, 0, 1)];
const seconds = (s) => Math.floor((s * RATE) / QUANTUM);

if (process.argv.length > 2) {
  for (const path of process.argv.slice(2)) {
    const length = seconds(Number(process.env.SECONDS || 20));
    const [here, there] = await both(readFileSync(path), {}, (side) => { side.tell(...start, songPlay(5)); side.run(length); });
    same(here.sound(), there.sound(), path);
    assert.ok(peak(here.sound()) > 0.01, 'it sounds');
    console.log(`the same to the bit: ${path.split('/').pop()}, ${length * QUANTUM / RATE | 0} s`);
  }
  process.exit(0);
}

const midi = smallSong(8);
const native = readFileSync(join(root, 'crates', 'worklet', 'test', 'fixtures', 'native_demo.cmod'));

for (const [name, file] of [['midi', midi], ['native', native]]) { // The same samples, and the page is told the same at the same frames.
  const [here, there] = await both(file, {}, (side) => side.tell(...start, songScopes(5, true), songPlay(5)) ?? side.run(seconds(12)));
  same(here.sound(), there.sound(), name);
  sameBeat(here.beats, there.beats, name);
  assert.ok(peak(here.sound()) > 0.05);
  const told = (side, type) => side.sent(type).filter((m) => m.frame > 0);
  assert.deepEqual(told(there, 'songpos').map((m) => [m.frame, ...m.status, ...m.levels]), told(here, 'songpos').map((m) => [m.frame, ...m.status, ...m.levels]));
  assert.ok(told(here, 'songpos').length > 600);
  assert.deepEqual(told(there, 'songscope').map((m) => [m.frame, m.data]), told(here, 'songscope').map((m) => [m.frame, m.data]));
  const report = there.sent('telemetry').at(-1).ahead[0];
  assert.equal(report.misses, 0);
  assert.ok(report.least > 0.15 && report.queued <= LEAD, `${report.least} ${report.queued}`);
}
{ // The mixer has it like any other voice: a bus's gain, moved while it plays, an effect, ducking under another song, the master.
  const [here, there] = await both(midi, {}, (side) => {
    side.tell(setBus(0, -9), setBus(2, -6), setBus(1, -3, { key: 2, depth: 12, threshold: -40, attack: 10, release: 200 }), playSource(5, 0, 1), songPlay(5));
    side.p.receive({ type: 'effect', bus: 1, slot: 0, kind: 0, params: new Float32Array(0) });
    side.p.receive({ type: 'tap', bus: 1, enable: true });
    side.run(300);
    side.build(songMessage(native, { source: 1 }));
    side.tell(playSource(6, 1, 2), songPlay(6));
    side.run(300);
    side.tell(busGain(1, -20));
    side.run(300);
  });
  same(here.sound(), there.sound(), 'in the mixer');
  assert.deepEqual(there.sent('taps').at(-1).data, here.sent('taps').at(-1).data);
  assert.deepEqual(there.sent('telemetry').at(-1).meters, here.sent('telemetry').at(-1).meters);
}
{ // From a bar that was sought before it plays; with a loop; and round and round. The page is told of a song that never played.
  const [here, there] = await both(midi, {}, (side) => { side.run(2); side.tell(...start, songSeek(5, 3, 4)); side.run(40); side.tell(songPlay(5)); side.run(500); });
  for (const side of [here, there]) {
    const stopped = side.sent('songpos').filter((m) => m.frame <= 42 * QUANTUM).at(-1);
    assert.deepEqual([...stopped.status.slice(0, 4)], [4, 3, 3, 4], 'stopped at bar 3, row 4');
  }
  // (The one made ahead starts when three chunks are there: here at once.)
  same(here.sound(42), there.sound(42), 'from bar 3');
  sameBeat(here.beats.slice(42), there.beats.slice(42), 'from bar 3');
  assert.ok(Math.abs(there.beats[42][1] - 13) < 0.01, 'bar 3, row 4 is the thirteenth beat');
  const [a, b] = await both(midi, {}, (side) => { side.tell(...start, songSeek(5, 2, 0), songLoop(5, 2), songPlay(5)); side.run(seconds(10)); });
  same(a.sound(), b.sound(), 'one bar again and again');
  const bars = (side) => side.sent('songpos').filter((m) => m.frame > 0).map((m) => [m.frame, m.status[1], m.status[3]]);
  assert.deepEqual(bars(b), bars(a));
  const [c, d] = await both(smallSong(2), {}, (side) => { side.tell(...start, songPlay(5)); side.run(seconds(13)); });
  same(c.sound(), d.sound(), 'round and round');
  sameBeat(c.beats, d.beats, 'round and round');
}
{ // Stop: silent within 40 ms, though the queue is full. Play goes on from there, to the frame.
  const whole = await Side.open();
  await whole.song(midi);
  whole.tell(...start, songPlay(5));
  whole.run(900);
  const side = await Side.open();
  await side.song(midi);
  side.tell(...start, songPlay(5));
  side.run(300);
  side.tell(songStop(5));
  side.run(200);
  assert.ok(peak(side.sound(300, 302)) > 0.02, 'it fades');
  assert.equal(peak(side.sound(300 + 16)), 0, 'and is silent');
  assert.ok(step(side.sound(295, 320)) <= step(whole.sound(290, 320)) * 1.05, 'without a click');
  const shown = side.sent('songpos').at(-1);
  assert.equal(shown.status[0] & 1, 0, 'the page is told that it stopped');
  assert.ok(shown.levels.every((x) => x === 0));
  assert.deepEqual([...shown.status.slice(1, 4)], [...whole.sent('songpos').filter((m) => m.frame <= 300 * QUANTUM).at(-1).status.slice(1, 4)], 'and where');
  side.tell(songPlay(5));
  side.run(600);
  same(side.sound(502, 1100), whole.sound(302, 900), 'it goes on where it was');
  assert.equal(side.sent('songpos').at(-1).status[0] & 1, 1);
  assert.equal(side.sent('telemetry').at(-1).ahead[0].misses, 0);
}
{ // A seek: the queue is empty at once, late chunks of the old place are not heard, and what follows is the new place.
  const side = await Side.open();
  await side.song(midi);
  side.tell(...start, songPlay(5));
  side.run(300);
  side.frozen = true; // Chunks are made, and still on their way when the song is moved.
  side.run(9);
  while (side.songs.turn());
  assert.ok(side.toMain.length >= 2);
  const before = side.sent('songpos').length;
  side.tell(songSeek(5, 6, 0));
  side.arrive();
  side.run(30);
  assert.equal(peak(side.sound(309 + 8)), 0, 'nothing of the old place after 20 ms');
  side.frozen = false;
  side.run(300);
  assert.equal(side.sent('songpos')[before].status[1], 6, 'the next that is told is the new place');
  assert.ok(peak(side.sound(345, 400)) > 0.05, 'which sounds');
  assert.equal(side.sent('telemetry').at(-1).ahead[0].misses, 0, 'and none of that is a miss');
}
{ // What still rings when the new place begins comes in without a click, and does not soften the notes there. (A chunk is
  // 24 ms late: the old sound has faded out.)
  const [here, there] = await both(midi, {}, (side) => {
    side.tell(...start, songPlay(5));
    for (const bar of [6, 1, 3, 5, 2, 7]) {
      side.run(333);
      side.tell(songSeek(5, bar, 0));
      side.frozen = true;
      side.run(9);
      side.frozen = false;
    }
    side.run(100);
  });
  let [apart, notes] = [0, 0];
  for (let k = 1; k <= 6; k++) {
    const at = k * 333 + (k - 1) * 9;
    const came = there.heard[0].findIndex((q, i) => i >= at + 8 && peak([q]) > 0);
    assert.ok(came >= at + 8 && came <= at + 11, `${came - at}`);
    assert.ok(step(there.sound(at, at + 30)) <= step(here.sound(at - 60, at + 60)) * 1.05, `seek ${k}: without a click`);
    const [is, was] = [there.sound(came + 2, came + 6), here.sound(at, at + 4)];
    // (Something else rings beneath: other notes than those that were heard last.)
    apart += peak(is.map((side, i) => side.map((x, n) => x - was[i][n])));
    notes += peak(was);
  }
  assert.ok(apart < notes, `the notes there are as they were: ${apart} ${notes}`);
}
{ // In the last moments of a song, when the worker has come to its end: it is moved like any other. One whose voice ends with it ends.
  const one = smallSong(1);
  const [here, there] = await both(one, { looped: false }, (side) => { side.tell(...start, songPlay(5)); side.run(seconds(2) - 20); side.tell(songSeek(5, 0, 4)); side.run(300); });
  for (const side of [here, there]) {
    assert.equal(side.sent('songpos').at(-1).status[0] & 1, 1, 'it plays');
    assert.ok(peak(side.sound(seconds(2) + 100)) > 0.05);
  }
  const side = await Side.open();
  await side.song(one, { stopped: false, follow: true, looped: false });
  side.tell(...start);
  while (![...side.songs.songs.values()][0].ended) side.run(1);
  assert.equal(side.sent('telemetry').at(-1).voices, 1, 'its last moments are still to be heard');
  side.tell(songSeek(5, 0, 0));
  side.run(100);
  assert.equal(side.sent('telemetry').at(-1).voices, 0);
}
{ // Stopped, then moved: it stays silent, says where it is, and plays from there without what rang when it was stopped.
  const side = await Side.open();
  await side.song(midi);
  side.tell(...start, songPlay(5));
  side.run(300);
  side.tell(songStop(5));
  side.run(100);
  side.tell(songSeek(5, 1, 0));
  side.run(100);
  assert.ok(peak(side.sound(320)) <= 1e-5, 'what rang in the worker is not heard');
  assert.deepEqual([...side.sent('songpos').at(-1).status.slice(0, 4)], [4, 1, 1, 0]);
  side.tell(songPlay(5));
  side.run(100);
  assert.ok(peak(side.sound(500)) > 0.05);
  assert.equal(side.sent('songpos').at(-1).status[0] & 1, 1);
}
{ // A worker that is held up: a miss, no click; and the song goes on where it broke off.
  const whole = await Side.open();
  await whole.song(midi);
  whole.tell(...start, songPlay(5));
  whole.run(900);
  const side = await Side.open();
  await side.song(midi);
  side.tell(...start, songPlay(5));
  side.run(300);
  side.frozen = true;
  side.run(200);
  const dry = 300 + 16 * 4 - (300 % 4);
  same(side.sound(0, dry - 4), whole.sound(0, dry - 4), 'what was made is heard');
  assert.equal(peak(side.sound(dry + 2, 500)), 0, 'then nothing');
  side.frozen = false;
  side.run(400);
  const report = side.sent('telemetry').at(-1).ahead[0];
  assert.equal(report.misses, 1);
  const again = side.heard[0].findIndex((q, i) => i > dry + 2 && peak([q]) > 0);
  assert.ok(again <= 502, `it goes on at once: ${again}`);
  let broke = dry - 8;
  while (peak(side.sound(broke, broke + 1)) > 0) broke++;
  assert.ok(step(side.sound(dry - 8, 510)) <= step(whole.sound(280, 400)) * 1.05, 'without a click');
  const from = [dry - 4, dry - 3, dry - 2, dry - 1, dry].find((q) => { try { same(side.sound(502, 800), whole.sound(q + 2, q + 300), ''); return true; } catch { return false; } });
  assert.ok(from !== undefined, 'where it broke off');
}
{ // Without the reverb and the chorus that it asks for: from its start, or from a command on while it plays; and so are the songs after it, whoever plays them.
  for (const ahead of [0, LEAD]) {
    const play = async (options, ...later) => {
      const side = await Side.open({ ahead });
      for (const more of options) assert.ok((await side.song(midi, more)).ok);
      side.tell(...start, songPlay(5));
      side.run(300);
      if (later.length) side.tell(...later);
      return side.run(900);
    };
    const [wet, dry] = [await play([{}]), await play([{ midiEffects: false }])];
    const apart = (a, b, from, to) => { const other = b.sound(from, to); return peak(a.sound(from, to).map((x, side) => x.map((y, i) => y - other[side][i]))); };
    assert.ok(apart(wet, dry, 0, 300) > 1e-3, 'one hears it');
    assert.ok(apart(await play([{ midiEffects: false }, {}]), dry) < 1e-6, 'kept for the next song');
    assert.ok(apart(await play([{ midiEffects: false }, { midiEffects: true }]), wet) < 1e-6, 'until it is said again');
    assert.ok(apart(await play([{ midiSet: 1 }, {}]), await play([{ midiSet: 1 }])) < 1e-6, 'and so is the synth');
    const told = await play([{}], songEffects(5, false));
    assert.ok(apart(told, wet, 0, 300) < 1e-6, 'not before it is told');
    assert.equal(told.sent('error').length, 0);
    assert.equal(told.sent('telemetry').at(-1).rejected, 0);
    const left = [told, wet].map((side) => apart(side, dry, 1100, 1200));
    assert.ok(left[0] < 0.1 * left[1], `what rang has rung out: ${left}`);
  }
}
{ // Other sounds in the middle of a song: the beat goes on, nothing breaks off, and soon it is as if it had been so all along.
  const [ADLIB, SID] = [1, 2];
  const loudness = (sound) => 10 * Math.log10(sound.reduce((a, side) => side.reduce((b, x) => b + x * x, a), 0) / sound[0].length);
  const change = (set) => ({ type: 'songSounds', source: 0, voice: 5, set });
  const play = async (ahead, midiSet, ...changes) => {
    const side = await Side.open({ ahead });
    assert.ok((await side.song(midi, { midiSet })).ok);
    side.tell(...start, songPlay(5));
    side.run(300);
    for (const set of changes) side.build(change(set));
    return side.run(900);
  };
  const [ours, adlib] = [await play(LEAD, 0), await play(LEAD, ADLIB)];
  assert.ok(Math.abs(loudness(ours.sound(900)) - loudness(adlib.sound(900))) > 0.01, 'they are other sounds');
  for (const ahead of [0, LEAD]) {
    // (Of two in a hurry the last one is heard.)
    for (const changes of [[ADLIB], [SID, ADLIB]]) {
      const side = await play(ahead, 0, ...changes);
      assert.equal(side.sent('error').length, 0);
      assert.ok(Math.abs(loudness(side.sound(900)) - loudness(adlib.sound(900))) < 0.5, 'the new sounds');
      const heard = side.heard[0].findIndex((q, i) => peak([q.map((x, k) => x - ours.heard[0][i][k])]) > 1e-4);
      // (Here an engine at a time, with a rest after each that is as long as it takes.)
      assert.ok(heard >= 300 && heard <= 300 + (ahead > 0 ? 64 + 8 : 500), `after ${heard - 300} quanta`);
      const place = (s) => s.sent('songpos').filter((m) => m.frame > 0).map((m) => [m.frame, m.status[1], m.status[3]]);
      assert.deepEqual(place(side), place(ours));
      sameBeat(side.beats, ours.beats, 'other sounds');
      if (ahead > 0) assert.equal(side.sent('telemetry').at(-1).ahead[0].misses, 0);
    }
  }
  // What is no MIDI song says so, and plays on; and there is no such set.
  const side = await Side.open({ ahead: 0 });
  await side.song(native);
  side.build(change(ADLIB));
  side.run(1);
  assert.match(side.sent('error').at(-1).message, /no MIDI song/);
  { // Two songs at once, each in its slot. A song that takes the slot meanwhile is left alone.
    const side = await Side.open({ ahead: 0 });
    for (const [slot, voice] of [[0, 5], [1, 6]]) {
      side.p.sent.length = 0;
      assert.ok((await side.song(midi, { source: slot })).ok);
      side.tell(setBus(1, 0), playSource(voice, slot, 1), songPlay(voice));
    }
    side.run(20);
    for (const [source, voice] of [[0, 5], [1, 6]]) side.p.receive({ type: 'songSounds', source, voice, set: ADLIB });
    side.run(1200);
    assert.deepEqual([side.p.changes.size, side.p.replaced.length], [0, 0]);
    side.p.receive({ type: 'songSounds', source: 0, voice: 5, set: SID });
    side.run(1);
    assert.ok((await side.song(midi, { source: 0 })).ok);
    side.run(20);
    assert.deepEqual([side.p.changes.size, side.p.replaced.length, side.sent('error').length], [0, 0, 0]);
  }
  const other = await play(LEAD, 0, 99);
  assert.match(other.sent('error').at(-1).message, /no set 99/);
  same(other.sound(), ours.sound(), 'the sounds it has');
}
{ // Mutes come late by the lead, and no more.
  const [here, there] = await both(midi, {}, (side) => { side.tell(...start, songPlay(5)); side.run(300); side.tell(songMutes(5, 0xffff)); side.run(200); });
  const silent = (side) => side.heard[0].findLastIndex((q) => peak([q]) > 0.02);
  assert.ok(silent(there) - silent(here) <= 64 + 4 && silent(there) >= silent(here), `${silent(there)} ${silent(here)}`);
}
{ // A song that ends: its voice ends, the host is told, and the worker lets go of it. So with a voice that is stopped.
  const one = smallSong(1);
  const [here, there] = await both(one, { stopped: false, follow: true, looped: false }, (side) => { side.tell(...start); side.run(seconds(12)); });
  same(here.sound(), there.sound(), 'to its end');
  const ends = (side) => side.sent('telemetry').filter((m) => m.events.byteLength > 0).map((m) => m.frame);
  assert.equal(ends(here).length, 1);
  assert.equal(ends(there).length, 1);
  assert.ok(ends(there)[0] - ends(here)[0] <= 4 * QUANTUM);
  assert.equal(there.songs.songs.size, 0);
  assert.equal(there.sent('telemetry').at(-1).voices, 0);
  const side = await Side.open();
  await side.song(midi);
  side.tell(...start, songPlay(5));
  side.run(100);
  assert.equal(side.songs.songs.size, 1);
  side.tell(stopVoice(5, 480));
  side.run(10);
  assert.equal(side.songs.songs.size, 0);
  assert.equal(peak(side.sound(105)), 0);
  side.tell();
  assert.equal(side.p.ahead.streams.length, 0);
}
{ // Two songs at once, the second in the slot of the first: both sound, and the page follows the new one.
  const side = await Side.open();
  await side.song(midi);
  side.tell(...start, songPlay(5));
  side.run(100);
  side.p.sent.length = 0;
  assert.ok((await side.song(native)).ok);
  side.tell(playSource(6, 0, 1), songPlay(6));
  side.run(100);
  assert.equal(side.sent('telemetry').at(-1).voices, 2);
  assert.equal(side.sent('telemetry').at(-1).ahead.length, 2);
  assert.equal(side.songs.songs.size, 2);
  // (16 channels of the demo as of MIDI: told apart by the bars, of which it has fewer rows.)
  assert.ok(side.sent('songpos').every((m) => m.sources.length === 1 && m.sources[0] === 0));
}
{ // A page that is hidden is told nothing, and where the song is when it is shown again.
  const side = await Side.open();
  await side.song(midi);
  side.tell(...start, songPlay(5));
  side.run(50);
  side.p.receive({ type: 'quiet', on: true });
  side.p.sent.length = 0;
  side.run(200);
  assert.equal(side.sent('songpos').length, 0);
  side.p.receive({ type: 'quiet', on: false });
  assert.equal(side.sent('songpos').length, 1);
}
{ // What is refused, and what is played here after all.
  const side = await Side.open();
  assert.match((await side.song(midi, { ahead: 0.03 })).error, /0\.064/);
  side.p.sent.length = 0;
  const broken = await side.song(new Uint8Array([77, 84, 104, 100, 0, 0]));
  assert.ok(!broken.ok && broken.error.length > 5, 'the worker says why a file cannot be played');
  side.p.sent.length = 0;
  assert.equal((await side.song(midi)).ahead, (16 * 512) / RATE);
  side.p.sent.length = 0;
  const live = { type: 'song', source: 1, format: 8, ahead: LEAD, bytes: new TextEncoder().encode('{"programs": [{"channel": 0, "program": 4}]}').buffer };
  side.p.receive(live);
  assert.deepEqual([side.sent('song')[0].ok, side.sent('song')[0].ahead], [true, 0], 'a synth that hands play stays here');
  const alone = await Side.open({ ahead: 0 });
  assert.equal((await alone.song(midi, { ahead: LEAD })).ahead, 0, 'no worker');
  alone.tell(...start, songPlay(5));
  alone.run(100);
  assert.ok(peak(alone.sound()) > 0.05);
  const offline = await Side.open({ offline: true });
  assert.equal((await offline.song(midi)).ahead, 0, 'an offline context does not wait');
}
const gone = { type: 'worker', port: null };
for (const stopped of [false, true]) { // The workers are gone: what they played ends, without a sound if it was stopped, whatever still comes.
  const side = await Side.open();
  await side.song(midi);
  side.tell(...start, songPlay(5));
  side.run(100);
  if (stopped) side.tell(songStop(5));
  side.run(100);
  if (!stopped) { side.frozen = true; side.run(5); side.songs.turn(); }
  side.p.receive(gone);
  assert.equal(side.toMain.length, stopped ? 0 : 1);
  side.arrive();
  side.frozen = true;
  side.run(100);
  assert.ok(step(side.sound(190)) <= step(side.sound(100, 200)) * 1.05, 'without a click');
  assert.equal(peak(side.sound(stopped ? 200 : 221)), 0);
  assert.equal(side.sent('telemetry').at(-1).voices, 0);
  assert.equal(side.sent('telemetry').filter((m) => m.events.byteLength > 0).length, 1, 'the host is told');
  side.p.sent.length = 0;
  assert.equal((await side.song(midi)).ahead, 0, 'the next song is played here');
}
{ // Every song that is asked for has one reply, whatever becomes of its worker, its slot or its voice.
  const replies = (side) => side.sent('song').map((m) => m.error ?? m.ahead);
  const ask = async (act, more) => {
    const side = await Side.open();
    if (more?.runs) { await side.song(midi, { source: 3 }); side.p.sent.length = 0; }
    side.frozen = true;
    side.p.receive(songMessage(midi, { ahead: LEAD }));
    // (As in `song`: here the worker's part of it took the audio thread's time.)
    side.p.settling = null;
    act(side);
    side.p.settling = null;
    side.run(5);
    return side;
  };
  const here = await ask((side) => side.p.receive(gone));
  assert.deepEqual(replies(here), [0], 'a worker that never ran: the song is played here');
  here.tell(...start, songPlay(5));
  assert.ok(peak(here.run(100).sound()) > 0.05);
  assert.deepEqual(replies(await ask((side) => side.p.receive(gone), { runs: true })), ['its worker is gone']);
  const waiting = await ask((side) => { side.tell(...start); side.run(2); side.p.receive(gone); });
  assert.deepEqual(replies(waiting), ['its worker is gone'], 'a voice waits for it');
  assert.equal(waiting.p.exports.cw_voices(), 0);
  assert.deepEqual(replies(await ask((side) => { side.tell(...start); side.run(2); side.tell(stopVoice(5, 1)); side.run(5); })), ['it was stopped or replaced before it was built']);
  const second = await ask((side) => side.p.receive(songMessage(midi, { ahead: LEAD })));
  second.frozen = false;
  while (second.sent('song').length < 2) { await new Promise((r) => setTimeout(r, 1)); second.work(); }
  second.tell();
  second.run(5);
  assert.deepEqual(replies(second), ['another song took its slot', (16 * 512) / RATE]);
}
console.log('ahead: ok');
