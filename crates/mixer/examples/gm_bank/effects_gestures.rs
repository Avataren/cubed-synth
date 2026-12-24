//! Sound effects that are one voice and its gesture: squeaks, birds, sirens, throats.

use cubed_dsp::PortId::*;
use serde_json::json;

use super::super::patch::{knob, By, Patch};
use super::super::Bank;
use super::filter_knobs;
use super::sounds::{small_keys, sound, stages, with, OUT};

pub fn add(bank: &mut Bank) {
    gestures(bank);
    voices(bank);
}

/// A voice that is all movement: one row of stages for its pitch, one for its level.
/// Grit is noise in the pitch, air is noise beside it. Birds, sirens, squeaks, rays.
fn gesture() -> Patch {
    let mut p = Patch::new("fx_gesture");
    let voice = p.add(
        "va_oscillator",
        "Voice",
        json!({"velocity": 0, "drift": 0, "phase_reset": true, "blend": 0.6, "gain": 0.5}),
    );
    let tone = p.add(
        "zdf_filter",
        "Tone",
        json!({"model": "Clean 12 dB", "cutoff": 2000}),
    );
    // The filter goes along: 48 semitones are four octaves.
    let pitch = p.add("stages", "Pitch", json!({"gain": 0.5}));
    p.wire(&pitch, &voice, DetuneMod, By::Add, 48.0);
    p.wire(&pitch, &tone, CutoffMod, By::Add, 0.4);
    let luck = small_keys(
        &mut p,
        "Luck",
        json!({"shape": "Random curve", "rate": 4, "depth": 0}),
    );
    p.wire(&luck, &voice, DetuneMod, By::Add, 12.0);
    p.wire(&luck, &tone, CutoffMod, By::Add, 0.1);
    p.connect((&luck, AudioOutput1), (&voice, DetuneMod), By::Add, 0.7, 0);
    let noise = p.add(
        "noise",
        "Noise",
        json!({"is_enabled": true, "noiseType": "White", "gain": 1}),
    );
    p.wire(&noise, &voice, AudioInput0, By::Add, 1.0);
    let air = p.add("combine", "Air", json!({"a_amount": 0}));
    p.wire(&noise, &air, AudioInput0, By::Add, 1.0);
    p.wire(&air, &tone, AudioInput0, By::Add, 1.0);
    p.wire(&air, &tone, AudioInput1, By::Add, 1.0);
    p.pair(&voice, &tone, 1.0);
    let velocity = p.velocity();
    p.wire(&velocity, &tone, CutoffMod, By::Add, 0.15);
    filter_knobs(&mut p, &tone);
    p.out(&tone, 1.0);
    let level = p.add("stages", "Level", json!({}));
    let mixer = p.mixer();
    p.wire(&level, &mixer, GainMod, By::Times, 1.0);
    p
}

