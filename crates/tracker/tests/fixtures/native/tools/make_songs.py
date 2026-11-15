#!/usr/bin/env python3
"""make_songs.py: write the synthetic NATIVE .cmod fixtures (TrackerSongFile v5, as the DAW writes them).

    python3 -I tools/make_songs.py OUT_DIR        # from the fixtures/native directory; OUT_DIR = a scratch directory

Standard library only, no DAW needed: the two patches the songs embed live in tools/patches/ (the Synth Studio's
"SawBass1" and "E. Piano 1" starter patches), so the repo alone regenerates every .cmod and index.json.  The event
streams, golden tuples, steps and canonical re-saves next to the songs come from the DAW harness (see ../README.md);
this script only writes the inputs.

Each song exercises one rule group of the DAW's native playback.  Notes stay inside MIDI 24..58 (C-1..A#3, where the
pre-fix DAW's period clamp does not bite: MIDI 59 = B-3 already clamped to 245.22 Hz instead of 246.94 Hz) except the
songs flagged pitchSensitive (n40_clamp_hi_notes, n64_cell_notes, ...), which document the clamp or the note grammar.
Writes OUT_DIR/<name>.cmod (ZIP, DEFLATE), OUT_DIR/index.json (the run options per song, read by the harness's
`dump_events.sh --manifest`), OUT_DIR/containers/, OUT_DIR/versions/, OUT_DIR/negative/ and OUT_DIR/unknown_keys.cmod.

DO NOT point it at fixtures/native itself: it replaces index.json and negative/expected.json with their song-side halves, and
the DAW's half (results, files, variants, daw, sizes; the "daw" verdict of every negative file) exists only after the harness has
run.  Write to a scratch directory and compare the .cmod files (or their decompressed song.json) with the committed ones.  The
script refuses an OUT_DIR whose index.json already carries the DAW's half unless --force is given.

The files follow the DAW writer (tracker-store.ts serializeSong): key order, 130 slots, `source:'song'`,
`instrumentType:'synth'`, `instrumentFormat:'native'`, 2-space JSON.  The harness's check_daw_load compares them to
the DAW's own re-serialisation of what it loaded (that comparison is the proof the shape is right).

The ZIP bytes are reproducible with one zlib build; another zlib may deflate the same JSON to other bytes, so compare
what a .cmod DECOMPRESSES to (song.json), never the compressed bytes.

Cell DSL: c('C-4 01 40 0A1 M80') = note inst volume macro macro2; '..'/'...' = empty; trailing columns optional.
"""
import json
import os
import struct
import sys
import uuid

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True   # no lib/__pycache__ next to committed files
sys.path.insert(0, os.path.join(HERE, 'lib'))
import cmodzip  # noqa: E402

PATCH_DIR = os.path.join(HERE, 'patches')
TRACK_COLORS = ['#4df2c5', '#9da6ff', '#ffde7b', '#70c2ff', '#ff9db5', '#8ef5c5', '#ffa95e', '#b08bff']


def load_patches():
    def read(name):
        with open(os.path.join(PATCH_DIR, name), encoding='utf-8') as f:
            return json.load(f)
    return {'saw': read('saw.patch.json'), 'epiano': read('epiano.patch.json')}


PATCHES = load_patches()


def is_empty(tok):
    return tok is None or tok == '' or set(tok) <= {'.'}


def c(text):
    """'C-4 01 40 0A1 M80' -> dict of the columns that are present."""
    toks = text.split()
    cols = ['note', 'instrument', 'volume', 'macro', 'macro2']
    out = {}
    for col, tok in zip(cols, toks):
        if not is_empty(tok):
            out[col] = tok
    return out


class Pattern:
    def __init__(self, name, rows, tracks, interps=None):
        self.name, self.rows, self.ntracks = name, rows, tracks
        self.cells = {}          # (row, track) -> dict
        self.interps = interps or {}   # track -> list of ranges
        self.raw_entries = {}    # track -> list of raw entry dicts (for quirk songs; bypasses put())

    def put(self, row, track, text):
        cell = c(text) if isinstance(text, str) else text
        if cell:
            self.cells[(row, track)] = cell
        return self

    def rowcells(self, row, *texts):
        for t, text in enumerate(texts):
            if text:
                self.put(row, t, text)
        return self

    def interp(self, track, start_row, end_row, macro_index, start_value, end_value, kind='linear'):
        self.interps.setdefault(track, []).append({
            'startRow': start_row, 'endRow': end_row, 'macroIndex': macro_index,
            'startValue': start_value, 'endValue': end_value, 'interpolation': kind})
        return self

    def entries_for(self, track):
        if track in self.raw_entries:
            return self.raw_entries[track]
        out = []
        for (row, t), cell in sorted(self.cells.items()):
            if t != track:
                continue
            e = {'row': row}
            for col in ('instrument', 'note', 'volume', 'macro', 'macro2'):
                if col in cell:
                    e[col] = cell[col]
            out.append(e)
        return out


def det_uuid(name):
    return str(uuid.uuid5(uuid.NAMESPACE_URL, 'cubed-daw-harness/' + name))


class Song:
    def __init__(self, name, *, group, desc, bpm=125, speed=6, tracks=1, slots=('saw',), seconds=None,
                 loop=False, title=None, step_size=1, pitch_sensitive=False, start_seq=0, start_row=0):
        self.name, self.group, self.desc = name, group, desc
        self.bpm, self.speed, self.ntracks = bpm, speed, tracks
        # slots: a tuple fills slots 1..n in order; a dict {slot number: 'saw'|'epiano'} fills those slots only
        self.slot_kinds = dict(slots) if isinstance(slots, dict) else {i + 1: k for i, k in enumerate(slots)}
        self.seconds, self.loop = seconds, loop
        self.title = title or name
        self.step_size = step_size
        self.pitch_sensitive = pitch_sensitive   # slides/vibrato/arpeggio: DAW-today and ratio streams differ
        self.start_seq = start_seq
        self.start_row = start_row
        self.slot_volumes = {}   # slot number -> volume (a JSON number: int and float forms are kept as given)
        self.patterns = []
        self.sequence = None
        self.default_rows = 16
        self.extra_data = {}
        self.mutators = []       # callables f(file_dict) run last: the load-time normalisation songs bend the file after it is built

    def pattern(self, rows=16, name=None, tracks=None):
        p = Pattern(name or f'Pattern {len(self.patterns) + 1}', rows, tracks or self.ntracks)
        self.patterns.append(p)
        return p

    def to_file(self):
        slots = []
        patches = {}
        for i in range(130):
            if (i + 1) in self.slot_kinds:
                kind = self.slot_kinds[i + 1]
                patch = json.loads(json.dumps(PATCHES[kind]))
                pid = patch['metadata']['id']
                patches[pid] = patch
                nm = patch['metadata']['name']
                slot = {'slot': i + 1, 'bankName': 'Song', 'patchId': pid, 'patchName': nm, 'instrumentName': nm,
                        'source': 'song', 'instrumentType': 'synth', 'instrumentFormat': 'native'}
                if (i + 1) in self.slot_volumes:
                    slot['volume'] = self.slot_volumes[i + 1]
                slots.append(slot)
            else:
                slots.append({'slot': i + 1, 'bankName': '', 'patchName': '', 'instrumentName': ''})
        pats = []
        for pi, p in enumerate(self.patterns):
            tracks = []
            for t in range(p.ntracks):
                tr = {'id': f'T{t + 1:02d}', 'name': f'Track {t + 1}', 'color': TRACK_COLORS[t % 8],
                      'entries': p.entries_for(t), 'interpolations': p.interps.get(t, [])}
                tracks.append(tr)
            pats.append({'id': det_uuid(f'{self.name}/{pi}'), 'name': p.name, 'rows': p.rows, 'tracks': tracks})
        ids = [p['id'] for p in pats]
        seq = [ids[i] for i in (self.sequence if self.sequence is not None else range(len(ids)))]
        data = {
            'currentSong': {'title': self.title, 'author': 'daw-harness', 'bpm': self.bpm},
            'moduleFormat': 'native',
            'initialSpeed': self.speed,
            'linearFrequency': True,
            'patternRows': self.default_rows,
            'stepSize': self.step_size,
            'patterns': pats,
            'sequence': seq,
            'currentPatternId': seq[0],
            'instrumentSlots': slots,
            'activeInstrumentId': '01',
            'currentInstrumentPage': 0,
            'songPatches': patches,
        }
        data.update(self.extra_data)
        file = {'version': 5, 'data': data}
        for mutate in self.mutators:
            mutate(file)
        return file

    def json_text(self):
        return json.dumps(self.to_file(), indent=2, ensure_ascii=False)


SONGS = []


def song(*a, **k):
    s = Song(*a, **k)
    SONGS.append(s)
    return s


# ---------------------------------------------------------------------------------------------------------
# 1. notes, note-off, volume column, velocity rules
# ---------------------------------------------------------------------------------------------------------
s = song('n01_notes_basic', group='notes', desc='plain notes C-1..A#3, sharps, the ### release, the lower and upper range edge',
         tracks=1, seconds=3)
p = s.pattern(16)
for r, n in enumerate(['C-1 01', 'C#1 01', 'D-1 01', 'F#2 01', 'A-2 01', 'A#3 01', '###', 'C-2 01', 'E-2 01', '###',
                       'G-2 01', 'g-2 01', 'C2 01', '...', 'c#3 01', '###']):
    if n != '...':
        p.put(r, 0, n)

s = song('n02_velocity_rules', group='notes', desc='note+instrument with no volume resets to 255; a note without an instrument keeps the running volume; volume-only rows',
         tracks=1, seconds=4)
p = s.pattern(16)
p.put(0, 0, 'C-2 01 40')      # explicit volume 0x40
p.put(1, 0, 'E-2')            # no instrument: keeps 0x40 (sticky instrument 01 within the pattern)
p.put(2, 0, 'G-2 01')         # instrument, no volume: velocity reset to 255
p.put(3, 0, '... .. 80')      # volume-only row: sets the sounding voice's gain (volume 'step')
p.put(4, 0, 'C-3')            # no instrument: keeps 0x80
p.put(5, 0, 'D-3 01 20')
p.put(6, 0, '... 01')         # instrument-only row builds NO step
p.put(7, 0, 'E-3 01 FF')
p.put(8, 0, '... .. 00')      # volume 00
p.put(9, 0, 'C-2 .. 7F')      # note with volume but no instrument column
p.put(10, 0, '###')
p.put(11, 0, '... .. 30')     # volume row after a note-off (no voice)
p.put(12, 0, 'A-2 01 4.')     # '4.' parses as 0x04 (prefix)
p.put(13, 0, 'B-2 01 .8')     # '.8' parses to NaN -> no volume -> reset 255
p.put(14, 0, 'F-2 01 c0')     # lowercase hex

s = song('n03_volume_column', group='notes', desc='volume column values 00 10 40 80 FF on notes, many tracks sharing one instrument',
         tracks=3, seconds=3)
p = s.pattern(8)
p.rowcells(0, 'C-2 01 10', 'E-2 01 40', 'G-2 01 80')
p.rowcells(2, 'C-3 01 FF', 'E-3 01 00', 'G-3 01 C8')
p.rowcells(4, '... .. 20', '... .. 60', '... .. A0')
p.rowcells(6, '###', '###', '###')

s = song('n04_cxx', group='effects', desc='Cxx set volume: 00 20 40 60 (clamp), Cxx beating the volume column, Cxx with no note',
         tracks=1, seconds=4)
p = s.pattern(16)
p.put(0, 0, 'C-2 01 .. C20')
p.put(1, 0, 'E-2 01 80 C40')      # Cxx overrides the volume column
p.put(2, 0, '... .. .. C10')      # Cxx on a naked row (sticky instrument, no note)
p.put(3, 0, 'G-2 .. .. C60')      # above 0x40: clamps to full
p.put(4, 0, 'C-3 01 .. C00')
p.put(5, 0, '... .. .. C80')
p.put(6, 0, 'E-3 .. 90 C21')      # note, volume col, Cxx
p.put(7, 0, 'G-3 01')             # reset

# ---------------------------------------------------------------------------------------------------------
# 2. pitch effects (DAW today = period domain; ratio = the intended domain)
# ---------------------------------------------------------------------------------------------------------
s = song('n05_arpeggio', group='pitch', desc='0xy arpeggio: 037 047 0C0 00F, 000 is a no-op, base note near the top of the safe range',
         tracks=1, seconds=4, pitch_sensitive=True)
p = s.pattern(16)
p.put(0, 0, 'C-2 01 .. 037')
p.put(1, 0, '... .. .. 047')
p.put(2, 0, 'E-2 01 .. 0C0')
p.put(3, 0, '... .. .. 00F')
p.put(4, 0, 'A-2 01 .. 000')
p.put(5, 0, '... .. .. 037')
p.put(6, 0, 'C-3 01 .. 0F0')
p.put(8, 0, 'D#3 01 .. 047')    # D#3 + 7 = A#3 (58), the top of the safe range
p.put(9, 0, '... .. .. 000')
p.put(10, 0, '###')
p.put(11, 0, '... .. .. 037')   # arpeggio with no voice

