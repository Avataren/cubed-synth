//! What the player needs to know about a patch, read from its JSON text
//! without parsing its audio.
//!
//! A song's patch is the DAW's `Patch` JSON (`{metadata, synthState,
//! audioAssets}`), kept in the model as text. The sound engine reads it in full
//! (`cubed_dsp`'s patch loader); [`PatchInfo`] is the little the sequencer and
//! the voice bank decide *before* an engine exists: how many voices the DAW
//! would give the instrument, how long a released note rings, whether the
//! instrument glides, the macros' starting values, and how long the effects
//! keep sounding after the last note (so an engine is not put to sleep with an
//! echo still to come).
//!
//! The reading is lenient: a patch with an odd shape gets the defaults, not an
//! error, and `audioAssets` is skipped (its base64 is never copied; only the
//! `duration` of an impulse response is picked up).

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use serde::de::{self, DeserializeOwned, Deserializer, MapAccess, Visitor};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::Value;

use super::playing::{Kit, Playing};

/// A hall or plate reverb rings at most this long (the generator clamps its
/// decay time to 0.1..=10 s; so does the estimate of every effect).
const MAX_EFFECT_TAIL_S: f64 = 10.0;
/// An echo or reverb is "gone" when it has fallen 60 dB.
const DECAY_60_DB: f64 = 0.001;

/// What is read of a patch: see the module docs.
#[derive(Clone, Debug, PartialEq)]
pub struct PatchInfo {
    /// `metadata.id`.
    pub id: String,
    /// `metadata.name`.
    pub name: String,
    /// `metadata.instrumentType` as written (`synth`, `sampler`, legacy `mod`).
    pub instrument_type: Option<String>,
    /// Voices the DAW allocates: `layout.voiceCount ?? layout.voices.length ??
    /// 8`, held to 1..=8 (one pooled engine of 8 voices is the most).
    pub daw_voices: usize,
    /// The longest envelope release in milliseconds, plus the DAW's 100 ms
    /// buffer when above 0 (`PooledInstrument.maxReleaseTimeMs`); 0 for none.
    /// A string or a comb that no envelope closes rings on by itself: longer
    /// than any release, it is what counts.
    pub max_release_ms: f64,
    /// Whether any glide is active with a time above 0 (the DAW's
    /// `hasActivePortamento`): a portamento instrument does not pulse its gate
    /// when a note steals a voice.
    pub portamento: bool,
    /// `synthState.macros.values`, the four macros' starting values (0..=1;
    /// missing = 0).
    pub macro_values: [f32; 4],
    /// How long the active effects (delay, chorus, reverb, convolver) keep
    /// sounding after their input stops, in seconds (the longest of them, each
    /// at most 10 s). An estimate that errs long: 0 when no effect is active.
    pub effect_tail_s: f64,
    /// Whether a gate of a single sample is a note to be heard: an envelope with a
    /// `shape` starts at once, and a module may be struck or plucked by its gate. No
    /// patch from before those has either, and its envelopes barely move in a sample.
    pub gate_strikes: bool,
    /// The patch's own `playing`; `None` when it has none or one that cannot be read. What
    /// to play it with is [`how_it_plays`](PatchInfo::how_it_plays).
    pub playing: Option<Playing>,
    /// The drum kit the patch carries. (The patch around it is one of its sounds.)
    pub kit: Option<Arc<Kit>>,
    /// Why its `playing` or its `kit` cannot be read (`"playing": gain 99 is not 0 to 16`).
    pub problems: Vec<String>,
}

