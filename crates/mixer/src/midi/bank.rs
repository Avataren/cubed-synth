//! The sounds of a MIDI synth: which patch plays program 5 of bank 8, and which
//! plays key 38 of drum kit 25.
//!
//! A [`MidiBank`] is one JSON document (the README's "MIDI" section shows the
//! whole format). Its `patches` are synth patches as the DAW saves them;
//! `programs` and `kits` say who plays them and how. Several programs or drums
//! may share a patch and change parameters of it, so a kit of sixty drums can be
//! made of a few patches.
//!
//! Reading a bank checks all of it, so a mistake is a message that names the
//! entry, not a silent channel in some song later. What a song asks for and the
//! bank does not have is no mistake: [`MidiBank::program`] and
//! [`MidiBank::kit`] fall back the way a sound module does.

use std::collections::HashMap;
use std::sync::OnceLock;

use cubed_dsp::catalog::{self, NodeSpec, ParamKind, ParamSpec};
use cubed_dsp::live;
use cubed_dsp::patch_edit::{NodeInfo, PatchDoc};
use cubed_midi::gm;
use cubed_tracker::native::{self, Glides, PatchInfo};
use serde_json::{json, Map, Value};

use super::sends::SendSpec;
use crate::synth::NoteLaw;

/// The most voices one program or drum can ask for.
pub const MAX_POLYPHONY: usize = native::MAX_POLYPHONY;
/// The macros of a channel whose controllers are at rest (the modulation wheel down, the
/// brightness and the resonance in the middle, no breath).
pub(crate) const MACROS_AT_REST: [f32; 4] = [0.0, 0.5, 0.5, 0.0];

/// A patch, and what this use of it changes.
#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    /// Index into the bank's patches.
    pub(crate) patch: usize,
    pub(crate) set: Vec<Override>,
}

/// One parameter of a patch, changed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Override {
    /// The node's id in the patch document.
    node: String,
    key: String,
    value: Value,
}

/// How the notes of a program or a drum are played.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Playing {
    /// Linear.
    pub gain: f32,
    /// How many notes may sound at once, those dying away included.
    pub polyphony: usize,
    /// How much of the velocity goes to the level: 1 is General MIDI's curve,
    /// `(velocity / 127)^2`, 0 plays every note at full level.
    pub dynamics: f32,
    /// A note sounds to its end however soon its key comes up.
    pub one_shot: bool,
    /// What the channel's reverb and chorus sends are multiplied by.
    pub reverb: f32,
    pub chorus: f32,
}

impl Playing {
    /// The level a velocity (1 to 127) plays at.
    pub(crate) fn level(&self, velocity: u8) -> f32 {
        let law = NoteLaw {
            gain: self.gain,
            dynamics: self.dynamics,
            tune: 1.0,
        };
        law.level(velocity.min(127) as f32 / 127.0)
    }
}

/// The vibrato a program has. The synth makes it, in the pitch, so that a patch
/// needs none of its own for the modulation wheel to work.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vibrato {
    /// Hz.
    pub rate: f32,
    /// Cents, with the wheel at rest.
    pub depth: f32,
    /// Seconds after a note starts before `depth` comes in.
    pub delay: f32,
    /// How much of the wheel's and the aftertouch's vibrato is made: 1 all of
    /// it, 0 none (a patch that does something else with macro 0).
    pub wheel: f32,
}

/// A setting of the patch's own effects that the modulation wheel moves, as an
/// organ's lever does the speed of its speaker: a macro reaches the voices only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WheelSetting {
    /// The effect and its parameter, as a live edit names them.
    pub node: u128,
    pub param: u16,
    /// Its value with the wheel at rest, and all the way up.
    pub rest: f32,
    pub full: f32,
    /// It has no values in between: it changes halfway.
    pub steps: bool,
}

/// A melodic program.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    /// The banks it is in: most and least significant byte.
    pub banks: Vec<(u8, u8)>,
    pub program: u8,
    pub name: String,
    pub sound: Sound,
    pub playing: Playing,
    /// Semitones; a fraction tunes it.
    pub transpose: f32,
    /// One note at a time, whatever the channel says.
    pub mono: bool,
    /// In mono, a note struck while another is held takes it over without a new
    /// attack.
    pub legato: bool,
    /// Seconds a note glides from the last, where the channel does not say, and which do.
    pub glide: f32,
    pub glides: Glides,
    /// Semitones the pitch wheel bends it by, until a song sets the channel's own range.
    pub bend: Option<f32>,
    /// It is blown: notes of a line go on from one another on one voice, with the breath so many
    /// dB down between them. 0: every note has a voice of its own.
    pub line: f32,
    pub vibrato: Vibrato,
    pub(crate) wheel: Vec<WheelSetting>,
}

