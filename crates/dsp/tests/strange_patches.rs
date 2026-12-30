//! Patches from strangers: a damaged or hostile file is refused or played, but it
//! never panics, hangs, takes all the memory or leaves an engine that puts out
//! anything but numbers.
#![cfg(feature = "native-host")]

mod common;
use common::*;
use cubed_dsp::audio_engine::native::AudioEngine;
use cubed_dsp::catalog::{all_specs, node_spec};
use cubed_dsp::patch_edit::PatchDoc;
use cubed_dsp::seed::with_deterministic;
use cubed_dsp::AutomationFrame;
use serde_json::{json, Value};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::Instant;

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % sides.max(1)
    }

    fn of<'a, T>(&mut self, list: &'a [T]) -> &'a T {
        &list[self.roll(list.len())]
    }
}

/// A WAV of `samples` with the header's fields as given.
fn wav(rate: u32, channels: u16, bits: u16, format: u16, data: &[u8]) -> Vec<u8> {
    let align = channels.wrapping_mul(bits / 8);
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + data.len() as u32).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0");
    wav.extend(format.to_le_bytes());
    wav.extend(channels.to_le_bytes());
    wav.extend(rate.to_le_bytes());
    wav.extend(rate.wrapping_mul(align as u32).to_le_bytes());
    wav.extend(align.to_le_bytes());
    wav.extend(bits.to_le_bytes());
    wav.extend(b"data");
    wav.extend((data.len() as u32).to_le_bytes());
    wav.extend(data);
    wav
}

fn float_wav(rate: u32, samples: impl Iterator<Item = f32>) -> Vec<u8> {
    let data: Vec<u8> = samples.flat_map(f32::to_le_bytes).collect();
    wav(rate, 1, 32, 3, &data)
}

fn asset(kind: &str, node: &str, wav: &[u8]) -> Value {
    use base64::Engine;
    let text = base64::engine::general_purpose::STANDARD.encode(wav);
    json!({
        "id": format!("{kind}_{node}"), "type": kind, "base64Data": text,
        "sampleRate": 44_100, "channels": 1,
    })
}

/// A sampler and a wavetable oscillator next to the oscillator, a convolver with
/// an impulse response, and audio for all three.
fn patch_with_audio() -> Value {
    const SAMPLER: &str = "00000000-0000-4000-8000-000000000020";
    const TABLE: &str = "00000000-0000-4000-8000-000000000021";
    let mut patch = basic_patch(2);
    let voice = &mut patch["synthState"]["layout"]["canonicalVoice"];
    voice["nodes"]["sampler"] = json!([{"id": SAMPLER, "type": "sampler", "name": "S"}]);
    voice["nodes"]["wavetable_oscillator"] =
        json!([{"id": TABLE, "type": "wavetable_oscillator", "name": "W"}]);
    for id in [SAMPLER, TABLE] {
        for (from, to, port) in [(id, FILTER, 0), (GLIDE, id, 9), (GATE_MIXER, id, 26)] {
            voice["connections"].as_array_mut().unwrap().push(json!({
                "fromId": from, "toId": to, "target": port, "amount": 1,
                "modulationType": 2, "modulationTransformation": 0,
            }));
        }
    }
    let oscillator = patch["synthState"]["oscillators"][OSCILLATOR].clone();
    patch["synthState"]["wavetableOscillators"] = json!({TABLE: oscillator});
    patch["synthState"]["wavetableOscillators"][TABLE]["id"] = json!(TABLE);
    patch["synthState"]["samplers"] = json!({SAMPLER: {
        "id": SAMPLER, "frequency": 440, "gain": 1, "loopMode": 1, "loopStart": 0.1,
        "loopEnd": 0.9, "rootNote": 60, "triggerMode": 1, "active": true,
    }});
    patch["synthState"]["convolvers"] =
        json!({"10003": {"id": "10003", "wetMix": 0.4, "active": true}});
    let tone = |n: usize| (0..n).map(|i| (i as f32 * 0.05).sin() * 0.5);
    patch["audioAssets"] = json!({
        "a": asset("sample", SAMPLER, &float_wav(44_100, tone(3_000))),
        "b": asset("wavetable", TABLE, &float_wav(48_000, tone(4 * 2_048))),
        "c": asset("impulse_response", "10003", &float_wav(44_100, tone(2_000))),
    });
    patch
}