fn gestures(bank: &mut Bank) {
    let g = &bank.patch(gesture());
    // A fingertip along a wound string: the windings it passes in a second are heard
    // as a note that rises and falls with its speed.
    let squeak = stages(&[(-0.2, 0.001, 0.0), (0.1, 0.17, 0.0), (-1.0, 0.13, -3.0)]);
    let scrape = stages(&[
        (0.3, 0.02, 0.0),
        (0.2, 0.06, 0.0),
        (1.0, 0.09, -1.0),
        (0.0, 0.13, 3.0),
    ]);
    sound(
        bank,
        g,
        120,
        0,
        "",
        json!({
            "gain": 0.668, "one_shot": true, "chorus": 0.5,
            "set": {
                "Voice": {"detune_oct": 3, "saw": 1, "fm": 0.1},
                "Tone": {"model": 1, "cutoff": 480, "resonance": 0.3},
                "Pitch": with(squeak, json!({"sustain": 0, "gain": 0.4})),
                "Level": with(scrape, json!({"sustain": 0})),
                "Air": {"a_amount": 0.3},
                "Luck": {"depth": 0.15, "rate": 20},
            },
        }),
    );
    // Air over the edge of a pipe, or out of a mouth: no note, a colour that opens and
    // closes.
    let puff = stages(&[(0.6, 0.001, 0.0), (1.0, 0.12, 0.0), (0.2, 0.35, 0.0)]);
    let push = stages(&[(1.0, 0.11, 1.0), (0.75, 0.16, 0.0), (0.0, 0.18, 1.0)]);
    sound(
        bank,
        g,
        121,
        0,
        "",
        json!({
            "gain": 0.407, "chorus": 0.5,
            "set": {
                "Voice": {"active": false},
                "Tone": {"model": 1, "mode": 1, "cutoff": 420, "resonance": 0.25},
                "Pitch": with(puff, json!({"sustain": 0, "gain": 0.12})),
                "Level": with(push, json!({"sustain": 0})),
                "Air": {"a_amount": 1},
                "Luck": {"depth": 0.2, "rate": 12},
            },
        }),
    );
    // Two chirps, an arch and a rest, again and again; no two the same.
    let beat = [0.012, 0.05, 0.12, 0.08, 0.1, 0.05, 0.05, 0.5];
    let notes = [0.3, 0.75, 0.0, 0.8, 0.35, 0.9, 0.1, 0.3];
    let loud = [0.8, 0.0, 0.0, 1.0, 0.6, 0.8, 0.0, 0.0];
    let row = |levels: [f64; 8], curve: f64| {
        let all: Vec<_> = (0..8).map(|i| (levels[i], beat[i], curve)).collect();
        with(
            stages(&all),
            json!({"loop": true, "loop_start": 1, "loop_end": 8}),
        )
    };
    sound(
        bank,
        g,
        123,
        0,
        "",
        json!({
            "gain": 0.653, "reverb": 1.3, "chorus": 0.5,
            "set": {
                "Voice": {"detune_oct": 3, "detune_semi": 3, "saw": 0, "triangle": 1, "fm": 0.005},
                "Tone": {"cutoff": 6000},
                "Pitch": with(row(notes, 1.0), json!({"gain": 0.25})),
                "Level": row(loud, 1.5),
                "Air": {"a_amount": 0.01},
                "Luck": {"depth": 0.3, "rate": 5},
            },
        }),
    );
    // Another bird: a trill, and a call that falls.
    let beat = [0.04, 0.035, 0.035, 0.035, 0.035, 0.035, 0.16, 0.6];
    let row = |levels: [f64; 8], curve: f64| {
        let all: Vec<_> = (0..8).map(|i| (levels[i], beat[i], curve)).collect();
        with(
            stages(&all),
            json!({"loop": true, "loop_start": 1, "loop_end": 8}),
        )
    };
    sound(
        bank,
        g,
        123,
        3,
        "Bird 2",
        json!({
            "gain": 0.668, "reverb": 1.3, "chorus": 0.5,
            "set": {
                "Voice": {"detune_oct": 3, "detune_semi": 3, "saw": 0, "triangle": 1},
                "Tone": {"cutoff": 6000},
                "Pitch": with(row([0.8, 0.1, 0.8, 0.1, 0.8, 0.9, -0.3, 0.8], 0.0), json!({"gain": 0.2})),
                "Level": row([1.0, 0.3, 1.0, 0.3, 1.0, 0.8, 0.0, 0.0], 0.0),
                "Air": {"a_amount": 0.01},
                "Luck": {"depth": 0.2, "rate": 3},
            },
        }),
    );
    // The bell of an electronic telephone: two notes a third apart, twelve times a second each.
    let ring = stages(&[
        (1.0, 0.004, 0.0),
        (1.0, 1.0, 0.0),
        (0.0, 0.03, 0.0),
        (0.0, 1.2, 0.0),
        (0.0, 0.02, 0.0),
    ]);
    let ring = with(ring, json!({"loop": true, "loop_start": 1, "loop_end": 4}));
    sound(
        bank,
        g,
        124,
        1,
        "Telephone 2",
        json!({
            "gain": 0.495,
            "set": {
                "Voice": {"detune_oct": 2, "detune_semi": 0, "saw": 0, "pulse": 0.6, "triangle": 0.6},
                "Tone": {"cutoff": 2500},
                "Pitch": {"mode": 1, "count": 2, "rate": 24, "level1": 0, "level2": 1, "gain": 0.0833},
                "Level": ring,
            },
        }),
    );
    // The hand that stops the strings.
    let chop = stages(&[(1.0, 0.002, 0.0), (0.0, 0.08, 4.0)]);
    sound(
        bank,
        g,
        120,
        1,
        "Guitar Cut Noise",
        json!({
            "gain": 2.07, "one_shot": true, "chorus": 0.5,
            "set": {
                "Voice": {"detune_oct": 0, "saw": 1, "unison": 5, "detune": 90, "fm": 0.15},
                "Tone": {"model": 1, "mode": 1, "cutoff": 330, "resonance": 0.35},
                "Pitch": with(stages(&[(0.4, 0.001, 0.0), (0.0, 0.05, 2.0)]), json!({"sustain": 0, "gain": 0.3})),
                "Level": with(chop, json!({"sustain": 0})),
                "Air": {"a_amount": 0.6},
            },
        }),
    );
    gestures_of_machines(bank, g);
}