s = song('n06_porta_up_down', group='pitch', desc='1xx/2xx portamento incl. memory (100/200), clamp towards the range edges',
         tracks=1, seconds=5, pitch_sensitive=True)
p = s.pattern(16)
p.put(0, 0, 'C-2 01 .. 108')
p.put(1, 0, '... .. .. 100')      # memory
p.put(2, 0, '... .. .. 210')
p.put(3, 0, '... .. .. 200')
p.put(4, 0, 'C-3 01 .. 1FF')
p.put(5, 0, '... .. .. 000')      # cleared slide
p.put(6, 0, 'A-2 01 .. 2FF')
p.put(7, 0, '... .. .. 101')
p.put(8, 0, 'A#3 01 .. 120')      # slide up from the top of the safe range
p.put(9, 0, '... .. .. 120')
p.put(10, 0, 'C-1 01 .. 220')     # slide down from the bottom
p.put(11, 0, '... .. .. 220')

s = song('n07_tone_porta', group='pitch', desc='3xx tone portamento: with note, memory (300), target inheritance on a naked row, no retrigger while a voice sounds; 5xy',
         tracks=1, seconds=6, pitch_sensitive=True, slots=('saw',))
p = s.pattern(16)
p.put(0, 0, 'C-2 01 .. 000')
p.put(1, 0, 'G-2 01 .. 308')      # 3xx with a note: slides to G-2
p.put(2, 0, '... .. .. 300')      # memory, continues
p.put(3, 0, '... .. .. 300')
p.put(4, 0, 'E-3 .. .. 310')
p.put(5, 0, '... .. .. 000')      # slide stops dead on a row without 3xx
p.put(6, 0, 'C-2 .. .. 320')
p.put(7, 0, '... .. .. 500')      # 5xy: tone porta continue + volume slide (memory)
p.put(8, 0, '... .. .. 5A0')
p.put(9, 0, '... .. .. 505')
p.put(10, 0, '... .. .. 300')
p.put(11, 0, '###')
p.put(12, 0, 'F-2 01 .. 340')    # 3xx note while no voice: starts the note at the target

s = song('n08_tone_porta_inherit', group='pitch', desc='3xx on a row with NO note inherits the last stated note as target, also across patterns',
         tracks=1, seconds=7, pitch_sensitive=True)
p = s.pattern(8)
p.put(0, 0, 'C-2 01')
p.put(2, 0, 'E-2 01')             # states a note: later 3xx rows inherit E-2
p.put(3, 0, '... .. .. 3F0')
p.put(4, 0, 'C-2 .. .. 000')
p.put(5, 0, '... .. .. 3F0')
p2 = s.pattern(8)
p2.put(0, 0, '... .. .. 3F0')     # across the pattern boundary: target inherited from the previous pattern
p2.put(2, 0, 'G-2 01')
p2.put(3, 0, 'C-3 .. .. 308')
p2.put(5, 0, '... .. .. 3F0')

s = song('n09_vibrato', group='pitch', desc='4xy and 6xy vibrato: speed/depth memory (4x0 / 40y), vibrato continuing over empty rows is NOT run, 6xy with volume slide',
         tracks=1, seconds=5, pitch_sensitive=True)
p = s.pattern(16)
p.put(0, 0, 'C-2 01 .. 481')
p.put(1, 0, '... .. .. 4F0')      # speed only, depth kept
p.put(2, 0, '... .. .. 408')      # depth only, speed kept
p.put(3, 0, '... .. .. 000')      # a row without vibrato
p.put(4, 0, 'G-2 01 .. 4A4')
p.put(5, 0, '... .. .. 600')      # 6xy: vibrato continue + volume slide, memory
p.put(6, 0, '... .. .. 6F0')
p.put(7, 0, '... .. .. 604')
p.put(8, 0, 'C-3 01 .. 4FF')      # deepest/fastest
p.put(10, 0, '... .. .. 400')     # 400: no new values (memory)
p.put(12, 0, 'E-3 01 .. 4F8')
p.put(13, 0, 'A-3 01')            # a new note resets the vibrato position

s = song('n10_tremolo', group='effects', desc='7xy tremolo (speed/depth), the volume restated after the last tremolo row',
         tracks=1, seconds=4)
p = s.pattern(16)
p.put(0, 0, 'C-2 01 80 781')
p.put(1, 0, '... .. .. 000')
p.put(2, 0, 'E-2 01 C0 742')
p.put(3, 0, '... .. .. 700')      # 700 memory? tremolo continue
p.put(4, 0, '... .. .. 7F8')
p.put(5, 0, '... .. .. 000')      # restate
p.put(6, 0, 'G-2 01 .. 7FF')
p.put(7, 0, 'G-2 .. .. 000')

s = song('n11_vol_slide', group='effects', desc='Axy volume slide: up/down, up nibble wins, A00 memory, then a note without instrument keeps the slid volume, with one resets',
         tracks=1, seconds=5)
p = s.pattern(16)
p.put(0, 0, 'C-2 01')
p.put(1, 0, '... .. .. A04')
p.put(2, 0, '... .. .. A00')      # memory: reuses A04
p.put(3, 0, 'E-2')                # no instrument: keeps the decayed volume
p.put(4, 0, '... .. .. A12')      # up nibble wins
p.put(5, 0, '... .. .. A40')
p.put(6, 0, 'G-2 01 .. A08')      # note with a slide
p.put(7, 0, '... .. .. A0F')
p.put(8, 0, 'C-3 01 20 A10')      # volume column + slide
p.put(9, 0, '... .. .. AF0')
p.put(10, 0, 'D-3 01')            # instrument: resets to 255

s = song('n12_ext_fine_slides', group='effects', desc='E1x E2x fine porta, EAx EBx fine volume slide, E5x finetune, Xxy extra fine porta',
         tracks=1, seconds=5, pitch_sensitive=True)
p = s.pattern(16)
p.put(0, 0, 'C-2 01 .. E14')
p.put(1, 0, '... .. .. E10')
p.put(2, 0, '... .. .. E24')
p.put(3, 0, '... .. .. E1F')
p.put(4, 0, 'E-2 01 .. EA4')
p.put(5, 0, '... .. .. EB2')
p.put(6, 0, '... .. .. EA0')
p.put(7, 0, 'G-2 01 .. E58')      # finetune -8/8
p.put(8, 0, 'G-2 01 .. E5F')      # finetune -1/8
p.put(9, 0, 'G-2 01 .. E51')
p.put(10, 0, 'C-3 01 .. X14')
p.put(11, 0, '... .. .. X24')
p.put(12, 0, 'E-3 01 .. XFF')

s = song('n13_ext_cut_delay', group='effects', desc='ECx note cut, EDx note delay (incl. x >= speed: carried to the next row only if it is empty), K00/K03 key off',
         tracks=1, seconds=6)
p = s.pattern(16)
p.put(0, 0, 'C-2 01 .. EC3')
p.put(1, 0, 'E-2 01 .. ED3')
p.put(2, 0, 'G-2 01 .. EC0')
p.put(3, 0, 'A-2 01 .. ED0')
p.put(4, 0, 'C-3 01 .. ED8')      # x >= speed (6): carried to the next row...
p.put(5, 0, '... .. .. 000')      # ...which has an effect-less cell? (000 = none) -> plays at its tick 0
p.put(6, 0, 'E-3 01 .. ED9')
p.put(7, 0, 'G-3 .. .. A00')      # next row has a note and an effect: the delayed note lingers
p.put(8, 0, 'C-2 01 .. K03')
p.put(9, 0, 'E-2 01 .. K00')
p.put(10, 0, 'G-2 01')
p.put(11, 0, '... .. .. K02')

s = song('n14_ext_retrig', group='effects', desc='E9x retrigger every x ticks, Rxy retrigger with volume change (table), memory',
         tracks=1, seconds=5, speed=8)
p = s.pattern(16)
p.put(0, 0, 'C-2 01 .. E92')
p.put(1, 0, 'E-2 01 .. E93')
p.put(2, 0, 'G-2 01 .. R12')
p.put(3, 0, '... .. .. R00')       # memory
p.put(4, 0, 'C-3 01 .. R82')       # x=8: no change
p.put(5, 0, 'D-3 01 .. R62')       # x=6: *11/16
p.put(6, 0, 'E-3 01 .. R71')       # x=7: *1/2
p.put(7, 0, 'F-3 01 .. R93')       # x=9: +1/64
p.put(8, 0, 'G-3 01 .. RE2')       # x=E: *3/2
p.put(9, 0, 'A-3 01 .. RF1')       # x=F: *2
p.put(10, 0, 'C-2 01 80 R32')

s = song('n15_ext_pattern_delay', group='flow', desc='EEx pattern delay: the row plays x more times, holding notes and only re-running tick effects',
         tracks=2, seconds=5, pitch_sensitive=True)
p = s.pattern(8)
p.rowcells(0, 'C-2 01 .. 4A8', 'C-3 01')
p.rowcells(1, 'E-2 01 .. EE2', 'E-3 01')     # delay: row 1 plays 3 times
p.rowcells(2, 'G-2 01', 'G-3 01')
p.rowcells(3, '... .. .. EE1', None)         # delay on a row with only an effect
p.rowcells(4, 'A-2 01', 'A-3 01')

s = song('n16_ext_pattern_loop', group='flow', desc='E60 loop start, E6x loop count (E62 = 2 loops), nested use over several rows',
         tracks=1, seconds=8)
p = s.pattern(16)
p.put(0, 0, 'C-2 01')
p.put(1, 0, 'E-2 01 .. E60')
p.put(2, 0, 'G-2 01')
p.put(3, 0, 'C-3 01 .. E62')      # loops rows 1..3 twice
p.put(4, 0, 'E-3 01')
p.put(5, 0, 'G-3 01 .. E60')
p.put(6, 0, 'A-2 01 .. E61')      # second loop, one repeat (the counter is shared by all E6x rows)
p.put(7, 0, 'B-2 01')
p.put(9, 0, 'C-2 01')

s = song('n17_ext_misc', group='effects', desc='E0x filter toggle, E3x glissando, E4x/E7x waveform select, E8x pan, EFx, 8xx pan, 9xx/Lxx (no sample)',
         tracks=1, seconds=7, pitch_sensitive=True)
p = s.pattern(16)
p.put(0, 0, 'C-2 01 .. E00')
p.put(1, 0, '... .. .. E01')
p.put(2, 0, 'E-2 01 .. E31')
p.put(3, 0, 'G-2 .. .. 310')       # glissando tone porta
p.put(4, 0, '... .. .. 300')
p.put(5, 0, 'C-3 01 .. E40')
p.put(6, 0, '... .. .. 4A8')
p.put(7, 0, 'C-3 01 .. E75')
p.put(8, 0, '... .. .. 7A8')
p.put(9, 0, 'E-3 01 .. E80')
p.put(10, 0, 'E-3 01 .. E8F')
p.put(11, 0, 'G-3 01 .. 800')
p.put(12, 0, 'G-3 01 .. 880')
p.put(13, 0, 'G-3 01 .. 8FF')
p.put(14, 0, 'A-3 01 .. 910')
p.put(15, 0, 'A#3 01 .. L02')

s = song('n18_speed_tempo', group='timing', desc='Fxx: speed 1..1F, tempo 20..FF, F00 (native: speed 1, NOT stop), two F on one row from two tracks, F in column 2 beside an effect',
         tracks=2, seconds=8, pitch_sensitive=True)
p = s.pattern(16)
p.rowcells(0, 'C-2 01', 'C-3 01')
p.rowcells(1, '... .. .. F03', None)
p.rowcells(2, 'E-2 01', None)
p.rowcells(4, '... .. .. F06', None)
p.rowcells(5, 'G-2 01 .. F80', 'G-3 01 .. F06')    # tempo 128 (col 1 track 0) + speed 6 (track 1) on one row
p.rowcells(6, 'A-2 01', None)
p.rowcells(7, '... .. .. F20', None)               # tempo 32 (the minimum)
p.rowcells(8, 'C-3 01', None)
p.rowcells(9, '... .. .. FFF', None)               # tempo clamp? (FF = 255)
p.rowcells(10, 'E-3 01 .. 4A8 F04', None)          # effect in col 1, speed in col 2
p.rowcells(11, 'G-3 01', None)
p.rowcells(12, '... .. .. F00', None)              # F00 native: speed 1
p.rowcells(13, 'A-3 01 .. F06', None)

s = song('n19_global_volume', group='timing', desc='Gxx set global volume (00 20 40 clamp 80), Hxy global volume slide (one nibble, both nibbles = ignored)',
         tracks=1, seconds=4)
p = s.pattern(16)
p.put(0, 0, 'C-2 01 .. G40')
p.put(1, 0, '... .. .. G20')
p.put(2, 0, '... .. .. H04')
p.put(3, 0, '... .. .. H40')
p.put(4, 0, '... .. .. H11')      # both nibbles: ignored but emits
p.put(5, 0, '... .. .. G00')
p.put(6, 0, '... .. .. G80')      # clamps to 64
p.put(7, 0, 'E-2 01 .. H20')
p.put(8, 0, '... .. .. H02')
p.put(9, 0, '... .. .. H00')