fn patches() -> Vec<Value> {
    let read = |text: &str| serde_json::from_str::<Value>(text).unwrap();
    let mut patches = vec![
        basic_patch(3),
        patch_with_audio(),
        read(include_str!("real_patch.json")),
    ];
    let bank = read(include_str!("fixtures/daw_patches.json"));
    patches.extend(bank["patches"].as_array().unwrap().iter().cloned());
    patches
}

/// The paths of all values under `value`.
fn paths(value: &Value, at: &mut String, out: &mut Vec<String>) {
    let mut visit = |key: &str, value: &Value| {
        let length = at.len();
        at.push('/');
        at.push_str(key);
        out.push(at.clone());
        paths(value, at, out);
        at.truncate(length);
    };
    match value {
        Value::Array(list) => {
            for (i, v) in list.iter().enumerate() {
                visit(&i.to_string(), v);
            }
        }
        Value::Object(map) => map.iter().for_each(|(k, v)| visit(k, v)),
        _ => {}
    }
}

const NUMBERS: [f64; 18] = [
    0.0, -0.0, 1.0, -1.0, 2.0, 7.0, 0.5, 1e-9, 1e-40, 100.0, -1000.0, 20_000.0, 1e5, 1e9, -1e9,
    1e30, 1e39, -1e39,
];

/// Damages `patch` in one place and says how.
fn damage(patch: &mut Value, dice: &mut Dice) -> String {
    let mut all = Vec::new();
    paths(&patch["synthState"], &mut "/synthState".into(), &mut all);
    let number = |dice: &mut Dice| {
        let x = *dice.of(&NUMBERS);
        if x.fract() == 0.0 && x.abs() < 1e12 {
            json!(x as i64)
        } else {
            json!(x)
        }
    };
    let voice = "/synthState/layout/canonicalVoice";
    match dice.roll(12) {
        // Another number (most often) or anything else, somewhere.
        0..=5 => {
            let numbers: Vec<&String> = all
                .iter()
                .filter(|p| patch.pointer(p).is_some_and(Value::is_number))
                .collect();
            let at = (*dice.of(&numbers)).clone();
            let to = number(dice);
            let what = format!("{at} = {to}");
            *patch.pointer_mut(&at).unwrap() = to;
            what
        }
        6 => {
            let at = dice.of(&all).clone();
            let others = [json!(null), json!({}), json!([]), json!(""), json!(true)];
            let to = dice.of(&others).clone();
            let what = format!("{at} = {to}");
            *patch.pointer_mut(&at).unwrap() = to;
            what
        }
        7 => {
            let at = dice.of(&all).clone();
            let (parent, key) = at.rsplit_once('/').unwrap();
            match patch.pointer_mut(parent) {
                Some(Value::Object(map)) => drop(map.remove(key)),
                Some(Value::Array(list)) => drop(list.remove(key.parse().unwrap())),
                _ => {}
            }
            format!("no {at}")
        }
        // Wires anywhere, to any port: circles, control into audio, twice the same.
        8 | 9 => {
            let ids: Vec<String> = all
                .iter()
                .filter(|p| p.starts_with(&format!("{voice}/nodes/")) && p.ends_with("/id"))
                .filter_map(|p| patch.pointer(p)?.as_str().map(str::to_owned))
                .collect();
            let Some(wires) = patch
                .pointer_mut(&format!("{voice}/connections"))
                .and_then(Value::as_array_mut)
                .filter(|_| !ids.is_empty())
            else {
                return "no voice".into();
            };
            let mut what = String::from("wires");
            for _ in 0..1 + dice.roll(6) {
                let mut wire = json!({
                    "fromId": dice.of(&ids), "toId": dice.of(&ids), "target": dice.roll(34),
                    "amount": number(dice), "modulationType": dice.roll(3),
                    "modulationTransformation": dice.roll(4),
                });
                if dice.roll(3) == 0 {
                    wire["fromPort"] = json!(dice.roll(34));
                }
                what += &format!(" {wire}");
                wires.push(wire);
            }
            what
        }
        // More nodes of a type there is, with the id of another or none.
        10 => {
            let Some(nodes) = patch
                .pointer_mut(&format!("{voice}/nodes"))
                .and_then(Value::as_object_mut)
            else {
                return "no nodes".into();
            };
            let types: Vec<String> = nodes.keys().cloned().collect();
            let Some(from) = (!types.is_empty()).then(|| dice.of(&types).clone()) else {
                return "no nodes".into();
            };
            let to = dice.of(&types).clone();
            let copies = nodes[&from].as_array().cloned().unwrap_or_default();
            if let Some(list) = nodes[&to].as_array_mut() {
                list.extend(copies);
            }
            format!("{from} also as {to}")
        }
        // Bytes of a recording.
        _ => {
            use base64::Engine;
            let base64 = base64::engine::general_purpose::STANDARD;
            let Some(assets) = patch["audioAssets"].as_object_mut() else {
                return "no audio".into();
            };
            let keys: Vec<String> = assets.keys().cloned().collect();
            if keys.is_empty() {
                return "no audio".into();
            }
            let key = dice.of(&keys);
            let asset = &mut assets[key];
            let Some(mut bytes) = asset["base64Data"]
                .as_str()
                .and_then(|t| base64.decode(t).ok())
            else {
                return "no bytes".into();
            };
            let mut what = format!("audio {key}:");
            for _ in 0..1 + dice.roll(4) {
                let near = if dice.roll(4) == 0 { bytes.len() } else { 48 };
                let at = dice.roll(near.min(bytes.len()));
                let to = *dice.of(&[0, 1, 2, 3, 8, 24, 32, 127, 128, 255]);
                bytes[at] = to;
                what += &format!(" [{at}] = {to}");
            }
            asset["base64Data"] = json!(base64.encode(bytes));
            what
        }
    }
}

