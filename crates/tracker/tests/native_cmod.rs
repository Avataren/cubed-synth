//! The native song model and its `.cmod` container.
//!
//! The first tests are the spike of RECONCILED C3: what serde_json can and
//! cannot do, which decides how the model is deserialised.
#![cfg(feature = "native")]

mod spike {
    use serde::de::{self, MapAccess, Visitor};
    use serde::Deserialize;
    use serde_json::value::RawValue;
    use serde_json::{Map, Value};
    use std::fmt;
    use std::sync::Arc;

    /// An object read by a hand-written visitor: `songPatches` streamed as raw
    /// text, every other key as a `Value`.
    #[derive(Debug)]
    struct Hand {
        patches: Vec<(String, Arc<str>)>,
        other: Map<String, Value>,
    }

    struct PatchList(Vec<(String, Arc<str>)>);

    impl<'de> Deserialize<'de> for PatchList {
        fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = PatchList;
                fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                    f.write_str("an object of patches")
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<PatchList, A::Error> {
                    let mut out = Vec::new();
                    while let Some(key) = map.next_key::<String>()? {
                        let raw: Box<RawValue> = map.next_value()?;
                        out.push((key, Arc::from(raw.get())));
                    }
                    Ok(PatchList(out))
                }
            }
            d.deserialize_map(V)
        }
    }

    impl<'de> Deserialize<'de> for Hand {
        fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = Hand;
                fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                    f.write_str("an object")
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Hand, A::Error> {
                    let mut patches = Vec::new();
                    let mut other = Map::new();
                    while let Some(key) = map.next_key::<String>()? {
                        if key == "songPatches" {
                            patches = map.next_value::<PatchList>()?.0;
                        } else {
                            other.insert(key, map.next_value::<Value>()?);
                        }
                    }
                    Ok(Hand { patches, other })
                }
            }
            d.deserialize_map(V)
        }
    }

    const TEXT: &str = r#"{ "a": 1, "songPatches": {
        "p1": {  "metadata" : {"id":"p1"},   "synthState":{"x":1.50},"audioAssets":{} },
        "p2": [1, 2,   3] }, "z": 2.0 }"#;

    #[test]
    fn raw_value_works_inside_a_hand_written_visitor() {
        let hand: Hand = serde_json::from_str(TEXT).expect("a hand visitor reads RawValue");
        assert_eq!(hand.patches.len(), 2);
        assert_eq!(hand.patches[0].0, "p1");
        // The text is the slice of the input, byte for byte: inner whitespace and number
        // spellings survive, the whitespace around the value does not.
        assert_eq!(
            &*hand.patches[0].1,
            r#"{  "metadata" : {"id":"p1"},   "synthState":{"x":1.50},"audioAssets":{} }"#
        );
        assert_eq!(&*hand.patches[1].1, "[1, 2,   3]");
        assert_eq!(hand.other["a"], serde_json::json!(1));
        assert!(hand.other["z"].is_f64(), "2.0 stays a float in a Value");
    }

    /// What RECONCILED C3 (and the CRITIC's B5) predicted, checked: `RawValue`
    /// cannot be read through serde's buffered `Content`, which is what a
    /// `#[serde(flatten)]` catch-all and an untagged enum read from. (A
    /// `RawValue` that is a DIRECT field of a struct that also has a flatten
    /// catch-all does read, see the next test: serde reads known fields straight
    /// from the map and buffers only the unknown ones. C3 said that fails; it
    /// does not.)
    #[test]
    fn raw_value_inside_the_flatten_catch_all_fails() {
        #[derive(Deserialize, Debug)]
        struct CatchAll {
            #[serde(flatten)]
            #[allow(dead_code)]
            everything: std::collections::BTreeMap<String, Box<RawValue>>,
        }
        let r = serde_json::from_str::<CatchAll>(TEXT);
        assert!(r.is_err(), "RawValue read through flatten's Content: {r:?}");

        #[derive(Deserialize, Debug)]
        #[serde(untagged)]
        enum Either {
            #[allow(dead_code)]
            Raw(Box<RawValue>),
        }
        let r = serde_json::from_str::<Either>(TEXT);
        assert!(
            r.is_err(),
            "RawValue read through untagged's Content: {r:?}"
        );
    }

    #[test]
    fn raw_value_as_a_direct_field_beside_a_flatten_catch_all_reads() {
        #[derive(Deserialize, Debug)]
        struct Beside {
            #[serde(rename = "songPatches")]
            patches: Box<RawValue>,
            #[serde(flatten)]
            extras: Map<String, Value>,
        }
        let b: Beside = serde_json::from_str(TEXT).unwrap();
        assert!(b.patches.get().starts_with('{') && b.patches.get().contains("p2"));
        assert_eq!(b.extras.len(), 2, "a and z are the unknown keys");
        // Why the model is still read by hand-written visitors: a catch-all
        // buffers every unknown value (a copy, and a number is retyped on the way
        // through), and a wrong-typed known field is an error instead of an extra.
        #[derive(Deserialize, Debug)]
        struct Typed {
            #[allow(dead_code)]
            note: Option<String>,
            #[serde(flatten)]
            #[allow(dead_code)]
            extras: Map<String, Value>,
        }
        assert!(serde_json::from_str::<Typed>(r#"{"note": 5}"#).is_err());
    }

    #[test]
    fn number_one_is_not_number_one_point_zero() {
        let one: Value = serde_json::from_str("1").unwrap();
        let one_f: Value = serde_json::from_str("1.0").unwrap();
        assert_ne!(one, one_f, "serde_json compares numbers by representation");
        // ... so the model carries `Number`s as read and a test compares as f64.
        assert_eq!(one.as_f64(), one_f.as_f64());
        // Both spellings survive a round trip.
        assert_eq!(serde_json::to_string(&one).unwrap(), "1");
        assert_eq!(serde_json::to_string(&one_f).unwrap(), "1.0");
        // float_roundtrip is on: the shortest repr parses back exactly.
        let v: Value = serde_json::from_str("0.30000000000000004").unwrap();
        assert_eq!(v.as_f64(), Some(0.1 + 0.2));
    }

    #[test]
    fn a_borrowed_raw_value_is_writable_without_a_copy() {
        // The writer splices a patch's text into a pretty document: `&RawValue`
        // borrows the stored text (validated, not copied).
        let text = r#"{ "k" :  [1,2] }"#;
        #[derive(serde::Serialize)]
        struct Out<'a> {
            p: &'a RawValue,
        }
        let raw: &RawValue = serde_json::from_str(text).unwrap();
        assert_eq!(raw.get(), text);
        let doc = serde_json::to_string_pretty(&Out { p: raw }).unwrap();
        assert!(doc.contains(text), "{doc}");
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

use cubed_tracker::native::{
    peek_cmod, read_cmod, read_cmod_json, to_json, write_cmod, write_cmod_stored, write_cmod_with,
    InterpKind, Interpolation, NativeEntry, NativePattern, NativeSong, NativeTrack, Number,
    PatchInfo, WriteMode, FILE_VERSION, SLOT_COUNT,
};
use serde_json::value::RawValue;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const DAW_PLACEHOLDER_ID: &str = "00000000-0000-4000-8000-000000000000";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("native")
}

fn fixture(parts: &[&str]) -> PathBuf {
    parts.iter().fold(fixtures(), |p, part| p.join(part))
}

fn bytes_of(parts: &[&str]) -> Vec<u8> {
    let path = fixture(parts);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn json_of(parts: &[&str]) -> Value {
    serde_json::from_slice(&bytes_of(parts)).unwrap()
}

/// `n01_*.cmod .. n76_*.cmod`, sorted.
fn songs() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(fixtures())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with('n') && n.ends_with(".cmod"))
        .map(|n| n.trim_end_matches(".cmod").to_owned())
        .collect();
    names.sort();
    assert!(names.len() >= 76, "the 76 synthetic songs: {}", names.len());
    names
}

/// Every `.cmod` of the committed positive fixtures, as (label, path parts).
fn positive_files() -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = songs()
        .into_iter()
        .map(|n| (n.clone(), vec![format!("{n}.cmod")]))
        .collect();
    for dir in ["containers", "versions"] {
        let mut names: Vec<String> = std::fs::read_dir(fixture(&[dir]))
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".cmod"))
            .collect();
        names.sort();
        for n in names {
            out.push((format!("{dir}/{n}"), vec![dir.to_owned(), n]));
        }
    }
    out.push((
        "unknown_keys".to_owned(),
        vec!["unknown_keys.cmod".to_owned()],
    ));
    out
}

fn read_fixture(parts: &[&str]) -> NativeSong {
    read_cmod(&bytes_of(parts)).unwrap_or_else(|e| panic!("{parts:?}: {e}"))
}

/// The song with each patch's text replaced by the compact form of its parsed
/// value: patches are kept verbatim, so two files that spell a patch differently
/// (compact, CRLF, indented) read as songs that differ only there.
fn normalized(mut song: NativeSong) -> NativeSong {
    for (_, text) in &mut song.patches {
        let value: Value = serde_json::from_str(text).unwrap();
        *text = Arc::from(serde_json::to_string(&value).unwrap());
    }
    song
}

/// One entry of a ZIP archive as the test's own reader sees it.
struct ZipEntry {
    name: String,
    flags: u16,
    method: u16,
    dos_time: u16,
    dos_date: u16,
    local_offset: usize,
    data: Vec<u8>,
}

fn le16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}
fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// A small independent ZIP reader (central directory, STORED and DEFLATE) for
/// looking at what the writer produced and at the original `song.json` of a
/// fixture. It does not share code with the crate's reader.
fn zip_entries(zip: &[u8]) -> Vec<ZipEntry> {
    let eocd = (0..=zip.len() - 22)
        .rev()
        .find(|&i| &zip[i..i + 4] == b"PK\x05\x06")
        .expect("end of central directory");
    let count = le16(zip, eocd + 10) as usize;
    let mut at = le32(zip, eocd + 16) as usize;
    let mut out = Vec::new();
    for _ in 0..count {
        assert_eq!(&zip[at..at + 4], b"PK\x01\x02");
        let flags = le16(zip, at + 8);
        let method = le16(zip, at + 10);
        let dos_time = le16(zip, at + 12);
        let dos_date = le16(zip, at + 14);
        let csize = le32(zip, at + 20) as usize;
        let nlen = le16(zip, at + 28) as usize;
        let elen = le16(zip, at + 30) as usize;
        let clen = le16(zip, at + 32) as usize;
        let local = le32(zip, at + 42) as usize;
        let name = String::from_utf8_lossy(&zip[at + 46..at + 46 + nlen]).into_owned();
        let lname = le16(zip, local + 26) as usize;
        let lextra = le16(zip, local + 28) as usize;
        let start = local + 30 + lname + lextra;
        let packed = &zip[start..start + csize];
        let data = match method {
            0 => packed.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec(packed).expect("inflate"),
            m => panic!("method {m}"),
        };
        out.push(ZipEntry {
            name,
            flags,
            method,
            dos_time,
            dos_date,
            local_offset: local,
            data,
        });
        at += 46 + nlen + elen + clen;
    }
    out
}

/// The text of the `.json` entry of a fixture, or the file itself when it is plain JSON.
fn original_text(parts: &[&str]) -> String {
    let bytes = bytes_of(parts);
    let raw = if bytes.starts_with(b"PK") {
        let entries = zip_entries(&bytes);
        let pick = entries
            .iter()
            .find(|e| e.name.to_ascii_lowercase().ends_with(".json"))
            .unwrap_or(&entries[0]);
        pick.data.clone()
    } else {
        bytes
    };
    let text = String::from_utf8(raw).unwrap();
    text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned()
}

/// Compares two JSON values, numbers as f64 (JS prints `1` where serde keeps
/// `1.0`), key order ignored. `Err` names the first difference.
fn same_json(a: &Value, b: &Value, path: &str) -> Result<(), String> {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            if x == y || x.as_f64() == y.as_f64() {
                Ok(())
            } else {
                Err(format!("{path}: {x} != {y}"))
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Err(format!("{path}: array length {} != {}", x.len(), y.len()));
            }
            for (i, (p, q)) in x.iter().zip(y).enumerate() {
                same_json(p, q, &format!("{path}[{i}]"))?;
            }
            Ok(())
        }
        (Value::Object(x), Value::Object(y)) => {
            let kx: Vec<_> = x.keys().collect();
            let ky: Vec<_> = y.keys().collect();
            if kx != ky {
                // Both are sorted maps.
                let only_a: Vec<_> = kx.iter().filter(|k| !y.contains_key(**k)).collect();
                let only_b: Vec<_> = ky.iter().filter(|k| !x.contains_key(**k)).collect();
                return Err(format!(
                    "{path}: keys differ, only left {only_a:?}, only right {only_b:?}"
                ));
            }
            for (k, v) in x {
                same_json(v, &y[k], &format!("{path}.{k}"))?;
            }
            Ok(())
        }
        _ if a == b => Ok(()),
        _ => Err(format!("{path}: {a} != {b}")),
    }
}

