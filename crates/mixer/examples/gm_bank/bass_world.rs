//! Basses and the instruments of the world: programs 32 to 39 and 104 to 111.

use cubed_dsp::PortId::{self, CutoffMod, DetuneMod, GainMod, ParamMod1, ParamMod2, ParamMod3};
use serde_json::{json, Value};

use super::patch::{knob, By, Node, Patch};
use super::Bank;

pub fn add(bank: &mut Bank) {
    basses(bank);
    synth_basses(bank);
    plucked(bank);
    blown(bank);
}

/// The settings of the second after those of the first.
fn with(base: Value, more: Value) -> Value {
    let mut all = base;
    let map = all.as_object_mut().expect("settings");
    map.extend(more.as_object().expect("settings").clone());
    all
}

/// A low-pass after a sound. `cutoff` is where it stands for the hardest note; the
/// softest is `octaves` darker. Controllers 74 and 71 move it.
fn tone(p: &mut Patch, cutoff: f32, octaves: f32, settings: Value) -> Node {
    // The brightness adds an octave at rest, two at the top.
    let low = json!({"model": "Clean 12 dB", "cutoff": cutoff / 2f32.powf(octaves + 1.0)});
    let tone = p.add("zdf_filter", "Tone", with(low, settings));
    let velocity = p.velocity();
    p.wire(&velocity, &tone, CutoffMod, By::Add, 0.1 * octaves);
    p.knob(knob::BRIGHTNESS, &tone, CutoffMod, By::Add, 0.2);
    p.knob(knob::RESONANCE, &tone, PortId::ResonanceMod, By::Times, 2.0);
    tone
}

/// The treble of a string once more beside it. Controller 74 takes it away or doubles
/// it: a string that is plucked as hard as it can be has nothing left to open. A soft
/// stroke has little of it.
fn treble(p: &mut Patch, string: &Node, corner: f32, amount: f32) {
    let high = p.add(
        "zdf_filter",
        "Treble",
        json!({"model": "Clean 12 dB", "mode": "High", "cutoff": corner}),
    );
    let velocity = p.velocity();
    p.wire(&velocity, &high, GainMod, By::Times, 1.2);
    p.knob(knob::BRIGHTNESS, &high, GainMod, By::Times, 2.0);
    p.mono(string, &high, 1.0);
    p.out_mono(&high, amount);
}

/// No finger lands on quite the same place twice.
fn human(p: &mut Patch, string: &Node) {
    let hand = p.add("performance", "Hand", json!({}));
    let chance = (&hand, PortId::AudioOutput1);
    p.connect(chance, (string, ParamMod1), By::Add, 0.03, 0);
    p.connect(chance, (string, ParamMod3), By::Add, 0.05, 0);
}

/// A note that starts off its pitch, by about so many semitones, and slides onto it;
/// no two the same.
fn slide(p: &mut Patch, semitones: f32, seconds: f32) {
    let bend = p.add(
        "envelope",
        "Slide",
        json!({"attack": 0.0, "decay": seconds, "sustain": 0.0, "decayCurve": 0, "release": 0.05}),
    );
    let pitch = p.pitch();
    p.wire(&bend, &pitch, DetuneMod, By::Add, semitones);
    let hand = p.add("performance", "Hand", json!({}));
    let chance = (&hand, PortId::AudioOutput1);
    p.connect(chance, (&bend, ParamMod1), By::Swing, 0.6, 0);
}

// ---------------------------------------------------------------------------
// Basses

/// What the string does with the velocity is part of the sound (the rattle on the
/// frets, the pitch that a wide swing pulls up), so the level is made in there and
/// the programs have `"dynamics": 0`.
fn bass_string(p: &mut Patch, settings: Value) -> Node {
    let base = json!({
        "vel_level": 1.0, "width": 0.0, "release": 0.07, "gain": 1.0,
    });
    let string = p.add("string", "String", with(base, settings));
    human(p, &string);
    string
}