/// How keys play one patch: what a bank says of a program beside its patch, or what a patch
/// of a song says of itself in its `playing`.
#[derive(Clone, Debug, PartialEq)]
pub struct Manner {
    pub playing: Playing,
    /// Semitones; a fraction tunes it.
    pub transpose: f32,
    pub mono: bool,
    pub legato: bool,
    pub glide: f32,
    pub glides: Glides,
    /// See [`Program::line`].
    pub line: f32,
    pub vibrato: Vibrato,
    pub(crate) wheel: Vec<WheelSetting>,
}

impl Manner {
    /// How the keys and the clip notes of a song play a patch: `info` is what the tracker
    /// read of the patch's JSON, `patch`. A `wheel` row for something the patch does not
    /// have moves nothing.
    pub fn of_patch(info: &PatchInfo, patch: &str) -> Manner {
        Manner::of_playing(&info.how_it_plays(), patch)
    }

    /// The same for settings that are not in the patch: a key's of a kit.
    pub fn of_playing(p: &native::Playing, patch: &str) -> Manner {
        let wheel = if p.wheel.is_empty() {
            Vec::new()
        } else {
            let nodes = PatchDoc::from_json(patch).map_or(Vec::new(), |doc| nodes_of(&doc));
            p.wheel
                .iter()
                .filter_map(|w| wheel_setting(&nodes, &w.node, &w.key, &w.rest, &w.full).ok())
                .collect()
        };
        Manner {
            playing: Playing {
                gain: p.gain,
                polyphony: p.polyphony,
                dynamics: p.dynamics,
                one_shot: p.one_shot,
                reverb: p.reverb,
                chorus: p.chorus,
            },
            transpose: p.transpose,
            mono: p.mono,
            legato: p.legato,
            glide: p.glide,
            glides: p.glides,
            line: p.line,
            vibrato: Vibrato {
                rate: p.vibrato.rate,
                depth: p.vibrato.depth,
                delay: p.vibrato.delay,
                wheel: p.vibrato.wheel,
            },
            wheel,
        }
    }

    /// How many notes sound at once.
    pub fn voices(&self) -> usize {
        if self.mono {
            1
        } else {
            self.playing.polyphony
        }
    }
}

impl Program {
    pub fn manner(&self) -> Manner {
        Manner {
            playing: self.playing,
            transpose: self.transpose,
            mono: self.mono,
            legato: self.legato,
            glide: self.glide,
            glides: self.glides,
            line: self.line,
            vibrato: self.vibrato,
            wheel: self.wheel.clone(),
        }
    }
}

/// One drum of a kit.
#[derive(Clone, Debug, PartialEq)]
pub struct Drum {
    pub name: String,
    pub sound: Sound,
    pub playing: Playing,
    /// The MIDI note the patch plays; a fraction tunes it.
    pub note: f32,
    /// -1 left, 1 right.
    pub pan: f32,
    /// Drums of one group cut each other off; 0 is none.
    pub group: u8,
}

/// A drum kit.
#[derive(Clone, Debug, PartialEq)]
pub struct Kit {
    pub program: u8,
    pub name: String,
    /// By key, with the drums of the kit it is based on.
    drums: Vec<Option<Drum>>,
}

impl Kit {
    pub fn drum(&self, key: u8) -> Option<&Drum> {
        self.drums.get(key as usize)?.as_ref()
    }

    /// The keys that have a drum.
    pub fn keys(&self) -> impl Iterator<Item = u8> + '_ {
        (0..128u8).filter(|key| self.drum(*key).is_some())
    }
}

/// How the synth around the patches is set up.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub reverb: SendSpec,
    pub chorus: SendSpec,
    /// What everything is multiplied by before the output stage.
    pub level: f32,
}

#[derive(Clone, Debug)]
struct BankPatch {
    name: String,
    /// The patch document.
    json: Value,
}

static GENERAL_MIDI: OnceLock<MidiBank> = OnceLock::new();

/// See the module docs.
#[derive(Clone, Debug)]
pub struct MidiBank {
    name: String,
    patches: Vec<BankPatch>,
    programs: Vec<Program>,
    kits: Vec<Kit>,
    settings: Settings,
}

impl MidiBank {
    /// The text of [`general_midi`](Self::general_midi).
    pub(super) const GENERAL_MIDI: &'static str = include_str!("general_midi.json");

