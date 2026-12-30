//! The edits of the song's studio: strips, the output, the meter and the editor's state;
//! and how an instrument is played (`playing`, a key of its patch).

use std::sync::Arc;

use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::value::RawValue;
use serde_json::{json, Map, Value};

use super::fields::{self, only_of, STRIP_FIELDS};
use super::history::{Change, MixState};
use super::instruments::filled_id;
use super::{Changes, NativeDoc};
use crate::edit::json::{field, req_str, Res};
use crate::native::clip::{json_len, MAX_OUTPUT_LEVEL, MAX_UI_BYTES, RETURN_FIELDS, REVERB_STYLES};
use crate::native::{Meter, Output, Playing, Returns, Strip, Studio};

/// How deep a value of the editor's state may be nested.
const MAX_UI_DEPTH: usize = 64;

/// The fields of `set_playing` and of a patch's `playing` that a hand can set.
const PLAYING_FIELDS: [&str; 11] = [
    "gain",
    "polyphony",
    "dynamics",
    "one_shot",
    "mono",
    "legato",
    "glide",
    "transpose",
    "reverb",
    "chorus",
    "vibrato",
];

/// The top level of a JSON object with its values as their text, in the file's order.
struct TopLevel<'a>(Vec<(String, &'a RawValue)>);

impl<'de> Deserialize<'de> for TopLevel<'de> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<TopLevel<'de>, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = TopLevel<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<TopLevel<'de>, A::Error> {
                let mut out = Vec::new();
                while let Some(entry) = map.next_entry::<String, &'de RawValue>()? {
                    out.push(entry);
                }
                Ok(TopLevel(out))
            }
        }
        d.deserialize_map(V)
    }
}

/// A patch's text with the top-level key `key` holding `value`, or without it: the rest is
/// copied as it is, a patch of megabytes is not decoded for a small key.
fn with_key(patch: &str, key: &str, value: Option<&Value>) -> Res<String> {
    let top: TopLevel = serde_json::from_str(patch).map_err(|e| e.to_string())?;
    let mut out = String::with_capacity(patch.len() + 256);
    out.push('{');
    let mut push = |name: &str, text: &str| {
        if out.len() > 1 {
            out.push(',');
        }
        out.push_str(&Value::from(name).to_string());
        out.push(':');
        out.push_str(text);
    };
    let mut value = value.map(Value::to_string);
    for (name, raw) in &top.0 {
        if name != key {
            push(name, raw.get());
        } else if let Some(text) = value.take() {
            push(name, &text);
        }
    }
    if let Some(text) = value {
        push(key, &text);
    }
    out.push('}');
    Ok(out)
}

/// How deep a value is nested, not counted past `most`.
fn depth(v: &Value, most: usize) -> usize {
    if most == 0 {
        return 1;
    }
    match v {
        Value::Array(list) => 1 + list.iter().map(|v| depth(v, most - 1)).max().unwrap_or(0),
        Value::Object(map) => 1 + map.values().map(|v| depth(v, most - 1)).max().unwrap_or(0),
        _ => 0,
    }
}

/// What `playing` starts from when a patch gets its first: what it means to have none, so
/// that a gain that is set changes the gain and nothing else.
fn playing_of_none(voices: usize) -> Map<String, Value> {
    let absent = Playing::absent(voices);
    let mut map = Map::new();
    map.insert("dynamics".into(), json!(absent.dynamics));
    map.insert("polyphony".into(), json!(absent.polyphony));
    map.insert("vibrato".into(), json!({"wheel": absent.vibrato.wheel}));
    map
}

impl NativeDoc {
    pub(super) fn change_mix(&mut self, f: impl FnOnce(&mut MixState)) -> Res<Changes> {
        let now = MixState::of(&self.song);
        let mut next = now.clone();
        // An edit replaces a studio of the file that cannot be read.
        next.kept = None;
        next.empty = false;
        f(&mut next);
        while next.tracks.last().is_some_and(Option::is_none) {
            next.tracks.pop();
        }
        // Nothing but the kept text would go: that is no edit.
        let same = (next.meter, &next.tracks, next.returns, next.output)
            == (now.meter, &now.tracks, now.returns, now.output)
            && next.chains == now.chains;
        let ((), changes) = self.edit(|d| {
            if !same {
                d.change(Change::Mix(Box::new(next)));
            }
            Ok(())
        })?;
        Ok(changes)
    }