# ---------------------------------------------------------------------------------------------------------
# 3. flow: position jump, pattern break, sequence
# ---------------------------------------------------------------------------------------------------------
s = song('n20_pattern_break', group='flow', desc='Dxx pattern break over a 3-pattern sequence: D04 (decimal row), D10 (row 10 clamps), D with B on the same row, break on the last pattern',
         tracks=1, seconds=8)
pa = s.pattern(8)
pa.put(0, 0, 'C-2 01')
pa.put(2, 0, 'E-2 01 .. D04')     # next pattern starts at row 4
pa.put(3, 0, 'G-2 01')            # never played
pb = s.pattern(8)
pb.put(3, 0, 'F-2 01')            # skipped
pb.put(4, 0, 'A-2 01')
pb.put(5, 0, 'B-2 01 .. D10')     # row 10 >= pattern length: clamps to the last row
pc = s.pattern(8)
pc.put(0, 0, 'C-3 01')
pc.put(7, 0, 'D-3 01 .. D02')     # break on the last pattern: wraps/ends like a natural end

s = song('n21_pos_jump_forward', group='flow', desc='Bxx jumps: B02 skips pattern 2, B on the last pattern pointing to itself ends the song with loop off, B and D on one row',
         tracks=2, seconds=8)
pa = s.pattern(4)
pa.rowcells(0, 'C-2 01', 'C-3 01')
pa.rowcells(2, '... .. .. B02', 'E-3 01 .. D01')   # B wins over D (same row, other track)
pb = s.pattern(4)
pb.rowcells(0, 'E-2 01', None)                    # skipped by the jump
pc = s.pattern(4)
pc.rowcells(0, 'G-2 01', 'G-3 01')
pc.rowcells(2, '... .. .. B02', None)             # self jump on the last pattern, loop off => songEnd

s = song('n22_pos_jump_past_end', group='flow', desc='Bxx beyond the order list: the engine stop()s without songEnd',
         tracks=1, seconds=4)
pa = s.pattern(4)
pa.put(0, 0, 'C-2 01')
pa.put(1, 0, '... .. .. B09')
pa.put(2, 0, 'E-2 01')
pb = s.pattern(4)
pb.put(0, 0, 'G-2 01')

s = song('n23_pos_jump_backward', group='flow', desc='Bxx backwards in the MIDDLE of the song (not the last pattern) jumps back: the song loops until the window ends',
         tracks=1, seconds=5)
pa = s.pattern(4)
pa.put(0, 0, 'C-2 01')
pb = s.pattern(4)
pb.put(0, 0, 'E-2 01')
pb.put(2, 0, '... .. .. B00')
pc = s.pattern(4)
pc.put(0, 0, 'G-2 01')           # never reached

s = song('n24_sequence_repeat', group='flow', desc='sequence with repeated pattern ids [A, B, A, A]; patterns of different lengths (7, 5, 1 rows)',
         tracks=1, seconds=8)
pa = s.pattern(7)
pa.put(0, 0, 'C-2 01')
pa.put(3, 0, 'E-2 01')
pb = s.pattern(5)
pb.put(0, 0, 'G-2 01')
pb.put(4, 0, '###')
pc = s.pattern(1)
pc.put(0, 0, 'B-2 01')
s.sequence = [0, 1, 0, 2, 2]

s = song('n25_loop_wrap', group='flow', desc='loop ON: at the end of the sequence the song restarts (all notes off, effect state reset, global volume back to 1)',
         tracks=2, seconds=5, loop=True, pitch_sensitive=True)
pa = s.pattern(8)
pa.rowcells(0, 'C-2 01 .. G20', 'C-3 01')
pa.rowcells(2, '... .. .. 4A8', 'E-3 01 .. A04')
pa.rowcells(4, '... .. .. F08', None)
pb = s.pattern(4)
pb.rowcells(0, 'E-2 01', 'G-3 01 .. 3F0')
pb.rowcells(2, '... .. .. 000', None)

s = song('n26_loop_off_end', group='flow', desc='loop OFF: the same sequence plays once, pendingEnd/songEnd time recorded',
         tracks=2, seconds=5, loop=False, pitch_sensitive=True)
s.patterns = []
pa = s.pattern(8)
pa.rowcells(0, 'C-2 01 .. G20', 'C-3 01')
pa.rowcells(2, '... .. .. 4A8', 'E-3 01 .. A04')
pa.rowcells(4, '... .. .. F08', None)
pb = s.pattern(4)
pb.rowcells(0, 'E-2 01', 'G-3 01 .. 3F0')
pb.rowcells(2, '... .. .. 000', None)

# ---------------------------------------------------------------------------------------------------------
# 4. key off, tremor, fine vibrato, pan, extra fine
# ---------------------------------------------------------------------------------------------------------
s = song('n27_keyoff_tremor_fine_vib', group='effects', desc='Kxx key off, Txy tremor (state persists across rows), Uxy fine vibrato, Pxx text is macro 3 (not a pan slide)',
         tracks=2, seconds=6, pitch_sensitive=True)
p = s.pattern(16)
p.rowcells(0, 'C-2 01 .. T11', 'C-3 01 .. U48')
p.rowcells(1, '... .. .. T00', '... .. .. U00')
p.rowcells(2, 'E-2 01 .. T31', 'E-3 01 .. UF8')
p.rowcells(3, '... .. .. 000', '... .. .. K02')
p.rowcells(4, 'G-2 01 .. K00', 'G-3 01 .. U81')
p.rowcells(5, '... .. .. T11', '... .. .. 000')    # after K00: tremor with no voice
p.rowcells(6, 'A-2 01 .. P20', 'A-3 01 .. 8C0')
p.rowcells(8, 'C-3 01', 'C-2 01')
p.rowcells(9, '... .. .. A04', '... .. .. K04')

# ---------------------------------------------------------------------------------------------------------
# 5. macros and interpolation
# ---------------------------------------------------------------------------------------------------------
s = song('n28_macros', group='macros', desc='M/N/O/P macro text: M80 N40 O02 PFF, M.. (value 0, not empty), M12 quirk (macro 1 value 0x20), M0FF explicit forms, macro in column 2 beating column 1',
         tracks=1, seconds=5, pitch_sensitive=True)
p = s.pattern(16)
p.put(0, 0, 'C-2 01 .. M80')
p.put(1, 0, 'E-2 01 .. N40')
p.put(2, 0, 'G-2 01 .. O02')
p.put(3, 0, 'C-3 01 .. PFF')
p.put(4, 0, 'D-3 01 .. M..')
p.put(5, 0, 'E-3 01 .. M12')       # macro 1, value 0x20 (not macro 0 = 0x12)
p.put(6, 0, 'F-3 01 .. M42')       # macro 0, value 0x42
p.put(7, 0, 'G-3 01 .. m80')       # lowercase
p.put(8, 0, 'A-3 01 .. 4A8 M20')   # effect in column 1, macro in column 2
p.put(9, 0, 'A#3 01 .. M10 N30')   # two macros: column 2 wins
p.put(10, 0, 'C-2 01 .. OFF')
p.put(11, 0, 'E-2 01 .. N.8')      # '.' counts as 0
p.put(12, 0, 'G-2 01 .. M0A')      # macro 0, 'M0A' -> macro index 0, value A.padEnd -> 0xA0
p.put(13, 0, 'A-2 01 .. M3')       # 2-char text
p.put(14, 0, 'B-2 01 .. X00')      # X extra fine porta with param 0

s = song('n29_macro_only_retrigger', group='macros', desc='a macro-only row with a sticky instrument re-triggers the track\'s last note (at its last velocity); not when volume/effect/speed present',
         tracks=1, seconds=5)
p = s.pattern(16)
p.put(0, 0, 'C-2 01 40')
p.put(1, 0, '... .. .. M80')       # macro-only: revives C-2 at 0x40 (as 255-scale 64 -> 127*? stored as round(vel/127*255))
p.put(2, 0, 'E-2 01')
p.put(3, 0, '... .. .. N10')       # revives E-2 (velocity 255)
p.put(4, 0, '... .. 30 O10')       # volume present: no retrigger
p.put(5, 0, '... .. .. M20 F05')   # speed present: no retrigger
p.put(6, 0, '... .. .. M30 A01')   # effect (A) in col 2 with macro col... (A beats? col2 macro) -> macro + volslide w/o note: no retrigger
p.put(7, 0, 'G-2 01 .. M40')       # note + macro: plain note
p.put(8, 0, '###')
p.put(9, 0, '... .. .. M50')       # after key off: still re-triggers the last note
p.put(10, 0, '... 01 .. M60')      # instrument + macro-only
p.put(12, 0, '... .. .. 3F0')      # tone porta, no note: effect present, no retrigger
p.put(13, 0, '... .. .. M70')

s = song('n30_macro_first_row', group='macros', desc='macro-only row BEFORE any note: no lastTrackNote, falls back to the effect state (currentMidi/currentVolume of a fresh track)',
         tracks=1, seconds=3, pitch_sensitive=True)
p = s.pattern(8)
p.put(0, 0, '... 01 .. M80')       # instrument + macro, no note ever played
p.put(2, 0, '... .. .. N20')
p.put(4, 0, 'C-2 01')

s = song('n31_interpolation', group='macros', desc='interpolation ranges: linear and exponential, start row with its own macro (ramp), start row without a macro (explicit value only), end rows, other index, over a tempo change',
         tracks=2, seconds=6)
p = s.pattern(16)
p.rowcells(0, 'C-2 01 .. O00', 'C-3 01')
p.rowcells(4, '... .. .. O80', None)
p.interp(0, 0, 4, 2, 0.0, 0.5019607843137255, 'linear')        # start row has O00: ramp to row 4
p.rowcells(6, '... .. .. M40', None)
p.rowcells(10, '... .. .. M70', None)
p.interp(0, 6, 10, 0, 0.25098039215686274, 0.4392156862745098, 'exponential')
p.rowcells(8, 'E-2 01', None)
p.interp(0, 11, 15, 1, 0.25, 0.75, 'linear')                    # no macro cells at all: start/end rows get synthesized macros
p.rowcells(12, None, '... .. .. M20')
p.interp(1, 12, 15, 3, 0.1, 0.9, 'exponential')                 # start row has an M macro (index 0 != 3): no ramp
p.rowcells(14, None, '... .. .. F0A')                          # tempo change mid-ramp

# ---------------------------------------------------------------------------------------------------------
# 6. polyphony, instruments, odd shapes
# ---------------------------------------------------------------------------------------------------------
s = song('n32_polyphony', group='voices', desc='two tracks on one instrument, a new note on a track while the previous still sounds (no noteOff before it), an 8-voice patch',
         tracks=3, seconds=4, slots=('saw', 'epiano'))
p = s.pattern(16)
p.rowcells(0, 'C-2 02', 'E-2 02', 'G-2 02')
p.rowcells(2, 'D-2 02', None, None)           # overlaps the release of the previous note on track 0
p.rowcells(3, None, 'F-2 02', None)
p.rowcells(4, '###', '###', None)
p.rowcells(5, 'C-3 02', 'E-3 02', 'G-3 02')
p.rowcells(8, 'C-3 01', 'C-2 01', None)       # a mono patch shared by two tracks
p.rowcells(9, 'D-3 01', 'D-2 01', None)

s = song('n33_instrument_sticky', group='voices', desc='instrument stickiness: within a pattern the builder carries the instrument; across patterns the engine latches it; instrument change mid-track; ids 1 / 001 / 0A / 00 / 03 (empty slot)',
         tracks=2, seconds=7, slots=('saw', 'epiano'))
pa = s.pattern(8)
pa.rowcells(0, 'C-2 02', 'C-3 01')
pa.rowcells(2, 'E-2', 'E-3')                  # sticky instrument in the pattern
pa.rowcells(4, 'G-2 01', None)                # change instrument on track 0
pa.rowcells(5, 'A-2', None)
pb = s.pattern(8)
pb.rowcells(0, 'C-2', 'C-3')                  # no instrument in this pattern at all: engine latch
pb.rowcells(2, '... .. .. M40', None)
pb.rowcells(4, 'G-2 1', 'G-3 001')            # '1' and '001' both resolve to slot 1
pb.rowcells(6, 'A-2 0A', 'A-3 00')            # 0A and 00 resolve to nothing playable
pb.rowcells(7, 'B-2 03', 'A#3 03')            # slot 3 is empty: latches, plays nothing in the bank

s = song('n34_bpm_float', group='timing', desc='fractional BPM 133.5 and an out-of-range BPM (20 clamps to 32), speed 4',
         tracks=1, bpm=133.5, speed=4, seconds=3, pitch_sensitive=True)
p = s.pattern(8)
p.put(0, 0, 'C-2 01')
p.put(2, 0, 'E-2 01 .. 4A8')
p.put(4, 0, 'G-2 01 .. F7B')
p.put(6, 0, 'C-3 01')
s2 = song('n35_bpm_clamp', group='timing', desc='currentSong.bpm = 20 (below the 32 floor), initialSpeed 3',
          tracks=1, bpm=20, speed=3, seconds=3)