impl PatchInfo {
    /// Reads `patch_json` (a patch object). Errors only when the text is not a
    /// JSON object; everything missing or malformed inside takes its default.
    pub fn parse(patch_json: &str) -> Result<PatchInfo, String> {
        // (serde would read a JSON array into the struct field by field.)
        if !patch_json.trim_start().starts_with('{') {
            return Err("this patch is not a patch object: expected a JSON object".to_owned());
        }
        let wire: Wire = serde_json::from_str(patch_json)
            .map_err(|e| format!("this patch is not a patch object: {e}"))?;
        let state = &wire.synth_state;
        let meta = &wire.metadata;

        let layout = state.get("layout");
        let voices = layout
            .and_then(|l| l.get("voiceCount"))
            .and_then(Value::as_f64)
            .or_else(|| {
                layout
                    .and_then(|l| l.get("voices"))
                    .and_then(Value::as_array)
                    .map(|v| v.len() as f64)
            })
            .unwrap_or(8.0);
        let daw_voices = voices.clamp(1.0, 8.0).floor() as usize;

        let mut max_release_ms = 0.0f64;
        if let Some(envelopes) = state.get("envelopes").and_then(Value::as_object) {
            for env in envelopes.values() {
                if let Some(release) = env.get("release").and_then(Value::as_f64) {
                    max_release_ms = max_release_ms.max(release * 1000.0);
                }
            }
        }
        max_release_ms = max_release_ms.max(own_ring(state) * 1000.0);
        if max_release_ms > 0.0 {
            max_release_ms += 100.0;
        }

        let portamento = state
            .get("glides")
            .and_then(Value::as_object)
            .is_some_and(|glides| {
                glides.values().any(|g| {
                    let active = g.get("active").is_some_and(truthy);
                    let time = g.get("time").and_then(Value::as_f64).unwrap_or(0.0);
                    active && time > 0.0
                })
            });

        let mut macro_values = [0.0f32; 4];
        if let Some(values) = state
            .get("macros")
            .and_then(|m| m.get("values"))
            .and_then(Value::as_array)
        {
            for (slot, v) in macro_values.iter_mut().zip(values) {
                *slot = v.as_f64().unwrap_or(0.0) as f32;
            }
        }

        let any = |map: &str, test: fn(&Value) -> bool| {
            state
                .get(map)
                .and_then(Value::as_object)
                .is_some_and(|nodes| nodes.values().any(test))
        };
        let gate_strikes =
            any("envelopes", |e| field(e, "shape") != 0.0) || any("modules", |_| true);

        let mut problems = Vec::new();
        let mut playing = None;
        // (`null` is how a tool says "none".)
        if let Some(raw) = wire.playing.filter(|raw| raw.get() != "null") {
            match serde_json::from_str::<Value>(raw.get())
                .map_err(|e| e.to_string())
                .and_then(|v| Playing::read(&v))
            {
                Ok(p) => playing = Some(p),
                Err(e) => problems.push(format!("\"playing\": {e}")),
            }
        }
        let mut kit = None;
        if let Some(raw) = wire.kit.filter(|raw| raw.get() != "null") {
            match Kit::read(raw.get()) {
                Ok(k) => kit = Some(Arc::new(k)),
                Err(e) => problems.push(format!("\"kit\": {e}")),
            }
        }

        Ok(PatchInfo {
            id: meta
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            name: meta
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            instrument_type: meta
                .get("instrumentType")
                .and_then(Value::as_str)
                .map(str::to_owned),
            daw_voices,
            max_release_ms,
            portamento,
            macro_values,
            effect_tail_s: effect_tail(state, &wire.audio_assets),
            gate_strikes,
            playing,
            kit,
            problems,
        })
    }

    /// How keys and clip notes play the patch: its own `playing`, or what a patch without one
    /// means.
    pub fn how_it_plays(&self) -> Playing {
        self.playing
            .clone()
            .unwrap_or_else(|| Playing::absent(self.daw_voices))
    }

    /// How long after its last note an instrument of this patch can still be
    /// heard: the longest release plus the effects' tails, in seconds.
    pub fn tail_seconds(&self) -> f64 {
        self.max_release_ms / 1000.0 + self.effect_tail_s
    }
}