    /// Forgets the strips and the effects of the tracks from `count` on: those tracks are gone
    /// (`ids` name them), and one that is added later is a new one.
    pub(super) fn drop_strips(&mut self, count: usize, ids: &[String]) {
        let now = MixState::of(&self.song);
        let mut next = now.clone();
        next.tracks.truncate(count);
        while next.tracks.last().is_some_and(Option::is_none) {
            next.tracks.pop();
        }
        for (i, id) in ids.iter().enumerate().rev() {
            next.chains.remove_track(count + i, id);
        }
        if (&next.tracks, &next.chains) != (&now.tracks, &now.chains) {
            self.change(Change::Mix(Box::new(next)));
        }
    }

    /// Sets a track's fader, place and sends.
    pub fn set_strip(&mut self, channel: usize, strip: Strip) -> Res<Changes> {
        if channel >= self.tracks() {
            return Err(format!(
                "track {channel} does not exist (the song has {}; tracks count from 0)",
                self.tracks()
            ));
        }
        for ((key, min, max), v) in
            STRIP_FIELDS
                .iter()
                .zip([strip.volume, strip.pan, strip.reverb, strip.chorus])
        {
            if !(*min..=*max).contains(&v) {
                return Err(format!("'{key}' {v} is not {min} to {max}"));
            }
        }
        self.change_mix(|m| {
            if m.tracks.len() <= channel {
                m.tracks.resize(channel + 1, None);
            }
            m.tracks[channel] = (strip != Strip::default()).then_some(strip);
        })
    }

    /// Sets the effects all tracks send to.
    pub fn set_returns(&mut self, returns: Returns) -> Res<Changes> {
        for ((key, min, max), v) in RETURN_FIELDS.iter().zip(returns.numbers()) {
            if !(*min..=*max).contains(&v) {
                return Err(format!("'{key}' {v} is not {min} to {max}"));
            }
        }
        if returns.style as usize >= REVERB_STYLES.len() {
            return Err(format!("there is no reverb style {}", returns.style));
        }
        self.change_mix(|m| m.returns = (returns != Returns::default()).then_some(returns))
    }

    /// Sets the song's output stage; `None`: the song goes out as it is.
    pub fn set_output(&mut self, output: Option<Output>) -> Res<Changes> {
        if let Some(o) = output {
            if !(0.0..=MAX_OUTPUT_LEVEL).contains(&o.level) {
                return Err(format!(
                    "'level' {} is not 0 to {MAX_OUTPUT_LEVEL}",
                    o.level
                ));
            }
        }
        self.change_mix(|m| m.output = output)
    }

    /// Sets the song's meter (`None`: 4 rows a beat, 16 a bar), or a pattern's own (`None`:
    /// the song's). A pattern's that says what the song's says is none.
    pub fn set_meter(&mut self, pattern: Option<usize>, meter: Option<Meter>) -> Res<Changes> {
        if let Some(m) = meter {
            if !(1..=32).contains(&m.rows_per_beat) || !(1..=256).contains(&m.rows_per_bar) {
                return Err("a meter has 1 to 32 rows a beat and 1 to 256 rows a bar".to_owned());
            }
        }
        let Some(index) = pattern else {
            return self.change_mix(|m| m.meter = meter.filter(|m| *m != Meter::default()));
        };
        self.pattern_ref(index)?;
        let meter = meter.filter(|m| *m != self.song.song_meter());
        let ((), changes) = self.edit(|d| {
            let p = &d.song.patterns[index];
            if p.meter != meter || p.meter_kept.is_some() {
                d.change(Change::PatternMeter {
                    index,
                    meter,
                    kept: None,
                });
            }
            Ok(())
        })?;
        Ok(changes)
    }

