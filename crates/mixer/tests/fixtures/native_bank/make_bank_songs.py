#!/usr/bin/env python3
"""make_bank_songs.py: tiny synthetic native .cmod songs that exercise what the n-songs (n01..n68) do not reach at the SONG BANK level.

    python3 -I make_bank_songs.py [OUT_DIR]        # default: this directory (the committed b01..b10.cmod); reads the template patches
                                                   # from the tracker's committed fixture n32_polyphony.cmod

The n-songs use two patches only (SawBass1: 1 voice, 200 ms; E. Piano 1: 8 voices, 500 ms), no slot volume, no instrumentGain, no
portamento, no macro base values. Here each song changes one patch/slot property so the bank's per-voice behaviour for it is on record:

  b01_slot_volume        slot.volume 0.5 / 2.0: gain = min(1, volume * slot.volume) (note-on velocity, volume column, Cxx)
  b02_instrument_gain    patch.synthState.instrumentGain vs slot.volume: which one the song bank ends up using
  b03_portamento         glide active with time > 0: 1 voice (no release before the next note, no pulse) and 8 voices
  b04_four_voices        voiceCount 4 with six tracks: voice stealing among held voices, the pulse, round robin
  b05_long_release       release 1.5 s (maxRelease 1600 ms) and release 0 (no +100 ms): when a released voice counts as free
  b06_macro_base         macro base values and a macro route in the patch, then M cells
  b07_instrument_switch  one track alternating instruments; a note-off row that names another instrument
  b08_stray_noteoff      note-offs with no owner: the track index used as a voice index
  b09_loop_wrap_poly     loop on with an 8-voice piano and a mono saw held across the wrap: cutAllVoicesAtTime's sweep
  b10_double_keyoff      two key-offs in a row on one track (K00 K00): the second reaches cancelScheduledNotes, which erases the whole instrument's
                         scheduled automation from `now` (every voice, every track), the other instrument is untouched

Writes <name>.cmod (ZIP) and manifest.json (the shape of the tracker fixtures' index.json: name, file, seconds, loop, startSequence, startRow,
group, desc; it is what the DAW harness's `dump_bank.sh --manifest` takes).
Standard library only. Deterministic bytes.
"""
import json
import os
import sys
import uuid
import zipfile

HERE = os.path.dirname(os.path.abspath(__file__))
# The tracker's fixtures hold the ZIP writer and the template song (crates/tracker/tests/fixtures/native).
TRACKER_FIXTURES = os.path.join(HERE, '..', '..', '..', '..', 'tracker', 'tests', 'fixtures', 'native')
sys.path.insert(0, os.path.join(TRACKER_FIXTURES, 'tools', 'lib'))
import cmodzip  # noqa: E402

TRACK_COLORS = ['#4df2c5', '#9da6ff', '#ffde7b', '#70c2ff', '#ff9db5', '#8ef5c5', '#ffa95e', '#b08bff']
TEMPLATE = os.path.join(TRACKER_FIXTURES, 'n32_polyphony.cmod')


def det_uuid(name):
    return str(uuid.uuid5(uuid.NAMESPACE_URL, 'cubed-daw-harness-bank/' + name))


def is_empty(tok):
    return tok is None or tok == '' or set(tok) <= {'.'}


def c(text):
    """'C-4 01 40 0A1 M80' -> note instrument volume macro macro2 (the make_songs.py cell DSL)."""
    out = {}
    for col, tok in zip(['note', 'instrument', 'volume', 'macro', 'macro2'], text.split()):
        if not is_empty(tok):
            out[col] = tok
    return out


def load_patches():
    z = zipfile.ZipFile(TEMPLATE)
    d = json.loads(z.read('song.json'))
    by_name = {p['metadata']['name']: p for p in d['data']['songPatches'].values()}
    return by_name['SawBass1'], by_name['E. Piano 1']


SAW, EPIANO = load_patches()


def variant(base, key, **kw):
    """A copy of a patch with its own id and the requested changes. voices, release, gain, glide, macros, route."""
    p = json.loads(json.dumps(base))
    pid = det_uuid('patch/' + key)
    p['metadata']['id'] = pid
    p['metadata']['name'] = key
    ss = p['synthState']
    if 'voices' in kw:
        ss['layout']['voiceCount'] = kw['voices']
    if 'release' in kw:
        for env in ss['envelopes'].values():
            env['release'] = kw['release']
    if 'gain' in kw:
        ss['instrumentGain'] = kw['gain']
    if 'glide' in kw:
        for g in ss['glides'].values():
            g['time'] = kw['glide']
            g['active'] = True
    if 'macros' in kw:
        ss['macros']['values'] = kw['macros']
    if 'route' in kw:
        ss['macros']['routes'].append(kw['route'])
    return p


