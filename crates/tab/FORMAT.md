# A tab as text

There are two forms. `exact_text` / `read_exact` are for the **exact** one described here: every note with its
time, length, velocity and way of playing, so that what is written comes back as it was. It is a list of beats and
not a picture: nothing has to stand in the same column as something else, which is where people and language
models make their mistakes. The other form is the tab as people draw it (`e|--5h7--|`); it is written for people, and reading
it means guessing lengths (see the end).

## In one minute

```tab
strings 1=E4 2=B3 3=G3 4=D3 5=A2 6=E2
bar 1 4/4: e 6:0(palm) *4  q 2:8(bend=2)  e 2:5  e r
bar 2: h 5:3 4:2 3:0 2:1 1:0  q 3:<12>  r
```

- A bar is its number, its metre if that is new, a colon and then its **beats**.
- A beat is a **length** and the notes that begin together: `e 6:0` is an eighth, `h 5:3 4:2 3:0` a half note of three notes.
- A note is **string:fret**. String 1 is the thinnest (the top line of a drawn tab), 6 the thickest of a guitar.
- How it is played stands in brackets right behind it: `2:8(bend=2 vibrato)`.
- `r` is a rest: `q r` a quarter of silence, `r` alone the rest of the bar.

The lengths of a bar must add up to its metre. A bar that is too long is a mistake; one that is too short ends with a rest and a warning.

## The head

All of it may be left out: the text is then read for the strings the track has.

```
strings 1=E4 2=B3 3=G3 4=D3 5=A2 6=E2     every open string without the capo; E4 is MIDI key 64
tuning drop d                             or by name: standard, drop d, half step down, whole step down, drop c, dadgad,
                                          open g, open d, open e, 7 strings, 8 strings, bass, bass 5, bass 6, ukulele, banjo
capo 2                                    frets are counted from the capo
frets 22                                  the last fret; 24 if not said
velocity 90                               of the notes that say none; 100 if not said
meter 3/4                                 of the bars that say none
title A song                              these three are for a text that becomes a song of its own;
artist Somebody                           written into a track they change nothing
tempo 96                                  quarters a minute
# anything                                a comment: # at the start of a line or after a space
```

## Bars

```tab
bar 3: q 6:0 *4          # a bar without a metre has that of the bar before
bar 4 6/8: q. 6:0 *2     # six eighths, from here on
bar 5: r                 # an empty bar
bars 6-9: r              # four empty bars
bar 10: = bar 4          # the same as bar 4, which is in this text
bars 11-12: = bars 4-5   # the same as those two
```

A bar goes on over the following lines until the next `bar`. The numbers go up; a bar that is left out is empty (with a warning).

## Lengths

| | | | |
|---|---|---|---|
| `w` whole | `h` half | `q` quarter | `e` eighth |
| `s` 16th | `t` 32nd | `x` 64th | `y` 128th |

- A dot makes it half as long again: `q.` is three eighths; `q..` is seven sixteenths.
- A number makes a tuplet of it: `e3` one of three eighths in the time of two (`e3 1:5 e3 1:7 e3 1:8` is a quarter), `q3`, `s3`, `s5`,
  `s6`, `s7`. All notes of the tuplet are written so.
- `h+e` is both together, for what one sign can not say.
- `117tk` is so many ticks (960 are a quarter note), for notes that somebody played.
- Note numbers are read too: `4` `8` `16.` `8t` `1/8`.

A note lasts as long as its beat. If it rings on under the next ones, `len=` says for how long:

```tab
bar 1: e 5:3(len=h) 2:1  e 3:0  e 2:1  e 3:0  h r        # the bass note lasts a half note under the melody
```

A note may last over the bar line: `q 1:5(len=h.)` in the last beat. Or it goes on in the next beat with `(tie)`: `q 1:5  e 1:5(tie)`.

`*4` behind a beat plays it four times: `s 6:0(palm) *4` is one quarter of sixteenths.

`g` stands for a grace note: it takes a 64th from the beat before it, so it counts nothing. `g 2:5  q 2:7(hammer)`.

## Notes

| | |
|---|---|
| `6:3` | string 6, fret 3 (from the capo) |
| `6:x` | a dead note: a click |
| `3:<12>` | a natural harmonic of the open string, touched over fret 12 (also `<7>` `<5>` `<4>` `<3>`, and `<19>` `<24>` `<9>` `<16>`, which stay as they are written) |
| `2:@E4` | the key that sounds, on string 2, whatever its fret |
| `?:@E4` | a key without a string |