p = s2.pattern(8)
p.put(0, 0, 'C-2 01')
p.put(4, 0, 'E-2 01')

s = song('n36_odd_lengths', group='timing', desc='patterns of 1, 3 and 13 rows; the header patternRows (32) differs from the patterns\' own rows',
         tracks=2, seconds=4)
pa = s.pattern(1)
pa.rowcells(0, 'C-2 01', 'C-3 01')
pb = s.pattern(3)
pb.rowcells(0, 'E-2 01', None)
pb.rowcells(2, 'G-2 01', 'G-3 01')
pc = s.pattern(13)
pc.rowcells(0, 'C-2 01', None)
pc.rowcells(12, '###', 'E-3 01')
s.default_rows = 32

s = song('n37_midrow_tempo', group='timing', desc='tempo change on a row that also has tick effects (vibrato, note delay, retrigger): the new tempo governs the WHOLE row incl. its own ticks',
         tracks=3, seconds=4, pitch_sensitive=True)
p = s.pattern(8)
p.rowcells(0, 'C-2 01 .. 4A8', 'E-2 01 .. ED3', 'G-2 01 .. E93')
p.rowcells(1, '... .. .. 4A8', None, None)
p.rowcells(2, '... .. .. 4A8', None, '... .. .. F60')     # tempo 96 from track 2: track 0's vibrato on this row uses the NEW tick length
p.rowcells(3, 'C-3 01 .. 4A8', 'E-3 01 .. ED3', 'G-3 01 .. E93')
p.rowcells(4, '... .. .. F7D', None, None)
p.rowcells(5, 'D-3 01 .. 4A8', None, None)
p.rowcells(6, '... .. .. F03', None, None)                # speed 3 mid-song
p.rowcells(7, 'E-3 01 .. 4A8', None, None)

s = song('n38_cell_quirks', group='parse', desc='cell parse leniency: lowercase notes, C4 / c#3 forms, flats and ---/=== are NO note, instrument spellings, whitespace, entries beyond the pattern length, duplicate rows (last wins), unsorted entries, unknown effect letters (I J Q S V W Y Z)',
         tracks=1, seconds=4)
pa = s.pattern(8)
pa.raw_entries[0] = [
    {'row': 6, 'note': 'e-2', 'instrument': '01'},
    {'row': 0, 'note': 'c-2', 'instrument': ' 1'},
    {'row': 1, 'note': 'Db2', 'instrument': '01'},          # flat: no note
    {'row': 2, 'note': '---', 'instrument': '01'},          # no note, instrument-only row
    {'row': 3, 'note': 'E-2', 'instrument': '01', 'macro': 'I12'},   # unknown effect letter
    {'row': 4, 'note': 'G-2', 'instrument': '01', 'macro': 'Z12', 'macro2': 'Q12'},
    {'row': 5, 'note': 'F#2', 'instrument': '01', 'volume': 'ff'},
    {'row': 5, 'note': 'F#3', 'instrument': '01', 'volume': '7f'},     # duplicate row: the last one wins
    {'row': 8, 'note': 'C-2', 'instrument': '01'},                      # row == pattern length: never played
    {'row': 99, 'note': 'C-2', 'instrument': '01'},
    {'row': 7, 'note': 'a-2', 'instrument': '01', 'macro': ' 4A8 '},   # whitespace around an effect letter cell
]

s = song('n39_stray_rules', group='parse', desc='the "stray rules" of d_rows: instrument-only rows are not steps, macro-only retrigger, interpolation start/end rows retrigger, speed rows do not retrigger, sticky instrument + volume-only row',
         tracks=2, seconds=4)
p = s.pattern(8)
p.rowcells(0, 'C-2 01 40', None)
p.rowcells(1, '... 01', 'E-2 01 20')                     # instrument-only on track 0; plain note on track 1
p.rowcells(2, '... .. .. M10', '... .. .. N20')         # macro-only rows revive both tracks' last notes
p.rowcells(3, '... .. .. F05', '... .. .. F06')         # speed-only rows: no retrigger
p.rowcells(4, '... .. 10', '... .. .. A04')
p.rowcells(5, '... .. .. 000', '... .. .. 000')         # '000' effect text is "none": an empty-effect row builds no step
p.rowcells(6, '... .. .. M01', None)
p.interp(1, 5, 7, 1, 0.0, 1.0, 'linear')                # interpolation start (row 5, no macro cell) and end (row 7) synthesize macros -> retrigger track 1

s = song('n40_clamp_hi_notes', group='clamp', desc='DOCUMENTS the DAW bug (commit 98630b9c): every note from MIDI 59 up plays at 245.22 Hz (period clamp 113..856); arpeggios past the table give 0 Hz. In the ratio stream the pitches are equal temperament.',
         tracks=2, seconds=4, pitch_sensitive=True)
p = s.pattern(16)
for r, n in enumerate(['C-4', 'D-4', 'E-4', 'A-4', 'C-5', 'G-5', 'C-6', 'A-6', 'C-7', 'C-3']):
    p.put(r, 0, f'{n} 01')
p.rowcells(10, 'A-3 01 .. 037', 'B-3 01 .. 047')   # B-3 = 59: the first clamped note
p.rowcells(11, 'C-4 01 .. 047', 'C-5 01 .. 108')
p.rowcells(12, 'C-4 01 .. 4A8', 'E-4 01 .. 208')
p.rowcells(13, 'A#3 01', 'A-3 01')                  # 58: still exact

s = song('n41_start_defaults', group='parse', desc='initialSpeed 6 vs F command later; tempo/speed commands in a later pattern; sequence start; a row-0 Fxx',
         tracks=1, seconds=6, bpm=100, speed=4)
pa = s.pattern(4)
pa.put(0, 0, 'C-2 01 .. F05')
pa.put(2, 0, 'E-2 01')
pb = s.pattern(4)
pb.put(0, 0, 'G-2 01 .. F90')
pb.put(2, 0, 'C-3 01')

s = song('n42_two_instruments_global', group='voices', desc='several instruments, several tracks, global volume and macros together (a small "realistic" pattern)',
         tracks=4, seconds=7, slots=('saw', 'epiano', 'saw'), bpm=140, pitch_sensitive=True)
p = s.pattern(16)
p.rowcells(0, 'C-2 01 .. G30', 'C-3 02 .. M40', 'E-3 02', 'G-3 02')
p.rowcells(2, None, None, 'F-3 02 40', 'A-3 02 80')
p.rowcells(4, 'G-2 01 .. 4A8', 'D-3 02', '###', '###')
p.rowcells(6, 'E-2 03 .. A04', 'E-3 02 .. N30', 'G-3 02', 'A#3 02')
p.rowcells(8, 'C-2 01', 'C-3 02', 'E-3 02', 'G-3 02')
p.rowcells(10, '... .. .. H02', None, None, None)
p.rowcells(12, 'G-2 01 .. E92', None, 'F-3 02 .. 3F0', None)
p.rowcells(14, '###', '###', '###', '###')

# vibrato in the arpeggio-over-end region (still in 24..59): arpeggio on a high base
s = song('n43_arpeggio_top', group='pitch', desc='arpeggio whose upper steps leave the 36-entry PT table (A#3 + 12): 0 Hz in the DAW (arpeggioWrapsToDC); equal temperament in the ratio domain',
         tracks=1, seconds=3, pitch_sensitive=True)
p = s.pattern(8)
p.put(0, 0, 'A#3 01 .. 0CC')
p.put(1, 0, 'A#3 01 .. 037')
p.put(2, 0, 'C-1 01 .. 0FF')
p.put(3, 0, '... .. .. 000')

# ---------------------------------------------------------------------------------------------------------
# 7. Bxx / Dxx at the end of the song, loop on and off
# ---------------------------------------------------------------------------------------------------------
def two_pattern_end_song(name, desc, effect, loop):
    s = song(name, group='flow', desc=desc, tracks=1, seconds=3, loop=loop)
    pa = s.pattern(4)
    pa.put(0, 0, 'C-2 01 .. G30')
    pa.put(2, 0, 'E-2 01')
    pb = s.pattern(4)
    pb.put(0, 0, 'G-2 01')
    pb.put(1, 0, '... .. .. ' + effect)
    pb.put(2, 0, 'A-2 01')          # played when the effect on row 1 does not leave the pattern
    pb.put(3, 0, 'C-3 01')
    return s


two_pattern_end_song('n44_break_last_loop_on', 'Dxx on the LAST pattern with loop ON: the sequence wraps (restart: all notes off + global volume reset), row xx of the FIRST pattern', 'D02', True)
two_pattern_end_song('n45_break_last_loop_off', 'Dxx on the LAST pattern with loop OFF: the song ends there (pendingEnd), no row of pattern 1 follows', 'D02', False)
two_pattern_end_song('n46_jump_self_loop_on', 'Bxx to the last pattern itself with loop ON: a plain jump (no restart events), repeats forever', 'B01', True)
two_pattern_end_song('n47_jump_self_loop_off', 'Bxx to the last pattern itself with loop OFF: treated as the song end (pendingEnd = next row time)', 'B01', False)
two_pattern_end_song('n48_jump_first_loop_on', 'Bxx to sequence index 0 from the last pattern with loop ON: a jump, no all-notes-off / global reset', 'B00', True)
two_pattern_end_song('n49_jump_first_loop_off', 'Bxx to sequence index 0 from the last pattern with loop OFF: also the song end (a jump out of the last pattern never runs past it)', 'B00', False)
two_pattern_end_song('n50_jump_past_end_loop_on', 'Bxx past the end of the order list with loop ON: still stop() (no songEnd, no wrap)', 'B05', True)

# ---------------------------------------------------------------------------------------------------------
# 8. starting mid-song: the engine scans earlier rows for speed/tempo and for each track's instrument
# ---------------------------------------------------------------------------------------------------------
s = song('n51_start_order1', group='start', desc='play from sequence index 1: speed/tempo set by pattern 0 and the instruments its rows latched must carry over (applyTimingForStartPosition, primeTrackInstrumentLatches)',
         tracks=2, seconds=3, slots=('saw', 'epiano'), start_seq=1)
pa = s.pattern(4)
pa.rowcells(0, 'C-2 01 .. F90', 'C-3 02 .. F05')
pa.rowcells(2, 'E-2 01', 'E-3 02')
pb = s.pattern(4)
pb.rowcells(0, 'G-2', 'G-3')                # no instrument anywhere in this pattern: only the primed latch knows
pb.rowcells(2, '... .. .. M40', None)       # macro-only: sticky instrument from the latch, retriggers the track's last note (none yet)
pb.rowcells(3, 'A-2', 'A-3')

s = song('n52_start_row', group='start', desc='play from row 4 of the first pattern: earlier rows still count for tempo (F command at row 1) and instrument',
         tracks=1, seconds=2, slots=('saw',), start_row=4)
pa = s.pattern(8)
pa.put(0, 0, 'C-2 01')
pa.put(1, 0, '... .. .. FA0')
pa.put(4, 0, 'E-2')
pa.put(5, 0, '... .. .. M20')
pa.put(6, 0, 'G-2')


# ---------------------------------------------------------------------------------------------------------
# 9. P0a additions: the cases the first 52 songs miss (RECONCILED C16, P0a).  Songs from n53 up.
# ---------------------------------------------------------------------------------------------------------
def raw(row, note=None, inst=None, vol=None, m1=None, m2=None):
    """A raw entry dict in the DAW writer's key order; row may be any JSON value (that is the point of the odd ones)."""
    e = {'row': row}
    for key, val in (('instrument', inst), ('note', note), ('volume', vol), ('macro', m1), ('macro2', m2)):
        if val is not None:
            e[key] = val
    return e


s = song('n53_ef0_guard', group='macros', pitch_sensitive=False, tracks=2, seconds=5,
         desc='DECIDES RECONCILED R7: does EF0 (invert loop, an effect that does nothing) in column 1 or 2 of a macro-only row, or on an interpolation start/end row, stop the sticky-instrument retrigger of the track\'s last note? ANSWER (DAW, both pitch modes): YES, no retrigger; it only restates the pitch. Control rows without EF0 retrigger; E00, EF1 and 000 beside a macro for comparison')
p = s.pattern(16)
# track 0: macro-only rows with and without the guard (an instrument is sticky from row 0)
p.rowcells(0, 'C-2 01 40', None)
p.rowcells(1, '... .. .. M80', None)                              # control: macro-only retriggers
p.rowcells(2, '... .. .. EF0 M81', None)                          # guard in column 1, macro in column 2
p.rowcells(3, '... .. .. M82 EF0', None)                          # macro in column 1, guard in column 2
p.rowcells(4, 'E-2 01', None)
p.rowcells(5, '... 01 .. EF0 M83', None)                          # instrument + guard + macro
p.rowcells(6, '... .. .. EF0', None)                              # the guard alone, no macro
p.rowcells(7, '... .. .. E00 M84', None)                          # another effect that does nothing audible (filter toggle)
p.rowcells(8, '... .. .. 000 M85', None)                          # '000' is "no effect": behaves like the control
p.rowcells(9, '... .. .. EF1 M86', None)                          # EF1: the same effect, parameter 1
p.rowcells(10, '... .. .. M87', None)                             # control again
# track 1: interpolation start/end rows (the builder synthesizes a macro there; the sticky instrument makes it a retrigger)
p.rowcells(0, None, 'C-3 01 40')
p.rowcells(2, None, '... .. .. EF0')                              # guard on the start row, and on the end row (6)
p.rowcells(6, None, '... .. .. EF0')
p.interp(1, 2, 6, 1, 0.0, 1.0, 'linear')
p.rowcells(8, None, '... .. .. EF0')                              # guard on the start row only (the end row 12 retriggers)
p.interp(1, 8, 12, 2, 0.25, 0.75, 'linear')
p.rowcells(15, None, '... .. .. EF0')                             # guard on the end row only (the start row 13 retriggers)
p.interp(1, 13, 15, 3, 0.5, 0.25, 'exponential')