class Song:
    def __init__(self, name, desc, slots, tracks, rows=16, seconds=4.0, bpm=125, speed=6, loop=False):
        self.name, self.desc, self.slots, self.ntracks, self.rows, self.loop = name, desc, slots, tracks, rows, loop
        self.seconds, self.bpm, self.speed = seconds, bpm, speed
        self.cells = {}

    def put(self, row, track, text):
        self.cells[(row, track)] = c(text) if isinstance(text, str) else text
        return self

    def to_file(self):
        slots, patches = [], {}
        for i in range(130):
            if i < len(self.slots):
                patch, volume = self.slots[i]
                pid = patch['metadata']['id']
                patches[pid] = patch
                nm = patch['metadata']['name']
                slot = {'slot': i + 1, 'bankName': 'Song', 'patchId': pid, 'patchName': nm, 'instrumentName': nm, 'source': 'song',
                        'instrumentType': 'synth', 'instrumentFormat': 'native'}
                if volume is not None:
                    slot['volume'] = volume
                slots.append(slot)
            else:
                slots.append({'slot': i + 1, 'bankName': '', 'patchName': '', 'instrumentName': ''})
        tracks = []
        for t in range(self.ntracks):
            entries = []
            for (row, tr), cell in sorted(self.cells.items()):
                if tr != t:
                    continue
                e = {'row': row}
                for col in ('instrument', 'note', 'volume', 'macro', 'macro2'):
                    if col in cell:
                        e[col] = cell[col]
                entries.append(e)
            tracks.append({'id': f'T{t + 1:02d}', 'name': f'Track {t + 1}', 'color': TRACK_COLORS[t % 8], 'entries': entries, 'interpolations': []})
        pid = det_uuid(f'{self.name}/0')
        data = {
            'currentSong': {'title': self.name, 'author': 'daw-harness', 'bpm': self.bpm},
            'moduleFormat': 'native', 'initialSpeed': self.speed, 'linearFrequency': True, 'patternRows': 16, 'stepSize': 1,
            'patterns': [{'id': pid, 'name': 'Pattern 1', 'rows': self.rows, 'tracks': tracks}],
            'sequence': [pid], 'currentPatternId': pid, 'instrumentSlots': slots, 'activeInstrumentId': '01', 'currentInstrumentPage': 0,
            'songPatches': patches,
        }
        return {'version': 5, 'data': data}


SONGS = []


def song(*a, **k):
    s = Song(*a, **k)
    SONGS.append(s)
    return s


# ----------------------------------------------------------------------------------------------------------------------------------
s = song('b01_slot_volume', 'slot.volume 0.5 on a mono saw and 2.0 on an 8-voice piano; note-on velocity, volume column and Cxx under a slot volume',
         [(variant(SAW, 'Saw v0.5'), 0.5), (variant(EPIANO, 'Piano v2'), 2.0)], tracks=2, rows=16, seconds=3.0)
for row, cell in [(0, 'C-2 01'), (2, 'C-2 01 20'), (4, 'C-2 01 40'), (6, 'C-2 01 .. C20'), (8, '### '), (10, 'C-2 01 10')]:
    s.put(row, 0, cell)
for row, cell in [(0, 'C-3 02'), (2, 'C-3 02 10'), (4, 'C-3 02 20'), (6, 'C-3 02 40'), (8, 'C-3 02 .. C30'), (10, '### '), (12, 'C-3 02 .. A04')]:
    s.put(row, 1, cell)

s = song('b02_instrument_gain', 'patch.synthState.instrumentGain 0.5 / 0.25 / 1.5 with no slot volume, slot volume 0.8 and slot volume 1.0: which one scales the voices',
         [(variant(SAW, 'Saw ig0.5', gain=0.5), None), (variant(EPIANO, 'Piano ig0.25 v0.8', gain=0.25), 0.8),
          (variant(SAW, 'Saw ig1.5 v1', gain=1.5), 1.0)], tracks=3, rows=16, seconds=3.0)