/// JavaScript truthiness of a JSON value (`!!glide.active`).
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// How many repeats of a loop with `feedback` it takes to fall 60 dB (0 when
/// there is no feedback; capped so a feedback of 1 stays finite).
fn repeats_to_silence(feedback: f64) -> f64 {
    let fb = feedback.clamp(0.0, 0.99);
    if fb <= 0.0 {
        0.0
    } else {
        (DECAY_60_DB.ln() / fb.ln()).ceil()
    }
}

fn field(v: &Value, key: &str) -> f64 {
    v.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

/// The seconds a loop that keeps `gain` of the sound each round, `rounds` times a
/// second, takes to fall 60 dB.
fn loop_ring(gain: f64, rounds: f64) -> f64 {
    let gain = gain.clamp(0.0, 0.995);
    if gain <= 0.0 {
        0.0
    } else {
        DECAY_60_DB.ln() / gain.ln() / rounds.max(1.0)
    }
}

/// How long the filter with this state rings by itself: a comb.
fn filter_ring(state: &Value) -> f64 {
    const COMB: f64 = 7.0;
    if field(state, "filter_type") != COMB {
        return 0.0;
    }
    // A comb that follows the keys rings longer the lower the note: as if for an
    // A two octaves under the one it is tuned at.
    let tracking = field(state, "keytracking").clamp(0.0, 1.0);
    let pitch = field(state, "comb_frequency") * (1.0 - 0.75 * tracking);
    loop_ring(field(state, "resonance"), pitch)
}

/// How long the module of this type and state rings by itself. One that does says
/// so with a parameter in seconds: `release`, after the gate, or else a `decay` (or
/// several, `noise_decay`) from the start of the note.
fn module_ring(node_type: &str, state: &Value) -> f64 {
    let Some(settings) = state.as_object() else {
        return 0.0;
    };
    if node_type == "zdf_filter" {
        // Its two combs: 10 ms to 30 s over the range of the resonance.
        return if field(state, "model") >= 4.0 {
            0.01 * (11.55 * field(state, "resonance").clamp(0.0, 1.0)).exp2()
        } else {
            0.0
        };
    }
    match node_type {
        "sid" => return sid_ring(state),
        "opl" => return opl_ring(state),
        _ => {}
    }
    let undamped = settings.get("damper").is_some_and(|d| !truthy(d));
    match settings.get("release").and_then(Value::as_f64) {
        Some(release) if !undamped => release,
        _ => settings
            .iter()
            .filter(|(key, _)| *key == "decay" || key.ends_with("_decay"))
            .filter_map(|(_, value)| value.as_f64())
            .fold(0.0, f64::max),
    }
}

/// The C64 chip's release is a register, 0 to 15: these times from the full level to nothing, in
/// its data sheet.
fn sid_ring(state: &Value) -> f64 {
    const MS: [u32; 16] = [
        6, 24, 48, 72, 114, 168, 204, 240, 300, 750, 1500, 2400, 3000, 9000, 15_000, 24_000,
    ];
    // (A patch says what is not as the node has it, or all of it.)
    let release = state.get("release").and_then(Value::as_f64).unwrap_or(5.0);
    f64::from(MS[release.clamp(0.0, 15.0) as usize]) / 1000.0
}

/// The AdLib chip's is one too, with half the time for every step up: the longest of the operators
/// that are heard.
fn opl_ring(state: &Value) -> f64 {
    let is = |key: &str| field(state, key) as i64;
    let both = |key: &str| is(key) != 0;
    let heard = match (is("drum"), is("mode")) {
        (0, 1) => match (both("connection"), both("connection2")) {
            (false, false) => [false, false, false, true],
            (true, false) => [true, false, false, true],
            (false, true) => [false, true, false, true],
            (true, true) => [true, false, true, true],
        },
        (0, 2) => [both("connection"), true, both("connection2"), true],
        (0 | 1, _) => [is("drum") == 0 && both("connection"), true, false, false],
        _ => [true, false, false, false],
    };
    (1..=4)
        .filter(|op| heard[op - 1])
        .map(
            |op| match state.get(format!("op{op}_release")).and_then(Value::as_f64) {
                // (The node lets go of one that has none, which would sound for ever.)
                Some(release) if release < 1.0 => 8.0,
                Some(release) => release.min(15.0),
                None => 7.0,
            },
        )
        .map(|release| 39.3 / (release - 1.0).exp2())
        .fold(0.0, f64::max)
}

/// How long a voice is heard after its gate through what rings in it, in seconds
/// (at most 10; 0 when nothing does, or an envelope closes behind it). An estimate:
/// it decides when a released voice counts as free, not when it stops.
fn own_ring(state: &Value) -> f64 {
    const GAIN: u64 = 17;
    let layout = state.get("layout");
    let voice = layout.and_then(|l| {
        l.get("canonicalVoice")
            .filter(|v| v.is_object())
            .or_else(|| l.get("voices")?.get(0))
    });
    let Some(nodes) = voice
        .and_then(|v| v.get("nodes"))
        .and_then(Value::as_object)
    else {
        return 0.0;
    };
    let of = |map: &str, id: &str| state.get(map).and_then(|m| m.get(id));
    let mut ringing = Vec::new();
    for (node_type, list) in nodes {
        for id in list.as_array().into_iter().flatten().filter_map(id_of) {
            let ring = match of("filters", id).or_else(|| of("modules", id)) {
                Some(s) if s.get("active").is_some_and(|a| !truthy(a)) => 0.0,
                Some(s) if node_type == "filter" => filter_ring(s),
                Some(s) => module_ring(node_type, s),
                None => 0.0,
            };
            if ring > 0.0 && ring.is_finite() {
                ringing.push((id, ring));
            }
        }
    }
    if ringing.is_empty() {
        return 0.0;
    }

    let edges: Vec<(&str, &str, bool)> = voice
        .and_then(|v| v.get("connections"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let from = c.get("fromId").and_then(Value::as_str)?;
            let to = c.get("toId").and_then(Value::as_str)?;
            // An envelope that multiplies a node's level (`VCA`, 0).
            let closes = c.get("target").and_then(Value::as_u64) == Some(GAIN)
                && c.get("modulationType").and_then(Value::as_i64) == Some(0)
                && of("envelopes", from).is_some_and(|e| e.get("active").is_none_or(truthy));
            Some((from, to, closes))
        })
        .collect();
    let closed = |id: &str| edges.iter().any(|(_, to, closes)| *closes && *to == id);
    let mixers: Vec<&str> = nodes
        .get("mixer")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(id_of)
        .collect();
    // Whether the sound of a node gets out: along the wires, not through a level
    // that an envelope closes.
    let heard = |start: &str| {
        let mut reached = vec![start];
        let mut next = 0;
        while let Some(&node) = reached.get(next) {
            next += 1;
            // (The classic filter has no level to close.)
            if closed(node) && of("filters", node).is_none() {
                continue;
            }
            if mixers.contains(&node) {
                return true;
            }
            for (_, to, _) in edges.iter().filter(|(from, _, _)| *from == node) {
                if !reached.contains(to) {
                    reached.push(to);
                }
            }
        }
        false
    };
    ringing
        .into_iter()
        .filter(|(id, _)| heard(id))
        .map(|(_, ring)| ring)
        .fold(0.0, f64::max)
        .min(MAX_EFFECT_TAIL_S)
}

fn id_of(node: &Value) -> Option<&str> {
    node.get("id").and_then(Value::as_str)
}

/// The longest tail of the patch's active effects (the DAW's fixed chain:
/// chorus 10000, delay 10001, freeverb 10002, convolver 10003; the limiter,
/// compressor, saturation and bitcrusher ring nothing).
fn effect_tail(state: &Value, assets: &Option<Assets>) -> f64 {
    let mut tail = 0.0f64;
    let each = |key: &str| {
        state
            .get(key)
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|m| m.iter())
            .filter(|(_, v)| v.get("active").is_some_and(truthy))
            .map(|(id, v)| (id.clone(), v))
            .collect::<Vec<_>>()
    };
    // delay: the delay line, repeated until the feedback has faded it.
    for (_, d) in each("delays") {
        if field(d, "wetMix") > 0.0 {
            let t = if d.get("tempo_sync").is_some_and(truthy) {
                // A note of the song, whose tempo is not known here: as long as the line.
                2.0
            } else {
                field(d, "delayMs").max(0.0) / 1000.0
            };
            tail = tail.max(t * (1.0 + repeats_to_silence(field(d, "feedback"))));
        }
    }
    // chorus: its modulated delay and feedback.
    for (_, c) in each("choruses") {
        if field(c, "mix") > 0.0 {
            let t = (field(c, "baseDelayMs") + field(c, "depthMs")).max(0.0) / 1000.0;
            tail = tail.max(t * (1.0 + repeats_to_silence(field(c, "feedback"))));
        }
    }
    // freeverb: eight combs of up to 1617 samples at 44.1 kHz with the room
    // size as their feedback: a 60 dB decay of `3 * delay / -log10(feedback)`.
    for (_, r) in each("reverbs") {
        if field(r, "wet") > 0.0 {
            let fb = field(r, "room_size").clamp(0.05, 0.995);
            let comb_s = 1617.0 / 44_100.0;
            tail = tail.max(3.0 * comb_s / -fb.log10());
        }
    }
    // convolver: the generator's decay time, else the impulse response's length.
    for (id, c) in each("convolvers") {
        if field(c, "wetMix") > 0.0 {
            let generated = c
                .get("generator")
                .and_then(|g| g.get("decayTime"))
                .and_then(Value::as_f64);
            let recorded = assets
                .as_ref()
                .and_then(|a| a.durations.get(&format!("impulse_response_{id}")))
                .copied()
                .flatten();
            tail = tail.max(generated.or(recorded).unwrap_or(2.0));
        }
    }
    tail.clamp(0.0, MAX_EFFECT_TAIL_S)
}

