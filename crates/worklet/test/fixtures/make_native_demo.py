"""Writes native_demo.cmod and native_cold.cmod: native synth songs (the DAW's `.cmod`) for the worklet's tests and measurements.

Usage (from anywhere): python3 -I make_native_demo.py [out_dir]     (default: this directory)

16 tracks on 6 instruments (SawBass1, E. Piano 1, Pad 1, Flutey, Organ1, Snare1, all patches of the DAW's own
bank, `crates/dsp/tests/fixtures/daw_patches.json`; Flutey and Organ1 play wavetables), 140 bpm at speed 6,
4 patterns of 32, 32, 32 and 16 rows in the order A B A C, a note on every 4th row of every track with the volume
column, vibrato, arpeggio, slides, tone portamento, volume slides, macros and two interpolation ramps between them,
and a note-off here and there, the instruments at a quarter of their volume or so. Notes stay below B-3 (MIDI 59), where the DAW's old pitch model clamps. The file
shape is copied from the tracker fixture n55_instrument_ids.cmod. The bytes do not depend on the machine (fixed
timestamp, fixed ZIP header).

It is what an editor sends a worklet: 6 engines to build in the message handler, 16 tracks to play.

native_cold.cmod is the same song with a seventh instrument in slot 7 (FMBass 1, a one-voice patch) that no cell
names: the song builds no engine for it, so a preview of that instrument is silent until the worklet's `song` message
asks for the slot (`extraSlots: [7]`, the cold preview). Standard library only.
"""
import copy
import io
import json
import os
import sys
import zipfile

here = os.path.dirname(os.path.abspath(__file__))
crates = os.path.join(here, '..', '..', '..')
TEMPLATE = os.path.join(crates, 'tracker', 'tests', 'fixtures', 'native', 'n55_instrument_ids.cmod')
BANK = os.path.join(crates, 'dsp', 'tests', 'fixtures', 'daw_patches.json')

PATCHES = ['SawBass1', 'E. Piano 1', 'Pad 1', 'Flutey', 'Organ1', 'Snare1']
# The instruments' volumes in the song (the slot's `volume`): sixteen tracks at the patches' own gain peak far above 1.
VOLUMES = {'SawBass1': 0.3, 'E. Piano 1': 0.25, 'Pad 1': 0.2, 'Flutey': 0.25, 'Organ1': 0.2, 'Snare1': 0.25}
TRACKS = 16
# What each instrument plays (names are the DAW's: C-4 is MIDI 60).
NOTES = {
    1: ['C-2', 'D#2', 'G-2', 'A#2'],
    2: ['C-3', 'D#3', 'G-3', 'A#3'],
    3: ['G-2', 'A#2', 'D-3', 'F-3'],
    4: ['C-3', 'G-3', 'D#3', 'A#3'],
    5: ['D#3', 'G-3', 'C-3', 'A#2'],
    6: ['C-3', 'C-3', 'D#3', 'C-3'],
}
EFFECTS = ['4A8', '047', 'M80', '1F0', '2F0', 'A0F', '3F0', 'M40']
COLORS = ['#4df2c5', '#9da6ff', '#ffb86b', '#ff7aa8']