fn gestures_of_machines(bank: &mut Bank, g: &str) {
    // A hinge that sticks and slips, twenty to a hundred times a second.
    let turn = stages(&[
        (-0.5, 0.001, 0.0),
        (0.2, 0.45, 0.0),
        (-0.2, 0.35, 0.0),
        (0.4, 0.4, 0.0),
        (0.0, 0.25, 0.0),
    ]);
    let push = stages(&[
        (1.0, 0.05, 0.0),
        (0.5, 0.5, 0.0),
        (1.0, 0.4, 0.0),
        (0.0, 0.4, 0.0),
    ]);
    sound(
        bank,
        g,
        124,
        2,
        "Door Creaking",
        json!({
            "gain": 1.62, "one_shot": true, "chorus": 0.5,
            "set": {
                "Voice": {"detune_oct": -2, "saw": 0, "pulse": 1, "pulse_width": 0.06, "fm": 0.05},
                "Tone": {"model": 1, "mode": 1, "cutoff": 250, "resonance": 0.75},
                "Pitch": with(turn, json!({"sustain": 0, "gain": 0.35})),
                "Level": with(push, json!({"sustain": 0})),
                "Luck": {"depth": 0.5, "rate": 9},
            },
        }),
    );
    let hand = stages(&[
        (-0.6, 0.001, 0.0),
        (0.6, 0.07, 0.0),
        (-0.4, 0.08, 0.0),
        (-0.4, 0.03, 0.0),
        (0.7, 0.06, 0.0),
        (-0.8, 0.15, 0.0),
    ]);
    let fader = stages(&[
        (1.0, 0.015, 0.0),
        (0.9, 0.12, 0.0),
        (0.0, 0.015, 0.0),
        (0.0, 0.03, 0.0),
        (1.0, 0.005, 0.0),
        (0.0, 0.2, 0.0),
    ]);
    sound(
        bank,
        g,
        124,
        4,
        "Scratch",
        json!({
            "gain": 0.556, "one_shot": true, "chorus": 0.5,
            "set": {
                "Voice": {"detune_oct": 0, "saw": 1, "fm": 0.4},
                "Tone": {"mode": 1, "cutoff": 350, "resonance": 0.5},
                "Pitch": with(hand, json!({"sustain": 0, "gain": 0.5})),
                "Level": with(fader, json!({"sustain": 0})),
                "Air": {"a_amount": 0.6},
            },
        }),
    );
    // Four tyres that slide, and hold at last.
    let skid = stages(&[
        (0.1, 0.001, 0.0),
        (0.05, 0.6, 0.0),
        (-0.2, 0.5, 0.0),
        (0.0, 0.08, 0.0),
    ]);
    let weight = stages(&[
        (0.8, 0.05, 0.0),
        (1.0, 0.6, 0.0),
        (0.8, 0.5, 0.0),
        (0.0, 0.07, 0.0),
    ]);
    sound(
        bank,
        g,
        125,
        2,
        "Car Stop",
        json!({
            "gain": 0.617, "one_shot": true, "chorus": 0.5,
            "set": {
                "Voice": {"detune_oct": 2, "saw": 1, "unison": 4, "detune": 50, "fm": 0.12},
                "Tone": {"model": 1, "cutoff": 500, "resonance": 0.4},
                "Pitch": with(skid, json!({"sustain": 0, "gain": 0.3})),
                "Level": with(weight, json!({"sustain": 0})),
                "Air": {"a_amount": 0.12},
                "Luck": {"depth": 0.12, "rate": 14},
            },
        }),
    );
    let course = stages(&[
        (-0.6, 0.001, 0.0),
        (0.5, 1.8, 0.0),
        (0.2, 1.2, 0.0),
        (0.6, 1.4, 0.0),
    ]);
    let engines = stages(&[(1.0, 0.25, 0.0), (0.9, 1.0, 0.0), (0.0, 1.0, 3.0)]);
    sound(
        bank,
        g,
        125,
        8,
        "Starship",
        json!({
            "gain": 0.562,
            "set": {
                "Voice": {"detune_oct": -1, "saw": 1, "sync": 19, "unison": 5, "detune": 30, "width": 1},
                "Tone": {"cutoff": 500, "resonance": 0.6},
                "Pitch": with(course, json!({"loop": true, "loop_start": 3, "loop_end": 4, "gain": 0.4})),
                "Level": with(engines, json!({"sustain": 2})),
                "Luck": {"shape": 0, "depth": 0.35, "rate": 6.5},
            },
        }),
    );
    // Four octaves down in a third of a second.
    let ray = stages(&[(1.0, 0.001, 0.0), (0.0, 0.3, 4.5)]);
    let burn = stages(&[(1.0, 0.001, 0.0), (0.45, 0.09, 0.0), (0.0, 0.22, 3.0)]);
    sound(
        bank,
        g,
        127,
        2,
        "Lasergun",
        json!({
            "gain": 1.57, "one_shot": true, "chorus": 0.5,
            "set": {
                "Voice": {"detune_oct": 0, "saw": 0.35, "pulse": 0.8, "pulse_width": 0.22, "unison": 2, "detune": 9, "fm": 0.06},
                "Tone": {"cutoff": 900, "resonance": 0.2},
                "Pitch": with(ray, json!({"sustain": 0, "gain": 1})),
                "Level": with(burn, json!({"sustain": 0})),
            },
        }),
    );
}