/// Loads `patch` and plays notes on it; the error is what must not happen.
fn try_out(patch: &Value, dice: &mut Dice) -> Result<bool, String> {
    let rate = *dice.of(&[48_000.0, 48_000.0, 44_100.0, 8_000.0, 96_000.0]);
    let block = *dice.of(&[128, 128, 32, 100]);
    let mut engine = AudioEngine::new_empty(rate, 1, block);
    let text = patch.to_string();
    let Ok(voices) = with_deterministic(3, || engine.init_with_patch(&text)) else {
        return Ok(false);
    };
    let mut frame = AutomationFrame::with_dimensions(voices, 4, block);
    let (mut l, mut r) = (vec![0.0; block], vec![0.0; block]);
    for at in 0..45 {
        for voice in 0..voices {
            let gate = (voice < 2 && !(15..25).contains(&at)) as u32 as f32;
            let pitch = [65.0, 440.0, 4_000.0][at / 15];
            frame.set_voice_values(voice, gate, pitch, 1.0, 0.8);
        }
        engine.process_with_frame_instrument(&frame, &mut l, &mut r);
        if let Some(x) = l.iter().chain(&r).find(|x| !(x.abs() < 1e8)) {
            return Err(format!("{x} in block {at}"));
        }
    }
    Ok(true)
}

#[test]
fn the_patches_play_as_they_are() {
    for patch in patches() {
        let played = try_out(&patch, &mut Dice(1));
        assert_eq!(played, Ok(true), "{}", patch["metadata"]["name"]);
    }
}

/// `CUBED_FUZZ_RUNS=100000 CUBED_FUZZ_FROM=1000` for a night's worth of others.
#[test]
fn damaged_patches_are_refused_or_played() {
    let number = |name: &str| std::env::var(name).ok().and_then(|n| n.parse::<u64>().ok());
    let from = number("CUBED_FUZZ_FROM").unwrap_or(0);
    let runs = number("CUBED_FUZZ_RUNS").unwrap_or(400);
    let patches = patches();
    let (mut played, mut bad, mut slowest) = (0, Vec::new(), (0.0, String::new()));
    for seed in from..from + runs {
        let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        dice.roll(2);
        let mut patch = dice.of(&patches).clone();
        if dice.roll(4) == 0 {
            patch["synthState"]["oversampling"] = json!(2);
        }
        let mut what = format!("seed {seed}, {}", patch["metadata"]["name"]);
        for _ in 0..1 + dice.roll(3) {
            what += "\n  ";
            what += &damage(&mut patch, &mut dice);
        }
        let start = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| try_out(&patch, &mut dice)));
        let took = start.elapsed().as_secs_f64();
        match result {
            Ok(Ok(sounded)) => played += sounded as u64,
            Ok(Err(e)) => bad.push(format!("{e}: {what}")),
            Err(_) => bad.push(format!("panic: {what}")),
        }
        if took > slowest.0 {
            slowest = (took, what);
        }
    }
    let (took, what) = slowest;
    println!("{played} of {runs} played; the slowest took {took:.2} s: {what}");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    assert!(played * 4 > runs, "most were refused: {played} of {runs}");
}