fn basses(bank: &mut Bank) {
    let mut p = Patch::new("bass_upright");
    let string = bass_string(
        &mut p,
        json!({
            "position": 0.26, "hardness": 0.35, "damping": 0.8, "decay": 4.6, "coupling": 0.45,
            "body": 0.45, "body_size": 1.5, "knock": 0.5, "noise": 0.7, "stiffness": 0.1,
            "tension": 0.1,
        }),
    );
    p.knob_down(knob::BRIGHTNESS, &string, ParamMod2, By::Add, 0.3);
    let tone = tone(&mut p, 1900.0, 2.0, json!({"key_track": 0.4}));
    p.mono(&string, &tone, 1.0);
    p.out_mono(&tone, 1.0);
    let upright = bank.patch(p);
    let on = |program: u8, patch: &str, gain: f32, set: Value| {
        json!({
            "program": program, "patch": patch, "gain": gain, "dynamics": 0, "polyphony": 6,
            "reverb": 0.25, "chorus": 0.5, "set": set,
        })
    };
    bank.program(on(32, &upright, 1.05, json!([])));

    let electric = bank.patch(electric_bass("bass_electric", 960.0, 2.0, 0.4, json!({})).0);
    bank.program(on(33, &electric, 0.8, json!([])));
    bank.program(on(
        34,
        &electric,
        0.8,
        json!([
            ["String", "position", 0.12],
            ["String", "hardness", 0.92],
            ["String", "pickup", 0.17],
            ["String", "damping", 0.41],
            ["String", "noise", 0.5],
            ["Tone", "cutoff", 350.0]
        ]),
    ));

    // The fingerboard is so near that the string sings against it (the "mwah").
    let settings = json!({
        "position": 0.065, "hardness": 0.92, "damping": 0.77, "decay": 12.0, "coupling": 0.2,
        "pickup": 0.44, "buzz": 0.27, "clearance": 0.18, "knock": 0.0, "tension": 0.0,
    });
    let fretless = bank.patch(electric_bass("bass_fretless", 900.0, 2.0, 0.4, settings).0);
    let mut entry = on(35, &fretless, 1.05, json!([]));
    entry["vibrato"] = json!({"rate": 4.8, "depth": 7, "delay": 0.45});
    entry["chorus"] = json!(1.0);
    bank.program(entry);

    // A string that is hit wide enough to clatter on the frets. The harder, the
    // nearer to the bridge: from the thumb to the finger that tears at it.
    let settings = json!({
        "position": 0.41, "hardness": 0.98, "damping": 0.5, "decay": 5.0, "coupling": 0.2,
        "pickup": 0.26, "buzz": 0.7, "clearance": 0.42, "knock": 0.38, "tension": 0.0,
        "noise": 0.9,
    });
    let (mut p, string, tone) = electric_bass("bass_slap", 12000.0, 3.0, 0.0, settings);
    let velocity = p.velocity();
    p.wire(&velocity, &string, ParamMod1, By::Add, -0.54);
    treble(&mut p, &tone, 1000.0, 0.85);
    let slap = bank.patch(p);
    bank.program(on(36, &slap, 1.05, json!([])));
    bank.program(on(
        37,
        &slap,
        0.98,
        json!([
            ["String", "damping", 0.3],
            ["String", "decay", 4.0],
            ["String", "pickup", 0.18],
            ["String", "detune_cents", 2.5],
            ["String", "buzz", 0.72],
            ["String", "clearance", 0.23]
        ]),
    ));
}

/// A string under a pickup and a tone knob (see [`tone`]).
fn electric_bass(
    name: &str,
    cutoff: f32,
    octaves: f32,
    key_track: f32,
    settings: Value,
) -> (Patch, Node, Node) {
    let mut p = Patch::new(name);
    // A solid body takes next to nothing from the string (the coupling), so it rings
    // on where the upright's is gone.
    let finger = json!({
        "position": 0.19, "hardness": 0.8, "damping": 0.35, "decay": 11.0, "coupling": 0.08,
        "pickup": 0.16, "body": 0.0, "knock": 0.05, "stiffness": 0.25, "tension": 0.08,
    });
    let string = bass_string(&mut p, with(finger, settings));
    let tone = tone(&mut p, cutoff, octaves, json!({"key_track": key_track}));
    p.mono(&string, &tone, 1.0);
    p.out_mono(&tone, 1.0);
    (p, string, tone)
}

