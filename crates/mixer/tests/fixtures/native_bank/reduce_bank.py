#!/usr/bin/env python3
"""Reduces the DAW harness's bank-level dumps to what the Rust voice bank is compared with.

The DAW's song bank (`TrackerSongBank` + `PooledInstrument` + `TrackVoiceRegistry`) was run under
vite-node with a recording `AudioParam` (the harness, `daw-harness/`, is not in this repository, see README.md)
and wrote, per song, `<name>.bank.json`: every call the bank made, every `AudioParam` call, and the timeline
each voice's gate / frequency / gain / macro params would hold. Those files are megabytes of raw calls. This
keeps what a comparison needs and nothing else:

  * `notes[]`: one line per note-on / retrigger / note-off the engine sent (`t`, `kind`, `inst`, `track`,
    `midi`, the `voice` it took, the note it took the voice from while that was still held (`stolenNote`),
    whether the gate `pulse`d, the
    gate-low writes `released` on the way, and for a note-off how the DAW released it);
  * `voices[]`: per instrument voice, the events of its `ph:'play'` lanes (`[t, kind, value]`, kind `s` set,
    `l` linear ramp, `e` exponential ramp; a ramp ENDS at `t` and starts at the event before it). A lane
    starts in its start-up state (gate 0, gain 1, the macros' base values, 440 Hz): the `load` / `start`
    events at t = 0 are not kept;
  * `master`: the global volume's `play` events;
  * `instruments[]`: what the pool is built from (voices, release, glide, slot volume, macro base values);
  * `allocs[]`: for every note the pool of an instrument placed, the pool's state BEFORE it chose (`rr`, which
    voices were `held`, when each was last used and released: seconds, 0 = never) and what it chose
    (`voice`, and `stolen` when the voice was taken from a note still held): the oracle of the Rust `Pool`;
  * `dropped[]`: the per-voice commands the DAW ignored (no voice for the track).

Usage (stdlib only):

    python3 reduce_bank.py --out OUT_DIR  DUMP_DIR [DUMP_DIR ...]

Every `<name>.bank.json` in a DUMP_DIR gives `OUT_DIR/<name>.json`; every `<name>.ratio.bank.json` (the fixed
DAW, only written when it differs from the pre-fix one) gives `OUT_DIR/<name>.ratio.json`. An
`index.json` in OUT_DIR lists the songs with the window, loop and start the DAW run used.
"""

import argparse
import json
import os
import sys

KIND = {"set": "s", "lin": "l", "exp": "e"}


def lane(events):
    """The play events of a lane as `[t, kind, value]`."""
    out = []
    for e in events:
        if e["ph"] != "play":
            continue
        if e["k"] not in KIND:
            raise SystemExit("an event kind the reduction does not know: %r" % (e,))
        out.append([e["t"], KIND[e["k"]], e["v"]])
    return out