def pattern(template, index, rows):
    p = copy.deepcopy(template)
    p['id'] = 'pattern-%d' % (index + 1)
    p['name'] = 'Pattern %d' % (index + 1)
    p['rows'] = rows
    p['tracks'] = []
    for t in range(TRACKS):
        instrument = 1 + t % len(PATCHES)
        entries = {}
        named = False
        for row in range(rows):
            phase = (row + 2 * t + index) % 8
            if phase == 0:
                note = NOTES[instrument][(row // 4 + t + index) % 4]
                entry = {'row': row, 'note': note, 'volume': 'A0' if (row // 8 + t) % 2 == 0 else 'C0'}
                if not named:
                    entry['instrument'] = '%02d' % instrument   # sticky for the rest of the pattern
                    named = True
                entries[row] = entry
            elif phase == 4 and row % 16 >= 8:
                entries[row] = {'row': row, 'macro': EFFECTS[(t + row // 4 + index) % len(EFFECTS)]}
            elif phase == 6 and t % 3 == 0 and instrument != 6:
                entries[row] = {'row': row, 'note': '###'}
        interpolations = []
        # Two macro ramps (macro 0 = 'M', macro 2 = 'O'): cells at both ends, a ramp between them.
        if rows >= 16 and t in (0, 3):
            macro_index = 0 if t == 0 else 2
            letter = 'MNOP'[macro_index]
            start, end = 8 + index % 2, 14
            low, high = (0x20, 0x90) if t == 0 else (0x10, 0xe0)
            entries[start] = dict(entries.get(start, {'row': start}), macro='%s%02X' % (letter, low))
            entries[end] = dict(entries.get(end, {'row': end}), macro='%s%02X' % (letter, high))
            interpolations.append({
                'startRow': start, 'endRow': end, 'macroIndex': macro_index,
                'startValue': low / 255, 'endValue': high / 255,
                'interpolation': 'linear' if t == 0 else 'exponential',
            })
        p['tracks'].append({
            'id': 'T%02d' % (t + 1),
            'name': 'Track %d' % (t + 1),
            'color': COLORS[t % len(COLORS)],
            'entries': [entries[r] for r in sorted(entries)],
            'interpolations': interpolations,
        })
    return p


COLD_PATCH = 'FMBass 1'
COLD_SLOT = 7


def main(out_dir):
    with zipfile.ZipFile(TEMPLATE) as z:
        name = [n for n in z.namelist() if n.endswith('.json')][0]
        song = json.loads(z.read(name))
    data = song['data']
    bank = {p['metadata']['name']: p for p in json.load(open(BANK, encoding='utf-8'))['patches']}
    template_pattern = data['patterns'][0]
    empty_slots = data['instrumentSlots']
    patches, slots = {}, []
    for i, name in enumerate(PATCHES):
        patch = bank[name]
        pid = patch['metadata']['id']
        patches[pid] = patch
        slots.append({
            'slot': i + 1, 'bankName': 'Song', 'patchId': pid, 'patchName': name, 'instrumentName': name,
            'source': 'song', 'instrumentType': 'synth', 'instrumentFormat': 'native', 'volume': VOLUMES[name],
        })
    data['instrumentSlots'] = slots + [s for s in empty_slots if s['slot'] > len(PATCHES)]
    data['songPatches'] = patches
    data['currentSong'] = {'title': 'native_demo', 'author': 'cubed-worklet', 'bpm': 140}
    data['initialSpeed'] = 6
    data['patternRows'] = 32
    data['patterns'] = [pattern(template_pattern, i, rows) for i, rows in enumerate([32, 32, 32, 16])]
    data['sequence'] = [data['patterns'][i]['id'] for i in (0, 1, 0, 3)]
    data['currentPatternId'] = data['patterns'][0]['id']
    os.makedirs(out_dir, exist_ok=True)
    write(out_dir, 'native_demo.cmod', song, len(PATCHES))

    # The same song with an instrument no cell uses.
    cold = bank[COLD_PATCH]
    data['songPatches'][cold['metadata']['id']] = cold
    data['instrumentSlots'] = slots + [{
        'slot': COLD_SLOT, 'bankName': 'Song', 'patchId': cold['metadata']['id'], 'patchName': COLD_PATCH,
        'instrumentName': COLD_PATCH, 'source': 'song', 'instrumentType': 'synth', 'instrumentFormat': 'native',
        'volume': 0.25,
    }] + [s for s in empty_slots if s['slot'] > COLD_SLOT]
    data['currentSong'] = {'title': 'native_cold', 'author': 'cubed-worklet', 'bpm': 140}
    write(out_dir, 'native_cold.cmod', song, len(PATCHES) + 1)


def write(out_dir, file, song, instruments):
    data = song['data']
    text = json.dumps(song, separators=(',', ':'), ensure_ascii=False)
    path = os.path.join(out_dir, file)
    info = zipfile.ZipInfo('song.json', date_time=(2026, 11, 15, 12, 0, 0))
    info.compress_type = zipfile.ZIP_DEFLATED
    info.create_system = 3   # pinned: Python writes 0 on Windows and 3 elsewhere
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        z.writestr(info, text.encode('utf-8'), compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
    with open(path, 'wb') as f:
        f.write(buffer.getvalue())
    print('%s: %d bytes (%d of JSON), %d tracks, %d patterns, %d instruments' % (
        path, len(buffer.getvalue()), len(text), TRACKS, len(data['patterns']), instruments))


if __name__ == '__main__':
    main(sys.argv[1] if len(sys.argv) > 1 else here)