fn synth_basses(bank: &mut Bank) {
    let build = |name: &str| {
        let mut p = Patch::new(name);
        let osc = p.add(
            "va_oscillator",
            "Osc",
            // The wave starts with the note: every attack is the same.
            json!({
                "saw": 0.8, "pulse": 0.3, "sub": 0.0, "phase_reset": true, "drift": 0.1,
                "velocity": 0.0, "gain": 1.0, "width": 0.0,
            }),
        );
        let tone = tone(
            &mut p,
            900.0,
            1.0,
            json!({"model": "Ladder 24 dB", "key_track": 0.4, "resonance": 0.25}),
        );
        let env = p.add(
            "envelope",
            "Sweep",
            json!({"attack": 0.0, "decay": 0.9, "sustain": 0.0, "release": 0.1, "decayCurve": -9}),
        );
        let depth = p.add("combine", "Depth", json!({}));
        let velocity = p.velocity();
        p.wire(&env, &depth, PortId::AudioInput0, By::Add, 1.0);
        p.wire(&velocity, &depth, PortId::AudioInput1, By::Add, 1.0);
        p.wire(&depth, &tone, CutoffMod, By::Add, 0.55);
        p.mono(&osc, &tone, 1.0);
        p.out_mono(&tone, 1.0);
        p.amp(
            "Amp",
            json!({"attack": 0.002, "decay": 0.7, "sustain": 0.25, "release": 0.06}),
        );
        p
    };
    let synth = bank.patch(build("bass_synth"));
    let on = |program: u8, gain: f32, set: Value| {
        json!({
            "program": program, "patch": synth, "gain": gain, "polyphony": 6,
            "reverb": 0.25, "chorus": 0.6, "set": set,
        })
    };
    bank.program(on(38, 1.6, json!([])));
    // An octave up, with a square an octave below it for the fundamental.
    bank.program(on(
        39,
        0.62,
        json!([
            ["Osc", "detune_oct", 1],
            ["Osc", "saw", 0.5],
            ["Osc", "pulse", 0.25],
            ["Osc", "sub", 0.75],
            ["Tone", "cutoff", 175.0],
            ["Depth", "a_amount", 0.4],
            ["Sweep", "decay", 0.5],
            ["Amp", "sustain", 0.85],
            ["Amp", "attack", 0.006]
        ]),
    ));
    // Variations, under the names that the Sound Canvas made known.
    let more =
        |bank: u8, name: &str, entry: Value| with(entry, json!({"bank": bank, "name": name}));
    let warm = on(
        38,
        0.7,
        json!([
            ["Osc", "saw", 1.0],
            ["Osc", "pulse", 0.0],
            ["Tone", "resonance", 0.4],
            ["Sweep", "decay", 0.6],
            ["Amp", "sustain", 0.6]
        ]),
    );
    bank.program(more(1, "Synth Bass 101", warm));
    let acid = on(
        38,
        0.56,
        json!([
            ["Osc", "saw", 1.0],
            ["Osc", "pulse", 0.0],
            ["Tone", "cutoff", 160.0],
            ["Tone", "resonance", 0.8],
            ["Tone", "drive", 0.3],
            ["Sweep", "decay", 0.8],
            ["Sweep", "decayCurve", -5.0],
            ["Amp", "sustain", 0.6]
        ]),
    );
    bank.program(more(8, "Acid Bass", acid));
    let rubber = on(
        39,
        0.7,
        json!([
            ["Osc", "saw", 0.0],
            ["Osc", "pulse", 1.0],
            ["Osc", "pulse_width", 0.3],
            ["Tone", "cutoff", 110.0],
            ["Tone", "resonance", 0.5],
            ["Depth", "a_amount", 0.6],
            ["Sweep", "decay", 0.35],
            ["Sweep", "decayCurve", -3.0],
            ["Amp", "sustain", 0.5]
        ]),
    );
    bank.program(more(8, "Rubber Bass", rubber));
}

// ---------------------------------------------------------------------------
// Plucked strings and tongues

fn plucked(bank: &mut Bank) {
    let on = |program: u8, patch: &str, more: Value| {
        with(
            json!({"program": program, "patch": patch, "polyphony": 8}),
            more,
        )
    };

    let mut p = Patch::new("kalimba");
    let tongue = p.add(
        "modal",
        "Tongue",
        json!({"model": "Kalimba", "vel_level": 0.0, "gain": 1.0, "stretch": 0.4, "decay": 0.42, "damping": 0.4, "hardness": 0.6, "brightness": 0.27, "noise": 0.4}),
    );
    let velocity = p.velocity();
    p.wire(&velocity, &tongue, PortId::ParamMod4, By::Add, 0.45);
    p.knob(knob::BRIGHTNESS, &tongue, PortId::ParamMod4, By::Times, 2.0);
    // The box under the thumbs: the same knock whichever tongue is plucked, so its
    // pitch undoes the key's.
    let knock = p.add(
        "modal",
        "Box",
        json!({
            "model": "Plate", "material": "Wood", "vel_level": 0.0, "decay": 1.0, "width": 0.6,
            "brightness": 0.7, "detune_semi": 4,
        }),
    );
    let key = p.add("performance", "Key", json!({}));
    p.connect(
        (&key, PortId::AudioOutput2),
        (&knock, DetuneMod),
        By::Add,
        -12.0,
        0,
    );
    p.out(&tongue, 1.0);
    p.out(&knock, 0.45);
    let kalimba = bank.patch(p);
    bank.program(on(108, &kalimba, json!({"gain": 0.8})));
}

