"""Writes extra/tone_porta_revisit.cmod: a song that visits patterns more than once, to pin what the DAW's
tone-portamento pass does on a revisit.

Usage (from the fixtures/native directory): python3 -I tools/make_tone_porta_revisit.py extra

The DAW's `precomputeTonePortaTargets` writes a target into the shared step, so a pattern visited twice keeps what its
first visit filled and takes it, on the second visit, as a note the row stated. Sequence a b c b d e a e c d: pattern b's
note-less 3xx rows aim at the note of `a` (60, 64) the first time; the second time (after c's other notes) they keep
that, and pattern d, which follows, aims at 60 and 64 too, not at c's 67 and 69.

Standard library only. Reads n63_sequence_repeat_state.cmod for the file shape (a v5 song with its slots and patches).
"""
import copy
import io
import json
import os
import sys
import zipfile

here = os.path.dirname(os.path.abspath(__file__))
source = os.path.join(here, '..', 'n63_sequence_repeat_state.cmod')


def main(out_dir):
    with zipfile.ZipFile(source) as z:
        name = [n for n in z.namelist() if n.endswith('.json')][0]
        song = json.loads(z.read(name))
    data = song['data']
    template = data['patterns'][0]

    def pattern(pid, tracks):
        p = copy.deepcopy(template)
        p['id'] = pid
        p['name'] = pid
        p['rows'] = 4
        p['tracks'] = [
            {
                'id': 'T%02d' % (i + 1),
                'name': 'Track %d' % (i + 1),
                'color': '#ffffff',
                'entries': [dict(row=row, **cell) for row, cell in entries],
                'interpolations': [],
            }
            for i, entries in enumerate(tracks)
        ]
        return p

    note = lambda n: {'note': n, 'instrument': '01'}
    effect = lambda e: {'macro': e}
    data['patterns'] = [
        pattern('a', [[(0, note('C-4'))], [(0, note('E-4'))]]),
        pattern('b', [[(1, effect('310'))], [(2, effect('320'))]]),
        pattern('c', [[(0, note('G-4'))], [(1, note('A-4')), (3, effect('3F0'))]]),
        pattern('d', [[(1, effect('310')), (3, effect('510'))], [(0, effect('300'))]]),
        pattern('e', [[(0, effect('310'))], [(1, effect('330'))]]),
    ]
    data['sequence'] = ['a', 'b', 'c', 'b', 'd', 'e', 'a', 'e', 'c', 'd']
    data['currentPatternId'] = 'a'
    os.makedirs(out_dir, exist_ok=True)
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, 'w', zipfile.ZIP_DEFLATED) as zo:
        zo.writestr('song.json', json.dumps(song))
    with open(os.path.join(out_dir, 'tone_porta_revisit.cmod'), 'wb') as f:
        f.write(buf.getvalue())


if __name__ == '__main__':
    main(sys.argv[1])