    /// The bank songs play on unless told otherwise. Read once, then shared.
    ///
    /// It is the file `general_midi.json` beside this one.
    pub fn general_midi() -> &'static MidiBank {
        GENERAL_MIDI.get_or_init(|| {
            MidiBank::parse(Self::GENERAL_MIDI).expect("the bank in this crate is tested")
        })
    }

    /// The same if somebody has asked for it before.
    pub(super) fn general_midi_if_read() -> Option<&'static MidiBank> {
        GENERAL_MIDI.get()
    }

    /// Reads a bank. The error says which entry is wrong, and how.
    pub fn parse(json: &str) -> Result<MidiBank, String> {
        let root: Value =
            serde_json::from_str(json).map_err(|e| format!("the bank is not JSON: {e}"))?;
        MidiBank::read(&root)
    }

    pub(super) fn read(root: &Value) -> Result<MidiBank, String> {
        let root = Entry::new(
            root,
            "bank",
            &[
                "name", "patches", "programs", "kits", "reverb", "chorus", "level",
            ],
        )?;
        let mut patches = Patches::read(root.required("patches")?)?;

        let mut programs: Vec<Program> = Vec::new();
        for (i, value) in root.list("programs")?.iter().enumerate() {
            let program = read_program(value, i, &mut patches)?;
            for other in &programs {
                let shared = program.banks.iter().find(|b| other.banks.contains(b));
                if let Some((msb, lsb)) = shared.filter(|_| other.program == program.program) {
                    return Err(format!(
                        "programs[{i}] ({}): bank {msb}/{lsb} program {} is taken by {}",
                        program.name, program.program, other.name
                    ));
                }
            }
            programs.push(program);
        }
        let kits = read_kits(root.list("kits")?, &mut patches)?;
        let settings = Settings {
            reverb: SendSpec::read(root.get("reverb"), "reverb", SendSpec::default_reverb)?,
            chorus: SendSpec::read(root.get("chorus"), "chorus", SendSpec::default_chorus)?,
            level: root.number("level", 1.0, 0.0, 16.0)?,
        };
        Ok(MidiBank {
            name: root.text("name")?.unwrap_or("").to_string(),
            patches: patches.done(),
            programs,
            kits,
            settings,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub(super) fn set_settings(&mut self, settings: Settings) {
        self.settings = settings;
    }

    pub fn programs(&self) -> &[Program] {
        &self.programs
    }

    pub fn kits(&self) -> &[Kit] {
        &self.kits
    }

    /// What plays a melodic program. A variation the bank does not have is the
    /// main sound (bank 0), and a program it does not have at all the nearest one
    /// of its family (the eight programs General MIDI counts together). `None`
    /// is a family with nothing in it.
    pub fn program(&self, bank_msb: u8, bank_lsb: u8, program: u8) -> Option<&Program> {
        let at = |bank: (u8, u8)| {
            self.programs
                .iter()
                .find(|p| p.program == program && p.banks.contains(&bank))
        };
        at((bank_msb, bank_lsb))
            .or_else(|| at((bank_msb, 0)))
            .or_else(|| at((0, 0)))
            .or_else(|| {
                self.programs
                    .iter()
                    .filter(|p| p.banks.contains(&(0, 0)) && p.program / 8 == program / 8)
                    .min_by_key(|p| (p.program.abs_diff(program), p.program))
            })
    }

    /// The drum kit with this program number, else the standard one (program 0),
    /// else none.
    pub fn kit(&self, program: u8) -> Option<&Kit> {
        let at = |program: u8| self.kits.iter().find(|k| k.program == program);
        at(program).or_else(|| at(0))
    }

    /// The name of a sound's patch.
    pub fn patch_name(&self, sound: &Sound) -> &str {
        &self.patches[sound.patch].name
    }

    /// A sound's patch as the synth engine loads it, with the parameters this
    /// use of it changes.
    pub fn patch_json(&self, sound: &Sound) -> String {
        let patch = &self.patches[sound.patch].json;
        if sound.set.is_empty() {
            return patch.to_string();
        }
        // Both were tried when the bank was read.
        let Ok(mut doc) = PatchDoc::from_value(patch.clone()) else {
            return patch.to_string();
        };
        for set in &sound.set {
            let _ = doc.set_param(&set.node, &set.key, &set.value);
        }
        doc.to_json()
    }

    /// A program as a patch of its own, for a song or an editor: its sound, its name, the
    /// macros where a channel at rest has them and what each is called, and how it is played
    /// in the patch's `playing`, all of it written out.
    pub fn song_patch(&self, program: &Program) -> String {
        let text = self.patch_json(&program.sound);
        // The bank was read, so this is a patch.
        let Ok(doc) = PatchDoc::from_json(&text) else {
            return text;
        };
        let nodes = nodes_of(&doc);
        let used = macros_used(
            &doc,
            !program.wheel.is_empty() || program.vibrato.wheel > 0.0,
        );
        let mut patch = at_rest(doc, &program.name, &program_id(program));
        patch["editor"] = json!({ "macroNames": macro_names(used) });
        patch["playing"] = playing_json(program, &nodes);
        patch.to_string()
    }

    /// A drum kit as one patch, for a slot of a song: all its drums in the patch's `kit`. The
    /// patch around them is its snare, for a program that knows no kits.
    pub fn kit_patch(&self, kit: &Kit) -> String {
        let Some((key, drum)) = [38]
            .into_iter()
            .chain(kit.keys())
            .find_map(|key| Some((key, kit.drum(key)?)))
        else {
            return PatchDoc::new(&kit_name(kit)).to_json();
        };
        let text = self.patch_json(&drum.sound);
        let Ok(doc) = PatchDoc::from_json(&text) else {
            return text;
        };
        let mut patch = at_rest(doc, &kit_name(kit), &format!("gm_kit_{}", kit.program));
        patch["playing"] = drum_playing_json(drum, drum.note - key as f32);

        let mut patches = Map::new();
        let mut keys = Vec::new();
        for (key, drum) in (0..128u8).filter_map(|key| Some((key, kit.drum(key)?))) {
            let of = &self.patches[drum.sound.patch];
            if !patches.contains_key(&of.name) {
                let value = PatchDoc::from_value(of.json.clone()).map_or_else(
                    |_| of.json.clone(),
                    |doc| at_rest(doc, &of.name, &format!("gm_{}", of.name)),
                );
                patches.insert(of.name.clone(), value);
            }
            let p = &drum.playing;
            let set: Vec<Value> = drum
                .sound
                .set
                .iter()
                .map(|s| json!([s.node, s.key, s.value]))
                .collect();
            // Everything is written: what a key that is left out means is the reader's word.
            keys.push(json!({
                "key": key,
                "name": drum.name,
                "patch": of.name,
                "set": set,
                "note": number(drum.note),
                "pan": number(drum.pan),
                "group": drum.group,
                "gain": number(p.gain),
                "polyphony": p.polyphony,
                "dynamics": number(p.dynamics),
                "one_shot": p.one_shot,
                "reverb": number(p.reverb),
                "chorus": number(p.chorus),
            }));
        }
        patch["kit"] = json!({
            "name": kit_name(kit),
            "program": kit.program,
            "patches": patches,
            "keys": keys,
        });
        patch.to_string()
    }

    /// One drum as a patch of its own, right at the note [`drum_note`] says. (Its place
    /// between the speakers is the kit's business.)
    pub fn drum_patch(&self, kit: &Kit, key: u8) -> Option<String> {
        let drum = kit.drum(key)?;
        let text = self.patch_json(&drum.sound);
        let Ok(doc) = PatchDoc::from_json(&text) else {
            return Some(text);
        };
        let used = macros_used(&doc, false);
        let id = format!("gm_kit_{}_{key}", kit.program);
        let mut patch = at_rest(doc, &drum.name, &id);
        patch["editor"] = json!({ "macroNames": macro_names(used) });
        patch["playing"] = drum_playing_json(drum, drum.note - drum_note(drum) as f32);
        Some(patch.to_string())
    }

    /// What is legal but most likely not meant: General MIDI's programs and drums
    /// that another sound stands in for or nothing plays, and patches nothing
    /// uses. For the tools of whoever makes a bank.
    pub fn warnings(&self) -> Vec<String> {
        let mut found = Vec::new();
        for program in 0..128u8 {
            let name = gm::program_name(program);
            match self.program(0, 0, program) {
                Some(p) if p.program == program => {}
                Some(p) => found.push(format!(
                    "program {program} ({name}) is played by {}",
                    p.name
                )),
                None => found.push(format!("program {program} ({name}) is silent")),
            }
        }
        let standard = self.kit(0);
        if standard.is_none() {
            found.push("there is no standard drum kit (program 0)".into());
        }
        for drum in gm::DRUMS.iter().filter(|d| d.is_level_1()) {
            if standard.is_some_and(|kit| kit.drum(drum.key).is_none()) {
                found.push(format!("drum {} ({}) is silent", drum.key, drum.name));
            }
        }
        let used = |i: usize| {
            self.programs.iter().any(|p| p.sound.patch == i)
                || self
                    .kits
                    .iter()
                    .flat_map(|k| k.drums.iter().flatten())
                    .any(|d| d.sound.patch == i)
        };
        for (i, patch) in self.patches.iter().enumerate() {
            if !used(i) {
                found.push(format!("nothing uses patch '{}'", patch.name));
            }
        }
        found
    }
}

/// The bank's patches while it is read, by name, and what their nodes are: a bank
/// changes thousands of parameters, and asking the document each time takes long.
struct Patches {
    patches: Vec<BankPatch>,
    nodes: Vec<Vec<NodeInfo>>,
    by_name: HashMap<String, usize>,
}

impl Patches {
    fn read(value: &Value) -> Result<Patches, String> {
        let map = value
            .as_object()
            .ok_or("'patches' is not an object of patches by name")?;
        let mut found = Patches {
            patches: Vec::new(),
            nodes: Vec::new(),
            by_name: HashMap::new(),
        };
        for (name, json) in map {
            let at = format!("patch '{name}'");
            if !json["synthState"]["effectChain"].is_array() {
                return Err(format!(
                    "{at} has no synthState.effectChain: list the effects it needs, or [] for none \
                     (a patch that says nothing gets the DAW's eight, 4 MB of them)"
                ));
            }
            let doc = PatchDoc::from_value(json.clone()).map_err(|e| format!("{at}: {e}"))?;
            if let Some(problem) = doc.validate().first() {
                return Err(format!("{at}: {problem}"));
            }
            found.by_name.insert(name.clone(), found.patches.len());
            found.patches.push(BankPatch {
                name: name.clone(),
                json: doc.value().clone(),
            });
            found.nodes.push(nodes_of(&doc));
        }
        Ok(found)
    }

    /// An entry's `patch` and `set`.
    fn sound(&mut self, entry: &Entry) -> Result<Sound, String> {
        let at = &entry.at;
        let name = entry
            .text("patch")?
            .ok_or_else(|| format!("{at} names no patch"))?;
        let patch = *self
            .by_name
            .get(name)
            .ok_or_else(|| format!("{at}: the bank has no patch '{name}'"))?;
        let mut set = Vec::new();
        for change in entry.list("set")? {
            let parts = change.as_array().map(Vec::as_slice).unwrap_or(&[]);
            let [Value::String(node), Value::String(key), value] = parts else {
                return Err(format!(
                    "{at}: 'set' takes [node, parameter, value], got {change}"
                ));
            };
            let (id, spec, index) = find_param(&self.nodes[patch], node, key)
                .map_err(|e| format!("{at}: patch '{name}' {e}"))?;
            let param = &spec.params[index];
            let value = param
                .check(&option_index(param, value))
                .map_err(|e| format!("{at}: '{node}' of patch '{name}': {e}"))?;
            set.push(Override {
                node: id.to_string(),
                key: key.clone(),
                value,
            });
        }
        // The same changes in another order are the same sound, and one engine.
        set.sort_by(|a, b| (&a.node, &a.key).cmp(&(&b.node, &b.key)));
        if let Some(twice) = set
            .windows(2)
            .find(|w| w[0].node == w[1].node && w[0].key == w[1].key)
        {
            return Err(format!("{at}: 'set' changes '{}' twice", twice[0].key));
        }
        Ok(Sound { patch, set })
    }

    /// An entry's `wheel`: `[effect, parameter, at rest, all the way up]`.
    fn wheel(&self, entry: &Entry, sound: &Sound) -> Result<Vec<WheelSetting>, String> {
        let at = &entry.at;
        let nodes = &self.nodes[sound.patch];
        let read = |change: &Value| {
            let parts = change.as_array().map(Vec::as_slice).unwrap_or(&[]);
            let [Value::String(node), Value::String(key), rest, full] = parts else {
                return Err(format!(
                    "{at}: 'wheel' takes [effect, parameter, at rest, all the way up], got {change}"
                ));
            };
            wheel_setting(nodes, node, key, rest, full)
        };
        let list = entry.list("wheel")?.iter();
        list.map(|change| read(change).map_err(|e| format!("{at}: wheel: {e}")))
            .collect()
    }

    fn done(self) -> Vec<BankPatch> {
        self.patches
    }
}

/// The nodes of a patch by what a bank may call them: an effect goes by its type as well
/// as by a name of its own.
fn nodes_of(doc: &PatchDoc) -> Vec<NodeInfo> {
    let mut nodes = doc.nodes();
    for mut effect in doc.effects() {
        if effect.name != effect.type_name {
            effect.name = effect.type_name.clone();
            nodes.push(effect);
        }
    }
    nodes
}

/// A row of a `wheel`, for a patch with these nodes.
fn wheel_setting(
    nodes: &[NodeInfo],
    node: &str,
    key: &str,
    rest: &Value,
    full: &Value,
) -> Result<WheelSetting, String> {
    let (id, spec, index) = find_param(nodes, node, key)?;
    let param = &spec.params[index];
    if !spec.is_effect() {
        return Err(format!("'{node}' is no effect: use macro 0"));
    }
    if !param.glides {
        return Err(format!("'{key}' of '{node}' does not change smoothly"));
    }
    let number = |v: &Value| match option_index(param, v).as_f64() {
        Some(x) if (param.min..=param.max).contains(&x) || param.kind != ParamKind::Float => {
            Ok(param.sanitize(x as f32))
        }
        _ => Err(format!("'{key}' of '{node}' cannot be {v}")),
    };
    Ok(WheelSetting {
        node: live::node_key(id).ok_or("an effect without a number")?,
        param: index as u16,
        rest: number(rest)?,
        full: number(full)?,
        steps: param.kind != ParamKind::Float,
    })
}

/// What the four macros of a bank's patch are for: a MIDI channel's controllers.
pub(crate) const MACRO_NAMES: [&str; 4] = ["Wheel", "Brightness", "Resonance", "Breath"];

/// [`MACRO_NAMES`], empty for a macro that does nothing.
pub(crate) fn macro_names(used: u8) -> [&'static str; 4] {
    std::array::from_fn(|m| {
        if used >> m & 1 == 1 {
            MACRO_NAMES[m]
        } else {
            ""
        }
    })
}

/// The macros that do something in a patch, to a voice or to an effect, a bit each. `wheel`: the
/// first does something beside it.
fn macros_used(doc: &PatchDoc, wheel: bool) -> u8 {
    let (voice, effects) = (doc.macro_routes(), doc.macro_effects());
    let voice = voice.iter().map(|r| r.macro_index);
    let moved = voice.chain(effects.iter().map(|r| r.macro_index));
    moved
        .filter(|m| *m < 4)
        .fold(wheel as u8, |used, m| used | 1 << m)
}

/// A kit's name with the word in it: the bank calls one "Jazz".
pub(crate) fn kit_name(kit: &Kit) -> String {
    if kit.name.to_ascii_lowercase().contains("kit") {
        kit.name.clone()
    } else {
        format!("{} Kit", kit.name)
    }
}

/// The key to play a drum's own patch on.
pub(crate) fn drum_note(drum: &Drum) -> u8 {
    drum.note.round().clamp(0.0, 127.0) as u8
}

/// The id of a program's patch: programs that share a patch in the bank do not in a song.
fn program_id(program: &Program) -> String {
    let (msb, lsb) = program.banks.first().copied().unwrap_or((0, 0));
    let bank = if lsb == 0 {
        msb.to_string()
    } else {
        format!("{msb}.{lsb}")
    };
    format!("gm_{bank}_{}", program.program)
}

/// A patch of the bank under its own name and id, the macros where a channel at rest has
/// them.
fn at_rest(mut doc: PatchDoc, name: &str, id: &str) -> Value {
    doc.set_name(name);
    for (m, rest) in MACROS_AT_REST.into_iter().enumerate() {
        let _ = doc.set_macro_value(m, rest as f64);
    }
    let mut patch = doc.into_value();
    patch["metadata"]["id"] = json!(id);
    patch
}

/// A number of a bank as JSON: the shortest decimal of an `f32`, not that of the `f64` it
/// widens to.
fn number(x: f32) -> Value {
    x.to_string()
        .parse::<f64>()
        .map_or(Value::Null, Value::from)
}

/// The `playing` of a patch that is one drum.
fn drum_playing_json(drum: &Drum, transpose: f32) -> Value {
    let p = &drum.playing;
    json!({
        "gain": number(p.gain),
        "polyphony": p.polyphony,
        "dynamics": number(p.dynamics),
        "one_shot": p.one_shot,
        "transpose": number(transpose.clamp(-48.0, 48.0)),
        "reverb": number(p.reverb),
        "chorus": number(p.chorus),
        "vibrato": { "wheel": 0 },
    })
}

/// A program's `playing`, as [`native::Playing::read`] reads it.
fn playing_json(program: &Program, nodes: &[NodeInfo]) -> Value {
    let p = &program.playing;
    let v = &program.vibrato;
    let wheel = program.wheel.iter().filter_map(|w| {
        let node = nodes
            .iter()
            .find(|n| live::node_key(&n.id) == Some(w.node))?;
        let param = catalog::node_spec(&node.type_name)?
            .params
            .get(w.param as usize)?;
        Some(json!([node.id, param.key, number(w.rest), number(w.full)]))
    });
    let bank = program.banks.first().copied().unwrap_or((0, 0));
    let mut playing = json!({
        "gain": number(p.gain),
        "polyphony": p.polyphony,
        "dynamics": number(p.dynamics),
        "one_shot": p.one_shot,
        "mono": program.mono,
        "legato": program.legato,
        "glide": number(program.glide),
        "transpose": number(program.transpose),
        "reverb": number(p.reverb),
        "chorus": number(p.chorus),
        "vibrato": {
            "rate": number(v.rate),
            "depth": number(v.depth),
            "delay": number(v.delay),
            "wheel": number(v.wheel),
        },
        "wheel": wheel.collect::<Vec<_>>(),
        "gm": { "program": program.program, "bank": [bank.0, bank.1] },
    });
    // Only what few programs have.
    if program.glides != Glides::default() {
        playing["glides"] = json!(program.glides.name());
    }
    if let Some(bend) = program.bend {
        playing["bend"] = number(bend);
    }
    if program.line > 0.0 {
        playing["line"] = number(program.line);
    }
    playing
}

/// The parameter `key` of the node `wanted` names, by its id or by its name if one node
/// has it: the node's id, its type, and the parameter's place in the type's list.
fn find_param<'a>(
    nodes: &'a [NodeInfo],
    wanted: &str,
    key: &str,
) -> Result<(&'a str, &'static NodeSpec, usize), String> {
    let by_id = nodes.iter().find(|n| n.id == wanted);
    let mut named = nodes.iter().filter(|n| n.name == wanted);
    let node = match (by_id, named.next(), named.next()) {
        (Some(node), ..) | (None, Some(node), None) => node,
        (None, None, _) => return Err(format!("has no node '{wanted}'")),
        _ => return Err(format!("has several nodes '{wanted}': use the id")),
    };
    let spec = catalog::node_spec(&node.type_name)
        .ok_or_else(|| format!("has a node of an unknown type, '{}'", node.type_name))?;
    let index = spec.param_index(key).ok_or_else(|| {
        let keys: Vec<&str> = spec.params.iter().map(|p| p.key).collect();
        format!("has no '{key}' in '{wanted}' (it has: {})", keys.join(", "))
    })?;
    Ok((&node.id, spec, index))
}

/// An option given by its name as the number a patch has for it; anything else as
/// it is.
fn option_index(param: &ParamSpec, value: &Value) -> Value {
    let index = value
        .as_str()
        .and_then(|name| param.options.iter().position(|o| *o == name));
    index.map_or_else(|| value.clone(), Value::from)
}

/// The keys that say how notes are played, of programs and drums alike.
const PLAYING_KEYS: [&str; 6] = [
    "gain",
    "polyphony",
    "dynamics",
    "one_shot",
    "reverb",
    "chorus",
];

fn read_playing(entry: &Entry, polyphony: usize, one_shot: bool) -> Result<Playing, String> {
    Ok(Playing {
        gain: entry.number("gain", 1.0, 0.0, 16.0)?,
        polyphony: entry.whole("polyphony", polyphony as i64, 1, MAX_POLYPHONY as i64)? as usize,
        dynamics: entry.number("dynamics", 1.0, 0.0, 2.0)?,
        one_shot: entry.flag("one_shot", one_shot)?,
        reverb: entry.number("reverb", 1.0, 0.0, 8.0)?,
        chorus: entry.number("chorus", 1.0, 0.0, 8.0)?,
    })
}

fn read_program(value: &Value, i: usize, patches: &mut Patches) -> Result<Program, String> {
    let mut keys = vec![
        "program",
        "bank",
        "also",
        "name",
        "patch",
        "set",
        "transpose",
        "mono",
        "legato",
        "glide",
        "glides",
        "bend",
        "line",
        "vibrato",
        "wheel",
    ];
    keys.extend(PLAYING_KEYS);
    let mut entry = Entry::new(value, &format!("programs[{i}]"), &keys)?;
    entry.name_it();
    let program = entry.whole_required("program", 0, 127)? as u8;
    let mut banks = vec![match entry.get("bank") {
        Some(bank) => read_bank(bank, &entry.at)?,
        None => (0, 0),
    }];
    for bank in entry.list("also")? {
        let bank = read_bank(bank, &entry.at)?;
        if banks.contains(&bank) {
            return Err(format!("{}: bank {}/{} twice", entry.at, bank.0, bank.1));
        }
        banks.push(bank);
    }
    let vibrato = match entry.get("vibrato") {
        Some(value) => {
            let keys = ["rate", "depth", "delay", "wheel"];
            Entry::new(value, &format!("{}: vibrato", entry.at), &keys)?
        }
        None => Entry::none(),
    };
    let glides = match entry.text("glides")? {
        None => Glides::default(),
        Some(name) => Glides::from_name(name)
            .ok_or_else(|| format!("{}: glides is mono, held or all, not '{name}'", entry.at))?,
    };
    let bend = match entry.get("bend") {
        None => None,
        Some(_) => Some(entry.number("bend", 2.0, 0.0, 48.0)?),
    };
    let sound = patches.sound(&entry)?;
    Ok(Program {
        wheel: patches.wheel(&entry, &sound)?,
        banks,
        program,
        name: entry
            .text("name")?
            .unwrap_or(gm::program_name(program))
            .to_string(),
        sound,
        playing: read_playing(&entry, 10, false)?,
        transpose: entry.number("transpose", 0.0, -48.0, 48.0)?,
        mono: entry.flag("mono", false)?,
        legato: entry.flag("legato", true)?,
        glide: entry.number("glide", 0.0, 0.0, 10.0)?,
        glides,
        bend,
        line: entry.number("line", 0.0, 0.0, 40.0)?,
        vibrato: Vibrato {
            rate: vibrato.number("rate", 5.5, 0.1, 20.0)?,
            depth: vibrato.number("depth", 0.0, 0.0, 1200.0)?,
            delay: vibrato.number("delay", 0.3, 0.0, 10.0)?,
            wheel: vibrato.number("wheel", 1.0, 0.0, 4.0)?,
        },
    })
}

/// A bank number: the most significant byte, or both.
fn read_bank(value: &Value, at: &str) -> Result<(u8, u8), String> {
    let byte = |v: &Value| v.as_u64().filter(|b| *b < 128).map(|b| b as u8);
    let read = match value {
        Value::Array(both) if both.len() == 2 => byte(&both[0]).zip(byte(&both[1])),
        one => byte(one).map(|msb| (msb, 0)),
    };
    read.ok_or_else(|| format!("{at}: a bank is 0 to 127 or [msb, lsb], got {value}"))
}

fn read_kits(list: &[Value], patches: &mut Patches) -> Result<Vec<Kit>, String> {
    let mut kits: Vec<Kit> = Vec::new();
    for (i, value) in list.iter().enumerate() {
        let mut entry = Entry::new(
            value,
            &format!("kits[{i}]"),
            &["program", "name", "base", "keys"],
        )?;
        entry.name_it();
        let at = entry.at.clone();
        let program = entry.whole("program", 0, 0, 127)? as u8;
        if kits.iter().any(|k| k.program == program) {
            return Err(format!("{at}: there is a kit {program} already"));
        }
        let mut drums = match entry.get("base") {
            None => vec![None; 128],
            Some(_) => {
                let base = entry.whole_required("base", 0, 127)? as u8;
                kits.iter()
                    .find(|k| k.program == base)
                    .ok_or_else(|| format!("{at}: its base, kit {base}, is not above it"))?
                    .drums
                    .clone()
            }
        };
        let mut seen = 0u128;
        for (j, value) in entry.list("keys")?.iter().enumerate() {
            let (key, drum) = read_drum(value, &format!("{at}: keys[{j}]"), patches)?;
            if seen & (1 << key) != 0 {
                return Err(format!("{at}: keys[{j}] is key {key} again"));
            }
            seen |= 1 << key;
            drums[key as usize] = Some(drum);
        }
        kits.push(Kit {
            program,
            name: entry.text("name")?.unwrap_or("Drums").to_string(),
            drums,
        });
    }
    Ok(kits)
}

fn read_drum(value: &Value, at: &str, patches: &mut Patches) -> Result<(u8, Drum), String> {
    let mut keys = vec!["key", "name", "patch", "set", "note", "pan", "group"];
    keys.extend(PLAYING_KEYS);
    let mut entry = Entry::new(value, at, &keys)?;
    let key = entry.whole_required("key", 0, 127)? as u8;
    entry.at = format!("{at} (key {key})");
    let standard = gm::drum_at(key);
    let group = standard.map_or(0, |d| d.group) as i64;
    Ok((
        key,
        Drum {
            name: entry
                .text("name")?
                .or(standard.map(|d| d.name))
                .unwrap_or("Drum")
                .to_string(),
            sound: patches.sound(&entry)?,
            playing: read_playing(&entry, 2, true)?,
            note: entry.number("note", key as f32, 0.0, 127.0)?,
            pan: entry.number("pan", 0.0, -1.0, 1.0)?,
            group: entry.whole("group", group, 0, 255)? as u8,
        },
    ))
}

/// An object of the document, with where it is for the messages.
pub(super) struct Entry<'a> {
    at: String,
    map: Option<&'a Map<String, Value>>,
}