/// The nodes of a type get the name of one that there is not, or of another one.
fn rename_a_type(patch: &mut Value, dice: &mut Dice) -> String {
    let nodes = patch.pointer_mut("/synthState/layout/canonicalVoice/nodes");
    let Some(nodes) = nodes.and_then(Value::as_object_mut) else {
        return "no nodes".into();
    };
    let types: Vec<String> = nodes.keys().cloned().collect();
    if types.is_empty() {
        return "no nodes".into();
    }
    let from = dice.of(&types).clone();
    let to = match dice.roll(4) {
        0 => dice.of(&types).clone(),
        1 => String::new(),
        _ => "granulator".into(),
    };
    let list = nodes.remove(&from).unwrap();
    nodes.insert(to.clone(), list);
    format!("{from} named '{to}'")
}

/// Asks a document everything an editor asks, and tries `edits` operations on it.
fn edit_at_random(patch: &Value, edits: usize, dice: &mut Dice) -> bool {
    let Ok(mut doc) = PatchDoc::from_value(patch.clone()) else {
        return false;
    };
    let mut ids: Vec<String> = doc.nodes().into_iter().map(|n| n.id).collect();
    ids.extend(doc.effect_chain());
    ids.push("nobody".into());
    let types: Vec<&str> = all_specs().map(|s| s.type_name).collect();
    if dice.roll(2) == 0 {
        let _ = doc.apply(&json!({"op": "set_history", "steps": 8}));
    }
    for _ in 0..edits {
        let id = dice.of(&ids).clone();
        let spec = doc.node_type(&id).and_then(|t| node_spec(&t));
        let keys: Vec<&str> = spec.iter().flat_map(|s| s.params).map(|p| p.key).collect();
        let key = match keys.is_empty() {
            true => "active",
            false => *dice.of(&keys),
        };
        let (other, port, to_port) = (dice.of(&ids).clone(), dice.roll(34), dice.roll(34));
        let value = json!(*dice.of(&NUMBERS));
        let (index, more) = (dice.roll(5), dice.roll(5));
        let wire = |op: &str| {
            json!({"op": op, "from": id, "from_port": port, "to": other, "to_port": to_port,
                   "amount": value})
        };
        let route = |op: &str| {
            json!({"op": op, "macro": index, "target": id, "port": port, "amount": value,
                   "key": key})
        };
        let op = match dice.roll(24) {
            0..=4 => json!({"op": "set_param", "id": id, "key": key, "value": value}),
            5 => json!({"op": "add_node", "type": dice.of(&types)}),
            6 => json!({"op": "remove_node", "id": id}),
            7 => json!({"op": "rename_node", "id": id, "name": "x"}),
            8 | 9 => wire("connect"),
            10 => wire("disconnect"),
            11 => wire("set_amount"),
            12 => json!({"op": "set_macro", "index": index, "value": value}),
            13 => route("macro_route"),
            14 => route("remove_macro_route"),
            15 => route("macro_effect"),
            16 => route("remove_macro_effect"),
            17 => json!({"op": "set_instrument_gain", "value": value}),
            18 => json!({"op": "set_dynamics", "value": value}),
            19 => json!({"op": "set_voices", "count": more}),
            20 => json!({"op": "move_effect", "from": index, "to": more}),
            21 => json!({"op": "set_name", "name": "x"}),
            22 => json!({"op": "undo"}),
            _ => json!({"op": "redo"}),
        };
        let _ = doc.apply(&op);
        let _ = (doc.get_param(&id, key), doc.get_param(&id, "active"));
        let _ = (doc.node_state(&id), doc.connections(), doc.effects());
    }
    for query in ["sample_info", "wavetable_info", "wavetable", "history"] {
        for id in &ids {
            let _ = doc.query(&json!({"query": query, "node": id, "id": id}));
        }
    }
    let _ = (doc.notes_follow_tempo(), doc.validate(), doc.name());
    let _ = (doc.macro_values(), doc.macro_routes(), doc.macro_effects());
    let _ = (doc.instrument_gain(), doc.oversampling(), doc.dynamics());
    PatchDoc::from_json(&doc.to_json()).is_ok()
}

