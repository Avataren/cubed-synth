//! How a patch is played from a keyboard and what a drum kit holds: the `playing` and `kit`
//! keys of a patch, beside its `metadata` and `synthState`.
//!
//! They have the key names and the limits of the General MIDI bank's programs and drums
//! (`cubed-mixer`'s `general_midi.json`), so that a bank's sound put into a song keeps its
//! settings, and this is their one reader: whoever plays a patch asks
//! [`PatchInfo::how_it_plays`](super::PatchInfo::how_it_plays).
//!
//! All or nothing: a `playing` or a `kit` with a wrong type or a value outside its limits
//! says nothing (the patch keeps it, it is text), and the reader says why. A key it does not
//! know is no error.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Map, Value};

use super::clip::brief;

/// The most voices a key sound may have.
pub const MAX_POLYPHONY: usize = 32;
/// The most settings a key of a kit changes in its patch.
const MAX_SETTINGS: usize = 1024;
/// The most rows of a `wheel` list.
const MAX_WHEEL: usize = 64;

/// How an instrument is played by keys and clip notes.
#[derive(Clone, Debug, PartialEq)]
pub struct Playing {
    /// Its level, 0-16 (1).
    pub gain: f32,
    /// How many notes sound at once, 1-32 (10; a kit's key 2).
    pub polyphony: usize,
    /// How much the velocity makes of the level: `((vel / 127)^2)^dynamics`, 0-2 (1).
    pub dynamics: f32,
    /// A note sounds to its own end, whatever its length says (false; a kit's key true).
    pub one_shot: bool,
    /// How much of the track's sends it takes, 0-8 (1).
    pub reverb: f32,
    pub chorus: f32,
    /// One note at a time (false), and whether a note played over another goes on from it
    /// without a new attack (true), sliding for `glide` seconds, 0-10 (0).
    pub mono: bool,
    pub legato: bool,
    pub glide: f32,
    /// Which notes glide (`mono`).
    pub glides: Glides,
    /// Somebody blows it: notes of a line go on from one another on one voice, and the breath gives
    /// way so many dB between them, 0-40 (0: each note has a voice of its own). Not with `mono`.
    pub line: f32,
    /// Semitones, -48 to 48 (0).
    pub transpose: f32,
    pub vibrato: Vibrato,
    /// What the modulation wheel (macro 1) moves in the patch's effects.
    pub wheel: Vec<WheelSetting>,
    /// The General MIDI program this is, for a MIDI file written of the song.
    pub gm: Option<GmProgram>,
}

/// Which notes glide from the one before, if there is a time for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Glides {
    /// Those of a sound that plays one note at a time, each from the last.
    #[default]
    Mono,
    /// Of those only the ones that are struck while another is held.
    Held,
    /// Every note, however many sound at once.
    All,
}

impl Glides {
    const NAMES: [(&'static str, Glides); 3] = [
        ("mono", Glides::Mono),
        ("held", Glides::Held),
        ("all", Glides::All),
    ];

    pub fn from_name(name: &str) -> Option<Glides> {
        let row = Glides::NAMES.iter().find(|n| n.0 == name)?;
        Some(row.1)
    }

    pub fn name(self) -> &'static str {
        Glides::NAMES[self as usize].0
    }