# every effect letter the native text grammar reaches (0-9 A B C D E F G H K L R T U X), in column 1 and in column 2;
# M N O P are macros (n28).  Flow effects (B D E6x EEx) get their own small patterns so a jump cannot swallow the rest.
s = song('n54_effect_letters', group='effects', bpm=200, speed=4, tracks=1, seconds=14, pitch_sensitive=True,
         desc='every effect letter 0-9 A B C D E F G H K L R T U X in effect column 1 (pattern 1) and column 2 (pattern 2); every E subcommand in both columns; E6x, EEx, Bxx, Dxx in both columns; both columns used on one row (col 1 wins, F beside an effect, macro beside an effect, two macros, two speeds, two tempos)')
LETTER_ROWS = [
    ('C-2', '047'), ('D-2', '108'), ('E-2', '208'), ('F-2', '3F0'), ('G-2', '4A8'), ('A-2', '5A2'), ('B-2', '6F1'),
    ('C-3', '7A4'), ('D-3', '880'), ('E-3', '910'), ('F-3', 'A04'), ('G-3', 'C30'), ('A-3', 'G30'), ('A#3', 'H04'),
    ('C-2', 'K02'), ('D-2', 'L03'), ('E-2', 'R12'), ('F-2', 'T22'), ('G-2', 'U48'), ('A-2', 'X14'),
    ('B-2', 'F04'), ('C-3', 'F90'), ('D-3', 'FC8'),
]
EXT_ROWS = [('C-2', 'E01'), ('D-2', 'E14'), ('E-2', 'E24'), ('F-2', 'E31'), ('G-2', 'E41'), ('A-2', 'E53'), ('B-2', 'E71'),
            ('C-3', 'E88'), ('D-3', 'E92'), ('E-3', 'EA4'), ('F-3', 'EB2'), ('G-3', 'EC3'), ('A-3', 'ED2'), ('A#3', 'EF3')]
for col in (1, 2):
    p = s.pattern(len(LETTER_ROWS), name=f'letters col {col}')
    for r, (note, eff) in enumerate(LETTER_ROWS):
        p.put(r, 0, f'{note} 01 60 {eff}' if col == 1 else f'{note} 01 60 .. {eff}')
for col in (1, 2):
    p = s.pattern(len(EXT_ROWS), name=f'E subcommands col {col}')
    for r, (note, eff) in enumerate(EXT_ROWS):
        p.put(r, 0, f'{note} 01 60 {eff}' if col == 1 else f'{note} 01 60 .. {eff}')
for col in (1, 2):
    p = s.pattern(5, name=f'E6x col {col}')
    pre = '' if col == 1 else '.. '
    p.put(0, 0, 'C-2 01')
    p.put(1, 0, f'E-2 01 .. {pre}E60')
    p.put(2, 0, 'G-2 01')
    p.put(3, 0, f'C-3 01 .. {pre}E61')
    p.put(4, 0, 'E-3 01')
for col in (1, 2):
    p = s.pattern(3, name=f'EEx col {col}')
    pre = '' if col == 1 else '.. '
    p.put(0, 0, 'C-2 01')
    p.put(1, 0, f'E-2 01 .. {pre}EE1')
    p.put(2, 0, 'G-2 01')
# flow: each jumping pattern is followed by a pattern that a working jump skips (a note on its row 0)
def flow(label, cells, skip=True):
    p = s.pattern(4, name=label)
    p.put(0, 0, 'C-2 01')
    for r, text in cells:
        p.put(r, 0, text)
    p.put(3, 0, 'E-2 01')           # never played when the jump leaves the pattern on row 1
    if skip:
        q = s.pattern(4, name=label + ' (skipped)')
        q.put(0, 0, 'G-3 01')
        q.put(1, 0, 'A-3 01')
    return p
def next_order():
    return len(s.patterns)        # the order index of the pattern that is about to be created
n = next_order(); flow('B col 1', [(1, f'... .. .. B{n + 2:02X}')])
n = next_order(); flow('B col 2', [(1, f'... .. .. .. B{n + 2:02X}')])
flow('D col 1', [(1, '... .. .. D02')], skip=False)
q = s.pattern(4, name='after D col 1'); q.put(0, 0, 'G-3 01'); q.put(1, 0, 'A-3 01'); q.put(2, 0, 'B-3 01'); q.put(3, 0, 'C-2 01')
flow('D col 2', [(1, '... .. .. .. D02')], skip=False)
q = s.pattern(4, name='after D col 2'); q.put(0, 0, 'G-3 01'); q.put(1, 0, 'A-3 01'); q.put(2, 0, 'B-3 01'); q.put(3, 0, 'C-2 01')
n = next_order(); flow('B col 1 and D col 2 (B wins)', [(1, f'... .. .. B{n + 2:02X} D03')])
flow('D col 1 and B col 2', [(1, '... .. .. D01 B00')], skip=False)
q = s.pattern(4, name='after D/B'); q.put(0, 0, 'G-3 01'); q.put(1, 0, 'A-3 01'); q.put(2, 0, 'B-3 01'); q.put(3, 0, 'C-2 01')
p = s.pattern(11, name='both columns on one row')
p.put(0, 0, 'C-2 01 60 4A8 A04')      # two effects: column 1 wins
p.put(1, 0, 'D-2 01 60 F90 4A8')      # tempo in column 1, vibrato in column 2: both run
p.put(2, 0, 'E-2 01 60 F06 C20')      # speed beside Cxx
p.put(3, 0, 'F-2 01 60 M80 4A8')      # macro in column 1, effect in column 2
p.put(4, 0, 'G-2 01 60 4A8 M80')      # effect in column 1, macro in column 2
p.put(5, 0, 'A-2 01 60 M80 N40')      # two macros: column 2 wins
p.put(6, 0, 'B-2 01 60 F04 F05')      # two speeds: the first wins
p.put(7, 0, 'C-3 01 60 F7D F90')      # two tempos: the first wins
p.put(8, 0, 'D-3 01 60 F05 F90')      # speed in column 1, tempo in column 2
p.put(9, 0, 'E-3 01 60 F90 F05')      # tempo in column 1, speed in column 2
p.put(10, 0, 'C-2 01 60 F04 FC8')     # back to speed 4 and 200 bpm

# instrument ids as written in cells: 3 digits (100, 130), unparseable (0A, 00, 131, abc), odd numbers (1e0, 0x10, 1.5, ' 7 ')
s = song('n55_instrument_ids', group='parse', tracks=2, seconds=6, slots={1: 'saw', 2: 'epiano', 7: 'saw', 16: 'epiano', 100: 'saw', 130: 'epiano'},
         desc='instrument ids: 1 001 1e0 " 7 " 0x10 100 130 (slots 1 7 16 100 130 are filled), 131 0A 00 1.5 -1 +2 abc and an empty string (no slot), sticky after each; macro-only and instrument-only rows with 100 131 0A 00')
p = s.pattern(16)
p.raw_entries[0] = [
    raw(0, 'C-2', '1'), raw(1, 'D-2', '001'), raw(2, 'E-2', '1e0'), raw(3, 'F-2', ' 7 '), raw(4, 'G-2', '0x10'), raw(5, 'A-2', '100'),
    raw(6, 'B-2', '130'), raw(7, 'C-3', '131'), raw(8, 'D-3', '0A'), raw(9, 'E-3', '00'), raw(10, 'F-3', '1.5'), raw(11, 'G-3', '-1'),
    raw(12, 'A-3', '+2'), raw(13, 'A#3', 'abc'), raw(14, 'C-2', ''), raw(15, 'D-2', '2'),
]
p.rowcells(0, None, 'C-3 02')
p.rowcells(1, None, '... 100 .. M40')       # macro-only with a 3-digit instrument
p.rowcells(2, None, '... 131 .. M41')       # macro-only with an instrument that has no slot
p.rowcells(3, None, '... 0A .. M42')
p.rowcells(4, None, '... 00 .. M43')
p.rowcells(5, None, '... 130')              # instrument-only: no step
p.rowcells(6, None, 'E-3')                  # sticky 130
p.rowcells(8, None, 'G-3 100')
p.rowcells(9, None, '... .. .. M44')        # macro-only, sticky 100: retriggers G-3

# patterns with rows != 64 and different track counts; the header says patternRows 64
s = song('n56_pattern_shapes', group='parse', tracks=4, seconds=6, bpm=255, speed=2, slots=('saw', 'epiano'),
         desc='patterns of 20, 48, 2, 128 and 65 rows (header patternRows 64) with 2, 4, 1, 3 and 1 tracks: a track with no entries in a pattern that has fewer tracks keeps its state; instrument latches across patterns that name no instrument')
s.default_rows = 64
p = s.pattern(20, tracks=2)
p.rowcells(0, 'C-2 01', 'C-3 02')
p.rowcells(10, 'E-2', 'E-3')
p.rowcells(19, '###', '###')
p = s.pattern(48, tracks=4)
p.rowcells(0, 'G-2', 'G-3', 'C-2 02', 'E-2 01')
p.rowcells(1, '... .. .. M10', None, '... .. .. M11', '... .. .. M12')
p.rowcells(24, None, '... .. .. N20', None, None)
p.rowcells(47, 'A-2 01', None, None, 'A-3 01')
p = s.pattern(2, tracks=1)
p.rowcells(0, '... .. .. M20')
p.rowcells(1, 'F-2')
p = s.pattern(128, tracks=3)
p.rowcells(0, 'C-2 01', 'E-2 02', 'G-2 01')
p.rowcells(50, '... .. .. M30', '... .. .. N31', '... .. .. O32')
p.rowcells(127, 'D-3 02', None, 'A#3 01')
p = s.pattern(65, tracks=1)
p.rowcells(0, 'C-3')
p.rowcells(64, 'E-3 01')

# header bpm values: above the 255 clamp, below the 32 floor, exactly 255 at speed 1, zero, a whole number written as a float
s = song('n57_bpm_hi_clamp', group='timing', tracks=1, bpm=300, speed=6, seconds=3, desc='currentSong.bpm = 300: the DAW plays it at 255 (rows carry bpm 255); a tempo command on row 4 (F9A = 154) still applies')
p = s.pattern(8)
p.put(0, 0, 'C-2 01')
p.put(4, 0, 'E-2 01 .. F9A')
p.put(6, 0, 'G-2 01')
s = song('n58_bpm_floor', group='timing', tracks=1, bpm=32, speed=2, seconds=4, desc='currentSong.bpm = 32 exactly (the floor), F20 and F21, speed 2')
p = s.pattern(8)
p.put(0, 0, 'C-2 01')
p.put(2, 0, 'E-2 01 .. F21')
p.put(4, 0, 'G-2 01 .. F20')
p.put(6, 0, 'C-3 01 .. F03')
s = song('n59_bpm_255_speed1', group='timing', tracks=1, bpm=255, speed=1, seconds=2,
         desc='currentSong.bpm = 255 exactly at speed 1 (row 9.8 ms, one tick per row): tick effects get no ticks beyond 0')
p = s.pattern(32)
for r, n in enumerate(['C-2', 'D-2', 'E-2', 'F-2', 'G-2', 'A-2', 'B-2', 'C-3']):
    p.put(r * 2, 0, f'{n} 01 .. 4A8')
p.put(17, 0, '... .. .. 108')
p.put(20, 0, 'E-3 01 .. EC1')
p.put(22, 0, 'F-3 01 .. ED1')
p.put(24, 0, 'G-3 01 .. E92')
s = song('n60_bpm_zero', group='timing', tracks=1, bpm=0, speed=4, seconds=3, desc='currentSong.bpm = 0: the DAW plays it at the 32 floor (rows carry bpm 32), not at a default tempo')
p = s.pattern(8)
p.put(0, 0, 'C-2 01')
p.put(4, 0, 'E-2 01')

# Dxx beyond the length of the pattern it lands in
def break_song(name, loop, desc):
    sg = song(name, group='flow', tracks=1, seconds=6, loop=loop, desc=desc)
    pa = sg.pattern(8)
    pa.put(0, 0, 'C-2 01')
    pa.put(2, 0, 'E-2 01 .. D20')       # row 20 (decimal) of a 5-row pattern
    pa.put(3, 0, 'G-2 01')
    pb = sg.pattern(5)
    pb.put(0, 0, 'F-2 01')              # skipped
    pb.put(4, 0, 'A-2 01 .. D63')       # row 63 of an 8-row pattern
    pc = sg.pattern(8)
    pc.put(0, 0, 'B-2 01')              # skipped
    pc.put(7, 0, 'C-3 01 .. D99')       # row 99 of a 3-row pattern
    pd = sg.pattern(3)
    pd.put(0, 0, 'D-3 01')              # skipped
    pd.put(2, 0, 'E-3 01 .. D50')       # the last pattern: row 50 of the first pattern when it loops, the end otherwise
    return sg