for t, inst, note in [(0, '01', 'C-2'), (1, '02', 'C-3'), (2, '03', 'G-2')]:
    s.put(0, t, f'{note} {inst}')
    s.put(4, t, f'{note} {inst} 20')
    s.put(8, t, '### ')

s = song('b03_portamento', 'a glide with time > 0: a mono saw (no release before the next note, no pulse on a steal), an 8-voice piano, a mono saw without glide as control',
         [(variant(SAW, 'Saw glide', glide=0.1), None), (variant(EPIANO, 'Piano glide', glide=0.1), None), (variant(SAW, 'Saw plain'), None)],
         tracks=4, rows=16, seconds=3.0)
for row, notes in enumerate(['C-2', 'E-2', 'G-2', 'C-3', 'G-2', 'E-2']):
    s.put(row, 0, f'{notes} 01')
    s.put(row, 1, f'{notes} 02')
    s.put(row, 2, f'{notes} 03')
for row, notes in [(8, 'C-2'), (9, 'D-2'), (10, 'E-2')]:   # two tracks on the glide saw at once: a steal with portamento
    s.put(row, 0, f'{notes} 01')
    s.put(row, 1, f'{notes} 02')
s.put(8, 3, 'G-3 01')
s.put(9, 3, 'A-3 01')
s.put(12, 2, 'C-2 03')
s.put(12, 3, 'E-2 03')

s = song('b04_four_voices', 'a 4-voice patch with six tracks: voices 0-3 taken, the 5th and 6th note steal the oldest (held, so a gate pulse), then releases and refills',
         [(variant(EPIANO, 'Piano 4v', voices=4), None)], tracks=6, rows=16, seconds=4.0)
for t, n in enumerate(['C-2', 'E-2', 'G-2', 'C-3', 'E-3', 'G-3']):
    s.put(0, t, f'{n} 01')
for t, n in enumerate(['D-2', 'F-2', 'A-2', 'D-3', 'F-3', 'A-3']):
    s.put(4, t, f'{n} 01')
for t in (0, 1, 2):
    s.put(8, t, '### ')
for t, n in enumerate(['E-2', 'G-2', 'B-2']):
    s.put(9, t, f'{n} 01')
for t in (3, 4, 5):
    s.put(10, t, '### ')
for t, n in enumerate(['C-2', 'C-3', 'A#3']):
    s.put(12, t + 3, f'{n} 01')

s = song('b05_long_release', 'release 1.5 s (a released voice is free only after 1600 ms) and release 0 (no +100 ms): the same eight-note run on both',
         [(variant(EPIANO, 'Piano rel1.5', release=1.5), None), (variant(EPIANO, 'Piano rel0', release=0.0), None)], tracks=2, rows=32, seconds=6.0)
for k in range(12):
    n = ['C-2', 'E-2', 'G-2', 'C-3'][k % 4]
    s.put(2 * k, 0, f'{n} 01')
    s.put(2 * k + 1, 0, '### ')
    s.put(2 * k, 1, f'{n} 02')
    s.put(2 * k + 1, 1, '### ')

s = song('b06_macro_base', 'macro base values [0.3, 0.6, 0.9, 0.1] and one macro route in the patch, then M cells and a macro on a note row',
         [(variant(SAW, 'Saw macros', macros=[0.3, 0.6, 0.9, 0.1],
                   route={'macroIndex': 1, 'targetId': next(iter(SAW['synthState']['filters'])), 'targetPort': 15, 'amount': 0.5}), None),
          (variant(EPIANO, 'Piano macros', macros=[0.25, 0.5, 0.75, 1.0]), None)], tracks=2, rows=16, seconds=3.0)
s.put(0, 0, 'C-2 01')
s.put(0, 1, 'C-3 02')
s.put(2, 0, '.. .. .. .. M80')
s.put(4, 0, 'E-2 01 .. .. M2F')
s.put(6, 1, '.. 02 .. .. M10')
s.put(8, 0, 'G-2 01')
s.put(8, 1, 'G-3 02')

s = song('b07_instrument_switch', 'one track alternating a mono saw and a piano without note-offs; a note-off row that names the other instrument',
         [(variant(SAW, 'Saw'), None), (variant(EPIANO, 'Piano'), None)], tracks=2, rows=16, seconds=3.0)
for row, (n, i) in enumerate([('C-2', '01'), ('C-3', '02'), ('###', None), ('E-2', '01'), ('###', '02'), ('G-2', '02'), ('E-3', '01'), ('###', '01')]):
    s.put(row, 0, f'{n} {i}' if i else f'{n}')