    /// Stores (or with `None` removes) a piece of the editor's state in the song. It is no
    /// edit: no undo step, no revision, and the song is not modified by it; it is saved with
    /// the next save.
    pub fn set_ui(&mut self, key: &str, value: Option<Value>) -> Res<()> {
        if self.song.studio_kept.is_some() {
            return Err(
                "the song's studio data cannot be read, so nothing can be stored in it".to_owned(),
            );
        }
        if key.is_empty() || key.len() > 64 {
            return Err("a 'key' has 1 to 64 characters".to_owned());
        }
        let mut ui = self
            .song
            .studio
            .as_ref()
            .map_or_else(Default::default, |s| s.ui.clone());
        match value {
            Some(value) => {
                if depth(&value, MAX_UI_DEPTH + 1) > MAX_UI_DEPTH {
                    return Err(format!("'value' is nested deeper than {MAX_UI_DEPTH}"));
                }
                ui.insert(key.to_owned(), value);
                if json_len(&*ui, MAX_UI_BYTES) > MAX_UI_BYTES {
                    return Err(format!(
                        "the editor's state holds at most {MAX_UI_BYTES} bytes"
                    ));
                }
            }
            None if !ui.contains_key(key) => return Ok(()),
            None => {
                ui.remove(key);
            }
        }
        let mut studio = self.song.studio.as_deref().cloned().unwrap_or_default();
        studio.ui = ui;
        self.song.studio = (studio != Studio::default()).then(|| Arc::new(studio));
        Ok(())
    }

    /// What [`set_ui`](Self::set_ui) stored.
    pub fn ui(&self, key: &str) -> Option<&Value> {
        self.song.studio.as_ref()?.ui.get(key)
    }

    /// Changes how an instrument is played: the fields of `set` in the patch's `playing`
    /// (made if the patch has none), or `None` takes the key away. The patch stays as it is
    /// otherwise; one that two slots share becomes this slot's own first.
    pub fn set_playing(&mut self, n: usize, set: Option<&Map<String, Value>>) -> Res<Changes> {
        let index = self.filled_slot(n)?;
        let text = self.patch_json(n)?;
        let value: Option<Value> = match set {
            None => None,
            Some(set) => {
                #[derive(serde::Deserialize)]
                struct PlayingOnly {
                    #[serde(default)]
                    playing: Option<Value>,
                }
                let held: PlayingOnly = serde_json::from_str(&text).map_err(|e| e.to_string())?;
                let mut map = match held.playing {
                    Some(v) if Playing::read(&v).is_ok() => v.as_object().cloned(),
                    _ => None,
                }
                .unwrap_or_else(|| playing_of_none(self.voices_of(index)));
                for (key, v) in set {
                    match (key.as_str(), v) {
                        ("vibrato", Value::Object(parts)) => {
                            only_of("vibrato", parts, &["rate", "depth", "delay", "wheel"])?;
                            let held = map.entry("vibrato").or_insert_with(|| json!({}));
                            for (k, v) in parts {
                                held[k] = tidy(v);
                            }
                        }
                        _ => {
                            map.insert(key.clone(), tidy(v));
                        }
                    }
                }
                let value = Value::Object(map);
                Playing::read(&value)?;
                Some(value)
            }
        };
        let next = with_key(&text, "playing", value.as_ref())?;
        let ((), changes) = self.edit(|d| {
            if with_key(&text, "", None)? != next {
                d.put_patch_text(index, next)?;
            }
            Ok(())
        })?;
        Ok(changes)
    }

    /// Records a slot whose patch text becomes `text` (a copy of its own if it shared one).
    fn put_patch_text(&mut self, index: usize, text: String) -> Res<()> {
        self.freeze_slot(index);
        let mut slot = self.song.slots[index].clone();
        let id = filled_id(&slot)
            .map(str::to_owned)
            .ok_or("the instrument has no patch")?;
        let shared = self
            .song
            .slots
            .iter()
            .enumerate()
            .any(|(i, s)| i != index && s.patch_id.as_deref() == Some(id.as_str()));
        let (pos, text) = if shared {
            let (fresh, text) = self.own_copy(&text)?;
            slot.patch_id = Some(fresh);
            (self.song.patches.len(), text)
        } else {
            let pos = self.song.patches.iter().position(|(k, _)| *k == id);
            (pos.unwrap_or(self.song.patches.len()), text)
        };
        self.change(Change::Slot {
            index,
            slot: Box::new(slot),
            text: Some((pos, Arc::from(text))),
        });
        Ok(())
    }

    // ----- as operations --------------------------------------------------------------------

