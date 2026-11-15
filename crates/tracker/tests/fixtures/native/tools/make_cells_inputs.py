"""The strings the DAW's cell parsers are run on for fixtures/native/cells.json.

Usage: python3 -I make_cells_inputs.py <out.json>

Writes {"notes": [...], "instruments": [...], "volumes": [...], "effects": [...]}: the inputs only.
cells.json holds each input beside what the DAW's own parser answered (see README.md, "cells.json").
Deterministic, standard library only.
"""
import itertools
import json
import sys


def uniq(xs):
    seen = set()
    out = []
    for x in xs:
        if x not in seen:
            seen.add(x)
            out.append(x)
    return out


# Note column: parseTrackerNoteSymbol. Letters (either case, and H, which is none), accidentals, octaves.
notes = []
for letter in "ACGHac":
    for acc in ["", "#", "-", "b", "--"]:
        for octave in ["", "0", "4", "9", "-1", "10", "x"]:
            notes.append(letter + acc + octave)
for letter in "BDEFbdef":
    for acc in ["#", "-"]:
        notes.append(letter + acc + "4")
notes += [
    "###", " ### ", "## #", "####", "###x", "---", "===", "...", "", " ", "\t", "C-4\n", "\nC-4",
    " C-4 ", "﻿C-4", "C-4﻿", "\u0085C-4", "C-4\u0085", " C-4 ", "᠎C-4",
    "　C-4", "C４", "Ｃ-4", "ı-4", "ſ-4", "ﬀ", "ﬀ#4", "C-٤", "K-4",
    "C -4", "C- 4", "C-4x", "xC-4", "OFF", "off", "^^^", "C-4-", "C#-1", "B#-1", "E#9", "C4C", "C--9", "G-9", "G#9", "g-9",
]
notes = uniq(notes)

# Instrument column: normalizeInstrumentId = Number(text) padded to 2 digits, else the text.
instruments = [str(n) for n in range(0, 24)] + [str(n) for n in range(96, 134)]
instruments += ["0" + str(n) for n in range(0, 4)] + ["00" + str(n) for n in range(0, 4)]
instruments += [
    "", " ", "  ", "\t", "\n", " ", "﻿", "\u0085", "1 ", " 1", " 7 ", "1e0", "1E0", "1e1", "1e2", "1e-1", "1e", "1e+",
    "1.", ".1", ".", "1.0", "1.5", "0.5", "130.0", "130.5", "131.0", "0x", "0x1", "0x10", "0X10", "0x82", "0x83", "0o17",
    "0O17", "0b11", "0B11", "0b", "0b2", "0o8", "-0x10", "+0x10", "+2", "-2", "-1", "-0", "+0", "++1", "+-1", "1+", "1-",
    "Infinity", "-Infinity", "+Infinity", "infinity", "INF", "NaN", "nan", "1e400", "-1e400", "1e-400", "abc", "0A", "A0",
    "0a", "FF", "1_0", "1,5", "1 2", "12 ", "١", "１", "０１", "9007199254740993", "100000", "1e21",
    "1e20", "123456789012345678901", "0.1e1", "10e-1", "1.0e0", "00001", "000130", "0130", "0131", "null", "undefined",
    "true", "[1]", "{}", "0x1.8", "1__",
]
instruments = uniq(instruments)

# Volume column: parseTrackerVolume = parseInt(trim, 16) held to 0..255.
alpha2 = list("09aAfFzZ.-+x 1")
volumes = ["".join(p) for p in itertools.product(alpha2, repeat=2)]
alpha3 = list("0F.x- ")
volumes += ["".join(p) for p in itertools.product(alpha3, repeat=3)]
volumes += list("0123456789abcdefABCDEF.-+ xzZ") + [
    "", " ", "\t", " ff", "ff ", "﻿f", "\u0085f", "0x", "0X", "0xg", "0x0", "0x00", "0xff", "0XFF", "-0x10",
    "+0x10", "1FF", "1ff", "100", "FFF", "FFFF", "FFFFFFFF", "0000000000000010", "F" * 100, "F" * 200, "F" * 255,
    "F" * 256, "F" * 257, "F" * 300, "-F", "+F", "- F", "1.5", "4.", ".8", "..", "...", "A.", ".A", "A-", "1_0",
    "１１", "١", "z1", "1z", "  12  ", "1 2", "1\n2",
]
volumes = uniq(volumes)

# Effect columns: parseEffectCommand (macros M N O P, speed and tempo F, E sub-commands, the letters).
first = ["M", "N", "O", "P", "m", "F", "E", "0", "A", "I", "5", "L", " ", ".", "-", "Z"]
second = ["0", "1", "3", "F", "A", ".", " ", "Z", "-"]
third = ["0", "8", "F", ".", "5", " ", "Z"]
effects = ["".join(p) for p in itertools.product(first, second, third)]
effects += [
    "", " ", "   ", "\t", " ", "M", "N", "O", "P", "m", "A", "F", "E", "0", "5", "L", ".", "..", "M0", "M1", "M2", "M3",
    "M4", "N1", "P3", "F0", "F2", "FF", "E1", "E0", "A4", "00", "01", "10", "M012", "M0FF", "M3A8", "M1234", "N123",
    "O1234", "P0000", "M 12", "M  1", "M1 ", "M1 2", " M12", " M12", "M12 ", "﻿M12", "M﻿12",
    "M 12", "M0 5", "M05 ", "M0-5", "M0+5", "M0x5", "M0X", "M1.0", "M1.5", "M..F", "M.F.", "mfF", "MfF", "A40 ",
    " A40", "A40\n", "\nA40", "A4 ", " A40", "﻿A40", "a4", "a", "A.", "A..", "A.0", "A0.", "a.0", "F.",
    "F..", "F.6", "F0.", "F.F", "E.", "E..", "E.1", "E1.", "0..", "0.1", "01.", "0A.", "ßA0", "Aß0", "ﬀ",
    "ﬁ", "ŉ", "A😀0", "😀A40", "A4😀", "Ａ４０",
    "١٢٣", "A４０", "ıA0", "ſ00", "K00", "Mß", "MßZ", "mß1", "MM0",
    "NN0", "PP0", "MN0", "MA0", "M0M", "N0N", "M-1", "M+1", "M-F", "M0-", "M1-", "M2-", "M3-", "M3+", "M١٢",
    "M1٢", "L00", "L1F", "K00", "K10", "X1F", "T10", "R10", "U10", "H10", "G10", "D10", "C10", "B10", "E01", "E12",
    "E5F", "E9F", "EA1", "EB2", "EC3", "ED4", "EE5", "EF6", "F1F", "F20", "F21", "FFF", "F7D", "0FF", "0F0", "00F",
    "P12", "P5", "N.8", "N40", "O20", "OFF", "M80", "M08", "MFF", "M40", "M12", "M3A", "P..", "M..",
]
effects = uniq(effects)

json.dump(
    {"notes": notes, "instruments": instruments, "volumes": volumes, "effects": effects},
    open(sys.argv[1], "w"),
    ensure_ascii=True,
    separators=(",", ":"),
)
print(len(notes), len(instruments), len(volumes), len(effects))