## Marks

In brackets, with spaces between them, in any order. Behind the length they are for all notes of the beat: `e(palm) 6:0 5:2 4:2`.
What a mark says of the way to a note stands at the note that is **reached**: `hammer`, `slide` and `shift` need a note before it on
the **same string** (there is a warning if none is), and a slide from nowhere is `in=below`.

| Mark | |
|---|---|
| `hammer` | a hammer-on or pull-off: reached from the note before on its string without a new stroke |
| `slide` | reached by a slide from the note before on its string, without a new stroke |
| `shift` | reached by a slide from the note before on its string, and struck |
| `in=below` `in=above` | a slide into the note from nowhere |
| `out=down` `out=up` | a slide out of it to nowhere |
| `bend=2` | bent up 2 semitones at its beginning, and held. `bend=full` is the same, `bend=half` or `bend=1/2` is 1 semitone, `bend=1 1/2` is 3: what has a stroke is in whole tones, as over the arrows of a tab book |
| `release=2` | bent up and let down again |
| `prebend=2` | bent before it is struck |
| `prebend-release=2` | and let down |
| `dip=1` | down 1 semitone and back, as with the whammy bar |
| `bend=0:0,0.5:2,1:0` | any bend: up to 8 points, where in the note (0-1) : semitones. Those with a name take as long as a hand does (300 ticks, half the note at most), whatever the note's length, ties included |
| `vibrato` `vibrato=wide` | |
| `palm` `dead` | a palm mute; a dead note |
| `harmonic=pinch` | or `natural` `artificial` `tapped`; the fret is where the string is stopped. `harmonic=pinch:3` is the third overtone, 2 the octave |
| `over=19` | the fret a natural harmonic is touched over, where `3:<19>` can not say it (`3:2(harmonic=natural:3 over=19)`) |
| `tap` `slap` `pop` | how it is struck |
| `down` `up` | the way of the plectrum |
| `strum=down` `strum=up:30` | (behind the length) the strings one after another, so many ticks apart |
| `ghost` `accent` `heavy` | how hard; softer and louder too if there is no `vel` |
| `ring` | rings until its string is played again |
| `staccato` | sounds for half its length |
| `tremolo=t` | tremolo picking in 32nds |
| `trill=2:t` | a trill with the note 2 semitones higher, in 32nds |
| `vel=64` | its velocity, 1-127 |
| `len=h` | its own length, if that is not the beat's |
| `tie` | goes on with the note before on its string instead of a new one; that note must last until here (if there is none in the text, the note is struck and there is a warning) |
| `at=+12tk` | so many ticks after (or before) the beat's place |
| `late=30tk` | sounds so many ticks after its place |
| `silent` | is there and not played |
| `grace` | drawn small (its length counts; `g` is the usual way) |

Text tabs' own signs and the usual words are read as well: `h p s ~ x pm t`, `pull-off`, `hammer-on`, `palm-mute`, `let-ring`. An unknown mark is
a mistake, never ignored, and the message names the nearest that there is.

## Three examples

A rock riff in E, palm muted, with a bend at its end:

```tab
bar 1 4/4: e(palm) 6:0 *2  e(accent) 6:3 5:5 4:5  e(palm) 6:0 *2  e(accent) 6:5 5:7 4:7  q 6:3(vibrato=wide)
bar 2: e(palm) 6:0 *2  e(accent) 6:3 5:5 4:5  e(palm) 6:0  e 2:5  e 2:8(hammer)  q 2:8(bend=2 vibrato)
```

A picked C and A minor, the basses ringing on:

```tab
bar 1 4/4: e 5:3(len=h)  e 3:0  e 2:1  e 3:0  e 4:2(len=h)  e 3:0  e 2:1  e 3:0
bar 2: e 5:0(len=h)  e 3:2  e 2:1  e 3:2  e 4:2(len=h)  e 3:2  e 2:1  e 3:2
```

A blues lick with triplets, a slide and a grace note, on a guitar tuned half a step down:

```tab
tuning half step down
bar 1 4/4: e3 2:8(bend=2)  e3 1:5  e3 2:8  e3 2:5  e3 3:7(release=2)  e3 3:5(hammer)  q 4:7(in=below vibrato)  g 3:4  q 3:5(hammer)
```

## What a mistake looks like

All of them are told at once, each with its bar and line:

```
bar 3 (line 4): the bar is too long: its lengths add up to 4 1/2 quarters, and it has 4
bar 5 (line 6): '2:26' : string 2 has the frets 0 to 24, not 26
```

## The grammar

```
text    = { comment | head | bar }
bar     = ("bar" | "bars") number ["-" number] [meter] ":" ( { beat } | "=" "bar" number ["-" number] )
beat    = ( length [marks] | "g" [marks] ) ( { note } | "r" ) [ "*" times ]  |  "r"
length  = part { "+" part } | ticks "tk"
part    = ( "w" | "h" | "q" | "e" | "s" | "t" | "x" | "y" ) [ "3" | "5" | "6" | "7" | "9" | "10" | "11" | "13" ] [ "." [ "." ] ]
note    = ( string | "?" ) ":" ( fret | "x" | "<" fret ">" | "@" key ) [marks]
marks   = "(" mark { " " mark } ")"
mark    = name [ "=" value ]
```

## The drawn form

What people paste from the web and write in mails is read too (`read_text` takes either form), and any tab is written so with
`drawn_text`:

```
Tuning: drop d
Capo 2
4/4
   PM------
   e e e e e q   e   h       q   e e
e|-----------------|-----------------|
B|-----------------|-8b10----7~------|
G|-----------------|-------------7/9-|
D|-0-0-3-5-5p3---0-|-----------------|
A|-0-0-3-5---------|-----------------|
D|-0-0-3-5---------|-----------------|
```

Read are

- systems of 4 to 8 strings (three if they have names), with names in front or none, the thickest on top too, with bar lines or
  without, long dashes, tabs, CRLF, an empty line after each line, and words, chords and headings around them, which are left out;
- the tuning from the names, `Tuning: ...` or its name, `Capo 2`, `3/4`, `Tempo: 96` and `96 bpm`; a title and an artist from `Title:`,
  `Artist:` or a first line `Song by Somebody`, or a short first line alone over one that says the artist, the tuning or the capo;
- `h p / \ s ~ x X ( ) < > t tr b r pb g %`, bends as `7b9`, `7b9r7`, `7bfull`, `7b1/2`, `7b(9)`; numbers one behind the other (`5775`) that
  are no fret; slides that go on over a bar line; a number in brackets where a bar begins, held from the bar before;
- `PM---|`, `let ring---`, `N.H.`, `P.H.`, `A.H.`, `~~~`, `T`, `>`, `full` and `1/2` over the notes they stand above.

**Lengths** come from the letters over the strings (`w h q e s t` with dots and a `3` for triplets, rests in brackets) or from a count
under them (`1 e & a 2`), if they fit the metre. Else they are guessed from the spaces: every even way to part the bar is tried, and
the simplest that the columns fit is taken; a dash too many somewhere and numbers of two digits are allowed for. A metre
that nobody says is guessed from the bars: one bar alone is in 4/4, and the rarer ones need three that agree. A first bar much
narrower than the next is an upbeat. All that was guessed is in `Reading.guessed`, each as a sentence, what was left out in
`Reading.warnings`, and `Reading.sure` (for each bar `DrawnBar.sure`) says how sure the lengths are, 0 to 1.

In our own trials 857 stretches of eight bars from Guitar Pro files were typed as tabs by a program, which people do less evenly. With
two or three columns for a sixteenth 92 to 95 of 100 notes came back where they were, with one column 78, with a dash too many after
every tenth note 90, and where long notes have hardly more room than short ones 73. The metre was right for 81 to 88 of 100. A bar of 2/4 looks as one of 4/4 and is taken for
one, and 6/8 and 3/4 are easily mistaken for each other.

Systems whose strings have other names are written for another tuning. A track has one, so their frets stay, all sounds as in the
first, and a warning says which bars they are.

**Not read**: `x4` and repeat signs (each bar is there once, and a warning says so), names of chords, words, rhythm drawn with stems.

Written are the same signs, with the letters of the lengths over the strings, so that it is read back in its rhythm. What has no sign there
is lost: velocities, the exact bends, how fast a trill is, vibrato that is wide.