break_song('n61_break_beyond_len', False, 'Dxx whose row is beyond the length of the next pattern: it lands on that pattern\'s LAST row (D20 into 5 rows, D63 into 8, D99 into 3); D50 on the last pattern with loop OFF ends the song')
break_song('n62_break_beyond_len_loop', True, 'the same song with loop ON: D50 on the last pattern wraps to the LAST row (7) of the first pattern, which has 8 rows, and the cycle repeats until the window ends')

# a sequence that repeats a pattern, with state that survives the revisit
s = song('n63_sequence_repeat_state', group='flow', tracks=2, seconds=9, pitch_sensitive=True, slots=('saw', 'epiano'),
         desc='sequence [A, B, A, A, B]: tone portamento target, vibrato, E6x counter, macro-only retrigger and the engine instrument latch across revisits of the same pattern')
pa = s.pattern(8)
pa.rowcells(0, 'C-2 01 40', 'C-3 02')
pa.rowcells(1, '... .. .. M80', '... .. .. 4A8')
pa.rowcells(2, 'G-2 .. .. 3F0', None)
pa.rowcells(4, '... .. .. 300', '... .. .. 000')
pa.rowcells(5, 'E-2 .. .. E60', None)
pa.rowcells(6, 'F-2 .. .. E61', 'E-3')
pb = s.pattern(4)
pb.rowcells(0, 'A-2 01', None)
pb.rowcells(2, '... .. .. M40', '... .. .. N10')
pb.rowcells(3, '... .. .. 3F0', None)
s.sequence = [0, 1, 0, 0, 1]

# cell grammar: note spellings (the note column is free text), volume spellings, the row key itself
s = song('n64_cell_notes', group='parse', tracks=1, seconds=7, bpm=255, speed=3, pitch_sensitive=True,
         desc='note column spellings: C--1 (MIDI 0), B-9 (131, unclamped), C-9, C#-1, E#2, C2 and c2 (no dash), lowercase, padded, flats (no note), ---, ===, ###, " ### ", C-22, C-, H-3: one per row, instrument 01 each')
p = s.pattern(32)
NOTE_SPELLINGS = ['C--1', 'B-9', 'c--1', 'C#-1', 'C-9', 'E#2', 'B#2', 'C2', 'c2', 'a#1', ' C-2 ', 'G--1', 'F#-1', 'Db2', 'Bb1', 'C-22', 'C-', 'H-3',
                  '---', '===', '###', ' ### ', '#', '##', '^^^', 'OFF', 'x-2', '', 'C-0', 'C-1', 'A#3', 'D-2']
p.raw_entries[0] = [raw(r, n, '01') for r, n in enumerate(NOTE_SPELLINGS)]

s = song('n65_cell_volumes', group='parse', tracks=2, seconds=8, bpm=255, speed=3,
         desc='volume column spellings on notes (track 0) and on volume-only rows over a held note (track 1): 4. .8 FF 1FF 0x10 " 40 " +7 -5 zz "" 100 0F f 7 .. -- 7f ff0 0x 00')
p = s.pattern(24)
VOLUME_SPELLINGS = ['4.', '.8', 'FF', '1FF', '0x10', ' 40 ', '+7', '-5', 'zz', '', '100', '0F', 'f', '7', '..', '--', '7f', 'ff0', '0x', '00', '80', 'c0', 'A', '40']
p.raw_entries[0] = [raw(r, ['C-2', 'D-2', 'E-2', 'G-2'][r % 4], '01', v) for r, v in enumerate(VOLUME_SPELLINGS)]
p.raw_entries[1] = [raw(0, 'C-3', '01', '40')] + [raw(r, None, None, v) for r, v in enumerate(VOLUME_SPELLINGS) if r > 0]

s = song('n66_entry_row_oddities', group='parse', tracks=1, seconds=3,
         desc='entries whose row is not a plain integer: -1, 1.5, "3" (a string), null, 2.0 and 100.0 (whole floats), a missing row key, and a normal row 4 twice; the DAW plays the integers it can match')
p = s.pattern(8)
p.raw_entries[0] = [
    raw(-1, 'C-2', '01'), raw(1.5, 'D-2', '01'), raw('3', 'E-2', '01'), raw(None, 'F-2', '01'), raw(2.0, 'G-2', '01'), raw(100.0, 'A-2', '01'),
    {'note': 'B-2', 'instrument': '01'},      # no row key at all
    raw(4, 'C-3', '01'), raw(4, 'E-3', '01'),
]
p.raw_entries[0][3]['row'] = None             # JSON null (raw() drops None values for the other keys)

s = song('n67_number_forms', group='parse', tracks=2, seconds=4, bpm=140.0, speed=6, slots=('saw', 'epiano', 'saw', 'epiano', 'saw', 'epiano'),
         desc='JSON number forms: bpm 140.0, stepSize 2.0, currentInstrumentPage 0.0, slot volumes 1 (int), 1.0 (float), 0.5, 2 (int), 0 and 2.0, interpolation values 0 and 1 as ints and 0.0 and 1.0 as floats (Number(1) != Number(1.0) in serde_json)')
s.extra_data = {'stepSize': 2.0, 'currentInstrumentPage': 0.0}
s.slot_volumes = {1: 1, 2: 1.0, 3: 0.5, 4: 2, 5: 0, 6: 2.0}
p = s.pattern(16)
p.rowcells(0, 'C-2 01 40 .. M10', 'C-3 02')
p.rowcells(4, '... .. .. M20', '... .. .. N20')
p.rowcells(8, '... .. .. M30', '... .. .. N30')
p.interp(0, 0, 4, 0, 0, 1, 'linear')            # ints
p.interp(1, 4, 8, 1, 0.0, 1.0, 'linear')        # whole floats
p.interp(0, 8, 12, 2, 0.25, 0.5, 'exponential')

s = song('n68_ef0_guard_ghost', group='macros', pitch_sensitive=True, tracks=2, seconds=4,
         desc='R7 on tracks that never played a note: an unguarded macro-only row revives the fresh effect state\'s MIDI 60 at velocity 127 (the ghost note of n30: 245.22 Hz pre-fix, 261.63 Hz fixed); with EF0 in either column, and on an interpolation start/end row, nothing sounds')
p = s.pattern(16)
p.rowcells(1, '... 01 .. EF0 M80', None)                          # guard on a track that never played: no ghost note
p.rowcells(3, '... 01 .. M80', None)                              # control: the ghost note C-4
p.rowcells(5, 'G-2 01 60', None)
p.rowcells(6, '... .. .. EF0 M90', None)                          # guard after a real note
p.rowcells(7, '... .. .. M91 EF0', None)                          # guard in column 2
p.rowcells(8, None, '... 01 .. EF0')                              # track 1 (never played): interpolation start row guarded, end row 12 not (ghost note)
p.interp(1, 8, 12, 1, 0.0, 1.0, 'linear')
p.rowcells(15, None, '... 01 .. EF0')                             # a second range 13..15: start row not guarded (ghost note), end row guarded
p.interp(1, 13, 15, 2, 0.5, 1.0, 'linear')


# ---------------------------------------------------------------------------------------------------------
# 10. Fix round after the review of P0a: what the first 68 songs still did not pin (waveforms, 9xx memory, the Rxy table,
#     the loader's normalisation).  Songs from n69 up.
# ---------------------------------------------------------------------------------------------------------
BLOCK_FIRST = ['C-2', 'D-2', 'E-2', 'F-2', 'G-2', 'A-2', 'B-2', 'C-3']
BLOCK_SECOND = ['E-2', 'F-2', 'G-2', 'A-2', 'B-2', 'C-3', 'D-3', 'E-3']
s = song('n69_vibrato_tremolo_waves', group='effects', bpm=200, speed=4, tracks=2, seconds=4, pitch_sensitive=True,
         desc='E4y (track 0) and E7y (track 1) waveform select for y = 0..7 (0 sine, 1 ramp, 2 and 3 square, bit 2 = do not restart on a new note: 4..7 repeat 0..3 but keep the phase over a new note); '
              'per y a block of 6 rows: the note with E4y/E7y, three rows of 4A8 (vibrato) or 7A3 (tremolo), then a NEW NOTE with UAF (fine vibrato, same wave) or 7A3, then one more row of the effect')
p = s.pattern(48)
for y in range(8):
    r = 6 * y
    n1, n2 = BLOCK_FIRST[y], BLOCK_SECOND[y]
    for t, (sel, eff, eff2) in enumerate((('E4', '4A8', 'UAF'), ('E7', '7A3', '7A3'))):
        p.put(r, t, f'{n1} 01 80 {sel}{y:X}')
        for k in (1, 2, 3):
            p.put(r + k, t, f'... .. .. {eff}')
        p.put(r + 4, t, f'{n2} 01 80 {eff2}')
        p.put(r + 5, t, f'... .. .. {eff2}')

s = song('n70_sample_offset_memory', group='effects', bpm=125, speed=6, tracks=2, seconds=4,
         desc='9xx sample offset memory: 910 then 900 on a note reuses 0x10; a note-less 920 only updates the memory; 9FF, 901; a note row without 9xx gets no offset and keeps the memory; '
              'the same in effect column 2; track 1 has its own memory (a fresh track\'s 900 is offset 0)')
p = s.pattern(16)
p.rowcells(0, 'C-2 01 .. 910', 'C-3 01 .. 900')       # track 1: a fresh track's 900 = offset 0
p.rowcells(1, 'D-2 01 .. 900', None)                  # 0x10 from memory
p.rowcells(2, '... .. .. 920', 'D-3 01 .. 930')       # track 0: memory only, no note; track 1: 0x30
p.rowcells(3, 'E-2 01 .. 900', '... .. .. 900')       # 0x20; track 1: memory only (0x30)
p.rowcells(4, 'F-2 01 .. 9FF', 'E-3 01 .. 900')       # 0xFF; track 1: 0x30
p.rowcells(5, 'G-2 01 .. 900', None)                  # 0xFF
p.rowcells(6, 'A-2 01 .. 901', 'F-3 01 .. 9A5')       # 0x01; 0xA5
p.rowcells(7, 'B-2 01 .. 900', '... .. .. 900')       # 0x01; memory only
p.rowcells(8, 'C-3 01', 'G-3 01')                     # no 9xx: no offset (and the memory stays)
p.rowcells(9, 'D-3 01 .. 900', 'A-3 01 .. 900')       # the memory again: 0x01 / 0xA5
p.rowcells(10, 'E-3 01 .. .. 940', None)              # effect column 2
p.rowcells(11, 'F-3 01 .. .. 900', None)              # column 2 memory 0x40
p.rowcells(12, 'G-3 01 .. 910', None)                 # column 1 and 2 share ONE memory: 0x10
p.rowcells(13, 'A-3 01 .. .. 900', None)              # 0x10

s = song('n71_retrig_table', group='effects', bpm=125, speed=8, tracks=1, seconds=5,
         desc='Rxy retrigger volume table for every x = 0..F at interval 2 (x = 0 has no change on a fresh track; 1..5 subtract 1 2 4 8 16 /64, 6 = x11/16, 7 = x0.5, 8 none, 9..D add, E = x1.5, F = x2; '
              'start volumes chosen so nothing clamps), then the memory (R00 repeats both nibbles, Rx0 keeps the interval, R0y keeps x), clamping at 1 and at 0, and E9x leaving the Rxy memory alone')
p = s.pattern(24)
RTNOTES = ['C-2', 'D-2', 'E-2', 'F-2', 'G-2', 'A-2', 'B-2', 'C-3']
for x in range(16):
    p.put(x, 0, f'{RTNOTES[x % 8]} 01 {"FF" if x <= 8 else "10"} R{x:X}2')
p.put(16, 0, 'C-2 01 FF R53')       # interval 3, x = 5
p.put(17, 0, 'D-2 01 FF R00')       # both nibbles from memory
p.put(18, 0, 'E-2 01 FF R40')       # interval from memory (3), new x = 4
p.put(19, 0, 'F-2 01 FF R02')       # x from memory (4), new interval 2
p.put(20, 0, 'G-2 01 30 RF1')       # every tick, x2: reaches 1.0 and clamps
p.put(21, 0, 'A-2 01 08 R51')       # every tick, -16/64: reaches 0 and clamps
p.put(22, 0, 'A#3 01 FF E93')       # E9x: no volume change, no memory
p.put(23, 0, 'G-2 01 FF R00')       # memory is still R51


