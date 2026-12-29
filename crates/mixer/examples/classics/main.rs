//! Writes the patches that play the sounds of the classic synths, the file `patches.json` in each
//! folder of `src/midi/classics`.
//!
//! cargo run --release -p cubed-mixer --features songs --example classics
//!
//! A file beside this one has the patches of a synth; `Patch` is what they are written with.

mod cz101;
mod juno106;
mod opl;
// (No synth has to use all of it.)
#[allow(dead_code)]
#[path = "../gm_bank/patch.rs"]
mod patch;
mod prophet5;
mod sid;
mod tb303;
mod tr808;
mod tx81z;

use std::path::PathBuf;

use cubed_dsp::PortId;
use patch::{By, Patch};
use serde_json::json;

const SYNTHS: [(&str, fn() -> Vec<Patch>); 8] = [
    ("juno106", juno106::patches),
    ("tr808", tr808::patches),
    ("tb303", tb303::patches),
    ("cz101", cz101::patches),
    ("prophet5", prophet5::patches),
    ("tx81z", tx81z::patches),
    ("sid", sid::patches),
    ("opl", opl::patches),
];

/// The patch played by an arpeggiator, which a sound sets (its `arpeggio`), at the song's tempo.
/// An accented note is 3 dB louder.
fn arpeggio(mut p: Patch) -> Patch {
    let arp = p.add("arpeggiator", "Arpeggiator", json!({ "tempo_sync": true }));
    let (mixer, accent) = (p.mixer(), PortId::AudioOutput1);
    p.connect((&arp, accent), (&mixer, PortId::GainMod), By::Add, 0.4, 0);
    p
}

/// The files and what is in each: a line for every patch.
pub fn written() -> Vec<(PathBuf, String)> {
    let file = |(synth, patches): &(&str, fn() -> Vec<Patch>)| {
        let mut lines: Vec<String> = Vec::new();
        for patch in patches() {
            let name = json!(patch.name()).to_string();
            let taken = lines.iter().any(|l| l.starts_with(&format!("{name}:")));
            assert!(!taken, "{synth}: two patches are called {name}");
            lines.push(format!("{name}: {}", patch.json()));
        }
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/src/midi/classics");
        let path = [folder, synth, "patches.json"].iter().collect();
        (path, format!("{{\n{}\n}}\n", lines.join(",\n")))
    };
    SYNTHS.iter().map(file).collect()
}

#[allow(dead_code)]
fn main() {
    for (path, text) in written() {
        std::fs::write(&path, &text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        println!("wrote {}, {} KB", path.display(), text.len().div_ceil(1024));
    }
}