    pub(super) fn op_set_strip(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["channel", "volume", "pan", "reverb", "chorus"])?;
        let channel = fields::index(op, "channel")?;
        let mut strip = self.song.strip(channel);
        for ((key, min, max), slot) in STRIP_FIELDS.iter().zip([
            &mut strip.volume,
            &mut strip.pan,
            &mut strip.reverb,
            &mut strip.chorus,
        ]) {
            if let Some(v) = fields::opt_number(op, key, *min, *max)? {
                *slot = v;
            }
        }
        done(self.set_strip(channel, strip)?)
    }

    pub(super) fn op_set_returns(&mut self, op: &Value) -> Res<Value> {
        let keys: Vec<&str> = RETURN_FIELDS.iter().map(|f| f.0).collect();
        fields::only(op, &[&keys[..], &["style", "off"]].concat())?;
        let mut returns = self.song.returns();
        let mut given = false;
        if let Some(v) = field(op, "style") {
            let named = |name: &str| REVERB_STYLES.iter().position(|s| *s == name);
            let Some(style) = v.as_str().and_then(named) else {
                return Err(format!("'style' is one of {}", REVERB_STYLES.join(", ")));
            };
            (returns.style, given) = (style as u8, true);
        }
        for ((key, min, max), slot) in RETURN_FIELDS.iter().zip(returns.numbers_mut()) {
            if let Some(v) = fields::opt_number(op, key, *min, *max)? {
                (*slot, given) = (v, true);
            }
        }
        if fields::opt_switch(op, "off")? == Some(true) {
            return done(self.set_returns(Returns::default())?);
        }
        if !given {
            return Err(format!(
                "set_returns needs 'style', '{}' or 'off'",
                keys.join("', '")
            ));
        }
        done(self.set_returns(returns)?)
    }

    pub(super) fn op_set_output(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["level", "limiter", "off"])?;
        let level = fields::opt_number(op, "level", 0.0, MAX_OUTPUT_LEVEL)?;
        let limiter = fields::opt_switch(op, "limiter")?;
        if fields::opt_switch(op, "off")? == Some(true) {
            return done(self.set_output(None)?);
        }
        if level.is_none() && limiter.is_none() {
            return Err("set_output needs 'level', 'limiter' or 'off'".to_owned());
        }
        let now = self.song.output().unwrap_or(Output {
            level: 1.0,
            limiter: true,
        });
        done(self.set_output(Some(Output {
            level: level.unwrap_or(now.level),
            limiter: limiter.unwrap_or(now.limiter),
        }))?)
    }

    pub(super) fn op_set_meter(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["rows_per_beat", "rows_per_bar", "pattern"])?;
        let pattern = fields::opt_index(op, "pattern")?;
        let beat = fields::opt_whole(op, "rows_per_beat", 1, 32)?;
        let bar = fields::opt_whole(op, "rows_per_bar", 1, 256)?;
        let now = pattern.map_or_else(|| self.song.song_meter(), |p| self.song.meter(p));
        let meter = (beat.is_some() || bar.is_some()).then(|| Meter {
            rows_per_beat: beat.map_or(now.rows_per_beat, |v| v as u8),
            rows_per_bar: bar.map_or(now.rows_per_bar, |v| v as u16),
        });
        done(self.set_meter(pattern, meter)?)
    }

    pub(super) fn op_set_playing(&mut self, op: &Value) -> Res<Value> {
        let mut known = vec!["instrument", "off"];
        known.extend(PLAYING_FIELDS);
        fields::only(op, &known)?;
        let n = fields::opt_slot(op)?.ok_or("'instrument' is needed (the slot number, 1-130)")?;
        if fields::opt_switch(op, "off")? == Some(true) {
            return done(self.set_playing(n as usize, None)?);
        }
        let set: Map<String, Value> = PLAYING_FIELDS
            .iter()
            .filter_map(|key| Some(((*key).to_owned(), field(op, key)?.clone())))
            .collect();
        if set.is_empty() {
            return Err(format!(
                "set_playing needs one of {}, or 'off'",
                PLAYING_FIELDS.join(", ")
            ));
        }
        done(self.set_playing(n as usize, Some(&set))?)
    }

    pub(super) fn op_set_ui(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["key", "value"])?;
        self.set_ui(req_str(op, "key")?, field(op, "value").cloned())?;
        Ok(json!({"changed": {}}))
    }
}

fn done(changes: Changes) -> Res<Value> {
    Ok(json!({"changed": changes.to_json()}))
}

/// A number of a script as the file has it: whole numbers without a point.
fn tidy(v: &Value) -> Value {
    match v.as_f64() {
        Some(x) if v.is_f64() && x.fract() == 0.0 && x.abs() < 9.0e15 => json!(x as i64),
        _ => v.clone(),
    }
}