// ---------------------------------------------------------------------------
// Blown and bowed

/// A wind or a bow with controller 74 on its brightness and the breath on its
/// pressure. `keen`: how much brighter the hardest note is than the softest, on top
/// of what the pressure does.
fn player(p: &mut Patch, brightness: f32, keen: f32, settings: Value) -> Node {
    let base = json!({"brightness": brightness - keen});
    let wind = p.add("blown_bowed", "Player", with(base, settings));
    let velocity = p.velocity();
    p.wire(&velocity, &wind, ParamMod2, By::Add, keen);
    p.knob(knob::BRIGHTNESS, &wind, ParamMod2, By::Times, 2.0);
    p.knob(knob::BREATH, &wind, ParamMod1, By::Add, 0.2);
    wind
}

fn blown(bank: &mut Bank) {
    let mut p = Patch::new("bagpipe");
    let chanter = player(
        &mut p,
        0.85,
        0.0,
        json!({
            "model": "Cone", "position": 0.25, "size": 0.6, "noise": 0.03,
            "bite": 0.0, "vel_pressure": 0.0, "pressure": 0.9, "body": 0.9, "attack": 0.02,
            "release": 0.12,
        }),
    );
    let drone = p.add(
        "va_oscillator",
        "Drone",
        json!({
            "saw": 0.0, "pulse": 1.0, "pulse_width": 0.2, "detune_oct": -1, "unison": 2,
            "detune": 6.0, "width": 0.0, "drift": 0.4, "velocity": 0.0,
        }),
    );
    let bore = p.add(
        "zdf_filter",
        "Bore",
        json!({"model": "Clean 12 dB", "cutoff": 1500.0, "resonance": 0.2, "key_track": 0.5}),
    );
    let bag = p.add(
        "envelope",
        "Bag",
        json!({"attack": 0.12, "decay": 0.0, "sustain": 1.0, "release": 0.12}),
    );
    p.mono(&drone, &bore, 1.0);
    p.wire(&bag, &drone, GainMod, By::Times, 1.0);
    p.out(&chanter, 0.8);
    p.out_mono(&bore, 0.35);
    let bagpipe = bank.patch(p);
    bank.program(json!({
        "program": 109, "patch": bagpipe, "gain": 0.6, "dynamics": 0, "polyphony": 8,
    }));

    // A violin that digs in: more hair, more bite, less of the left hand.
    let mut p = Patch::new("fiddle");
    let bow = player(
        &mut p,
        0.8,
        0.45,
        json!({
            "model": "Violin", "size": 1.0, "position": 0.8, "bite": 0.75, "pressure": 0.62,
            "vel_pressure": 0.6, "body": 1.0, "attack": 0.035, "noise": 0.08, "release": 0.16,
            "stroke": 1.6,
        }),
    );
    let hand = p.add(
        "performance",
        "Vibrato",
        json!({"rate": 6.0, "depth": 0.3, "delay": 0.25, "fade": 0.3, "human": 0.7, "drift_rate": 0.9}),
    );
    let pitch = p.pitch();
    let sway = (&hand, PortId::AudioOutput0);
    p.connect(sway, (&pitch, PortId::DetuneMod), By::Add, 0.35, 0);
    p.connect(sway, (&bow, ParamMod1), By::Add, 0.09, 0);
    p.knob(knob::WHEEL, &hand, ParamMod1, By::Add, 0.5);
    slide(&mut p, -0.35, 0.05);
    p.out(&bow, 1.0);
    let fiddle = bank.patch(p);
    bank.program(json!({
        "program": 110, "patch": fiddle, "gain": 0.59, "dynamics": 0.6, "polyphony": 8,
        "vibrato": {"wheel": 0},
    }));

    let mut p = Patch::new("shanai");
    let reed = player(
        &mut p,
        0.7,
        0.35,
        json!({
            "model": "Cone", "position": 0.93, "size": 0.79, "pressure": 0.75, "noise": 0.1,
            "body": 0.95, "attack": 0.015, "release": 0.07, "gain": 1.0,
        }),
    );
    slide(&mut p, -0.8, 0.12);
    p.out(&reed, 1.0);
    let shanai = bank.patch(p);
    bank.program(json!({
        "program": 111, "patch": shanai, "gain": 0.31, "dynamics": 0.8, "polyphony": 8,
        "vibrato": {"rate": 5.2, "depth": 18, "delay": 0.4},
    }));
}