impl<'a> Entry<'a> {
    /// Refuses keys it does not know: a misspelt one would otherwise be a
    /// setting that does nothing.
    pub(super) fn new(value: &'a Value, at: &str, keys: &[&str]) -> Result<Entry<'a>, String> {
        let map = value
            .as_object()
            .ok_or_else(|| format!("{at} is not an object"))?;
        if let Some(key) = map.keys().find(|k| !keys.contains(&k.as_str())) {
            return Err(format!(
                "{at}: unknown key '{key}' (known: {})",
                keys.join(", ")
            ));
        }
        Ok(Entry {
            at: at.to_string(),
            map: Some(map),
        })
    }

    /// An object that is not there: everything is at its default.
    fn none() -> Entry<'a> {
        Entry {
            at: String::new(),
            map: None,
        }
    }

    /// Adds the entry's name to where it is.
    fn name_it(&mut self) {
        if let Ok(Some(name)) = self.text("name") {
            self.at = format!("{} ({name})", self.at);
        }
    }

    pub(super) fn get(&self, key: &str) -> Option<&'a Value> {
        self.map?.get(key)
    }

    fn required(&self, key: &str) -> Result<&'a Value, String> {
        self.get(key)
            .ok_or_else(|| format!("{} has no '{key}'", self.at))
    }

    fn list(&self, key: &str) -> Result<&'a [Value], String> {
        match self.get(key) {
            None => Ok(&[]),
            Some(Value::Array(list)) => Ok(list),
            Some(_) => Err(format!("{}: '{key}' is not a list", self.at)),
        }
    }

    pub(super) fn text(&self, key: &str) -> Result<Option<&'a str>, String> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(text)),
            Some(other) => Err(format!("{}: '{key}' is not a text: {other}", self.at)),
        }
    }

    fn flag(&self, key: &str, default: bool) -> Result<bool, String> {
        match self.get(key) {
            None => Ok(default),
            Some(Value::Bool(on)) => Ok(*on),
            Some(other) => Err(format!(
                "{}: '{key}' is true or false, got {other}",
                self.at
            )),
        }
    }

    pub(super) fn number(
        &self,
        key: &str,
        default: f32,
        min: f32,
        max: f32,
    ) -> Result<f32, String> {
        let Some(value) = self.get(key) else {
            return Ok(default);
        };
        value
            .as_f64()
            .map(|x| x as f32)
            .filter(|x| (min..=max).contains(x))
            .ok_or_else(|| format!("{}: '{key}' is {min} to {max}, got {value}", self.at))
    }

    fn whole(&self, key: &str, default: i64, min: i64, max: i64) -> Result<i64, String> {
        if self.get(key).is_none() {
            return Ok(default);
        }
        self.whole_required(key, min, max)
    }

    fn whole_required(&self, key: &str, min: i64, max: i64) -> Result<i64, String> {
        let value = self.required(key)?;
        value
            .as_i64()
            .filter(|x| (min..=max).contains(x))
            .ok_or_else(|| {
                format!(
                    "{}: '{key}' is a whole number {min} to {max}, got {value}",
                    self.at
                )
            })
    }
}