def reduce_one(dump, name):
    opts = dump["options"]
    notes = []
    for n in dump["notes"]:
        item = {k: n[k] for k in ("t", "kind", "inst", "track") if k in n}
        for k in ("midi", "voice", "stolenNote", "pulse", "owner", "how", "dropped"):
            if k in n and n[k] is not None and n[k] is not False:
                item[k] = n[k]
        if n.get("released"):
            item["released"] = [[r["inst"], r["voice"], r["t"]] for r in n["released"]]
        notes.append(item)
    voices = []
    for v in dump["voices"]:
        item = {
            "inst": v["inst"],
            "voice": v["voice"],
            "gate": lane(v["gate"]["events"]),
            "frequency": lane(v["frequency"]["events"]),
            "gain": lane(v["gain"]["events"]),
            "macro": [lane(m["events"]) for m in v["macro"]],
        }
        voices.append(item)
    instruments = []
    for i in dump["instruments"]:
        instruments.append(
            {
                "id": i["id"],
                "slot": i["slot"],
                "patch": i["patch"],
                "voices": i["voices"],
                "maxReleaseMs": i["maxReleaseMs"],
                "portamento": i["portamento"],
                "slotVolume": i["slotVolume"],
                "outputGain": i["outputGain"],
                "macroValues": i["macroValues"],
            }
        )
    dropped = []
    allocs = []
    for c in dump["calls"]:
        if c.get("dropped"):
            dropped.append({"t": c.get("t"), "call": c["call"], "reason": c.get("dropReason")})
        for sub in c.get("sub", []):
            alloc = sub.get("alloc")
            if sub.get("fn") != "noteOnAtTime" or not alloc:
                continue
            pool = alloc["pool"]
            allocs.append(
                {
                    "inst": sub["inst"],
                    "t": sub["t"],
                    "rr": pool["rr"],
                    "held": [m is not None for m in pool["held"]],
                    "lastUsed": pool["lastUsed"],
                    "released": pool["released"],
                    "voice": alloc["voice"],
                    "stolen": alloc["stolenNote"] is not None,
                }
            )
    return {
        "format": 1,
        "name": name,
        "pitch": opts["pitch"],
        "daw": dump["daw"]["head"][:8],
        "rate": opts["sampleRate"],
        "seconds": opts["seconds"],
        "loop": opts["loop"],
        "startSequence": opts["startSequence"],
        "startRow": opts["startRow"],
        "gateLeadSeconds": dump["constants"]["gateLeadSeconds"],
        "gatePulseSeconds": dump["constants"]["gatePulseSeconds"],
        "instruments": instruments,
        "notes": notes,
        "voices": voices,
        "master": lane(dump["master"]["gain"]["events"]),
        "allocs": allocs,
        "dropped": dropped,
    }


def dumps_text(r):
    """Header fields pretty, then the big lists one item a line (diff friendly, small)."""
    lines = ["{"]
    scalars = [k for k in r if not isinstance(r[k], list)]
    for k in scalars:
        lines.append(" %s: %s," % (json.dumps(k), json.dumps(r[k])))
    lists = [k for k in r if isinstance(r[k], list)]
    for n, k in enumerate(lists):
        lines.append(" %s: [" % json.dumps(k))
        items = r[k]
        for i, item in enumerate(items):
            comma = "," if i + 1 < len(items) else ""
            lines.append("  " + json.dumps(item, separators=(",", ":")) + comma)
        lines.append(" ]" + ("," if n + 1 < len(lists) else ""))
    lines.append("}")
    return "\n".join(lines) + "\n"


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--out", required=True)
    ap.add_argument("dumps", nargs="+", help="directories holding <name>.bank.json and <name>.ratio.bank.json")
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    songs = {}
    for d in args.dumps:
        for f in sorted(os.listdir(d)):
            if not f.endswith(".bank.json"):
                continue
            ratio = f.endswith(".ratio.bank.json")
            name = f[: -len(".ratio.bank.json")] if ratio else f[: -len(".bank.json")]
            with open(os.path.join(d, f), encoding="utf-8") as fh:
                dump = json.load(fh)
            r = reduce_one(dump, name)
            out_name = name + (".ratio.json" if ratio else ".json")
            with open(os.path.join(args.out, out_name), "w", encoding="utf-8", newline="\n") as fh:
                fh.write(dumps_text(r))
            s = songs.setdefault(name, {"name": name, "files": []})
            s["files"].append(out_name)
            s["source"] = dump["source"] if isinstance(dump.get("source"), str) else name + ".cmod"
            s["seconds"] = r["seconds"]
            s["loop"] = r["loop"]
            s["startSequence"] = r["startSequence"]
            s["startRow"] = r["startRow"]
            s["daw"] = r["daw"]
    index = {"format": 1, "songs": [songs[k] for k in sorted(songs)]}
    for s in index["songs"]:
        s["files"].sort()
        s["source"] = os.path.basename(s["source"])
    with open(os.path.join(args.out, "index.json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(index, fh, indent=1)
        fh.write("\n")
    print("%d songs, %d files" % (len(index["songs"]), sum(len(s["files"]) for s in index["songs"])), file=sys.stderr)


if __name__ == "__main__":
    main()