/// A throat: a gesture for the pitch, one for the breath behind it, and a mouth.
fn voice() -> Patch {
    let mut p = Patch::new("fx_voice");
    let cords = p.add(
        "va_oscillator",
        "Cords",
        json!({"velocity": 0, "drift": 0.4, "phase_reset": true, "fm": 0.03, "gain": 0.7}),
    );
    let pitch = p.add("stages", "Pitch", json!({"gain": 0.25}));
    p.wire(&pitch, &cords, DetuneMod, By::Add, 48.0);
    let luck = small_keys(
        &mut p,
        "Luck",
        json!({"shape": "Random curve", "rate": 6, "depth": 0.1}),
    );
    p.wire(&luck, &cords, DetuneMod, By::Add, 12.0);
    p.connect((&luck, AudioOutput1), (&cords, DetuneMod), By::Add, 1.5, 0);
    // A smaller head for a higher voice, or its partials would run through the vowel.
    let mouth = p.add(
        "formant",
        "Mouth",
        json!({"model": "Vowel", "resonance": 1.5, "width": 0.4}),
    );
    p.connect(
        (&luck, AudioOutput2),
        (&mouth, ParamMod2),
        By::Add,
        1.0 / 6.0,
        0,
    );
    let noise = p.add(
        "noise",
        "Noise",
        json!({"is_enabled": true, "noiseType": "White", "gain": 1}),
    );
    p.wire(&noise, &cords, AudioInput0, By::Add, 1.0);
    let breath = p.add("combine", "Breath", json!({"a_amount": 0.2}));
    p.wire(&noise, &breath, AudioInput0, By::Add, 1.0);
    // The breath makes most of the highs, and a soft voice has less of it.
    let velocity = p.velocity();
    p.wire(&velocity, &breath, AudioInput0, By::Times, 1.0);
    p.mono(&cords, &mouth, 1.0);
    p.mono(&breath, &mouth, 1.0);
    let word = p.add("stages", "Word", json!({}));
    p.wire(&word, &mouth, ParamMod1, By::Add, 1.0);
    p.out(&mouth, 1.0);
    // The cords need more push than the breath does: they start later and stop first.
    let level = p.add("stages", "Level", json!({}));
    let mixer = p.mixer();
    p.wire(&level, &mixer, GainMod, By::Times, 1.0);
    p.wire(&level, &cords, GainMod, By::Times, 1.0);
    // And opens its mouth less.
    p.connect((&velocity, OUT), (&mouth, ParamMod2), By::Add, -0.15, 1);
    p.knob(knob::BRIGHTNESS, &mouth, ParamMod2, By::Add, 0.1);
    p
}