fn assert_same_json(a: &Value, b: &Value, what: &str) {
    if let Err(e) = same_json(a, b, "$") {
        panic!("{what}: {e}");
    }
}

/// The patch texts of a song's JSON (`data.songPatches`), exactly as they sit in it.
fn patch_texts(json_text: &str) -> BTreeMap<String, String> {
    #[derive(serde::Deserialize)]
    struct File<'a> {
        #[serde(borrow)]
        data: Data<'a>,
    }
    #[derive(serde::Deserialize)]
    struct Data<'a> {
        #[serde(borrow, rename = "songPatches", default)]
        patches: BTreeMap<String, &'a RawValue>,
    }
    let file: File = serde_json::from_str(json_text).unwrap();
    file.data
        .patches
        .into_iter()
        .map(|(k, v)| (k, v.get().to_owned()))
        .collect()
}

// ---------------------------------------------------------------------------
// The containers
// ---------------------------------------------------------------------------

mod containers {
    use super::*;

    #[test]
    fn every_container_variant_reads_as_the_same_song() {
        let base = normalized(read_fixture(&["n04_cxx.cmod"]));
        assert_eq!(base.version, 5);
        let mut checked = 0;
        for name in [
            "bom_plain_json",
            "compact_json_zip",
            "crlf_json_zip",
            "minimal_data_descriptor",
            "minimal_deflate",
            "minimal_extra_entry_after",
            "minimal_no_utf8_flag",
            "minimal_stored",
            "minimal_zip_comment",
            "plain_json",
            "python_deflate9",
            "zip_directory_entry_first",
            "zip_other_json_first",
            "zip_without_json_name",
        ] {
            let song = normalized(read_fixture(&["containers", &format!("{name}.cmod")]));
            assert_eq!(song, base, "containers/{name}.cmod");
            checked += 1;
        }
        assert_eq!(checked, 14);
    }

    #[test]
    fn the_container_shapes_are_what_they_claim() {
        // The fixtures are only a test of the reader if they have the shapes the
        // README says: look at them with the test's own ZIP reader.
        let flags = |n: &str| zip_entries(&bytes_of(&["containers", n]));
        let stored = flags("minimal_stored.cmod");
        assert_eq!(stored[0].method, 0);
        let dd = bytes_of(&["containers", "minimal_data_descriptor.cmod"]);
        assert_ne!(
            zip_entries(&dd)[0].flags & 0x0008,
            0,
            "data descriptor flag"
        );
        let no_utf8 = flags("minimal_no_utf8_flag.cmod");
        assert_eq!(no_utf8[0].flags & 0x0800, 0);
        let extra = flags("minimal_extra_entry_after.cmod");
        assert!(extra.len() >= 2);
        let dir_first = flags("zip_directory_entry_first.cmod");
        assert!(dir_first[0].name.ends_with('/'));
        let other = flags("zip_other_json_first.cmod");
        assert!(other[0].name.ends_with(".json") && other[0].name != "song.json");
        let noname = flags("zip_without_json_name.cmod");
        assert!(noname
            .iter()
            .all(|e| !e.name.to_ascii_lowercase().ends_with(".json")));
        let comment = bytes_of(&["containers", "minimal_zip_comment.cmod"]);
        let eocd = comment.len() - 22;
        assert!(
            comment
                .windows(4)
                .rposition(|w| w == b"PK\x05\x06")
                .unwrap()
                < eocd
        );
        assert!(bytes_of(&["containers", "bom_plain_json.cmod"]).starts_with(&[0xEF, 0xBB, 0xBF]));
        assert!(bytes_of(&["containers", "plain_json.cmod"]).starts_with(b"{"));
        assert!(original_text(&["containers", "crlf_json_zip.cmod"]).contains("\r\n"));
    }

    #[test]
    fn a_non_ascii_title_survives_and_matches_the_daws_resave() {
        let song = read_fixture(&["containers", "utf8_title.cmod"]);
        let index = json_of(&["index.json"]);
        let title = index["variants"]["containers/utf8_title.cmod"]["title"]
            .as_str()
            .unwrap();
        assert_eq!(song.title, title);
        assert_eq!(
            song.title,
            "S\u{f8}gne \u{2013} \u{591c} \u{266a} \u{1f3b9}"
        );
        let out = to_json(&song, WriteMode::DawCanonical).unwrap();
        let canonical = json_of(&["containers", "utf8_title.canonical.json"]);
        assert_same_json(
            &serde_json::from_str(&out).unwrap(),
            &canonical,
            "utf8_title",
        );
        // Written as UTF-8 text, not escaped.
        assert!(out.contains(title));
    }

    #[test]
    fn plain_json_with_a_bom_and_with_crlf_reads() {
        let text = original_text(&["n04_cxx.cmod"]);
        let base = read_cmod_json(&text).unwrap();
        assert_eq!(base, read_fixture(&["n04_cxx.cmod"]));
        let bom = format!("\u{feff}{text}");
        assert_eq!(read_cmod_json(&bom).unwrap(), base);
        assert_eq!(read_cmod(bom.as_bytes()).unwrap(), base);
        let crlf = text.replace('\n', "\r\n");
        assert_ne!(crlf, text);
        // The patch keeps the line endings it had, so compare by value there.
        assert_eq!(
            normalized(read_cmod(crlf.as_bytes()).unwrap()),
            normalized(base.clone())
        );
        // The writer never starts a file with a BOM and never writes CR.
        let out = to_json(&base, WriteMode::Lossless).unwrap();
        assert!(!out.starts_with('\u{feff}') && !out.contains('\r'));
    }

    #[test]
    fn a_bom_inside_a_zip_entry_is_read_though_the_daw_cannot() {
        // negative/bom_json_zip.cmod: policy `either`: the DAW cannot parse it, we may.
        let song = read_fixture(&["negative", "bom_json_zip.cmod"]);
        assert_eq!(
            normalized(song),
            normalized(read_fixture(&["n04_cxx.cmod"]))
        );
    }

    #[test]
    fn versions_one_to_five_read_and_upgrade() {
        let base = read_fixture(&["n04_cxx.cmod"]);
        for (name, version) in [
            ("n04_cxx.v1.cmod", 1),
            ("n04_cxx.v1.plain_json.cmod", 1),
            ("n04_cxx.v2.cmod", 2),
            ("n04_cxx.v3.cmod", 3),
            ("n04_cxx.v4.cmod", 4),
            ("n04_cxx.v5_float_version.cmod", 5),
        ] {
            let song = read_fixture(&["versions", name]);
            assert_eq!(song.version, version, "{name}");
            // Same song once the version is set the same (older files have no per-pattern
            // rows, no slot tags: normalize fills them as the DAW does).
            let mut upgraded = song.clone();
            upgraded.version = 5;
            assert_eq!(upgraded.slots.len(), SLOT_COUNT, "{name}");
            let written = to_json(&song, WriteMode::DawCanonical).unwrap();
            let canonical = json_of(&["n04_cxx.canonical.json"]);
            assert_same_json(&serde_json::from_str(&written).unwrap(), &canonical, name);
            assert_eq!(
                serde_json::from_str::<Value>(&written).unwrap()["version"],
                json!(FILE_VERSION)
            );
        }
        let _ = base;
    }