    /// Whether a note glides by itself: of a sound that is `mono` or not, struck while another
    /// is `held` or not.
    pub fn now(self, mono: bool, held: bool) -> bool {
        match self {
            Glides::Mono => mono,
            Glides::Held => mono && held,
            Glides::All => true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vibrato {
    /// Hz, 0.1-20 (5.5).
    pub rate: f32,
    /// Cents without the wheel, 0-1200 (0).
    pub depth: f32,
    /// Seconds before it sets in, 0-10 (0.3).
    pub delay: f32,
    /// How much of 50 cents the wheel adds, 0-4 (1; a patch without `playing` 0).
    pub wheel: f32,
}

/// `[effect, parameter, rest, full]`: where the wheel leaves a parameter of an effect, and
/// where it takes it. The effect by its id or its name; an option may be given by its name.
#[derive(Clone, Debug, PartialEq)]
pub struct WheelSetting {
    pub node: String,
    pub key: String,
    pub rest: Value,
    pub full: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GmProgram {
    pub program: u8,
    pub bank: (u8, u8),
}

/// A drum kit: a sound for each of its keys.
#[derive(Clone, Debug, PartialEq)]
pub struct Kit {
    pub name: String,
    /// The kit's General MIDI program.
    pub program: u8,
    /// The patches its keys are made of, by name, as JSON text.
    pub patches: Vec<(String, Arc<str>)>,
    /// By pitch; each once.
    pub keys: Vec<KitKey>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KitKey {
    /// The key that strikes it, 0-127.
    pub pitch: u8,
    /// Empty if the file does not say.
    pub name: String,
    /// The patch, a name of [`Kit::patches`].
    pub patch: String,
    /// What differs from the patch: node (its id or its name), parameter, value.
    pub set: Vec<(String, String, Value)>,
    /// The pitch it is played at (its key).
    pub note: f32,
    /// -1 to 1 (0).
    pub pan: f32,
    /// Keys of one group cut each other; 0 is none.
    pub group: u8,
    pub playing: Playing,
}

impl Playing {
    /// How a patch without `playing` is played: its level goes with the velocity as a cell's
    /// volume does, and it has the voices the patch says.
    pub fn absent(voices: usize) -> Playing {
        let mut playing = Playing::defaults(voices.clamp(1, MAX_POLYPHONY), false);
        playing.dynamics = 0.5;
        playing.vibrato.wheel = 0.0;
        playing
    }

    /// What the keys that are left out mean.
    fn defaults(polyphony: usize, one_shot: bool) -> Playing {
        Playing {
            gain: 1.0,
            polyphony,
            dynamics: 1.0,
            one_shot,
            reverb: 1.0,
            chorus: 1.0,
            mono: false,
            legato: true,
            glide: 0.0,
            glides: Glides::Mono,
            line: 0.0,
            transpose: 0.0,
            vibrato: Vibrato {
                rate: 5.5,
                depth: 0.0,
                delay: 0.3,
                wheel: 1.0,
            },
            wheel: Vec::new(),
            gm: None,
        }
    }

    /// Reads a patch's `playing`.
    pub fn read(value: &Value) -> Result<Playing, String> {
        let entry = Entry::of(value, "playing")?;
        let mut p = Playing::defaults(10, false);
        entry.common(&mut p)?;
        entry.flag("mono", &mut p.mono)?;
        entry.flag("legato", &mut p.legato)?;
        entry.number("glide", &mut p.glide, 0.0, 10.0)?;
        if let Some(name) = entry.text("glides")? {
            p.glides = Glides::from_name(name)
                .ok_or_else(|| format!("glides '{name}' is not mono, held or all"))?;
        }
        entry.number("line", &mut p.line, 0.0, 40.0)?;
        entry.number("transpose", &mut p.transpose, -48.0, 48.0)?;
        if let Some(value) = entry.get("vibrato") {
            let v = Entry::of(value, "vibrato")?;
            v.number("rate", &mut p.vibrato.rate, 0.1, 20.0)?;
            v.number("depth", &mut p.vibrato.depth, 0.0, 1200.0)?;
            v.number("delay", &mut p.vibrato.delay, 0.0, 10.0)?;
            v.number("wheel", &mut p.vibrato.wheel, 0.0, 4.0)?;
        }
        for (i, row) in entry.list("wheel", MAX_WHEEL)?.iter().enumerate() {
            let setting = match row.as_array().map(Vec::as_slice) {
                Some([Value::String(node), Value::String(key), rest, full])
                    if [rest, full].iter().all(|v| v.is_number() || v.is_string()) =>
                {
                    WheelSetting {
                        node: node.clone(),
                        key: key.clone(),
                        rest: rest.clone(),
                        full: full.clone(),
                    }
                }
                _ => return Err(format!("wheel {i} is not [effect, parameter, rest, full]")),
            };
            p.wheel.push(setting);
        }
        if let Some(value) = entry.get("gm") {
            let gm = Entry::of(value, "gm")?;
            let mut program = 0;
            gm.whole("program", &mut program, 0, 127)?;
            let byte = |v: &Value| v.as_u64().filter(|b| *b < 128).map(|b| b as u8);
            let bank =
                match gm.get("bank") {
                    None => (0, 0),
                    Some(Value::Array(both)) if both.len() == 2 => byte(&both[0])
                        .zip(byte(&both[1]))
                        .ok_or("a bank is two numbers 0 to 127")?,
                    Some(_) => return Err("a bank is two numbers 0 to 127".to_owned()),
                };
            p.gm = Some(GmProgram {
                program: program as u8,
                bank,
            });
        }
        Ok(p)
    }
}

impl Kit {
    /// Reads a patch's `kit` from its JSON text.
    pub fn read(text: &str) -> Result<Kit, String> {
        #[derive(Deserialize)]
        struct KitIn<'a> {
            #[serde(default)]
            name: Option<Value>,
            #[serde(default)]
            program: Option<Value>,
            #[serde(borrow)]
            patches: Option<&'a RawValue>,
            #[serde(borrow)]
            keys: Option<&'a RawValue>,
        }
        if !text.trim_start().starts_with('{') {
            return Err("the kit is no object".to_owned());
        }
        let kit: KitIn = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let patches: std::collections::BTreeMap<String, &RawValue> =
            serde_json::from_str(kit.patches.map_or("{}", RawValue::get))
                .map_err(|_| "its patches are no object".to_owned())?;
        let mut list = Vec::with_capacity(patches.len());
        for (name, patch) in patches {
            if !patch.get().starts_with('{') {
                return Err(format!("its patch '{name}' is no object"));
            }
            list.push((name, Arc::from(patch.get())));
        }
        let rows: Vec<&RawValue> = serde_json::from_str(kit.keys.map_or("[]", RawValue::get))
            .map_err(|_| "its keys are no list".to_owned())?;
        if rows.len() > 128 {
            return Err(format!("{} keys, there are 128", rows.len()));
        }
        let mut keys: Vec<KitKey> = Vec::with_capacity(rows.len());
        for (i, row) in rows.iter().enumerate() {
            let value: Value = serde_json::from_str(row.get()).map_err(|e| e.to_string())?;
            let key = KitKey::read(&value).map_err(|e| format!("key {i}: {e}"))?;
            if keys.iter().any(|k| k.pitch == key.pitch) {
                return Err(format!("key {i}: pitch {} is there already", key.pitch));
            }
            if !list.iter().any(|(name, _)| *name == key.patch) {
                return Err(format!("key {i}: there is no patch '{}'", key.patch));
            }
            keys.push(key);
        }
        keys.sort_by_key(|k| k.pitch);
        let head = Map::from_iter(
            [("name", kit.name), ("program", kit.program)]
                .into_iter()
                .filter_map(|(k, v)| Some((k.to_owned(), v?))),
        );
        let entry = Entry { map: &head };
        let mut program = 0;
        entry.whole("program", &mut program, 0, 127)?;
        Ok(Kit {
            name: entry.text("name")?.unwrap_or("Drums").to_owned(),
            program: program as u8,
            patches: list,
            keys,
        })
    }

    /// The sound on a key.
    pub fn key(&self, pitch: u8) -> Option<&KitKey> {
        self.keys
            .binary_search_by_key(&pitch, |k| k.pitch)
            .ok()
            .map(|i| &self.keys[i])
    }

    /// The patch of that name.
    pub fn patch(&self, name: &str) -> Option<&Arc<str>> {
        self.patches.iter().find(|(n, _)| n == name).map(|(_, p)| p)
    }
}

impl KitKey {
    fn read(value: &Value) -> Result<KitKey, String> {
        let entry = Entry::of(value, "it")?;
        let mut pitch = -1;
        entry.whole("key", &mut pitch, 0, 127)?;
        if pitch < 0 {
            return Err("it has no key".to_owned());
        }
        let mut key = KitKey {
            pitch: pitch as u8,
            name: entry.text("name")?.unwrap_or_default().to_owned(),
            patch: entry.text("patch")?.ok_or("it has no patch")?.to_owned(),
            set: Vec::new(),
            note: pitch as f32,
            pan: 0.0,
            group: 0,
            playing: Playing::defaults(2, true),
        };
        for (i, row) in entry.list("set", MAX_SETTINGS)?.iter().enumerate() {
            match row.as_array().map(Vec::as_slice) {
                Some([Value::String(node), Value::String(param), value])
                    if value.is_number() || value.is_string() || value.is_boolean() =>
                {
                    key.set.push((node.clone(), param.clone(), value.clone()));
                }
                _ => return Err(format!("set {i} is not [node, parameter, value]")),
            }
        }
        let mut group = 0;
        entry.number("note", &mut key.note, 0.0, 127.0)?;
        entry.number("pan", &mut key.pan, -1.0, 1.0)?;
        entry.whole("group", &mut group, 0, 255)?;
        key.group = group as u8;
        entry.common(&mut key.playing)?;
        Ok(key)
    }
}

/// An object whose keys are read one by one; a key that is not there leaves the default.
struct Entry<'a> {
    map: &'a Map<String, Value>,
}

impl<'a> Entry<'a> {
    fn of(value: &'a Value, what: &str) -> Result<Entry<'a>, String> {
        match value.as_object() {
            Some(map) => Ok(Entry { map }),
            None => Err(format!("{what} is no object")),
        }
    }

    fn get(&self, key: &str) -> Option<&'a Value> {
        self.map.get(key)
    }

    /// The keys programs and drums have alike.
    fn common(&self, p: &mut Playing) -> Result<(), String> {
        let mut polyphony = p.polyphony as i64;
        self.number("gain", &mut p.gain, 0.0, 16.0)?;
        self.whole("polyphony", &mut polyphony, 1, MAX_POLYPHONY as i64)?;
        self.number("dynamics", &mut p.dynamics, 0.0, 2.0)?;
        self.flag("one_shot", &mut p.one_shot)?;
        self.number("reverb", &mut p.reverb, 0.0, 8.0)?;
        self.number("chorus", &mut p.chorus, 0.0, 8.0)?;
        p.polyphony = polyphony as usize;
        Ok(())
    }

    fn number(&self, key: &str, slot: &mut f32, min: f32, max: f32) -> Result<(), String> {
        let Some(value) = self.get(key) else {
            return Ok(());
        };
        *slot = value
            .as_f64()
            .map(|x| x as f32)
            .filter(|x| (min..=max).contains(x))
            .ok_or_else(|| format!("{key} {} is not {min} to {max}", brief(value)))?;
        Ok(())
    }

    fn whole(&self, key: &str, slot: &mut i64, min: i64, max: i64) -> Result<(), String> {
        let Some(value) = self.get(key) else {
            return Ok(());
        };
        *slot = value
            .as_f64()
            .filter(|x| x.fract() == 0.0 && (min as f64..=max as f64).contains(x))
            .ok_or_else(|| {
                format!(
                    "{key} {} is not a whole number {min} to {max}",
                    brief(value)
                )
            })? as i64;
        Ok(())
    }

    fn flag(&self, key: &str, slot: &mut bool) -> Result<(), String> {
        match self.get(key) {
            None => Ok(()),
            Some(Value::Bool(on)) => {
                *slot = *on;
                Ok(())
            }
            Some(v) => Err(format!("{key} {} is not true or false", brief(v))),
        }
    }

    fn text(&self, key: &str) -> Result<Option<&'a str>, String> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(text)),
            Some(v) => Err(format!("{key} {} is no text", brief(v))),
        }
    }

    fn list(&self, key: &str, max: usize) -> Result<&'a [Value], String> {
        match self.get(key) {
            None => Ok(&[]),
            Some(Value::Array(list)) if list.len() <= max => Ok(list),
            Some(Value::Array(_)) => Err(format!("{key} has more than {max} rows")),
            Some(_) => Err(format!("{key} is no list")),
        }
    }
}
