# tools: regenerate the native fixture songs

```
python3 -I tools/make_songs.py <scratch-outdir>   # from the fixtures/native directory; py -3 -I tools\make_songs.py <scratch-outdir> on Windows
```

Standard library only; nothing else in the repo and no DAW is needed. It writes every `<name>.cmod`
(n01 .. n76), `index.json` (the run options per song; the DAW harness adds the results), `containers/`,
`versions/`, `negative/` (with the policy half of `negative/expected.json`) and `unknown_keys.cmod` into
`<scratch-outdir>`, replacing what an earlier run wrote there.

**Never point it at `fixtures/native` itself.** It replaces `index.json` and `negative/expected.json` with their
song-side halves; the DAW's half (results, `variants`, `daw`, `sizes`, the `daw` verdict of each negative file, the
streams) exists only after the uncommitted DAW harness has run, and would be lost. The script refuses an output
directory whose `index.json` carries the DAW's half unless you pass `--force`. Write to a scratch directory and
compare the `.cmod` files by what they decompress to (`song.json`). The run takes under a second and about 300 MB of RAM at its peak (building the 129 MiB entry of `negative/zip_over_cap.cmod`).

* `make_songs.py`: the songs (a small cell DSL: `c('C-4 01 40 0A1 M80')` = note, instrument, volume, effect
  column 1, effect column 2) and the file writer. A new fixture is a new `song(...)` block at the end of the song
  list; keep the file in the DAW writer's shape (`Song.to_file`).
* `lib/cmodzip.py`: ZIP writers (Python's `zipfile`, and a hand-rolled one shaped like a Rust writer: STORED or raw
  DEFLATE, data descriptor, comment, extra and directory entries, BOM; and the broken shapes of `negative/`: wrong
  CRC-32, encrypted flag, zip64 sizes, unknown method, an entry padded past the size cap).
* `make_cells_inputs.py`: the strings of `../cells.json` (`python3 -I tools/make_cells_inputs.py <out.json>`); the answers beside them are the DAW's own and come from the harness, see `../README.md`, "cells.json".
* `patches/`: the two patches the songs embed (Synth Studio starter patches "SawBass1" and "E. Piano 1").

The JSON inside each `.cmod` is reproducible on every platform. The compressed bytes depend on the zlib build, so
compare what a `.cmod` decompresses to. What the DAW does with the songs (event streams, steps, canonical
re-saves) is described in `../README.md`; the harness that produces it is not part of the repo.