fn voices(bank: &mut Bank) {
    let v = &bank.patch(voice());
    // Two barks: the jaw opens and shuts.
    let bark = |levels: [f64; 5]| {
        let times = [0.03, 0.05, 0.1, 0.24, 0.03];
        let all: Vec<_> = (0..5).map(|i| (levels[i], times[i], 0.5)).collect();
        with(
            stages(&all),
            json!({"sustain": 0, "loop": true, "loop_start": 1, "loop_end": 4}),
        )
    };
    sound(
        bank,
        v,
        123,
        1,
        "Dog",
        json!({
            "gain": 0.684, "chorus": 0.5,
            "set": {
                "Cords": {"detune_oct": 0, "saw": 1, "fm": 0.12},
                "Breath": {"a_amount": 0.35},
                "Mouth": {"vowel": 2.4, "voice": 0.2, "resonance": 1.3},
                "Pitch": with(bark([0.3, 0.9, -0.4, 0.0, 0.0]), json!({"gain": 0.25})),
                "Word": with(bark([0.0, -0.8, 1.0, 0.0, 0.0]), json!({"gain": 0.3})),
                "Level": bark([0.7, 1.0, 0.0, 0.0, 0.0]),
            },
        }),
    );
    // Ha ha ha ha: each one falls, and the row of them too; then for breath.
    let ha = |high: [f64; 4], low: [f64; 4], curve: f64| {
        let rest = [0.13, 0.13, 0.13, 0.5];
        let all = (0..8).map(|i| match i % 2 {
            0 => (high[i / 2], 0.06, 0.0),
            _ => (low[i / 2], rest[i / 2], curve),
        });
        let all: Vec<_> = all.collect();
        with(
            stages(&all),
            json!({"loop": true, "loop_start": 1, "loop_end": 8}),
        )
    };
    sound(
        bank,
        v,
        126,
        1,
        "Laughing",
        json!({
            "gain": 0.66, "chorus": 0.5,
            "set": {
                "Cords": {"detune_oct": 0, "saw": 1, "fm": 0.04},
                "Breath": {"a_amount": 0.3},
                "Mouth": {"vowel": 1.9, "voice": 0.5, "resonance": 1.4},
                "Pitch": with(ha([0.6, 0.5, 0.25, 0.0], [0.1, 0.0, -0.3, -0.6], 1.0), json!({"gain": 0.2})),
                "Word": {"gain": 0},
                "Level": ha([1.0, 0.95, 0.8, 0.65], [0.0; 4], 2.5),
                "Luck": {"depth": 0.2, "rate": 3},
            },
        }),
    );
    let cry = stages(&[
        (0.0, 0.001, 0.0),
        (0.9, 0.25, 2.0),
        (1.0, 0.5, 0.0),
        (0.2, 0.7, -1.0),
    ]);
    let cry_level = stages(&[(1.0, 0.06, 0.0), (0.9, 0.9, 0.0), (0.0, 0.5, 0.0)]);
    sound(
        bank,
        v,
        126,
        2,
        "Screaming",
        json!({
            "gain": 0.861, "chorus": 0.5,
            "set": {
                "Cords": {"detune_oct": 1, "detune_semi": 4, "saw": 1, "fm": 0.1},
                "Breath": {"a_amount": 0.15},
                "Mouth": {"vowel": 1.7, "voice": 1, "resonance": 1.3},
                "Pitch": with(cry, json!({"sustain": 0, "gain": 0.2})),
                "Word": {"gain": 0},
                "Level": with(cry_level, json!({"sustain": 0})),
                "Luck": {"depth": 0.12, "rate": 11},
            },
        }),
    );
}