/// An editor asks more of a document than an engine that plays it. With `CUBED_FUZZ_RUNS`, too.
#[test]
fn damaged_patches_are_read_and_edited_without_a_panic() {
    let number = |name: &str| std::env::var(name).ok().and_then(|n| n.parse::<u64>().ok());
    let from = number("CUBED_FUZZ_FROM").unwrap_or(0);
    let runs = number("CUBED_FUZZ_RUNS").unwrap_or(400);
    let patches = patches();
    let (mut opened, mut bad) = (0, Vec::new());
    for seed in from..from + runs {
        let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5eed);
        dice.roll(2);
        let mut patch = dice.of(&patches).clone();
        let mut what = format!("seed {seed}, {}", patch["metadata"]["name"]);
        for _ in 0..1 + dice.roll(3) {
            what += "\n  ";
            what += &match dice.roll(3) {
                0 => rename_a_type(&mut patch, &mut dice),
                _ => damage(&mut patch, &mut dice),
            };
        }
        let edited = catch_unwind(AssertUnwindSafe(|| edit_at_random(&patch, 30, &mut dice)));
        match edited {
            Ok(fine) => opened += fine as u64,
            Err(_) => bad.push(what),
        }
    }
    println!("{opened} of {runs} opened");
    assert!(bad.is_empty(), "{} panics:\n{}", bad.len(), bad.join("\n"));
    assert!(opened * 2 > runs, "most were refused: {opened} of {runs}");
}

#[test]
fn a_recording_may_say_anything_of_itself() {
    let plain = patch_with_audio();
    let nan = [f32::NAN, f32::INFINITY, 0.5, -1e3, 1e-42, 0.25].repeat(1_500);
    let float: Vec<u8> = nan.into_iter().flat_map(f32::to_le_bytes).collect();
    let mut played = 0;
    let encodings = [(8, 1), (16, 1), (24, 1), (32, 1), (32, 3), (0, 3), (64, 3)];
    let rates = [0, 1, 50, 3_000_000, u32::MAX].map(|rate| (rate, 1, 16, 1));
    let channels = [0, 1, 2, 7, u16::MAX].map(|channels| (44_100, channels, 32, 3));
    let encodings = encodings.map(|(bits, format)| (48_000, 1, bits, format));
    for (rate, channels, bits, format) in [&rates[..], &channels, &encodings].concat() {
        let recording = wav(rate, channels, bits, format, &float);
        // One of the three at a time: a refusal must not hide the others.
        for key in ["a", "b", "c"] {
            let mut patch = plain.clone();
            let own = &mut patch["audioAssets"][key];
            let (kind, node) = own["id"].as_str().unwrap().rsplit_once('_').unwrap();
            *own = asset(kind, node, &recording);
            let start = Instant::now();
            match try_out(&patch, &mut Dice(1)) {
                Ok(sounded) => played += sounded as usize,
                Err(e) => panic!("{key} {rate} {channels} {bits} {format}: {e}"),
            }
            let took = start.elapsed().as_secs_f32();
            assert!(took < 5.0, "{key} {rate} {channels} {bits}: {took} s");
        }
    }
    assert!(played > 15, "{played} of 51 played");
}