    #[test]
    fn bad_versions_are_refused_with_a_clear_message() {
        for name in [
            "version_0",
            "version_6",
            "version_99",
            "version_negative",
            "version_fraction",
            "version_null",
            "version_string",
        ] {
            let err = read_cmod(&bytes_of(&["negative", &format!("{name}.cmod")])).unwrap_err();
            assert!(
                err.starts_with("Cannot read this .cmod: its file version is "),
                "{name}: {err}"
            );
            assert!(err.contains("versions 1 to 5"), "{name}: {err}");
        }
        // The string "5" is quoted in the message so the reader can see why.
        let err = read_cmod(&bytes_of(&["negative", "version_string.cmod"])).unwrap_err();
        assert!(err.contains("\"5\""), "{err}");
        // A file with no version at all.
        let err = read_cmod_json(r#"{"data": {}}"#).unwrap_err();
        assert!(err.contains("no \"version\""), "{err}");
    }

    #[test]
    fn missing_or_empty_data_and_odd_shapes() {
        let err = read_cmod(&bytes_of(&["negative", "no_data.cmod"])).unwrap_err();
        assert!(
            err.starts_with("Cannot read this .cmod:") && err.contains("\"data\""),
            "{err}"
        );
        let err = read_cmod_json(r#"{"version": 5, "data": null}"#).unwrap_err();
        assert!(err.contains("\"data\""), "{err}");
        let err = read_cmod_json(r#"{"version": 5, "data": 7}"#).unwrap_err();
        assert!(err.starts_with("Cannot read this .cmod:"), "{err}");
        let err = read_cmod(&bytes_of(&["negative", "sequence_not_array.cmod"])).unwrap_err();
        assert!(err.contains("data.sequence"), "{err}");
        // A pattern with no tracks, a track with no entries, a null pattern.
        for (text, what) in [
            (
                r#"{"version":5,"data":{"patterns":[{"id":"a","name":"A","rows":4}]}}"#,
                "tracks",
            ),
            (
                r#"{"version":5,"data":{"patterns":[{"id":"a","name":"A","rows":4,"tracks":[{"id":"T01"}]}]}}"#,
                "entries",
            ),
            (r#"{"version":5,"data":{"patterns":[null]}}"#, "patterns"),
        ] {
            let err = read_cmod_json(text).unwrap_err();
            assert!(
                err.starts_with("Cannot read this .cmod:") && err.contains(what),
                "{text}: {err}"
            );
        }
    }

    #[test]
    fn foreign_formats_are_refused_with_the_exact_message() {
        for format in ["a2m", "ahx", "protracker", "s3m", "sid", "xm"] {
            let err =
                read_cmod(&bytes_of(&["negative", &format!("format_{format}.cmod")])).unwrap_err();
            assert_eq!(
                err,
                format!(
                    "This .cmod holds a {format} song (moduleFormat '{format}'); only native synth songs play here for now."
                )
            );
        }
    }

    #[test]
    fn a_foreign_file_that_does_not_fit_our_shapes_is_still_named_by_its_format() {
        // A SID song's data has no patterns of our shape: the refusal names the format.
        let text =
            r#"{"version":5,"data":{"moduleFormat":"sid","patterns":"nonsense","sidFile":"AAAA"}}"#;
        let err = read_cmod_json(text).unwrap_err();
        assert_eq!(
            err,
            "This .cmod holds a sid song (moduleFormat 'sid'); only native synth songs play here for now."
        );
        // An absent tag with a legacy MOD import's `mod` slot is a ProTracker song.
        let text = r#"{"version":1,"data":{"instrumentSlots":[{"slot":1,"patchId":"p","instrumentType":"mod"}]}}"#;
        let err = read_cmod_json(text).unwrap_err();
        assert!(err.contains("protracker"), "{err}");
    }

    #[test]
    fn a_sampler_slot_is_refused_with_the_exact_message() {
        let err = read_cmod(&bytes_of(&["negative", "sampler_slot.cmod"])).unwrap_err();
        assert_eq!(
            err,
            "This .cmod's instrument 01 (SawBass1) is a sampler instrument; only synth instruments play here for now."
        );
    }

    #[test]
    fn a_v1_slot_with_a_patch_is_a_synth_even_when_the_patch_has_a_sampler_node() {
        // The real v1 files (env-gated below) have patches with Sampler nodes and
        // sample assets and no instrumentType: they play. Here the shape: no tags.
        let patch = r#"{"metadata":{"id":"p","name":"P"},"synthState":{"layout":{"voiceCount":1},"samplers":{"s":{"id":"s"}}},"audioAssets":{"sample_s":{"id":"sample_s","type":"sample","base64Data":"AAAA"}}}"#;
        let text = format!(
            r#"{{"version":1,"data":{{"instrumentSlots":[{{"slot":1,"patchId":"p","patchName":"P"}}],"songPatches":{{"p":{patch}}}}}}}"#
        );
        let song = read_cmod_json(&text).unwrap();
        assert_eq!(song.slots[0].instrument_type.as_deref(), Some("synth"));
        assert_eq!(song.slots[0].instrument_format.as_deref(), Some("native"));
        // ... but a patch whose own metadata says sampler makes the slot one: refused.
        let sampler = patch.replace(r#""name":"P""#, r#""name":"P","instrumentType":"sampler""#);
        let text = text.replace(patch, &sampler);
        let err = read_cmod_json(&text).unwrap_err();
        assert!(err.contains("is a sampler instrument"), "{err}");
    }

    #[test]
    fn neither_zip_nor_json_is_refused() {
        for name in ["payload_xm", "payload_mod"] {
            let err = read_cmod(&bytes_of(&["negative", &format!("{name}.cmod")])).unwrap_err();
            assert_eq!(
                err, "Cannot read this .cmod: it is neither a ZIP archive nor JSON text.",
                "{name}"
            );
        }
        let err = read_cmod(b"hello, this is not a song").unwrap_err();
        assert!(err.contains("neither a ZIP archive nor JSON text"), "{err}");
        let err = read_cmod(b"[1, 2, 3]").unwrap_err();
        assert!(err.contains("neither a ZIP archive nor JSON text"), "{err}");
        let err = read_cmod(&bytes_of(&["negative", "empty_file.cmod"])).unwrap_err();
        assert!(err.starts_with("Cannot read this .cmod:"), "{err}");
        // A ZIP whose entry is not JSON.
        let err = read_cmod(&bytes_of(&["negative", "not_json.cmod"])).unwrap_err();
        assert!(err.contains("not JSON"), "{err}");
        // JSON that starts like a song and breaks off.
        let err = read_cmod(b"{\"version\": 5, \"data\": {\"patterns\": [").unwrap_err();
        assert!(err.starts_with("Cannot read this .cmod:"), "{err}");
    }

    #[test]
    fn damaged_zip_archives_are_refused_and_say_why() {
        let expect = |name: &str, needle: &str| {
            let err = read_cmod(&bytes_of(&["negative", &format!("{name}.cmod")])).unwrap_err();
            assert!(err.starts_with("Cannot read this .cmod:"), "{name}: {err}");
            assert!(err.contains(needle), "{name}: {err}");
        };
        expect("truncated_zip", "cut short");
        expect("empty_zip", "no entry");
        expect("zip_bad_crc", "CRC-32");
        expect("zip_encrypted", "encrypted");
        expect("zip_zip64", "zip64");
        expect("zip_unknown_method", "method 12");
        expect("zip_over_cap", "128 MiB");
    }

    #[test]
    fn the_unpacked_size_is_capped_before_inflating() {
        // zip_over_cap.cmod is 130 KB and says it unpacks to 129 MiB: refused from
        // the directory, without allocating 129 MiB.
        let bytes = bytes_of(&["negative", "zip_over_cap.cmod"]);
        assert!(bytes.len() < 1_000_000);
        let err = read_cmod(&bytes).unwrap_err();
        assert!(err.contains("larger than 128 MiB"), "{err}");
    }

    #[test]
    fn follow_the_daw_negatives_load_like_the_daw() {
        let expected = json_of(&["negative", "expected.json"]);
        let files = expected["files"].as_object().unwrap();
        assert_eq!(files.len(), 31);
        let mut loaded = Vec::new();
        for (name, info) in files {
            let result = read_cmod(&bytes_of(&["negative", name]));
            match info["rust"].as_str().unwrap() {
                "refuse" => {
                    let err = result.expect_err(name);
                    assert!(
                        err.starts_with("Cannot read this .cmod:") || err.starts_with("This .cmod"),
                        "{name}: {err}"
                    );
                }
                "follow-daw" => {
                    assert_eq!(info["daw"]["loads"], json!(true), "{name}");
                    result.unwrap_or_else(|e| panic!("{name}: {e}"));
                    loaded.push(name.clone());
                }
                "either" => {
                    // Whatever it does, our writer never produces it.
                    if let Ok(song) = result {
                        let out = write_cmod(&song).unwrap();
                        assert!(read_cmod(&out).is_ok());
                        assert!(!zip_entries(&out)[0].data.starts_with(&[0xEF, 0xBB, 0xBF]));
                    }
                }
                other => panic!("policy {other}"),
            }
        }
        loaded.sort();
        assert_eq!(
            loaded,
            [
                "empty_data.cmod",
                "no_patterns.cmod",
                "sequence_unknown_ids.cmod"
            ]
        );
    }

    #[test]
    fn a_zip_written_here_is_exactly_one_song_json_entry_written_first() {
        let song = read_fixture(&["n42_two_instruments_global.cmod"]);
        let bytes = write_cmod(&song).unwrap();
        assert!(
            bytes.starts_with(b"PK\x03\x04"),
            "the local header is the first thing in the file"
        );
        let entries = zip_entries(&bytes);
        assert_eq!(entries.len(), 1);
        let e = &entries[0];
        assert_eq!(e.name, "song.json");
        assert_eq!(e.local_offset, 0);
        assert_eq!(e.method, 8, "DEFLATE");
        assert_eq!(
            e.flags, 0x0800,
            "UTF-8 name, no data descriptor, no encryption"
        );
        assert_eq!(e.dos_time, 0);
        assert_eq!(e.dos_date, 0x0021, "1980-01-01");
        // No archive comment, no extra fields, and the entry is the song JSON.
        assert_eq!(le16(&bytes, bytes.len() - 2), 0);
        assert_eq!(
            e.data,
            to_json(&song, WriteMode::Lossless).unwrap().into_bytes()
        );
        // Reads back to the same song.
        assert_eq!(read_cmod(&bytes).unwrap(), song);
    }

    #[test]
    fn written_bytes_are_reproducible() {
        for (label, parts) in positive_files().into_iter().step_by(7) {
            let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
            let song = read_fixture(&parts);
            let a = write_cmod(&song).unwrap();
            let b = write_cmod(&song).unwrap();
            assert_eq!(a, b, "{label}: the same song gives the same bytes");
            // Rust to Rust is a fixed point: read what was written and write it again.
            let again = write_cmod(&read_cmod(&a).unwrap()).unwrap();
            assert_eq!(a, again, "{label}: read(write(x)) writes the same bytes");
        }
    }

    #[test]
    fn a_stored_zip_reads_the_same() {
        let song = read_fixture(&["n31_interpolation.cmod"]);
        let stored = write_cmod_stored(&song).unwrap();
        let entries = zip_entries(&stored);
        assert_eq!(entries[0].method, 0);
        assert_eq!(read_cmod(&stored).unwrap(), song);
        assert!(stored.len() > write_cmod(&song).unwrap().len());
    }

    #[test]
    fn peek_says_what_the_file_is_without_reading_it_all() {
        let bytes = bytes_of(&["n04_cxx.cmod"]);
        let info = peek_cmod(&bytes).unwrap();
        assert_eq!(info.version, 5);
        assert_eq!(info.module_format, "native");
        assert_eq!(info.title, "n04_cxx");
        assert_eq!(info.author, "daw-harness");
        assert_eq!(info.size, original_text(&["n04_cxx.cmod"]).len());
        assert_eq!(
            peek_cmod(&bytes_of(&["versions", "n04_cxx.v1.cmod"]))
                .unwrap()
                .version,
            1
        );
        assert_eq!(
            peek_cmod(&bytes_of(&["containers", "bom_plain_json.cmod"]))
                .unwrap()
                .title,
            "n04_cxx"
        );
        assert_eq!(
            peek_cmod(&bytes_of(&["containers", "utf8_title.cmod"]))
                .unwrap()
                .title,
            "S\u{f8}gne \u{2013} \u{591c} \u{266a} \u{1f3b9}"
        );
        // A foreign file is described, not refused; a bad container or version is.
        assert_eq!(
            peek_cmod(&bytes_of(&["negative", "format_xm.cmod"]))
                .unwrap()
                .module_format,
            "xm"
        );
        assert!(peek_cmod(&bytes_of(&["negative", "version_6.cmod"])).is_err());
        assert!(peek_cmod(&bytes_of(&["negative", "truncated_zip.cmod"])).is_err());
        assert!(peek_cmod(&bytes_of(&["negative", "payload_xm.cmod"])).is_err());
        assert!(peek_cmod(&bytes_of(&["negative", "no_data.cmod"])).is_err());
    }
}

// ---------------------------------------------------------------------------
// The ZIP reader against hand-built archives
// ---------------------------------------------------------------------------

mod zip_reader {
    use super::*;

    fn crc32(data: &[u8]) -> u32 {
        let mut c = 0xFFFF_FFFFu32;
        for &b in data {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
        }
        !c
    }

    /// One entry of an archive being built by hand.
    #[derive(Clone)]
    struct Part {
        name: String,
        flags: u16,
        method: u16,
        packed: Vec<u8>,
        /// What the directory says it unpacks to, and its CRC.
        size: u32,
        crc: u32,
        local_extra: Vec<u8>,
        central_extra: Vec<u8>,
    }

    fn stored(name: &str, data: &[u8]) -> Part {
        Part {
            name: name.to_owned(),
            flags: 0,
            method: 0,
            packed: data.to_vec(),
            size: data.len() as u32,
            crc: crc32(data),
            local_extra: vec![],
            central_extra: vec![],
        }
    }

    fn deflated(name: &str, data: &[u8]) -> Part {
        Part {
            method: 8,
            packed: miniz_oxide::deflate::compress_to_vec(data, 6),
            ..stored(name, data)
        }
    }

    fn directory(name: &str) -> Part {
        stored(name, b"")
    }

    fn build(parts: &[Part], comment: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut offsets = Vec::new();
        for p in parts {
            offsets.push(out.len() as u32);
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&p.flags.to_le_bytes());
            out.extend_from_slice(&p.method.to_le_bytes());
            out.extend_from_slice(&[0, 0, 0x21, 0]);
            out.extend_from_slice(&p.crc.to_le_bytes());
            out.extend_from_slice(&(p.packed.len() as u32).to_le_bytes());
            out.extend_from_slice(&p.size.to_le_bytes());
            out.extend_from_slice(&(p.name.len() as u16).to_le_bytes());
            out.extend_from_slice(&(p.local_extra.len() as u16).to_le_bytes());
            out.extend_from_slice(p.name.as_bytes());
            out.extend_from_slice(&p.local_extra);
            out.extend_from_slice(&p.packed);
        }
        let cd = out.len();
        for (p, off) in parts.iter().zip(&offsets) {
            out.extend_from_slice(b"PK\x01\x02");
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&p.flags.to_le_bytes());
            out.extend_from_slice(&p.method.to_le_bytes());
            out.extend_from_slice(&[0, 0, 0x21, 0]);
            out.extend_from_slice(&p.crc.to_le_bytes());
            out.extend_from_slice(&(p.packed.len() as u32).to_le_bytes());
            out.extend_from_slice(&p.size.to_le_bytes());
            out.extend_from_slice(&(p.name.len() as u16).to_le_bytes());
            out.extend_from_slice(&(p.central_extra.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&[0; 8]);
            out.extend_from_slice(&off.to_le_bytes());
            out.extend_from_slice(p.name.as_bytes());
            out.extend_from_slice(&p.central_extra);
        }
        let cd_len = out.len() - cd;
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&(parts.len() as u16).to_le_bytes());
        out.extend_from_slice(&(parts.len() as u16).to_le_bytes());
        out.extend_from_slice(&(cd_len as u32).to_le_bytes());
        out.extend_from_slice(&(cd as u32).to_le_bytes());
        out.extend_from_slice(&(comment.len() as u16).to_le_bytes());
        out.extend_from_slice(comment);
        out
    }

    fn song_text() -> Vec<u8> {
        original_text(&["n04_cxx.cmod"]).into_bytes()
    }

    fn reads(zip: &[u8]) -> NativeSong {
        read_cmod(zip).unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn the_data_starts_after_the_local_headers_own_extra_field() {
        let song = song_text();
        let mut part = deflated("song.json", &song);
        part.local_extra = vec![0xAA; 24]; // the local header says 24, the directory says 0
        assert_eq!(
            reads(&build(&[part.clone()], b"")),
            read_fixture(&["n04_cxx.cmod"])
        );
        part.method = 0;
        part.packed = song.clone();
        assert_eq!(reads(&build(&[part], b"")), read_fixture(&["n04_cxx.cmod"]));
    }

    #[test]
    fn an_end_record_inside_the_archive_comment_is_not_taken_for_the_real_one() {
        let mut comment = b"a note PK\x05\x06".to_vec();
        comment.extend_from_slice(&[0; 18]);
        comment.extend_from_slice(b" and then some more text after the fake record");
        let zip = build(&[deflated("song.json", &song_text())], &comment);
        assert_eq!(reads(&zip), read_fixture(&["n04_cxx.cmod"]));
        // Junk after the archive (no exact match): the last record that fits.
        let mut junk = build(&[deflated("song.json", &song_text())], b"");
        junk.extend_from_slice(&[0xEE; 40]);
        assert_eq!(reads(&junk), read_fixture(&["n04_cxx.cmod"]));
    }

    #[test]
    fn the_song_is_the_first_json_entry_whatever_the_case_or_folder() {
        let song = song_text();
        let want = read_fixture(&["n04_cxx.cmod"]);
        for names in [
            vec!["SONG.JSON"],
            vec!["sub/dir/song.json"],
            vec!["readme.txt", "song.json"],
            vec!["notes.md", "other.dat", "x.Json"],
        ] {
            let mut parts: Vec<Part> = names.iter().map(|n| stored(n, b"not a song")).collect();
            let last = parts.len() - 1;
            parts[last] = deflated(names[last], &song);
            assert_eq!(reads(&build(&parts, b"")), want, "{names:?}");
        }
        // No `.json` name: the first entry that is not a folder.
        let parts = [
            directory("folder/"),
            deflated("data.bin", &song),
            stored("later", b"x"),
        ];
        assert_eq!(reads(&build(&parts, b"")), want);
        // Only folders.
        let err = read_cmod(&build(&[directory("a/"), directory("b/")], b"")).unwrap_err();
        assert!(err.contains("only folders"), "{err}");
    }

    #[test]
    fn lies_about_sizes_and_bad_entries_are_refused_without_panicking() {
        let song = song_text();
        // The directory says it unpacks to fewer bytes than it does: the stream outgrows the limit.
        let mut p = deflated("song.json", &song);
        p.size -= 10;
        let err = read_cmod(&build(&[p], b"")).unwrap_err();
        assert!(err.contains("does not inflate"), "{err}");
        // ... or to more: another size than the archive says.
        let mut p = deflated("song.json", &song);
        p.size += 10;
        let err = read_cmod(&build(&[p], b"")).unwrap_err();
        assert!(err.contains("another size"), "{err}");
        // A stored entry whose two sizes differ.
        let mut p = stored("song.json", &song);
        p.size += 1;
        let err = read_cmod(&build(&[p], b"")).unwrap_err();
        assert!(err.contains("sizes differ"), "{err}");
        // A deflate bomb: 4 MiB of zeros declared as 100 bytes is stopped at 100.
        let zeros = vec![0u8; 4 * 1024 * 1024];
        let mut p = stored("song.json", &zeros);
        p.method = 8;
        p.packed = miniz_oxide::deflate::compress_to_vec(&zeros, 1);
        p.size = 100;
        let err = read_cmod(&build(&[p], b"")).unwrap_err();
        assert!(err.starts_with("Cannot read this .cmod:"), "{err}");
        // The strong-encryption flag and zip64 extra field.
        let mut p = stored("song.json", &song);
        p.flags = 0x0040;
        assert!(read_cmod(&build(&[p], b""))
            .unwrap_err()
            .contains("encrypted"));
        let mut p = stored("song.json", &song);
        p.central_extra = vec![0x01, 0x00, 0x04, 0x00, 1, 2, 3, 4];
        assert!(read_cmod(&build(&[p], b"")).unwrap_err().contains("zip64"));
        // A CRC that is wrong.
        let mut p = deflated("song.json", &song);
        p.crc ^= 1;
        assert!(read_cmod(&build(&[p], b"")).unwrap_err().contains("CRC-32"));
        // A local header that is not one, and data that runs past the end of the file.
        let mut zip = build(&[deflated("song.json", &song)], b"");
        zip[2] = b'X';
        assert!(read_cmod(&zip).is_err());
        let mut zip = build(&[deflated("song.json", &song)], b"");
        let cd = zip.windows(4).rposition(|w| w == b"PK\x01\x02").unwrap();
        zip[cd + 20..cd + 24].copy_from_slice(&0x7FFF_0000u32.to_le_bytes());
        let err = read_cmod(&zip).unwrap_err();
        assert!(err.contains("past the end"), "{err}");
    }

    #[test]
    fn a_damaged_json_song_never_panics() {
        // Structural damage in a small song that has every kind of thing in it.
        let text = r##"{"version":5,"x":[1,2.0],"data":{"currentSong":{"title":"T","bpm":120,"y":null},
            "initialSpeed":6,"patternRows":16,"stepSize":1,"sequence":["p","p"],"currentPatternId":"p",
            "patterns":[{"id":"p","name":"P","rows":4,"z":{},"tracks":[{"id":"T01","name":"t","color":"#fff",
              "entries":[{"row":0,"note":"C-4","instrument":"01","volume":"40","macro":"A40","macro2":"M80","e":1},
                         {"row":1.5},{"row":"2"},{"note":5}],
              "interpolations":[{"startRow":0,"endRow":3,"macroIndex":0,"startValue":0,"endValue":1,"interpolation":"linear","q":true}]}]}],
            "instrumentSlots":[{"slot":1,"patchId":"a","patchName":"A","volume":1.5,"w":[]},null,7,{"slot":"x"}],
            "activeInstrumentId":"01","currentInstrumentPage":0,
            "songPatches":{"a":{"metadata":{"id":"a","name":"A"},"synthState":{"layout":{"voiceCount":2}},"audioAssets":{}},"b":null}}}"##;
        assert!(read_cmod_json(text).is_ok());
        let bytes = text.as_bytes();
        for at in (0..bytes.len()).step_by(3) {
            for replacement in *b"\"{}[],:0nt-." {
                let mut bad = bytes.to_vec();
                bad[at] = replacement;
                if let Ok(s) = String::from_utf8(bad) {
                    let _ = read_cmod_json(&s);
                }
            }
            let _ = read_cmod_json(&text[..at]);
        }
    }

    #[test]
    fn no_truncation_and_no_flipped_byte_panics() {
        // A reader that indexes with the numbers a file gives it must never panic on a bad file.
        let zip = write_cmod(&NativeSong::empty()).unwrap();
        for len in 0..zip.len() {
            let _ = read_cmod(&zip[..len]);
        }
        for at in 0..zip.len() {
            for flip in [0x01u8, 0x80, 0xFF] {
                let mut bad = zip.clone();
                bad[at] ^= flip;
                let _ = read_cmod(&bad);
            }
        }
        // And the plain-JSON path.
        let json = to_json(&NativeSong::empty(), WriteMode::Lossless).unwrap();
        for len in (0..json.len()).step_by(7) {
            let _ = read_cmod(&json.as_bytes()[..len]);
        }
    }
}

// ---------------------------------------------------------------------------
// The DAW's own re-save as the target of WriteMode::DawCanonical
// ---------------------------------------------------------------------------

mod canonical {
    use super::*;

    /// Our canonical JSON for `parts`, as a value.
    fn ours(parts: &[&str]) -> Value {
        let song = read_fixture(parts);
        serde_json::from_str(&to_json(&song, WriteMode::DawCanonical).unwrap()).unwrap()
    }

    #[test]
    fn all_76_songs_write_what_the_daw_writes_back() {
        let mut n = 0;
        for name in songs() {
            let want = json_of(&[&format!("{name}.canonical.json")]);
            assert_same_json(&ours(&[&format!("{name}.cmod")]), &want, &name);
            n += 1;
        }
        assert_eq!(n, 76);
    }

    #[test]
    fn the_container_variants_write_the_daws_resave_of_n04() {
        let want = json_of(&["n04_cxx.canonical.json"]);
        for (label, parts) in positive_files() {
            if !label.starts_with("containers/") || label.contains("utf8_title") {
                continue;
            }
            let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
            assert_same_json(&ours(&parts), &want, &label);
        }
    }

    #[test]
    fn unknown_keys_are_dropped_where_the_daw_drops_them_and_only_there() {
        let got = ours(&["unknown_keys.cmod"]);
        let want = json_of(&["unknown_keys.canonical.json"]);
        assert_same_json(&got, &want, "unknown_keys");
        // What the DAW keeps: pattern, track, entry, patch, metadata. What it drops:
        // data and slot keys, and the orphan patch.
        let data = &got["data"];
        assert_eq!(data["patterns"][0]["x_pattern"], json!({"a": 1}));
        assert_eq!(data["patterns"][0]["tracks"][0]["x_track"], json!([1, 2]));
        assert_eq!(
            data["patterns"][0]["tracks"][0]["entries"][0]["x_entry"],
            json!(true)
        );
        assert!(data.get("x_studio").is_none());
        assert!(data["instrumentSlots"][0].get("x_slot").is_none());
        let patches = data["songPatches"].as_object().unwrap();
        assert_eq!(patches.len(), 1, "the orphan is dropped");
        let patch = patches.values().next().unwrap();
        assert_eq!(patch["x_patch"], json!("a patch-level key"));
        assert_eq!(patch["metadata"]["x_meta"], json!("a metadata key"));
    }

    #[test]
    fn the_daws_defaults_for_a_song_with_nothing_in_it() {
        // negative/empty_data, no_patterns, sequence_unknown_ids: loaded like the DAW.
        for name in ["empty_data", "no_patterns", "sequence_unknown_ids"] {
            let mut got = ours(&["negative", &format!("{name}.cmod")]);
            let mut want = json_of(&["negative", &format!("{name}.canonical.json")]);
            // A song with no pattern gets one with a fresh id (a random UUID in the DAW,
            // a placeholder in the file): compare ignoring the id.
            let placeholder =
                want["data"]["patterns"][0]["id"].as_str() == Some(DAW_PLACEHOLDER_ID);
            if placeholder {
                let ours_id = got["data"]["patterns"][0]["id"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                for v in [&mut got, &mut want] {
                    v["data"]["patterns"][0]["id"] = json!("PLACEHOLDER");
                    v["data"]["sequence"] = json!(["PLACEHOLDER"]);
                    v["data"]["currentPatternId"] = json!("PLACEHOLDER");
                }
                assert!(!ours_id.is_empty());
            }
            assert_same_json(&got, &want, name);
        }
        // empty_data: a pattern of 64 rows with 8 tracks T01..T08, the default colours.
        let song = read_fixture(&["negative", "empty_data.cmod"]);
        assert_eq!(song.patterns.len(), 1);
        assert_eq!(song.patterns[0].rows, 64);
        assert_eq!(song.patterns[0].tracks.len(), 8);
        assert_eq!(song.patterns[0].tracks[7].id, "T08");
        assert_eq!(song.patterns[0].tracks[7].color.as_deref(), Some("#b08bff"));
        assert_eq!(song.title, "Untitled song");
        assert_eq!(song.author, "Unknown");
        assert_eq!(song.bpm, Number::from(120));
        assert_eq!(song.initial_speed, 6);
        assert_eq!(song.slots.len(), 130);
        assert!(song.patches.is_empty());
        // sequence_unknown_ids: the first pattern.
        let song = read_fixture(&["negative", "sequence_unknown_ids.cmod"]);
        assert_eq!(song.sequence, [song.patterns[0].id.clone()]);
    }

    #[test]
    fn the_loaders_rules_n72_to_n75() {
        // n72: initialSpeed 99 -> 31; no title/bpm -> defaults; missing keys -> 1, 0, null, true, 64;
        // a currentPatternId naming nothing -> the first sequence entry.
        let s = read_fixture(&["n72_norm_header.cmod"]);
        assert_eq!(s.initial_speed, 31);
        assert_eq!(s.title, "Untitled song");
        assert_eq!(s.bpm, Number::from(120));
        assert_eq!(s.step_size, Number::from(1));
        assert_eq!(s.current_instrument_page, Number::from(0));
        assert_eq!(s.active_instrument_id, None);
        assert!(s.linear_frequency);
        assert_eq!(s.pattern_rows, 64);
        assert_eq!(
            s.current_pattern_id.as_deref(),
            Some(s.sequence[0].as_str())
        );
        // n73: 0 is finite and clamps to 1 (not the default 6). n74: a string is not finite: 6.
        assert_eq!(
            read_fixture(&["n73_norm_speed_floor.cmod"]).initial_speed,
            1
        );
        assert_eq!(
            read_fixture(&["n74_norm_speed_string.cmod"]).initial_speed,
            6
        );
        // n75: 300 -> 256, 0 -> 1, 2.6 -> 3, "12" -> 64, null and missing -> the song's 8, -5 -> 1.
        let s = read_fixture(&["n75_norm_pattern_rows.cmod"]);
        let rows: Vec<u32> = s.patterns.iter().map(|p| p.rows).collect();
        assert_eq!(rows, [256, 1, 3, 64, 8, 8, 1]);
        // The entries past the end are kept in the file and never match a row.
        let long = &s.patterns[0].tracks[0];
        assert!(long.entries.iter().any(|e| e.row_index() == Some(299)));
        assert!(long.entry_at(255).is_some());
    }

    #[test]
    fn n76_slots_are_cut_padded_numbered_and_never_renumbered() {
        let s = read_fixture(&["n76_norm_slots.cmod"]);
        assert_eq!(s.slots.len(), SLOT_COUNT, "135 slots are cut to 130");
        // index 1: a `null` element is a default slot numbered by its index.
        assert_eq!(s.slots[1].slot, 2);
        assert!(!s.slots[1].is_filled());
        // index 2: no `slot` key: index + 1.
        assert_eq!(s.slots[2].slot, 3);
        assert!(s.slots[2].is_filled());
        // index 3 is numbered 4 and names a patch the song does not have; it stays, and plays nothing.
        assert_eq!(s.slots[3].slot, 4);
        assert!(s.slots[3].is_filled());
        assert!(s.slot_patch(4).is_none());
        // index 4 is numbered 3: the DAW keeps both numbers and builds from the FIRST slot numbered 3.
        assert_eq!(s.slots[4].slot, 3);
        assert_eq!(s.duplicate_slot_numbers(), [3]);
        assert_eq!(s.slot_index(3), Some(2));
        assert_eq!(
            s.slot_patch(3).unwrap().as_ref(),
            s.patch("patch_1763675032191_paui29z").unwrap().as_ref()
        );
        // index 5 would be 6 in a clean file; here its number is 6 and nothing is numbered 5.
        assert_eq!(s.slot_index(5), None);
        // Both numbers are written back as they were.
        let out: Value = serde_json::from_str(&to_json(&s, WriteMode::Lossless).unwrap()).unwrap();
        let slots = out["data"]["instrumentSlots"].as_array().unwrap();
        assert_eq!(slots.len(), 130);
        assert_eq!(slots[2]["slot"], json!(3));
        assert_eq!(slots[4]["slot"], json!(3));
        // The patch only a cut slot named is a kept orphan in the lossless file and gone in the canonical one.
        let lossless: Value = out;
        let canonical: Value =
            serde_json::from_str(&to_json(&s, WriteMode::DawCanonical).unwrap()).unwrap();
        assert!(
            lossless["data"]["songPatches"].as_object().unwrap().len()
                >= canonical["data"]["songPatches"].as_object().unwrap().len()
        );
    }

    #[test]
    fn a_track_without_interpolations_stays_without_them() {
        let s = read_fixture(&["n76_norm_slots.cmod"]);
        let track = &s.patterns[0].tracks[0];
        assert!(track.interpolations.is_none());
        for mode in [WriteMode::Lossless, WriteMode::DawCanonical] {
            let out: Value = serde_json::from_str(&to_json(&s, mode).unwrap()).unwrap();
            let t = &out["data"]["patterns"][0]["tracks"][0];
            assert!(t.get("interpolations").is_none(), "{mode:?}: not injected");
        }
        // A track the editor makes carries `[]` (what the DAW writes for its own).
        assert_eq!(NativeTrack::new(0).interpolations, Some(vec![]));
        let empty: Value =
            serde_json::from_str(&to_json(&NativeSong::empty(), WriteMode::Lossless).unwrap())
                .unwrap();
        assert_eq!(
            empty["data"]["patterns"][0]["tracks"][0]["interpolations"],
            json!([])
        );
    }
}

// ---------------------------------------------------------------------------
// Lossless: what is read is what is written
// ---------------------------------------------------------------------------

mod lossless {
    use super::*;

    /// n31's song.json with an unknown key at every level the model has.
    fn song_with_unknown_keys() -> Value {
        let mut v: Value =
            serde_json::from_str(&original_text(&["n31_interpolation.cmod"])).unwrap();
        v["x_file"] = json!({"a": [1, 2.0, "x"], "b": null});
        let data = &mut v["data"];
        data["x_data"] = json!({"nested": {"deep": [true, 1.0e3, 0.1]}});
        data["currentSong"]["x_song"] = json!("a currentSong key");
        let pattern = &mut data["patterns"][0];
        pattern["x_pattern"] = json!(["p", 1.0]);
        let track = &mut pattern["tracks"][0];
        track["x_track"] = json!({"t": 2.0});
        track["entries"][0]["x_entry"] = json!({"e": [1, 2.50]});
        assert!(
            !track["interpolations"].as_array().unwrap().is_empty(),
            "n31 has interpolation ranges"
        );
        track["interpolations"][0]["x_range"] = json!("a range key");
        let slot = data["instrumentSlots"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|s| s.get("patchId").is_some())
            .unwrap();
        slot["x_slot"] = json!({"s": 1.0});
        slot["modVolume"] = json!(5);
        let patches = data["songPatches"].as_object_mut().unwrap();
        for patch in patches.values_mut() {
            patch["x_patch"] = json!("a patch key");
            patch["metadata"]["x_meta"] = json!(7.0);
            patch["synthState"]["x_state"] = json!([1.0, {"k": 0.5}]);
        }
        v
    }

    #[test]
    fn unknown_keys_survive_at_every_level() {
        let original = song_with_unknown_keys();
        let song = read_cmod_json(&serde_json::to_string_pretty(&original).unwrap()).unwrap();
        // Where they sit in the model.
        assert_eq!(song.file_extras["x_file"], original["x_file"]);
        assert_eq!(song.data_extras["x_data"], original["data"]["x_data"]);
        assert_eq!(song.song_extras["x_song"], json!("a currentSong key"));
        let track = &song.patterns[0].tracks[0];
        assert_eq!(song.patterns[0].extras["x_pattern"], json!(["p", 1.0]));
        assert_eq!(track.extras["x_track"], json!({"t": 2.0}));
        assert_eq!(track.entries[0].extras["x_entry"], json!({"e": [1, 2.50]}));
        assert_eq!(
            track.interpolations.as_ref().unwrap()[0].extras["x_range"],
            json!("a range key")
        );
        let slot = song.slots.iter().find(|s| s.is_filled()).unwrap();
        assert_eq!(slot.extras["x_slot"], json!({"s": 1.0}));
        assert_eq!(slot.extras["modVolume"], json!(5));

        // Written back: every key, value for value and the number spellings (`2.0`, `1000.0`) too.
        let text = to_json(&song, WriteMode::Lossless).unwrap();
        let written: Value = serde_json::from_str(&text).unwrap();
        assert_same_json(&written, &original, "lossless round trip");
        for path in [
            "/x_file",
            "/data/x_data",
            "/data/patterns/0/x_pattern",
            "/data/patterns/0/tracks/0/x_track",
        ] {
            assert_eq!(
                serde_json::to_string(written.pointer(path).unwrap()).unwrap(),
                serde_json::to_string(original.pointer(path).unwrap()).unwrap(),
                "{path}: the same text, `2.0` stays `2.0`"
            );
        }
        // Reading what was written gives the same song (a fixed point).
        assert_eq!(read_cmod_json(&text).unwrap(), song);
    }

    #[test]
    fn the_canonical_mode_drops_the_daws_drops_from_the_same_song() {
        let original = song_with_unknown_keys();
        let song = read_cmod_json(&serde_json::to_string_pretty(&original).unwrap()).unwrap();
        let out: Value =
            serde_json::from_str(&to_json(&song, WriteMode::DawCanonical).unwrap()).unwrap();
        assert!(out.get("x_file").is_none());
        assert!(out["data"].get("x_data").is_none());
        assert!(out["data"]["currentSong"].get("x_song").is_none());
        let slot = out["data"]["instrumentSlots"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s.get("patchId").is_some())
            .unwrap();
        assert!(slot.get("x_slot").is_none() && slot.get("modVolume").is_none());
        // Kept: pattern, track, entry, range, patch, metadata, synthState keys.
        assert_eq!(out["data"]["patterns"][0]["x_pattern"], json!(["p", 1.0]));
        assert_eq!(
            out["data"]["patterns"][0]["tracks"][0]["x_track"],
            json!({"t": 2.0})
        );
        assert_eq!(
            out["data"]["patterns"][0]["tracks"][0]["entries"][0]["x_entry"],
            json!({"e": [1, 2.50]})
        );
        assert_eq!(
            out["data"]["patterns"][0]["tracks"][0]["interpolations"][0]["x_range"],
            json!("a range key")
        );
        let patch = out["data"]["songPatches"]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap();
        assert_eq!(patch["x_patch"], json!("a patch key"));
        assert_eq!(patch["metadata"]["x_meta"], json!(7.0));
        assert_eq!(patch["synthState"]["x_state"], json!([1.0, {"k": 0.5}]));
    }

    #[test]
    fn orphan_patches_are_kept_by_the_lossless_writer_and_dropped_by_the_canonical_one() {
        let song = read_fixture(&["unknown_keys.cmod"]);
        assert_eq!(song.patches.len(), 2);
        assert_eq!(song.orphan_patch_ids(), ["orphan-patch-not-in-any-slot"]);
        let lossless: Value =
            serde_json::from_str(&to_json(&song, WriteMode::Lossless).unwrap()).unwrap();
        assert_eq!(
            lossless["data"]["songPatches"].as_object().unwrap().len(),
            2
        );
        assert!(lossless["data"]["songPatches"]
            .get("orphan-patch-not-in-any-slot")
            .is_some());
        // The whole file, unknown data-level key included, is what was read.
        assert_same_json(
            &lossless,
            &serde_json::from_str(&original_text(&["unknown_keys.cmod"])).unwrap(),
            "unknown_keys lossless",
        );
        let canonical: Value =
            serde_json::from_str(&to_json(&song, WriteMode::DawCanonical).unwrap()).unwrap();
        assert_eq!(
            canonical["data"]["songPatches"].as_object().unwrap().len(),
            1
        );
    }

    #[test]
    fn patch_text_is_byte_identical_through_read_and_write() {
        let mut checked = 0;
        for (label, parts) in positive_files() {
            let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
            let original = patch_texts(&original_text(&parts));
            let song = read_fixture(&parts);
            // What the model holds is the text of the file ...
            assert_eq!(song.patches.len(), original.len(), "{label}");
            for (id, text) in &song.patches {
                assert_eq!(text.as_ref(), original[id], "{label}: patch {id} as read");
            }
            // ... and what is written is the text that was held.
            let written = to_json(&song, WriteMode::Lossless).unwrap();
            let after = patch_texts(&written);
            for (id, text) in &original {
                assert_eq!(&after[id], text, "{label}: patch {id} as written");
                checked += 1;
            }
            // The ZIP the writer makes holds the same bytes.
            let zipped = zip_entries(&write_cmod(&song).unwrap());
            assert_eq!(zipped[0].data, written.as_bytes(), "{label}");
        }
        assert!(checked > 90);
    }

    #[test]
    fn a_large_patch_with_odd_text_is_kept_to_the_byte() {
        // Spacing, escapes, number spellings and a few megabytes of audio: none of it is touched.
        let base64: String = (0..3_000_000u32)
            .map(|i| {
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
                    [(i * 7 % 64) as usize] as char
            })
            .collect();
        let patch = format!(
            "{{ \"metadata\" : {{\"id\":\"big\", \"name\":\"B\\u00e9\\/g \\\"quoted\\\"\", \"created\": 1763675032191,\n\t\"modified\":1.50E3,\"version\":1}},\r\n \"synthState\":{{\"layout\":{{\"voiceCount\":2}},\"x\":[1.0, -0, 12345678901234567890, 1e-7, 0.30000000000000004]}},\n\"audioAssets\":{{\"sample_a\":{{\"id\":\"sample_a\",\"type\":\"sample\",\"base64Data\":\"{base64}\",\"sampleRate\":44100.0,\"channels\":1}}}} }}"
        );
        let text = format!(
            r#"{{"version":5,"data":{{"instrumentSlots":[{{"slot":1,"patchId":"big","patchName":"B","instrumentName":"B"}}],"songPatches":{{"big":{patch}}}}}}}"#
        );
        let song = read_cmod_json(&text).unwrap();
        assert_eq!(song.patch("big").unwrap().as_ref(), patch);
        let written = to_json(&song, WriteMode::Lossless).unwrap();
        assert!(
            written.contains(&patch),
            "the patch text is spliced in unchanged"
        );
        // Through the ZIP and back.
        let again = read_cmod(&write_cmod(&song).unwrap()).unwrap();
        assert_eq!(again.patch("big").unwrap().as_ref(), patch);
        let info = PatchInfo::parse(&patch).unwrap();
        assert_eq!(info.id, "big");
        assert_eq!(info.daw_voices, 2);
    }

    #[test]
    fn entries_keep_their_order_duplicates_and_rows_past_the_end() {
        // n38: unsorted rows, a duplicate row (5), a row past the pattern (99).
        let original: Value =
            serde_json::from_str(&original_text(&["n38_cell_quirks.cmod"])).unwrap();
        let want = &original["data"]["patterns"][0]["tracks"][0]["entries"];
        let song = read_fixture(&["n38_cell_quirks.cmod"]);
        let track = &song.patterns[0].tracks[0];
        let rows: Vec<Option<u32>> = track.entries.iter().map(|e| e.row_index()).collect();
        let want_rows: Vec<Option<u32>> = want
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["row"].as_u64().map(|r| r as u32))
            .collect();
        assert_eq!(rows, want_rows, "file order, no sorting, no dedupe");
        assert_eq!(rows[0], Some(6));
        assert_eq!(rows.iter().filter(|r| **r == Some(5)).count(), 2);
        assert!(rows.contains(&Some(99)));
        // At playback the last entry of a row wins.
        let last5 = track.entry_at(5).unwrap();
        assert_eq!(last5.note.as_deref(), Some("F#3"));
        assert_eq!(last5.volume.as_deref(), Some("7f"));
        // Cell text is kept as typed: lowercase, a leading space, an unknown letter.
        assert_eq!(track.entry_at(0).unwrap().instrument.as_deref(), Some(" 1"));
        assert_eq!(track.entry_at(7).unwrap().macro_.as_deref(), Some(" 4A8 "));
        assert_eq!(track.entry_at(3).unwrap().macro_.as_deref(), Some("I12"));
        assert_eq!(track.entry_at(4).unwrap().macro2.as_deref(), Some("Q12"));
        // And written in that order, canonically too.
        for mode in [WriteMode::Lossless, WriteMode::DawCanonical] {
            let out: Value = serde_json::from_str(&to_json(&song, mode).unwrap()).unwrap();
            let got = &out["data"]["patterns"][0]["tracks"][0]["entries"];
            assert_same_json(got, want, &format!("entries {mode:?}"));
        }
    }

    #[test]
    fn entry_rows_the_daw_cannot_match_are_kept_and_match_nothing() {
        // n66: rows -1, 1.5, "3", null, 2.0, 100.0, no row at all, then 4 twice.
        let song = read_fixture(&["n66_entry_row_oddities.cmod"]);
        let track = &song.patterns[0].tracks[0];
        let rows: Vec<Option<u32>> = track.entries.iter().map(|e| e.row_index()).collect();
        assert_eq!(
            rows,
            [
                None,
                None,
                None,
                None,
                Some(2),
                Some(100),
                None,
                Some(4),
                Some(4)
            ]
        );
        assert_eq!(track.entries.len(), 9);
        // A wrong-typed `row` is not lost: it is an extra, written back as it was.
        assert_eq!(track.entries[2].extras["row"], json!("3"));
        assert_eq!(track.entries[3].extras["row"], Value::Null);
        assert!(track.entries[6].row.is_none() && !track.entries[6].extras.contains_key("row"));
        assert_eq!(track.entries[0].row, Some(Number::from(-1)));
        assert_eq!(
            track.entries[1].row.as_ref().and_then(Number::as_f64),
            Some(1.5)
        );
        // 2.0 plays on row 2 and is written as 2.0; the last of the two row-4 entries wins.
        assert_eq!(track.entry_at(2).unwrap().note.as_deref(), Some("G-2"));
        assert_eq!(track.entry_at(4).unwrap().note.as_deref(), Some("E-3"));
        assert!(track.entry_at(1).is_none() && track.entry_at(3).is_none());
        let out: Value =
            serde_json::from_str(&to_json(&song, WriteMode::Lossless).unwrap()).unwrap();
        let written = out["data"]["patterns"][0]["tracks"][0]["entries"]
            .as_array()
            .unwrap();
        assert_eq!(written[2]["row"], json!("3"));
        assert_eq!(written[3]["row"], Value::Null);
        assert!(written[6].get("row").is_none());
        assert!(written[4]["row"].is_f64(), "2.0 stays a float");
        assert_eq!(written[4]["row"].as_f64(), Some(2.0));
    }

    #[test]
    fn number_spellings_are_kept_as_read() {
        // n67: bpm 140.0, stepSize 2.0, slot volumes 1 / 1.0 / 0.5 / 2 / 0 / 2.0, interpolation values 0 / 1 / 0.25 ...
        let song = read_fixture(&["n67_number_forms.cmod"]);
        assert!(song.bpm.is_f64() && song.step_size.is_f64());
        let vols: Vec<_> = song
            .slots
            .iter()
            .filter_map(|s| s.volume.as_ref())
            .map(|v| (v.is_f64(), v.as_f64().unwrap()))
            .collect();
        assert_eq!(
            vols,
            [
                (false, 1.0),
                (true, 1.0),
                (true, 0.5),
                (false, 2.0),
                (false, 0.0),
                (true, 2.0)
            ]
        );
        let out = to_json(&song, WriteMode::Lossless).unwrap();
        assert!(out.contains("\"bpm\": 140.0"), "140.0 stays 140.0");
        assert!(out.contains("\"stepSize\": 2.0"));
        // An integer bpm is not turned into 120.0.
        let song = read_fixture(&["n04_cxx.cmod"]);
        assert!(song.bpm.is_u64());
        assert!(to_json(&song, WriteMode::Lossless)
            .unwrap()
            .contains("\"bpm\": 125\n"));
        let ranges = read_fixture(&["n67_number_forms.cmod"]).patterns[0].tracks[0]
            .interpolations
            .clone()
            .unwrap();
        assert_eq!(ranges.len(), 2);
        assert_eq!(ranges[0].kind(), InterpKind::Linear);
        assert_eq!(ranges[1].kind(), InterpKind::Exponential);
        assert_eq!(
            (
                ranges[1].start_row_index(),
                ranges[1].end_row_index(),
                ranges[1].macro_slot()
            ),
            (Some(8), Some(12), Some(2))
        );
        assert_eq!((ranges[1].start_f64(), ranges[1].end_f64()), (0.25, 0.5));
        assert!(
            ranges[0].start_value.as_ref().unwrap().is_u64(),
            "an integer 0 stays an integer"
        );
    }

    #[test]
    fn wrong_typed_values_become_extras_instead_of_errors() {
        let text = r#"{"version":5,"data":{"patterns":[{"id":"p","name":5,"rows":4,"tracks":[
            {"id":"T01","name":"t","color":7,"entries":[
                {"row":0,"note":5,"instrument":null,"volume":["x"],"macro":{"a":1},"macro2":true}],
             "interpolations":[{"startRow":"a","endRow":2,"macroIndex":1,"startValue":"x","endValue":1,"interpolation":"cubic"}]}]}],
            "instrumentSlots":[{"slot":"x","bankName":3,"patchId":5,"volume":"loud","instrumentType":9}]}}"#;
        let song = read_cmod_json(text).unwrap();
        let track = &song.patterns[0].tracks[0];
        let e = &track.entries[0];
        assert!(
            e.note.is_none()
                && e.instrument.is_none()
                && e.volume.is_none()
                && e.macro_.is_none()
                && e.macro2.is_none()
        );
        assert_eq!(e.extras["note"], json!(5));
        assert_eq!(e.extras["instrument"], Value::Null);
        assert_eq!(e.extras["volume"], json!(["x"]));
        assert_eq!(e.extras["macro"], json!({"a": 1}));
        assert_eq!(e.extras["macro2"], json!(true));
        assert_eq!(track.color, None);
        assert_eq!(track.extras["color"], json!(7));
        let r = &track.interpolations.as_ref().unwrap()[0];
        assert_eq!(r.start_row, None);
        assert_eq!(r.extras["startRow"], json!("a"));
        assert_eq!(r.extras["startValue"], json!("x"));
        assert_eq!(r.extras["interpolation"], json!("cubic"));
        assert_eq!(r.kind(), InterpKind::Linear);
        let slot = &song.slots[0];
        assert_eq!(
            slot.slot, 1,
            "a slot number that is not a number: index + 1"
        );
        assert_eq!(slot.extras["slot"], json!("x"));
        assert_eq!(slot.volume, None);
        assert_eq!(slot.extras["volume"], json!("loud"));
        // Written back they are what they were.
        let out: Value =
            serde_json::from_str(&to_json(&song, WriteMode::Lossless).unwrap()).unwrap();
        let entry = &out["data"]["patterns"][0]["tracks"][0]["entries"][0];
        assert_eq!(entry["note"], json!(5));
        assert_eq!(entry["instrument"], Value::Null);
        assert_eq!(entry["macro2"], json!(true));
        let range = &out["data"]["patterns"][0]["tracks"][0]["interpolations"][0];
        assert_eq!(range["startRow"], json!("a"));
        assert_eq!(range["interpolation"], json!("cubic"));
    }

    #[test]
    fn setting_a_field_that_was_an_extra_does_not_write_the_key_twice() {
        let song = read_cmod_json(
            r#"{"version":5,"data":{"patterns":[{"id":"p","name":"P","rows":4,"tracks":[{"id":"T01","name":"t","entries":[{"row":0,"note":5}]}]}]}}"#,
        )
        .unwrap();
        let mut song = song;
        Arc::make_mut(&mut song.patterns[0]).tracks[0].entries[0].note = Some("C-4".to_owned());
        let text = to_json(&song, WriteMode::Lossless).unwrap();
        assert_eq!(text.matches("\"note\"").count(), 1, "{text}");
        assert!(text.contains("\"note\": \"C-4\""));
    }

    #[test]
    fn a_repeated_key_takes_the_last_value_and_the_first_place() {
        // What JSON.parse does; the model holds one value per key.
        let song = read_cmod_json(
            r#"{"version":5,"data":{"songPatches":{"a":{"metadata":{"id":"a"}},"b":{"metadata":{"id":"b"}},"a":{"metadata":{"id":"a2"}}},
            "patterns":[{"id":"p","name":"P","rows":4,"tracks":[{"id":"T01","name":"t","entries":[{"row":0,"note":"C-4","note":"D-4"}]}]}]}}"#,
        )
        .unwrap();
        let ids: Vec<&str> = song.patches.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(ids, ["a", "b"]);
        assert!(song.patches[0].1.contains("a2"));
        assert_eq!(
            song.patterns[0].tracks[0].entries[0].note.as_deref(),
            Some("D-4")
        );
    }

    #[test]
    fn patches_that_are_null_are_skipped_and_other_non_objects_refused() {
        let song = read_cmod_json(
            r#"{"version":5,"data":{"songPatches":{"a":null,"b":{"metadata":{"id":"b"}}}}}"#,
        )
        .unwrap();
        assert_eq!(song.patches.len(), 1);
        let err = read_cmod_json(r#"{"version":5,"data":{"songPatches":{"a":[1]}}}"#).unwrap_err();
        assert!(err.contains("patch a is not an object"), "{err}");
        let song = read_cmod_json(r#"{"version":5,"data":{"songPatches":null}}"#).unwrap();
        assert!(song.patches.is_empty());
    }
}

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

mod model {
    use super::*;

    #[test]
    fn a_new_song_is_the_daws_and_survives_a_round_trip() {
        let song = NativeSong::empty();
        assert_eq!(song.version, FILE_VERSION);
        assert_eq!(song.patterns.len(), 1);
        assert_eq!(song.patterns[0].rows, 64);
        assert_eq!(song.patterns[0].tracks.len(), 8);
        assert_eq!(song.track_count(), 8);
        assert_eq!(song.slots.len(), SLOT_COUNT);
        assert!(song
            .slots
            .iter()
            .enumerate()
            .all(|(i, s)| s.slot == i as u32 + 1 && !s.is_filled()));
        assert_eq!(song.sequence, [song.patterns[0].id.clone()]);
        assert_eq!(
            song.current_pattern_id.as_deref(),
            Some(song.patterns[0].id.as_str())
        );
        let colors: Vec<_> = song.patterns[0]
            .tracks
            .iter()
            .map(|t| t.color.clone().unwrap())
            .collect();
        assert_eq!(
            colors,
            [
                "#4df2c5", "#9da6ff", "#ffde7b", "#70c2ff", "#ff9db5", "#8ef5c5", "#ffa95e",
                "#b08bff"
            ]
        );
        let bytes = write_cmod(&song).unwrap();
        assert_eq!(read_cmod(&bytes).unwrap(), song);
        // normalize is idempotent.
        let mut again = song.clone();
        again.normalize();
        assert_eq!(again, song);
    }

    #[test]
    fn normalize_repairs_a_song_edited_into_a_bad_state_and_is_idempotent() {
        let mut song = NativeSong::empty();
        song.initial_speed = 99;
        song.pattern_rows = 1000;
        song.slots.truncate(10);
        song.sequence = vec!["nope".into()];
        song.current_pattern_id = Some("nope".into());
        song.patterns.clear();
        song.normalize();
        assert_eq!(song.initial_speed, 31);
        assert_eq!(song.pattern_rows, 256);
        assert_eq!(song.slots.len(), SLOT_COUNT);
        assert_eq!(song.slots[129].slot, 130);
        assert_eq!(song.patterns.len(), 1);
        assert_eq!(song.patterns[0].rows, 256);
        assert_eq!(song.sequence, [song.patterns[0].id.clone()]);
        let snapshot = song.clone();
        song.normalize();
        assert_eq!(song, snapshot);
    }

    #[test]
    fn a_snapshot_shares_its_patterns() {
        let song = read_fixture(&["n42_two_instruments_global.cmod"]);
        let copy = song.clone();
        for (a, b) in song.patterns.iter().zip(&copy.patterns) {
            assert!(
                Arc::ptr_eq(a, b),
                "cloning a song does not copy its patterns"
            );
        }
        for (a, b) in song.patches.iter().zip(&copy.patches) {
            assert!(Arc::ptr_eq(&a.1, &b.1), "nor its patches");
        }
        // Editing one pattern copies that one only.
        let mut edited = song.clone();
        Arc::make_mut(&mut edited.patterns[0]).name = "Changed".into();
        assert!(!Arc::ptr_eq(&song.patterns[0], &edited.patterns[0]));
        assert_eq!(song.patterns.len(), edited.patterns.len());
        if song.patterns.len() > 1 {
            assert!(Arc::ptr_eq(&song.patterns[1], &edited.patterns[1]));
        }
    }

    #[test]
    fn entries_tracks_and_ranges_have_constructors_and_accessors() {
        let mut e = NativeEntry::new(12);
        assert_eq!(e.row_index(), Some(12));
        assert!(e.is_blank());
        e.note = Some("C-4".into());
        assert!(!e.is_blank());
        let mut e2 = NativeEntry::new(0);
        e2.row = Some(Number::from_f64(3.0).unwrap());
        assert_eq!(e2.row_index(), Some(3), "3.0 is row 3");
        e2.row = Some(Number::from(-2));
        assert_eq!(e2.row_index(), None);
        let mut track = NativeTrack::new(9);
        assert_eq!(
            (track.id.as_str(), track.name.as_str()),
            ("T10", "Track 10")
        );
        assert_eq!(
            track.color.as_deref(),
            Some("#9da6ff"),
            "the palette repeats"
        );
        track.entries.push(NativeEntry::new(2));
        let mut later = NativeEntry::new(2);
        later.note = Some("###".into());
        track.entries.push(later);
        assert_eq!(track.entry_at(2).unwrap().note.as_deref(), Some("###"));
        assert!(track.entry_at(3).is_none());
        let r = Interpolation::new(1, 5, 2, 0.0, 1.0, InterpKind::Exponential);
        assert_eq!(r.kind(), InterpKind::Exponential);
        assert_eq!(
            (r.start_row_index(), r.end_row_index(), r.macro_slot()),
            (Some(1), Some(5), Some(2))
        );
        assert_eq!((r.start_f64(), r.end_f64()), (0.0, 1.0));
        assert_eq!(
            Interpolation::new(0, 1, 9, 0.0, 0.0, InterpKind::Linear).macro_slot(),
            None
        );
        let pattern = NativePattern::new("p", "P", 1000, 3);
        assert_eq!((pattern.rows, pattern.tracks.len()), (256, 3));
    }

    #[test]
    fn slot_addressing_is_by_the_slots_own_number() {
        let mut song = NativeSong::empty();
        song.slots[6].slot = 40;
        song.slots[6].patch_id = Some("p".into());
        song.patches
            .push(("p".into(), Arc::from(r#"{"metadata":{"id":"p"}}"#)));
        assert_eq!(song.slot_index(40), Some(6));
        assert_eq!(song.slot_index(7), None, "index 6 is no longer number 7");
        assert!(song.slot_patch(40).is_some());
        assert!(song.slot_patch(7).is_none());
        assert_eq!(song.slots[6].display_name(), "unnamed");
        song.slots[6].patch_name = "Pad".into();
        assert_eq!(song.slots[6].display_name(), "Pad");
        song.slots[6].volume = Some(Number::from_f64(3.5).unwrap());
        assert_eq!(
            song.slots[6].volume_f64(),
            2.0,
            "the mixer volume is held to 0..=2"
        );
        assert_eq!(song.slots[0].volume_f64(), 1.0);
    }

    #[test]
    fn the_writers_refuse_a_patch_that_is_not_json() {
        let mut song = NativeSong::empty();
        song.patches.push(("bad".into(), Arc::from("{not json")));
        let err = to_json(&song, WriteMode::Lossless).unwrap_err();
        assert!(err.contains("patch bad is not valid JSON"), "{err}");
    }

    #[test]
    fn more_than_32_tracks_are_read_not_refused() {
        let mut song = NativeSong::empty();
        let p = Arc::make_mut(&mut song.patterns[0]);
        p.tracks = (0..40).map(NativeTrack::new).collect();
        let back = read_cmod(&write_cmod(&song).unwrap()).unwrap();
        assert_eq!(back.track_count(), 40);
    }
}

// ---------------------------------------------------------------------------
// PatchInfo
// ---------------------------------------------------------------------------

mod patch_info {
    use super::*;

    fn tool_patch(name: &str) -> String {
        String::from_utf8(bytes_of(&["tools", "patches", name])).unwrap()
    }

    #[test]
    fn the_starter_patches() {
        let saw = PatchInfo::parse(&tool_patch("saw.patch.json")).unwrap();
        assert_eq!(saw.name, "SawBass1");
        assert_eq!(saw.id, "patch_1763675032191_paui29z");
        assert_eq!(saw.instrument_type, None);
        assert_eq!(saw.daw_voices, 1);
        // Both envelopes release in 0.1 s: 100 ms, plus the DAW's 100 ms buffer.
        assert_eq!(saw.max_release_ms, 200.0);
        assert!(!saw.portamento, "the glide is inactive at time 0");
        assert_eq!(saw.macro_values, [0.0; 4]);
        assert_eq!(saw.effect_tail_s, 0.0, "no effect is active");
        assert_eq!(saw.tail_seconds(), 0.2);

        let piano = PatchInfo::parse(&tool_patch("epiano.patch.json")).unwrap();
        assert_eq!(piano.name, "E. Piano 1");
        assert!(piano.daw_voices >= 1 && piano.daw_voices <= 8);
        assert!(piano.max_release_ms > 0.0);
    }

    #[test]
    fn the_patches_of_a_song_read() {
        let song = read_fixture(&["n42_two_instruments_global.cmod"]);
        assert!(!song.patches.is_empty());
        for (id, text) in &song.patches {
            let info = PatchInfo::parse(text).unwrap();
            assert_eq!(&info.id, id);
            assert!((1..=8).contains(&info.daw_voices));
        }
    }

    fn patch_with(state: Value) -> String {
        serde_json::to_string(&json!({
            "metadata": {"id": "t", "name": "T", "instrumentType": "synth"},
            "synthState": state,
            "audioAssets": {}
        }))
        .unwrap()
    }

    #[test]
    fn voices_follow_the_daws_rule() {
        let n = |state: Value| PatchInfo::parse(&patch_with(state)).unwrap().daw_voices;
        assert_eq!(n(json!({"layout": {"voiceCount": 3}})), 3);
        assert_eq!(
            n(json!({"layout": {"voiceCount": 20}})),
            8,
            "at most one engine of 8"
        );
        assert_eq!(n(json!({"layout": {"voiceCount": 0}})), 1, "at least 1");
        assert_eq!(n(json!({"layout": {"voices": [{}, {}, {}, {}, {}]}})), 5);
        assert_eq!(
            n(json!({"layout": {"voiceCount": 2, "voices": [{}, {}, {}, {}]}})),
            2
        );
        assert_eq!(n(json!({"layout": {}})), 8, "no count and no voices: 8");
        assert_eq!(n(json!({})), 8);
        assert_eq!(n(json!(null)), 8, "a null synthState is the defaults");
    }

    #[test]
    fn release_glide_and_macros() {
        let info = PatchInfo::parse(&patch_with(json!({
            "envelopes": {"a": {"release": 0.5}, "b": {"release": 1.25}, "c": {"release": "x"}, "d": null},
            "glides": {"g1": {"time": 0.2, "active": false}, "g2": {"time": 0, "active": true}},
            "macros": {"values": [0.25, 1, 0.5], "routes": []}
        })))
        .unwrap();
        assert_eq!(info.max_release_ms, 1350.0, "1250 + 100");
        assert!(
            !info.portamento,
            "neither glide is active with a time above 0"
        );
        assert_eq!(info.macro_values, [0.25, 1.0, 0.5, 0.0]);
        assert_eq!(info.instrument_type.as_deref(), Some("synth"));
        let info = PatchInfo::parse(&patch_with(
            json!({"glides": {"g": {"time": 0.1, "active": true}}}),
        ))
        .unwrap();
        assert!(info.portamento);
        assert_eq!(
            info.max_release_ms, 0.0,
            "no envelope: no release and no buffer"
        );
    }

    #[test]
    fn what_rings_by_itself_counts_unless_an_envelope_closes_behind_it() {
        // ring -> after -> mixer, and an envelope on the level of `closed`.
        let release = |node_type: &str, state: Value, closed: Option<&str>| {
            let map = if node_type == "filter" {
                "filters"
            } else {
                "modules"
            };
            let mut wires = vec![
                json!({"fromId": "ring", "toId": "after", "target": 0, "amount": 1, "modulationType": 2}),
                json!({"fromId": "after", "toId": "out", "target": 0, "amount": 1, "modulationType": 2}),
                // Round in a circle, as feedback goes.
                json!({"fromId": "after", "toId": "ring", "target": 14, "amount": 1, "modulationType": 2}),
            ];
            if let Some(closed) = closed {
                wires.push(json!({"fromId": "env", "toId": closed, "target": 17, "amount": 1, "modulationType": 0}));
            }
            let mut patch = json!({
                "layout": {"canonicalVoice": {"id": 0, "nodes": {
                    node_type: [{"id": "ring", "type": node_type, "name": "R"}],
                    "ring_mod": [{"id": "after", "type": "ring_mod", "name": "A"}],
                    "mixer": [{"id": "out", "type": "mixer", "name": "M"}],
                    "envelope": [{"id": "env", "type": "envelope", "name": "E"}],
                }, "connections": wires}},
                "envelopes": {"env": {"id": "env", "release": 0.1, "active": true}},
            });
            patch[map] = json!({ "ring": state });
            PatchInfo::parse(&patch_with(patch))
                .unwrap()
                .max_release_ms
                .round()
        };
        let comb = |resonance: f64, tracking: f64| json!({"id": "ring", "filter_type": 7, "resonance": resonance, "keytracking": tracking, "comb_frequency": 220});
        // ln 0.001 / ln 0.98 = 342 rounds at 220 Hz: 1.554 s.
        assert_eq!(release("filter", comb(0.98, 0.0), None), 1654.0);
        assert_eq!(
            release("filter", comb(0.98, 1.0), None),
            6317.0,
            "a low note"
        );
        assert_eq!(
            release("filter", comb(1.0, 1.0), None),
            10_100.0,
            "10 s at most"
        );
        assert_eq!(release("filter", comb(0.0, 0.0), None), 200.0);
        // Behind an envelope the comb is not heard after it, wherever that sits.
        for closed in ["after", "out"] {
            assert_eq!(release("filter", comb(0.98, 0.0), Some(closed)), 200.0);
        }
        let mut other = comb(0.98, 0.0);
        other["filter_type"] = json!(0);
        assert_eq!(
            release("filter", other, None),
            200.0,
            "a filter that is no comb"
        );

        let string = json!({"release": 0.4, "decay": 7, "active": true});
        assert_eq!(release("string", string.clone(), None), 500.0);
        assert_eq!(release("string", string, Some("ring")), 200.0);
        let struck = json!({"damper": false, "release": 0.2, "decay": 3});
        assert_eq!(release("modal", struck, None), 3100.0, "nothing damps it");
        let drum = json!({"tone_decay": 0.5, "noise_decay": 1.5, "active": true});
        assert_eq!(release("percussion", drum, None), 1600.0);
        let off = json!({"release": 5, "active": false});
        assert_eq!(release("string", off, None), 200.0);
        assert_eq!(release("string", json!({"release": "x"}), None), 200.0);
        assert_eq!(release("string", json!(null), None), 200.0);

        // The chips' releases (and decays) are registers of 0 to 15, and no seconds.
        assert_eq!(
            release("sid", json!({"release": 9, "decay": 15}), None),
            850.0
        );
        assert_eq!(release("sid", json!({"release": 0}), None), 200.0);
        assert_eq!(release("sid", json!({"release": 15}), None), 10_100.0);
        assert_eq!(release("sid", json!({}), None), 268.0, "as the node has it");
        let opl = |state: Value| release("opl", state, None);
        assert_eq!(opl(json!({"op2_decay": 4})), 714.0, "as the node has it");
        assert_eq!(opl(json!({"op1_release": 1, "op2_release": 9})), 254.0);
        assert_eq!(
            opl(json!({"connection": 1, "op1_release": 5, "op2_release": 9})),
            2556.0
        );
        assert_eq!(
            opl(json!({"op2_release": 0})),
            407.0,
            "the node lets go of it"
        );
        let four = json!({"mode": 1, "op2_release": 1, "op4_release": 6});
        assert_eq!(opl(four), 1328.0);
    }

    #[test]
    fn effect_tails_are_estimated_from_the_active_effects() {
        let tail = |state: Value| PatchInfo::parse(&patch_with(state)).unwrap().effect_tail_s;
        // A 300 ms delay at feedback 0.5 repeats until -60 dB: ceil(ln 0.001 / ln 0.5) = 10 repeats.
        let delay = |active: bool, wet: f64| json!({"delays": {"10001": {"id": "10001", "delayMs": 300, "feedback": 0.5, "wetMix": wet, "active": active}}});
        let t = tail(delay(true, 0.3));
        assert!((t - 0.3 * 11.0).abs() < 1e-9, "{t}");
        assert_eq!(
            tail(delay(false, 0.3)),
            0.0,
            "an inactive effect rings nothing"
        );
        assert_eq!(
            tail(delay(true, 0.0)),
            0.0,
            "and nor does one with no wet signal"
        );
        // No feedback: one pass of the line.
        let t = tail(
            json!({"delays": {"1": {"delayMs": 500, "feedback": 0, "wetMix": 1, "active": true}}}),
        );
        assert!((t - 0.5).abs() < 1e-9);
        // Reverb: the room size is the comb feedback; 0.95 rings a few seconds, capped at 10 s.
        let t =
            tail(json!({"reverbs": {"10002": {"active": true, "room_size": 0.95, "wet": 0.3}}}));
        assert!(t > 3.0 && t < 7.0, "{t}");
        let t = tail(json!({"reverbs": {"10002": {"active": true, "room_size": 1.0, "wet": 0.3}}}));
        assert!(t <= 10.0 && t > 7.0, "{t}");
        // Chorus: its delay, a little.
        let t = tail(
            json!({"choruses": {"10000": {"active": true, "baseDelayMs": 15, "depthMs": 5, "feedback": 0.3, "mix": 0.5}}}),
        );
        assert!(t > 0.02 && t < 0.2, "{t}");
        // Convolver: the generator's decay time, else the impulse response's duration, else 2 s.
        let conv = |extra: Value| json!({"convolvers": {"10003": {"id": "10003", "wetMix": 0.5, "active": true, "generator": extra}}});
        assert_eq!(tail(conv(json!({"type": "hall", "decayTime": 3.5}))), 3.5);
        assert_eq!(tail(conv(json!({"type": "hall"}))), 2.0);
        // The longest of several wins.
        let t = tail(json!({
            "delays": {"1": {"delayMs": 100, "feedback": 0, "wetMix": 1, "active": true}},
            "convolvers": {"10003": {"wetMix": 1, "active": true, "generator": {"decayTime": 1.5}}}
        }));
        assert_eq!(t, 1.5);
        // An effect without numbers does not make the whole read fail.
        assert!(PatchInfo::parse(&patch_with(
            json!({"delays": {"1": {"active": true, "delayMs": "x"}}})
        ))
        .is_ok());
    }

    #[test]
    fn a_convolvers_recorded_impulse_response_gives_its_duration() {
        let patch = json!({
            "metadata": {"id": "t", "name": "T"},
            "synthState": {"convolvers": {"10003": {"id": "10003", "wetMix": 0.5, "active": true}}},
            "audioAssets": {
                "impulse_response_10003": {"id": "impulse_response_10003", "type": "impulse_response", "base64Data": "AAAA", "sampleRate": 48000, "channels": 2, "duration": 1.75},
                "sample_x": {"id": "sample_x", "type": "sample", "base64Data": "AAAA", "sampleRate": 44100, "channels": 1}
            }
        });
        let info = PatchInfo::parse(&patch.to_string()).unwrap();
        assert_eq!(info.effect_tail_s, 1.75);
    }

    #[test]
    fn what_is_not_a_patch_is_an_error_and_the_rest_is_lenient() {
        assert!(PatchInfo::parse("[1, 2]").is_err());
        assert!(PatchInfo::parse("not json").is_err());
        let info = PatchInfo::parse("{}").unwrap();
        assert_eq!(
            (info.id.as_str(), info.daw_voices, info.max_release_ms),
            ("", 8, 0.0)
        );
        let info =
            PatchInfo::parse(r#"{"metadata": 5, "synthState": [1], "audioAssets": null}"#).unwrap();
        assert_eq!(info.daw_voices, 8);
        assert_eq!(
            PatchInfo::parse(r#"{"metadata": {"instrumentType": "mod"}}"#)
                .unwrap()
                .instrument_type
                .as_deref(),
            Some("mod")
        );
    }
}

// ---------------------------------------------------------------------------
// Every committed fixture, and the real files
// ---------------------------------------------------------------------------

mod fixtures_and_real_files {
    use super::*;

    #[test]
    fn every_committed_synthetic_fixture_reads_and_rewrites() {
        let files = positive_files();
        assert!(files.len() >= 76 + 14 + 6, "{}", files.len());
        for (label, parts) in &files {
            let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
            let song = read_fixture(&parts);
            assert_eq!(song.slots.len(), SLOT_COUNT, "{label}");
            assert!(
                !song.patterns.is_empty() && !song.sequence.is_empty(),
                "{label}"
            );
            for mode in [WriteMode::Lossless, WriteMode::DawCanonical] {
                let bytes = write_cmod_with(&song, mode).unwrap();
                let back = read_cmod(&bytes).unwrap_or_else(|e| panic!("{label} {mode:?}: {e}"));
                if mode == WriteMode::Lossless {
                    assert_eq!(back.version, FILE_VERSION);
                    let mut upgraded = song.clone();
                    upgraded.version = FILE_VERSION;
                    assert_eq!(back, upgraded, "{label}: read(write(x)) == x");
                } else {
                    // The canonical file is what the DAW would write: reading it and writing it again
                    // changes nothing.
                    let again = write_cmod_with(&back, WriteMode::DawCanonical).unwrap();
                    assert_eq!(again, bytes, "{label}: canonical is a fixed point");
                }
                // The plain JSON is the same song.
                let text = to_json(&song, mode).unwrap();
                assert!(!text.ends_with('\n'));
                assert_eq!(
                    read_cmod_json(&text).unwrap().patterns,
                    back.patterns,
                    "{label}"
                );
            }
        }
    }

    /// Walks `dir` for `.cmod` files (paths built with `Path::join`).
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(read) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = read.filter_map(|e| e.ok()).collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("cmod"))
            {
                out.push(path);
            }
        }
    }

    /// The user's real DAW songs: `CUBED_DAW_CMODS=$HOME/Downloads cargo test ...` (a directory,
    /// walked recursively). Skipped when unset. Never committed, never copied.
    #[test]
    fn real_daw_songs_read_write_and_read_equal() {
        let Some(root) = std::env::var_os("CUBED_DAW_CMODS") else {
            eprintln!("CUBED_DAW_CMODS is not set: skipping the real .cmod files");
            return;
        };
        let mut files = Vec::new();
        walk(Path::new(&root), &mut files);
        assert!(
            !files.is_empty(),
            "no .cmod under {}",
            Path::new(&root).display()
        );
        let (mut native, mut refused) = (0, 0);
        for path in &files {
            let name = path.display().to_string();
            let bytes = std::fs::read(path).unwrap();
            let info = peek_cmod(&bytes).unwrap_or_else(|e| panic!("{name}: peek: {e}"));
            if info.module_format != "native" {
                // A SID, AHX, XM ... song: named, not played.
                let err = read_cmod(&bytes).unwrap_err();
                assert!(err.starts_with("This .cmod holds a "), "{name}: {err}");
                assert!(err.contains(&info.module_format), "{name}: {err}");
                refused += 1;
                continue;
            }
            let song = read_cmod(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(song.version, info.version, "{name}");
            assert_eq!(song.title, info.title, "{name}");
            assert_eq!(song.slots.len(), SLOT_COUNT, "{name}");

            // Write and read back: equal; the patches are the very text the file held.
            let out = write_cmod(&song).unwrap_or_else(|e| panic!("{name}: write: {e}"));
            let back = read_cmod(&out).unwrap_or_else(|e| panic!("{name}: reread: {e}"));
            let mut want = song.clone();
            want.version = FILE_VERSION;
            assert_eq!(back, want, "{name}: read(write(x)) == x");
            let original = patch_texts(&original_text_of_path(path));
            for (id, text) in &song.patches {
                assert_eq!(text.as_ref(), original[id], "{name}: patch {id} as read");
            }
            let again = write_cmod(&back).unwrap();
            assert_eq!(again, out, "{name}: a fixed point, byte for byte");
            // The DAW-canonical write holds only what slots name and reads too.
            let canonical = write_cmod_with(&song, WriteMode::DawCanonical).unwrap();
            assert!(read_cmod(&canonical).is_ok(), "{name}");
            // Every slot the song uses is a synth with its patch present.
            for slot in song.slots.iter().filter(|s| s.is_filled()) {
                assert_eq!(
                    slot.instrument_type.as_deref(),
                    Some("synth"),
                    "{name}: slot {}",
                    slot.slot
                );
                assert!(
                    song.slot_patch(slot.slot).is_some(),
                    "{name}: slot {}",
                    slot.slot
                );
                PatchInfo::parse(song.slot_patch(slot.slot).unwrap())
                    .unwrap_or_else(|e| panic!("{name}: slot {}: {e}", slot.slot));
            }
            native += 1;
        }
        eprintln!(
            "real songs: {native} native read/written, {refused} of other formats named; {} files",
            files.len()
        );
        assert!(native + refused == files.len());
    }

    /// Writes what this crate writes (a spread of the fixtures, a new song and, when
    /// `CUBED_DAW_CMODS` is set, the user's real songs) into the directory named by
    /// `CUBED_CMOD_OUT`, so the DAW harness can load each (`native_daw_check.py`: a ZIP
    /// written here must load in the DAW). Skipped when unset.
    #[test]
    fn write_rust_made_files_for_the_daw_check() {
        let Some(out) = std::env::var_os("CUBED_CMOD_OUT") else {
            eprintln!("CUBED_CMOD_OUT is not set: not writing files for the DAW check");
            return;
        };
        let out = PathBuf::from(out);
        std::fs::create_dir_all(&out).unwrap();
        let mut sources: Vec<(String, NativeSong)> = vec![("new_song".into(), NativeSong::empty())];
        for name in [
            "n01_notes_basic",
            "n04_cxx",
            "n31_interpolation",
            "n38_cell_quirks",
            "n42_two_instruments_global",
            "n54_effect_letters",
            "n66_entry_row_oddities",
            "n67_number_forms",
            "n75_norm_pattern_rows",
            "n76_norm_slots",
        ] {
            sources.push((name.into(), read_fixture(&[&format!("{name}.cmod")])));
        }
        sources.push(("unknown_keys".into(), read_fixture(&["unknown_keys.cmod"])));
        if let Some(root) = std::env::var_os("CUBED_DAW_CMODS") {
            let mut files = Vec::new();
            walk(Path::new(&root), &mut files);
            for path in files {
                if let Ok(song) = read_cmod(&std::fs::read(&path).unwrap()) {
                    let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
                    sources.push((format!("real_{stem}"), song));
                }
            }
        }
        for (name, song) in &sources {
            for (suffix, mode) in [
                ("lossless", WriteMode::Lossless),
                ("canonical", WriteMode::DawCanonical),
            ] {
                let file = out.join(format!("{name}.{suffix}.cmod"));
                std::fs::write(&file, write_cmod_with(song, mode).unwrap()).unwrap();
            }
            std::fs::write(
                out.join(format!("{name}.plain.cmod")),
                to_json(song, WriteMode::Lossless).unwrap(),
            )
            .unwrap();
            std::fs::write(
                out.join(format!("{name}.stored.cmod")),
                write_cmod_stored(song).unwrap(),
            )
            .unwrap();
        }
        eprintln!(
            "wrote {} songs x 4 files to {}",
            sources.len(),
            out.display()
        );
    }

    fn original_text_of_path(path: &Path) -> String {
        let bytes = std::fs::read(path).unwrap();
        let raw = if bytes.starts_with(b"PK") {
            let entries = zip_entries(&bytes);
            entries
                .iter()
                .find(|e| e.name.to_ascii_lowercase().ends_with(".json"))
                .unwrap_or(&entries[0])
                .data
                .clone()
        } else {
            bytes
        };
        let text = String::from_utf8(raw).unwrap();
        text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned()
    }

    #[test]
    fn the_real_files_walk_uses_path_join_and_finds_nested_files() {
        // The walker the real-file test uses, on the committed fixtures (a nested tree).
        let mut found = Vec::new();
        walk(&fixtures(), &mut found);
        assert!(found.len() > 100, "{}", found.len());
        assert!(found
            .iter()
            .any(|p| p.ends_with(Path::new("containers").join("plain_json.cmod"))));
        assert!(found
            .iter()
            .any(|p| p.ends_with(Path::new("negative").join("format_xm.cmod"))));
    }
}