def norm_song(name, desc, mutate, *, bpm=125, speed=6, rows=4, seconds=3, notes=(('C-2', 0), ('E-2', 2)), tracks=1):
    sg = song(name, group='normalise', bpm=bpm, speed=speed, tracks=tracks, seconds=seconds, desc=desc)
    pt = sg.pattern(rows)
    for note, row in notes:
        pt.put(row, 0, f'{note} 01')
    sg.mutators.append(mutate)
    return sg


def mut_header(f):
    d = f['data']
    d['initialSpeed'] = 99                              # -> 31
    d['currentSong'] = {'author': 'daw-harness'}         # no title (-> 'Untitled song') and no bpm (-> 120)
    for k in ('stepSize', 'currentInstrumentPage', 'activeInstrumentId', 'linearFrequency', 'patternRows'):
        del d[k]                                         # -> 1, 0, null (absent), true, 64
    d['currentPatternId'] = 'no-such-pattern'            # -> the first sequence entry


norm_song('n72_norm_header', 'load-time defaults of the header: initialSpeed 99 plays at 31 (clamp 1..31); currentSong without title and bpm (Untitled song, 120); '
          'no stepSize, currentInstrumentPage, activeInstrumentId, linearFrequency, patternRows; currentPatternId naming no pattern', mut_header,
          bpm=125, rows=4, seconds=4)


def mut_speed_zero(f):
    f['data']['initialSpeed'] = 0                        # finite, so clamped up to 1 (not the default 6)


norm_song('n73_norm_speed_floor', 'initialSpeed 0 is a finite number: clamped to 1, NOT replaced by the default 6 (255 bpm: 9.8 ms rows)', mut_speed_zero,
          bpm=255, rows=4, seconds=2, notes=(('C-2', 0), ('E-2', 1)))


def mut_speed_string(f):
    f['data']['initialSpeed'] = '8'                      # Number.isFinite('8') is false: the default 6 wins


norm_song('n74_norm_speed_string', 'initialSpeed "8" as a JSON string: not a finite number (no coercion), so the default speed 6 plays', mut_speed_string,
          bpm=125, rows=4, seconds=2, notes=(('C-2', 0), ('E-2', 2)))

s = song('n75_norm_pattern_rows', group='normalise', bpm=255, speed=1, tracks=1, seconds=6,
         desc='pattern rows after the DAW\'s clampPatternRows (round, 1..256, default 64): 300 -> 256 (a note on row 255 plays, rows 260 and 299 are kept but never play), '
              '0 -> 1, 2.6 -> 3, "12" (a string) -> 64, null -> the header patternRows (8), missing -> 8, -5 -> 1')
P = [s.pattern(8, name=f'rows {label}') for label in ('300', '0', '2.6', '"12"', 'null', 'missing', '-5')]
P[0].put(255, 0, 'C-2 01')
P[0].put(260, 0, 'D-2 01')
P[0].put(299, 0, 'E-2 01')
P[1].put(0, 0, 'F-2 01')
P[2].put(2, 0, 'G-2 01')
P[3].put(63, 0, 'A-2 01')
P[3].put(70, 0, 'B-2 01')
P[4].put(7, 0, 'C-3 01')
P[5].put(7, 0, 'D-3 01')
P[6].put(0, 0, 'E-3 01')
s.default_rows = 8


def mut_rows(f):
    pats = f['data']['patterns']
    pats[0]['rows'] = 300
    pats[1]['rows'] = 0
    pats[2]['rows'] = 2.6
    pats[3]['rows'] = '12'
    pats[4]['rows'] = None
    del pats[5]['rows']
    pats[6]['rows'] = -5


s.mutators.append(mut_rows)

s = song('n76_norm_slots', group='normalise', bpm=200, speed=3, tracks=2, seconds=4, slots=('saw', 'epiano', 'saw', 'saw', 'epiano'),
         desc='load-time normalisation of the slot list and the tracks: 135 slots (131..135 are dropped with their patch), slot 2 = null (a default slot), slot 3 without its own "slot" key, '
              'slot 4 naming a patch that is not in songPatches (silent), slot 5 numbered 3 (a duplicate slot number), a track without the "interpolations" key (stays without)')
p = s.pattern(8)
p.rowcells(0, 'C-2 01', 'C-3 01')
p.rowcells(1, 'D-2 02', None)
p.rowcells(2, 'E-2 03', 'E-3 03')
p.rowcells(3, 'F-2 04', None)
p.rowcells(4, 'G-2 05', 'G-3 05')
p.rowcells(5, 'A-2 06', None)


def mut_slots(f):
    d = f['data']
    slots = d['instrumentSlots']
    slots[1] = None                                       # a null element: the DAW puts a default slot there
    del slots[2]['slot']                                  # no own number: index + 1
    slots[3]['patchId'] = 'patch-that-is-not-in-songPatches'
    slots[4]['slot'] = 3                                  # a duplicate slot number (the element's own number wins in the DAW)
    pid = slots[0]['patchId']
    for n in range(131, 136):                             # beyond 130: truncated
        slots.append({'slot': n, 'bankName': 'Song', 'patchId': 'patch-beyond-130', 'patchName': 'beyond', 'instrumentName': 'beyond',
                      'source': 'song', 'instrumentType': 'synth', 'instrumentFormat': 'native'})
    extra = json.loads(json.dumps(d['songPatches'][pid]))
    extra['metadata']['id'] = 'patch-beyond-130'
    d['songPatches']['patch-beyond-130'] = extra
    del d['patterns'][0]['tracks'][0]['interpolations']   # a v1-shaped track


s.mutators.append(mut_slots)


# ---------------------------------------------------------------------------------------------------------
OVER_CAP_BYTES = 129 * 1024 * 1024   # uncompressed song.json of zip_over_cap.cmod: 1 MiB over the 128 MiB cap (RECONCILED C14)


def xm_header_bytes():
    """A well-formed, empty FastTracker 2 module header (magic 'Extended Module: ' at 0): no pattern, no instrument, one order entry."""
    head = b'Extended Module: ' + b'fixture'.ljust(20, b'\0') + b'\x1a' + b'daw-harness'.ljust(20, b'\0') + struct.pack('<H', 0x0104)
    body = struct.pack('<IHHHHHHHH', 276, 1, 0, 8, 0, 0, 1, 6, 125) + bytes(256)
    return head + body


def mod_header_bytes():
    """A ProTracker module with no sample and no pattern data: 'M.K.' at offset 1080."""
    title = b'fixture'.ljust(20, b'\0')
    samples = (b'\0' * 22 + struct.pack('>HBBHH', 0, 0, 0, 0, 1)) * 31
    return title + samples + bytes([1, 127]) + bytes(128) + b'M.K.'


def downgrade(file, version):
    """Older file shapes of the same song (v1..v4): the DAW must load them to the same song (same event stream)."""
    f = json.loads(json.dumps(file))
    f['version'] = version
    d = f['data']
    if version <= 4:
        for k in ('moduleFormat', 'initialSpeed', 'linearFrequency'):
            d.pop(k, None)
    if version <= 3:
        for p in d['patterns']:
            p.pop('rows', None)
        d['instrumentSlots'] = d['instrumentSlots'][:25]
        for sl in d['instrumentSlots']:
            sl.pop('instrumentType', None)
            sl.pop('instrumentFormat', None)
    return f