/// The patch object as read: the two small sections as values, `audioAssets`
/// as the impulse responses' durations (the base64 is skipped).
#[derive(Deserialize)]
struct Wire<'a> {
    #[serde(default, borrow)]
    playing: Option<&'a RawValue>,
    #[serde(default, borrow)]
    kit: Option<&'a RawValue>,
    #[serde(default)]
    metadata: Value,
    #[serde(default, rename = "synthState")]
    synth_state: Value,
    #[serde(default, rename = "audioAssets")]
    audio_assets: Option<Assets>,
}

struct Assets {
    /// Asset id -> `duration` seconds, when it has one.
    durations: HashMap<String, Option<f64>>,
}

#[derive(Deserialize)]
struct AssetWire {
    #[serde(default, deserialize_with = "lenient")]
    duration: Option<f64>,
}

impl<'de> Deserialize<'de> for Assets {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Assets;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an object of audio assets")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Assets, A::Error> {
                let mut durations = HashMap::new();
                while let Some(key) = map.next_key::<String>()? {
                    let asset: AssetWire = map.next_value()?;
                    durations.insert(key, asset.duration);
                }
                Ok(Assets { durations })
            }
        }
        d.deserialize_map(V)
    }
}

/// A field whose wrong type is not an error: it reads as `None`.
pub(crate) fn lenient<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let value = Value::deserialize(d).map_err(de::Error::custom)?;
    Ok(T::deserialize(value).ok())
}

/// The `metadata.instrumentType` of a patch's JSON text, without reading any
/// of the rest (the DAW's slot-tag inference needs it for v1 files).
pub(crate) fn peek_instrument_type(patch_json: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Peek {
        #[serde(default)]
        metadata: Option<Meta>,
    }
    #[derive(Deserialize)]
    struct Meta {
        #[serde(default, rename = "instrumentType", deserialize_with = "lenient")]
        instrument_type: Option<String>,
    }
    serde_json::from_str::<Peek>(patch_json)
        .ok()?
        .metadata?
        .instrument_type
}