s.put(9, 1, 'C-2 01')
s.put(10, 1, '### 02')
s.put(11, 1, 'C-3 02')
s.put(12, 1, '### 01')

s = song('b08_stray_noteoff', 'note-offs with no owner: a saw (1 voice), a 4-voice piano and a 2-voice piano in one pool; the stray note-off passes the TRACK index as the voice index',
         [(variant(SAW, 'Saw'), None), (variant(EPIANO, 'Piano 4v', voices=4), None), (variant(EPIANO, 'Piano 2v', voices=2), None)],
         tracks=4, rows=16, seconds=3.0)
s.put(0, 0, 'C-2 01')
s.put(0, 1, 'C-2 02')
s.put(0, 2, 'E-2 02')
s.put(0, 3, 'G-2 03')
s.put(2, 1, '### 01')     # track 1 owns a voice of inst 02, the row names inst 01
s.put(3, 2, '### ')       # a note-off with no instrument on the row
s.put(4, 3, '### 01')     # inst 01 has one voice: track 3 as the voice index points into the next instrument
s.put(5, 1, '### 01')     # second note-off on track 1: no owner now
s.put(6, 2, '### 02')
s.put(8, 3, 'C-3 03')
s.put(9, 3, '### 01')
s.put(10, 0, '### 03')

s = song('b09_loop_wrap_poly', 'loop on, 8 rows: an 8-voice piano (two tracks) and a mono saw hold notes across the wrap, so cutAllVoicesAtTime sweeps every voice',
         [(variant(EPIANO, 'Piano'), None), (variant(SAW, 'Saw'), None)], tracks=3, rows=8, seconds=2.5, loop=True)
s.put(0, 0, 'C-2 01')
s.put(0, 1, 'E-2 01')
s.put(0, 2, 'G-2 02')
s.put(4, 0, 'D-2 01')

# Two key-offs in a row on track 0 (the first releases its voice and clears the track's owner and last voice; the second finds nothing and
# calls instrument.cancelScheduledNotes()). Track 1 plays the SAME piano: its notes scheduled in the lookahead window (cancelScheduledValues(now) on every
# voice of the instrument) disappear with it; track 2 plays the saw (another instrument): untouched. The second pair, later in the song, wipes only what
# was scheduled by then.
s = song('b10_double_keyoff', 'K00 twice on one track: the second key-off reaches cancelScheduledNotes, which erases the whole piano\'s lookahead window (all tracks); the saw is untouched',
         [(variant(EPIANO, 'Piano'), None), (variant(SAW, 'Saw'), None)], tracks=3, rows=24, seconds=4.0)
s.put(0, 0, 'C-2 01')
s.put(2, 0, '.. .. .. K00')
s.put(3, 0, '.. .. .. K00')
s.put(0, 1, 'C-3 01')
s.put(4, 1, 'E-3 01')
s.put(6, 1, 'G-3 01')
s.put(0, 2, 'C-2 02')
s.put(4, 2, 'G-2 02')
s.put(8, 0, 'D-2 01')
s.put(10, 0, '.. .. .. K00')
s.put(11, 0, '.. .. .. K00')
s.put(9, 1, 'A-3 01')
s.put(14, 1, 'D-3 01')
s.put(16, 0, 'E-2 01')


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else HERE
    if not os.path.isfile(TEMPLATE):
        sys.exit(f'{TEMPLATE} is missing: it is committed with the tracker fixtures')
    os.makedirs(out, exist_ok=True)
    manifest = []
    for s in SONGS:
        text = json.dumps(s.to_file(), indent=2, ensure_ascii=False)
        cmodzip.write_python_zip(os.path.join(out, s.name + '.cmod'), text)
        manifest.append({'name': s.name, 'file': s.name + '.cmod', 'group': 'bank', 'desc': s.desc, 'seconds': s.seconds, 'loop': s.loop,
                         'startSequence': 0, 'startRow': 0, 'pitchSensitive': False, 'bpm': s.bpm, 'initialSpeed': s.speed, 'tracks': s.ntracks})
    with open(os.path.join(out, 'manifest.json'), 'w') as f:
        json.dump({'songs': manifest}, f, indent=1)
    print(f'wrote {len(SONGS)} songs to {out}')


if __name__ == '__main__':
    main()