def write_versions_and_negatives(out, base):
    vdir = os.path.join(out, 'versions')
    ndir = os.path.join(out, 'negative')
    os.makedirs(vdir, exist_ok=True)
    os.makedirs(ndir, exist_ok=True)
    good = base.to_file()
    for v in (1, 2, 3, 4):
        cmodzip.write_python_zip(os.path.join(vdir, f'n04_cxx.v{v}.cmod'), json.dumps(downgrade(good, v), indent=2, ensure_ascii=False))
    # a version written as 5.0: JavaScript cannot tell it from 5 (Number.isInteger(5.0)), so the DAW loads it; serde_json keeps the float
    v50 = json.loads(json.dumps(good)); v50['version'] = 5.0
    cmodzip.write_python_zip(os.path.join(vdir, 'n04_cxx.v5_float_version.cmod'), json.dumps(v50, indent=2, ensure_ascii=False))
    # the first versions of the DAW wrote plain JSON, not a ZIP
    cmodzip.write_plain_json(os.path.join(vdir, 'n04_cxx.v1.plain_json.cmod'), json.dumps(downgrade(good, 1), indent=2, ensure_ascii=False))
    # --- unknown keys at every level: the DAW keeps some and drops others (check_daw_load.sh prints which)
    uk = json.loads(json.dumps(good))
    d = uk['data']
    d['x_studio'] = {'note': 'a data-level key'}
    d['instrumentSlots'][0]['x_slot'] = 'a slot-level key'
    d['patterns'][0]['x_pattern'] = {'a': 1}
    d['patterns'][0]['tracks'][0]['x_track'] = [1, 2]
    d['patterns'][0]['tracks'][0]['entries'][0]['x_entry'] = True
    pid = d['instrumentSlots'][0]['patchId']
    d['songPatches'][pid]['x_patch'] = 'a patch-level key'
    d['songPatches'][pid]['metadata']['x_meta'] = 'a metadata key'
    d['songPatches'][pid]['synthState']['x_state'] = 'a synthState key'
    orphan = json.loads(json.dumps(d['songPatches'][pid]))
    orphan['metadata']['id'] = 'orphan-patch-not-in-any-slot'
    d['songPatches']['orphan-patch-not-in-any-slot'] = orphan
    cmodzip.write_python_zip(os.path.join(out, 'unknown_keys.cmod'), json.dumps(uk, indent=2, ensure_ascii=False))
    # --- songs of other formats / broken files (our readers must REFUSE or fail clearly; the DAW's behaviour is recorded)
    xm = json.loads(json.dumps(good)); xm['data']['moduleFormat'] = 'xm'
    cmodzip.write_python_zip(os.path.join(ndir, 'format_xm.cmod'), json.dumps(xm, indent=2))
    pt = json.loads(json.dumps(good)); pt['data']['moduleFormat'] = 'protracker'
    cmodzip.write_python_zip(os.path.join(ndir, 'format_protracker.cmod'), json.dumps(pt, indent=2))
    for fmt in ('s3m', 'ahx', 'sid', 'a2m'):
        o = json.loads(json.dumps(good)); o['data']['moduleFormat'] = fmt
        cmodzip.write_python_zip(os.path.join(ndir, f'format_{fmt}.cmod'), json.dumps(o, indent=2))
    sam = json.loads(json.dumps(good))
    sl = sam['data']['instrumentSlots'][0]
    sl['instrumentType'] = 'sampler'
    cmodzip.write_python_zip(os.path.join(ndir, 'sampler_slot.cmod'), json.dumps(sam, indent=2))
    v6 = json.loads(json.dumps(good)); v6['version'] = 6
    cmodzip.write_python_zip(os.path.join(ndir, 'version_6.cmod'), json.dumps(v6, indent=2))
    v0 = json.loads(json.dumps(good)); v0['version'] = 0
    cmodzip.write_python_zip(os.path.join(ndir, 'version_0.cmod'), json.dumps(v0, indent=2))
    vs = json.loads(json.dumps(good)); vs['version'] = '5'
    cmodzip.write_python_zip(os.path.join(ndir, 'version_string.cmod'), json.dumps(vs, indent=2))
    nd = {'version': 5}
    cmodzip.write_python_zip(os.path.join(ndir, 'no_data.cmod'), json.dumps(nd))
    cmodzip.write_python_zip(os.path.join(ndir, 'empty_data.cmod'), json.dumps({'version': 5, 'data': {}}))
    # a UTF-8 byte order mark inside the ZIP entry: JSZip hands the DAW the text with the BOM and JSON.parse throws (a BOM before PLAIN
    # json is fine: TextDecoder strips it, see containers/bom_plain_json)
    cmodzip.write_minimal_zip(os.path.join(ndir, 'bom_json_zip.cmod'), json.dumps(good, indent=2), method=8, bom=True)
    cmodzip.write_python_zip(os.path.join(ndir, 'not_json.cmod'), 'this is not json')
    with open(os.path.join(ndir, 'empty_zip.cmod'), 'wb') as f:
        import zipfile
        zipfile.ZipFile(f, 'w').close()
    full = cmodzip.minimal_zip_bytes(json.dumps(good, indent=2))
    with open(os.path.join(ndir, 'truncated_zip.cmod'), 'wb') as f:
        f.write(full[: len(full) // 2])
    cmodzip.write_plain_json(os.path.join(ndir, 'empty_file.cmod'), '')
    no_pat = json.loads(json.dumps(good)); no_pat['data']['patterns'] = []
    cmodzip.write_python_zip(os.path.join(ndir, 'no_patterns.cmod'), json.dumps(no_pat, indent=2))
    seq_bad = json.loads(json.dumps(good)); seq_bad['data']['sequence'] = ['no-such-pattern']
    cmodzip.write_python_zip(os.path.join(ndir, 'sequence_unknown_ids.cmod'), json.dumps(seq_bad, indent=2))
    seq_nonarray = json.loads(json.dumps(good)); seq_nonarray['data']['sequence'] = 'abc'
    cmodzip.write_python_zip(os.path.join(ndir, 'sequence_not_array.cmod'), json.dumps(seq_nonarray, indent=2))
    # versions no reader may take (the DAW ignores each of them SILENTLY: loadSongFile returns without a word)
    for fname, ver in (('version_99.cmod', 99), ('version_negative.cmod', -1), ('version_fraction.cmod', 4.5), ('version_null.cmod', None)):
        o = json.loads(json.dumps(good)); o['version'] = ver
        cmodzip.write_python_zip(os.path.join(ndir, fname), json.dumps(o, indent=2))
    # container defects CORE 2.3 / C14 refuse (a reader must say so; none of them may be read as a song)
    song_text = json.dumps(good, indent=2)
    cmodzip.write_minimal_zip(os.path.join(ndir, 'zip_bad_crc.cmod'), song_text, method=8, crc_xor=1)
    cmodzip.write_minimal_zip(os.path.join(ndir, 'zip_encrypted.cmod'), song_text, method=8, encrypted=True)
    cmodzip.write_minimal_zip(os.path.join(ndir, 'zip_zip64.cmod'), song_text, method=8, zip64=True)
    cmodzip.write_minimal_zip(os.path.join(ndir, 'zip_unknown_method.cmod'), song_text, method=8, method_field=12)
    # a valid song padded with JSON whitespace past the 128 MiB cap (about 130 KB deflated): a reader without the cap loads it, one with the cap must refuse
    cmodzip.write_minimal_zip(os.path.join(ndir, 'zip_over_cap.cmod'), song_text, method=8, pad_to=OVER_CAP_BYTES)
    # something that is neither a ZIP nor JSON text: real XM and MOD headers (an XM with no pattern and no instrument, a MOD with no sample and no pattern data)
    with open(os.path.join(ndir, 'payload_xm.cmod'), 'wb') as f:
        f.write(xm_header_bytes())
    with open(os.path.join(ndir, 'payload_mod.cmod'), 'wb') as f:
        f.write(mod_header_bytes())
    # ZIPs the DAW accepts although the entry is odd (they live in containers/: the reader must take them too)
    cdir = os.path.join(out, 'containers')
    cmodzip.write_minimal_zip(os.path.join(cdir, 'zip_without_json_name.cmod'), json.dumps(good, indent=2), name='song.txt')
    cmodzip.write_minimal_zip(os.path.join(cdir, 'zip_other_json_first.cmod'), json.dumps(good, indent=2), name='a.json',
                              extra_entries=[('song.json', json.dumps({'version': 5, 'data': {}}).encode())])
    write_negative_policy(ndir)


# What OUR reader must do with each negative file (the DAW's own verdict is merged in by the harness, see ../README.md).
#   refuse     : always an error with a clear message (CORE 2.2 / 2.5), whatever the DAW does
#   follow-daw : accept exactly when the DAW loads it (its verdict is in "daw")
#   either     : the DAW refuses it; our reader may refuse or be lenient, but our writer must never produce it
NEGATIVE = {
    'format_xm.cmod': ('refuse', "moduleFormat 'xm': the DAW loads a native-structured file tagged xm as an XM song; we play native synth songs only"),
    'format_protracker.cmod': ('refuse', "moduleFormat 'protracker'"),
    'format_s3m.cmod': ('refuse', "moduleFormat 's3m'"),
    'format_ahx.cmod': ('refuse', "moduleFormat 'ahx'"),
    'format_sid.cmod': ('refuse', "moduleFormat 'sid'"),
    'format_a2m.cmod': ('refuse', "moduleFormat 'a2m'"),
    'sampler_slot.cmod': ('refuse', "slot 1 has instrumentType 'sampler': only synth instruments play here"),
    'version_0.cmod': ('refuse', 'version 0: the DAW ignores the file silently, we say so'),
    'version_6.cmod': ('refuse', 'version 6 is newer than this reader: the DAW ignores the file silently, we say so'),
    'version_string.cmod': ('refuse', "version \"5\" as a string: the DAW ignores the file silently"),
    'no_data.cmod': ('refuse', 'no data object'),
    'empty_data.cmod': ('follow-daw', 'data is an empty object: whatever the DAW makes of it'),
    'not_json.cmod': ('refuse', 'a ZIP whose entry is not JSON'),
    'empty_file.cmod': ('refuse', 'zero bytes'),
    'empty_zip.cmod': ('refuse', 'a ZIP with no entry'),
    'truncated_zip.cmod': ('refuse', 'a ZIP cut in half: no end of central directory'),
    'no_patterns.cmod': ('follow-daw', 'patterns: []'),
    'sequence_unknown_ids.cmod': ('follow-daw', 'sequence names a pattern id that does not exist'),
    'sequence_not_array.cmod': ('refuse', 'data.sequence is a string: the DAW throws'),
    'version_99.cmod': ('refuse', 'version 99, newer than any this reader knows: the DAW ignores the file silently'),
    'version_negative.cmod': ('refuse', 'version -1'),
    'version_fraction.cmod': ('refuse', 'version 4.5, not an integer'),
    'version_null.cmod': ('refuse', 'version null'),
    'zip_bad_crc.cmod': ('refuse', 'the entry\'s CRC-32 does not match its data (one bit flipped in the local and the central header): CORE 2.3 verifies it (the DAW\'s JSZip does not, so it loads the song)'),
    'zip_encrypted.cmod': ('refuse', 'general purpose flag bit 0 (encrypted entry)'),
    'zip_zip64.cmod': ('refuse', 'zip64: 0xFFFFFFFF sizes with a zip64 extra field (CORE 2.3 refuses; the DAW\'s JSZip reads it)'),
    'zip_unknown_method.cmod': ('refuse', 'compression method 12 (bzip2): only STORED (0) and DEFLATE (8) are read'),
    'zip_over_cap.cmod': ('refuse', 'a valid song padded with whitespace to 129 MiB uncompressed: over the 128 MiB cap (RECONCILED C14). A reader with no cap would load it, so the message must name the cap'),
    'payload_xm.cmod': ('refuse', 'not a ZIP and not JSON: an XM module (magic "Extended Module: "); the message is "neither a ZIP archive nor JSON text". The DAW sniffs module magic and imports the file as an XM song, which we do not do here'),
    'payload_mod.cmod': ('refuse', 'not a ZIP and not JSON: a ProTracker module ("M.K." at offset 1080); the DAW imports it as a MOD song, we refuse'),
    'bom_json_zip.cmod': ('either', 'UTF-8 BOM inside the ZIP entry: the DAW cannot parse it (CORE 2.3 strips a BOM, which is more lenient)'),
}


def write_negative_policy(ndir):
    files = sorted(f for f in os.listdir(ndir) if f.endswith('.cmod'))
    missing = [f for f in files if f not in NEGATIVE]
    extra = [f for f in NEGATIVE if f not in files]
    assert not missing and not extra, ('negative policy out of step with the files', missing, extra)
    doc = {
        'note': "negative/*.cmod: files our reader must refuse or treat like the DAW. 'rust' is OUR policy (refuse | follow-daw | either), "
                "'why' says what is wrong with the file, 'daw' (merged in by the harness's check_negative.sh) is what the DAW's loader did.",
        'files': {f: {'rust': NEGATIVE[f][0], 'why': NEGATIVE[f][1]} for f in files},
    }
    with open(os.path.join(ndir, 'expected.json'), 'w', encoding='utf-8', newline='\n') as f:
        json.dump(doc, f, indent=1)
        f.write('\n')


def clean(out):
    """Remove what an earlier run of this script wrote (and only that), so a renamed or dropped song leaves nothing behind."""
    import re
    import shutil
    for sub in ('containers', 'versions', 'negative'):
        shutil.rmtree(os.path.join(out, sub), ignore_errors=True)
    for f in os.listdir(out) if os.path.isdir(out) else []:
        if re.fullmatch(r'n\d\d_[a-z0-9_]+\.cmod|unknown_keys\.cmod|index\.json', f):
            os.remove(os.path.join(out, f))


def main(out):
    clean(out)
    os.makedirs(out, exist_ok=True)
    os.makedirs(os.path.join(out, 'containers'), exist_ok=True)
    index = []
    for sg in SONGS:
        text = sg.json_text()
        cmodzip.write_python_zip(os.path.join(out, sg.name + '.cmod'), text)
        index.append({
            'name': sg.name, 'file': sg.name + '.cmod', 'group': sg.group, 'desc': sg.desc,
            'seconds': sg.seconds, 'loop': sg.loop, 'startSequence': sg.start_seq, 'startRow': sg.start_row,
            'pitchSensitive': sg.pitch_sensitive, 'bpm': sg.bpm, 'initialSpeed': sg.speed,
            'tracks': sg.ntracks, 'patterns': [(p.name, p.rows) for p in sg.patterns],
        })
    # container variants of one song (same JSON text): the loader check reads all of them
    base = next(s for s in SONGS if s.name == 'n04_cxx')
    text = base.json_text()
    cmodzip.write_plain_json(os.path.join(out, 'containers', 'plain_json.cmod'), text)
    cmodzip.write_minimal_zip(os.path.join(out, 'containers', 'minimal_deflate.cmod'), text, method=8)
    cmodzip.write_minimal_zip(os.path.join(out, 'containers', 'minimal_stored.cmod'), text, method=0)
    cmodzip.write_python_zip(os.path.join(out, 'containers', 'python_deflate9.cmod'), text, level=9)
    # compact JSON (no indentation) in a ZIP, and the same with a BOM-less CRLF text
    cmodzip.write_python_zip(os.path.join(out, 'containers', 'compact_json_zip.cmod'),
                             json.dumps(base.to_file(), separators=(',', ':'), ensure_ascii=False))
    cmodzip.write_python_zip(os.path.join(out, 'containers', 'crlf_json_zip.cmod'), text.replace('\n', '\r\n'))
    # streaming-writer shape (flag bit 3, sizes after the data) and an archive comment
    cmodzip.write_minimal_zip(os.path.join(out, 'containers', 'minimal_data_descriptor.cmod'), text, method=8, data_descriptor=True)
    cmodzip.write_minimal_zip(os.path.join(out, 'containers', 'minimal_zip_comment.cmod'), text, method=8, comment=b'written by a Rust zip writer')
    cmodzip.write_minimal_zip(os.path.join(out, 'containers', 'minimal_no_utf8_flag.cmod'), text, method=8, utf8_flag=False)
    # a ZIP whose first .json entry is NOT song.json: the DAW takes the first name ending .json
    cmodzip.write_minimal_zip(os.path.join(out, 'containers', 'minimal_extra_entry_after.cmod'), text, method=8,
                              extra_entries=[('readme.txt', b'hello')])
    # a byte order mark before plain JSON, a directory entry before song.json, non-ASCII text (a BOM inside a ZIP entry is negative/bom_json_zip)
    cmodzip.write_plain_json(os.path.join(out, 'containers', 'bom_plain_json.cmod'), '\ufeff' + text)
    cmodzip.write_minimal_zip(os.path.join(out, 'containers', 'zip_directory_entry_first.cmod'), text, method=8, leading_entries=[('docs/', b'')])
    utf8 = base.to_file()
    utf8['data']['currentSong']['title'] = 'S\u00f8gne \u2013 \u591c \u266a \U0001f3b9'
    cmodzip.write_python_zip(os.path.join(out, 'containers', 'utf8_title.cmod'), json.dumps(utf8, indent=2, ensure_ascii=False))
    write_versions_and_negatives(out, base)
    index_doc = {
        'format': 1,
        'about': 'Frozen oracle for the native (.cmod) tracker, see README.md. songs[] = run options per synthetic song '
                 '(window seconds, loop, startSequence/startRow, pitchSensitive); the DAW harness adds result, files, variants and daw.',
        'songs': index,
        'containers': sorted(os.listdir(os.path.join(out, 'containers'))),
    }
    with open(os.path.join(out, 'index.json'), 'w', encoding='utf-8', newline='\n') as f:
        json.dump(index_doc, f, indent=1)
    print(f'wrote {len(SONGS)} songs + {len(os.listdir(os.path.join(out, "containers")))} container variants to {out}')


def refuses_to_overwrite(out):
    """True when OUT_DIR holds a finished fixture set (index.json with the DAW's results): regenerating there would lose them."""
    path = os.path.join(out, 'index.json')
    if not os.path.isfile(path):
        return False
    try:
        with open(path, encoding='utf-8') as f:
            doc = json.load(f)
    except (OSError, ValueError):
        return False
    return isinstance(doc, dict) and ('daw' in doc or any('result' in sg for sg in doc.get('songs', []) if isinstance(sg, dict)))


if __name__ == '__main__':
    args = [a for a in sys.argv[1:] if a != '--force']
    force = len(args) != len(sys.argv) - 1
    if len(args) != 1:
        sys.exit('usage: python3 -I tools/make_songs.py [--force] OUT_DIR   (OUT_DIR is created; earlier generated songs in it are replaced;\n'
                 '       use a scratch directory, not fixtures/native)')
    if not force and refuses_to_overwrite(args[0]):
        sys.exit(f'{args[0]} holds a finished fixture set (its index.json carries the DAW results). Regenerating there would drop the DAW\'s half of '
                 'index.json and negative/expected.json. Use a scratch directory, or pass --force if the DAW harness runs next.')
    main(args[0])
