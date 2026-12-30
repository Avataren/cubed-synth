// The commands the tests send, encoded as cubed_mixer::wire does (in node and in a page).

const bytes = (length, fill) => {
  const v = new DataView(new ArrayBuffer(length));
  fill(v);
  return new Uint8Array(v.buffer);
};
/** `duck`: {key, depth, threshold, attack, release} (a bus, dB, dB, ms, ms). */
export const setBus = (bus, gainDb, duck) => bytes(duck ? 35 : 17, (v) => {
  v.setUint8(0, 1); v.setUint16(1, bus, true); v.setFloat32(5, gainDb, true); v.setUint16(14, 0xffff, true);
  if (!duck) return;
  v.setUint8(16, 1); v.setUint16(17, duck.key, true);
  [duck.depth, duck.threshold, duck.attack, duck.release].forEach((x, i) => v.setFloat32(19 + 4 * i, x, true));
});
export const busGain = (bus, db) => bytes(7, (v) => { v.setUint8(0, 3); v.setUint16(1, bus, true); v.setFloat32(3, db, true); });
export const playSource = (voice, source, bus) => bytes(34, (v) => {
  v.setUint8(0, 21); v.setBigUint64(1, BigInt(voice), true); v.setUint32(9, source, true);
  v.setUint16(13, bus, true); v.setFloat32(15, 1, true); v.setUint8(23, 128);
});
export const stopVoice = (voice, frames) => bytes(13, (v) => { v.setUint8(0, 15); v.setBigUint64(1, BigInt(voice), true); v.setUint32(9, frames, true); });
/** Whether a synth hears the computer's input (`SourceEvent::Monitor`). */
export const monitor = (voice, on) => bytes(19, (v) => { v.setUint8(0, 24); v.setBigUint64(1, BigInt(voice), true); v.setUint8(9, 3); v.setUint8(10, on ? 1 : 0); });
/** Whether a song's track hears it (`LiveControl::Monitor`): 0 no, 1 beside its clips, 2 instead of them. */
export const monitorTrack = (voice, track, mode) => bytes(12, (v) => { v.setUint8(0, 36); v.setBigUint64(1, BigInt(voice), true); v.setUint8(9, 13); v.setUint8(10, track); v.setUint8(11, mode); });
/** Shows what the effects of a track (or, 255, of the song) do and the sound behind the one called `id`; without an id, no more. */
export const watchEffect = (voice, place, id) => bytes(16, (v) => { v.setUint8(0, 36); v.setBigUint64(1, BigInt(voice), true); v.setUint8(9, 19); v.setUint8(10, id === undefined ? 0 : 1); v.setUint8(11, place); v.setUint32(12, id ?? 0, true); });
const control = (kind) => (voice, a = 0, b = 0, c = 0, long = 0) => bytes(24, (v) => {
  v.setUint8(0, 30); v.setBigUint64(1, BigInt(voice), true); v.setUint8(9, kind);
  v.setUint16(10, a, true); v.setUint16(12, b, true); v.setUint16(14, c, true); v.setUint32(20, long, true);
});
export const songPlay = control(0);
export const songStop = control(1);
/** (voice, order, row) */
export const songSeek = control(2);
/** (voice, order): repeats it. */
export const songLoop = control(4);
export const songMutes = (voice, mask) => control(8)(voice, 0, 0, 0, mask);
export const songScopes = (voice, on) => control(13)(voice, 0, on ? 1 : 0);
export const songEffects = (voice, on) => control(21)(voice, 0, on ? 1 : 0);
export const songMeters = (voice, on) => control(22)(voice, 0, on ? 1 : 0);

export const commands = (...list) => ({ type: 'commands', bytes: new Uint8Array(list.flatMap((c) => [...c])).buffer });
export const formatOf = (file) => (String.fromCharCode(...file.subarray(0, 4)) === 'MThd' ? 7 : 6);
/** The page's 'song' message for a file of node. */
export const songMessage = (file, more) => ({
  type: 'song', source: 0, format: formatOf(file), bytes: file.buffer.slice(file.byteOffset, file.byteOffset + file.byteLength), subsong: 0, looped: true, stopped: true, ...more,
});