#[test]
fn a_patch_that_asks_for_too_much_is_refused_and_not_built() {
    let load = |patch: &Value, voices: Option<usize>| {
        let mut engine = AudioEngine::new_empty(RATE, 1, BLOCK);
        let text = patch.to_string();
        let start = Instant::now();
        let result = match voices {
            None => engine.init_with_patch(&text),
            Some(n) => engine.init_with_patch_voices(&text, n).map(|_| n),
        };
        (result, start.elapsed().as_secs_f32())
    };
    // A million voices: as many as anybody has use for.
    let (voices, _) = load(&basic_patch(1_000_000), None);
    assert_eq!(voices, Ok(64));

    let voice = "/synthState/layout/canonicalVoice";
    let mut nodes = basic_patch(8);
    let mixers = nodes.pointer_mut(&format!("{voice}/nodes/mixer")).unwrap();
    for n in 0..5_000 {
        let id = format!("00000000-0000-4000-9000-{n:012}");
        mixers
            .as_array_mut()
            .unwrap()
            .push(json!({"id": id, "type": "mixer", "name": "M"}));
    }
    let mut wires = basic_patch(8);
    let list = wires.pointer_mut(&format!("{voice}/connections")).unwrap();
    let list = list.as_array_mut().unwrap();
    let wire = list[5].clone();
    list.resize(40_000, wire);
    let mut effects = basic_patch(1);
    effects["synthState"]["effectChain"] = json!(vec!["10003"; 1_000]);
    for (patch, what) in [
        (nodes, "nodes"),
        (wires, "connections"),
        (effects, "effects"),
    ] {
        let (result, took) = load(&patch, None);
        let error = result.expect_err(what);
        assert!(
            error.contains("too large") && error.contains(what),
            "{error}"
        );
        assert!(took < 1.0, "{what}: {took} s");
    }
}

#[test]
fn a_voice_that_broke_down_plays_the_next_note() {
    // Two filters in a circle: what is no number would go round for good.
    const SECOND: &str = "00000000-0000-4000-8000-000000000030";
    let mut patch = basic_patch(1);
    let voice = &mut patch["synthState"]["layout"]["canonicalVoice"];
    let second = json!({"id": SECOND, "type": "filter", "name": "Second"});
    voice["nodes"]["filter"]
        .as_array_mut()
        .unwrap()
        .push(second);
    for (from, to) in [(FILTER, SECOND), (SECOND, FILTER)] {
        voice["connections"].as_array_mut().unwrap().push(json!({
            "fromId": from, "toId": to, "target": 0, "amount": 0.5,
            "modulationType": 2, "modulationTransformation": 0,
        }));
    }
    let mut state = patch["synthState"]["filters"][FILTER].clone();
    state["id"] = json!(SECOND);
    patch["synthState"]["filters"][SECOND] = state;
    // And a macro on the cutoff.
    patch["synthState"]["macros"] = json!({"values": [0, 0, 0, 0], "routes": [{
        "macroIndex": 0, "targetId": FILTER, "targetPort": 15, "amount": 1,
        "modulationType": 2, "modulationTransformation": 0,
    }]});
    for oversampling in [1, 2] {
        patch["synthState"]["oversampling"] = json!(oversampling);
        for garbage in [f32::NAN, f32::INFINITY, f32::MAX, -1e30] {
            for lane in 0..4 {
                let mut engine = engine_with(&patch);
                let mut frame = AutomationFrame::with_dimensions(1, 4, BLOCK);
                let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
                let mut levels = [0.0; 2];
                for block in 0..200 {
                    let mut values = [1.0, 220.0, 1.0, 0.0];
                    if (60..100).contains(&block) {
                        values[lane] = garbage;
                    }
                    let [gate, pitch, velocity, cutoff] = values;
                    frame.set_voice_values(0, gate, pitch, velocity, 1.0);
                    frame.set_macro_value(0, 0, cutoff);
                    engine.process_with_frame(&frame, 1.0, &mut l, &mut r);
                    assert!(l.iter().all(|x| x.abs() < 1e6), "{lane} at {garbage}");
                    if block % 100 >= 40 && block % 100 < 60 {
                        levels[block / 100] += rms(&l) / 20.0;
                    }
                }
                let change = levels[1] / levels[0];
                assert!(
                    levels[0] > 1e-3 && (0.7..1.4).contains(&change),
                    "{oversampling}x, {lane} at {garbage}: {levels:?}"
                );
            }
        }
    }
}
