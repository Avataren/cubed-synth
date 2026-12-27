//! Recorded sound in a `.cmod`: what is written, what is read of it, and what becomes of files
//! that are damaged, unreadable or want more memory than there is.
#![cfg(feature = "native")]

use std::sync::Arc;

use cubed_dsp::flac;
use cubed_tracker::native::*;
use miniz_oxide::deflate::compress_to_vec;
use serde_json::{json, Value};

/// Something that has every bit of its samples in use.
fn sound(count: usize, seed: u64) -> Vec<i16> {
    let mut x = seed | 1;
    let mut low = 0.0f64;
    (0..count)
        .map(|i| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            low += 0.1 * ((x as i16) as f64 - low);
            (low + 9000.0 * (i as f64 * 0.03).sin()) as i16
        })
        .collect()
}

/// A recording of `frames` under an id.
fn recording(id: &str, frames: usize, channels: u8, rate: f64) -> Arc<Recording> {
    let samples = sound(frames * channels as usize, frames as u64 + rate as u64);
    let mut r = Recording::new(&format!("Take {id}"), samples, channels, rate, 0.31);
    if let Ok(r) = &mut r {
        r.id = id.to_owned();
    }
    Arc::new(r.unwrap())
}

fn take(recording: &str, from: f64) -> Take {
    Take {
        recording: recording.to_owned(),
        from,
    }
}

fn clip(track: u8, tick: u32, takes: Vec<Take>) -> AudioClip {
    AudioClip {
        id: 0,
        track,
        order: 0,
        tick,
        seconds: 0.05,
        takes,
        take: 0,
        gain: 1.0,
        fade_in: 0.0,
        fade_out: 0.0,
        mute: false,
        name: None,
    }
}

/// Two tracks, three recordings that clips have and one that none has.
fn song() -> NativeSong {
    let mut song = NativeSong::empty();
    let audio = SongAudio {
        tracks: vec![
            AudioTrack { track: 2, slot: 5 },
            AudioTrack { track: 3, slot: 6 },
        ],
        recordings: vec![
            recording("r1", 9000, 1, 47_998.6),
            recording("r2", 8000, 2, 44_100.0),
            recording("r3", 10_000, 1, 48_000.0),
            recording("r7", 5000, 1, 48_000.0),
        ],
        clips: vec![
            clip(2, 480, vec![take("r1", 0.0)]),
            AudioClip {
                take: 1,
                gain: 1.2,
                fade_in: 0.01,
                fade_out: 0.02,
                mute: true,
                name: Some("Verse \"1\"".to_owned()),
                ..clip(3, 0, vec![take("r2", 0.0123456789), take("r7", 0.1)])
            },
        ],
        rev: 0,
    };
    song.audio = Some(Arc::new(audio));
    song.normalize();
    song
}

/// The `audio` of a file's `song.json`.
fn audio_json(bytes: &[u8]) -> Value {
    let (entries, _) = entries(bytes);
    let json: Value = serde_json::from_slice(&entries[0].1).unwrap();
    json["data"]["audio"].clone()
}

/// How many entries an archive has, as it says at its end.
fn count(zip: &[u8]) -> usize {
    zip[zip.len() - 12] as usize
}

/// What an archive that is stored holds: `(name, data)`, and the place of each data.
fn entries(zip: &[u8]) -> (Vec<(String, Vec<u8>)>, Vec<usize>) {
    let u16_at = |at: usize| u16::from_le_bytes([zip[at], zip[at + 1]]) as usize;
    let u32_at = |at: usize| u32::from_le_bytes(zip[at..at + 4].try_into().unwrap()) as usize;
    let (mut at, mut out, mut places) = (0, Vec::new(), Vec::new());
    while zip[at..].starts_with(b"PK\x03\x04") {
        assert!(u16_at(at + 8) == 0, "stored");
        let (size, name, extra) = (u32_at(at + 18), u16_at(at + 26), u16_at(at + 28));
        let data = at + 30 + name + extra;
        let text = String::from_utf8(zip[at + 30..at + 30 + name].to_vec()).unwrap();
        out.push((text, zip[data..data + size].to_vec()));
        places.push(data);
        at = data + size;
    }
    (out, places)
}

/// A plain archive of these entries, deflated if asked for, as another program writes it.
fn archive(entries: &[(&str, &[u8])], deflate: bool) -> Vec<u8> {
    let crc32 = |data: &[u8]| {
        let mut c = !0u32;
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
    };
    let (mut out, mut directory) = (Vec::new(), Vec::new());
    for (name, data) in entries {
        let packed = if deflate {
            compress_to_vec(data, 6)
        } else {
            data.to_vec()
        };
        let mut fields = Vec::new();
        fields.extend([20, 0, 0, 0, if deflate { 8 } else { 0 }, 0, 0, 0, 0x21, 0]);
        fields.extend(crc32(data).to_le_bytes());
        fields.extend((packed.len() as u32).to_le_bytes());
        fields.extend((data.len() as u32).to_le_bytes());
        fields.extend((name.len() as u16).to_le_bytes());
        fields.extend([0, 0]);
        directory.extend(b"PK\x01\x02\x14\0");
        directory.extend(&fields);
        directory.extend([0; 10]);
        directory.extend((out.len() as u32).to_le_bytes());
        directory.extend(name.as_bytes());
        out.extend(b"PK\x03\x04");
        out.extend(&fields);
        out.extend(name.as_bytes());
        out.extend(&packed);
    }
    let start = out.len() as u32;
    out.extend(&directory);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend((directory.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0, 0]);
    out
}

/// A file with this `audio` and these sounds.
fn file(audio: Value, sounds: &[(&str, &[u8])]) -> Vec<u8> {
    let mut json: Value =
        serde_json::from_str(&to_json(&NativeSong::empty(), WriteMode::Lossless).unwrap()).unwrap();
    json["data"]["audio"] = audio;
    let text = json.to_string();
    let mut all = vec![("song.json", text.as_bytes())];
    all.extend(sounds);
    archive(&all, false)
}

#[test]
fn a_song_with_recordings_reads_back() {
    let song = song();
    for bytes in [write_cmod(&song), write_cmod_stored(&song)] {
        let bytes = bytes.unwrap();
        let back = read_cmod(&bytes).unwrap();
        let (a, b) = (song.audio.as_ref().unwrap(), back.audio.as_ref().unwrap());
        assert_eq!(a.tracks, b.tracks);
        assert_eq!(a.clips.len(), b.clips.len());
        for (a, b) in a.clips.iter().zip(&b.clips) {
            assert_eq!(
                (a.takes.clone(), a.take, a.gain),
                (b.takes.clone(), b.take, b.gain)
            );
            assert_eq!(
                a,
                &AudioClip {
                    id: a.id,
                    ..b.clone()
                }
            );
            assert!(b.id > 0);
        }
        assert!(b.rev > 0 && b.clips[0].id != b.clips[1].id);
        // The one no clip has is not in the file; r7 is a take that is not heard.
        let ids: Vec<&str> = b.recordings.iter().map(|r| &r.id[..]).collect();
        assert_eq!(ids, ["r1", "r2", "r7"]);
        for r in &b.recordings {
            assert_eq!(a.recording(&r.id).unwrap(), r);
            assert_eq!(a.recording(&r.id).unwrap().key(), r.key());
            assert!(!r.is_missing());
        }
        assert_eq!(b.samples(), 9000 + 16_000 + 5000);
        // The same song, the same bytes; so has one that was read.
        assert_eq!(
            write_cmod_stored(&song).unwrap(),
            write_cmod_stored(&back).unwrap()
        );
        assert_eq!(write_cmod(&song).unwrap(), write_cmod(&back).unwrap());
        assert_eq!(peek_cmod(&bytes).unwrap().title, song.title);
    }
}

#[test]
fn the_file_has_the_shape_of_the_format() {
    let song = song();
    let bytes = write_cmod_stored(&song).unwrap();
    let (entries, _) = entries(&bytes);
    let names: Vec<&str> = entries.iter().map(|e| &e.0[..]).collect();
    assert_eq!(
        names,
        [
            "song.json",
            "audio/r1.flac",
            "audio/r2.flac",
            "audio/r7.flac"
        ]
    );
    let two = flac::decode(&entries[2].1, 8000).unwrap();
    assert_eq!((two.channels, two.rate, two.frames()), (2, 44_100, 8000));
    let expected = json!({
        "tracks": [[2, 5], [3, 6]],
        "recordings": [
            {"id": "r1", "name": "Take r1", "rate": 47998.6, "channels": 1, "frames": 9000, "gain": 0.31},
            {"id": "r2", "name": "Take r2", "rate": 44100, "channels": 2, "frames": 8000, "gain": 0.31},
            {"id": "r7", "name": "Take r7", "rate": 48000, "channels": 1, "frames": 5000, "gain": 0.31},
        ],
        "clips": [
            {"track": 2, "order": 0, "tick": 480, "seconds": 0.05, "takes": [["r1", 0]]},
            {"track": 3, "order": 0, "tick": 0, "seconds": 0.05,
             "takes": [["r2", 0.0123456789], ["r7", 0.1]], "take": 1, "gain": 1.2,
             "fadeIn": 0.01, "fadeOut": 0.02, "mute": true, "name": "Verse \"1\""},
        ],
    });
    assert_eq!(audio_json(&bytes), expected);
    // After the studio, a clip a line.
    let text = String::from_utf8(entries[0].1.clone()).unwrap();
    assert!(
        text.contains("\n        {\"track\":2,\"order\":0,\"tick\":480,"),
        "{text}"
    );
    assert!(
        text.trim_end().ends_with("      ]\n    }\n  }\n}"),
        "{text}"
    );
    // The DAW knows nothing of it.
    let daw = write_cmod_with(&song, WriteMode::DawCanonical).unwrap();
    assert!(read_cmod(&daw).unwrap().audio.is_none());
}

#[test]
fn a_song_without_recordings_is_written_as_before() {
    let plain = NativeSong::empty();
    let before = write_cmod(&plain).unwrap();
    let mut empty = plain.clone();
    empty.audio = Some(Arc::new(SongAudio::default()));
    assert_eq!(write_cmod(&empty).unwrap(), before);
    // Recordings that nothing plays are nothing to keep.
    let unused = SongAudio {
        recordings: vec![recording("r1", 100, 1, 48_000.0)],
        ..SongAudio::default()
    };
    empty.audio = Some(Arc::new(unused));
    assert_eq!(write_cmod(&empty).unwrap(), before);
    let back = read_cmod(&file(json!({}), &[])).unwrap();
    assert!(back.audio.is_none() && back.kept_audio().is_none());
}

#[test]
fn a_snapshot_has_keys_and_ids_and_no_sound() {
    let song = song();
    let audio = song.audio.as_ref().unwrap();
    let bytes = write_cmod_snapshot(&song).unwrap();
    let (entries, _) = entries(&bytes);
    assert_eq!(entries.len(), 1);
    let json = audio_json(&bytes);
    let key = format!("{:016x}", audio.recordings[0].key());
    assert_eq!(json["recordings"][0]["key"], Value::String(key));
    assert_eq!(json["clips"][1]["id"], audio.clips[1].id);

    let there = read_cmod(&bytes).unwrap();
    let there = there.audio.as_ref().unwrap();
    for r in &there.recordings {
        let ours = audio.recording(&r.id).unwrap();
        assert!(r.is_missing() && r.packed().is_none());
        assert_eq!((r.key(), r.frames), (ours.key(), ours.frames));
        assert_eq!(r.seconds(), ours.seconds());
    }
    assert_eq!(there.clips, audio.clips);
    // A saved file has neither.
    let saved = audio_json(&write_cmod_stored(&song).unwrap()).to_string();
    assert!(
        !saved.contains("key") && !saved.contains("\"id\":1,"),
        "{saved}"
    );
}

#[test]
fn a_song_apart_from_its_sounds_gets_them_back_by_their_keys() {
    let song = song();
    let ours = song.audio.as_ref().unwrap();
    let whole = write_cmod(&song).unwrap();
    let apart = write_cmod_apart(&song).unwrap();
    assert_eq!(count(&apart), 1, "no sound is in it");
    assert!(apart.len() < whole.len() / 2);
    let used: Vec<_> = ours.used().collect();
    assert!(used.len() > 1);
    let sound = |key| {
        let r = used.iter().find(|r| r.key() == key)?;
        r.packed().map(<[u8]>::to_vec)
    };

    // All of them: the same song, and the same file.
    let mut back = read_cmod(&apart).unwrap();
    back.give_sounds(sound);
    let there = back.audio.as_ref().unwrap();
    for r in &there.recordings {
        let ours = ours.recording(&r.id).unwrap();
        assert_eq!((&r.samples, r.key()), (&ours.samples, ours.key()));
    }
    assert_eq!(write_cmod(&back).unwrap(), whole);

    // One is not there, and another is not the sound that its key says, or nothing at all:
    // they are missing, and go on being named by their keys in whatever is written.
    let keys: Vec<u64> = used.iter().map(|r| r.key()).collect();
    for wrong in [sound(keys[0]).unwrap(), b"fLaC?".to_vec(), Vec::new()] {
        let mut back = read_cmod(&apart).unwrap();
        back.give_sounds(|key| (key != keys[0]).then(|| wrong.clone()));
        for bytes in [write_cmod_apart(&back).unwrap(), write_cmod(&back).unwrap()] {
            assert_eq!(count(&bytes), 1);
            let mut again = read_cmod(&bytes).unwrap();
            let missing = again.audio.as_ref().unwrap();
            assert!(missing.used().all(|r| r.is_missing()));
            assert!(missing.used().map(|r| r.key()).eq(keys.iter().copied()));
            again.give_sounds(sound);
            assert_eq!(write_cmod(&again).unwrap(), whole);
        }
    }
}

#[test]
fn a_sound_that_no_key_finds_stays_in_the_song() {
    // A file whose sound is damaged: nobody can say its key, so its bytes stay with the song.
    let song = song();
    let id = song
        .audio
        .as_ref()
        .unwrap()
        .used()
        .next()
        .unwrap()
        .id
        .clone();
    let name = format!("audio/{id}.flac");
    let json = audio_json(&write_cmod_stored(&song).unwrap());
    let song = read_cmod(&file(json, &[(&name, b"no sound at all")])).unwrap();
    let apart = write_cmod_apart(&song).unwrap();
    let kept = read_cmod(&apart).unwrap();
    let kept = kept.audio.as_ref().unwrap().recording(&id).unwrap();
    assert_eq!(kept.packed(), Some(&b"no sound at all"[..]));
}

#[test]
fn keys_belong_to_the_sound() {
    let a = recording("r1", 4001, 1, 48_000.0);
    let same = |samples: Vec<i16>, channels, rate, gain| {
        Recording::new("other", samples, channels, rate, gain)
            .unwrap()
            .key()
    };
    let samples = a.samples.to_vec();
    assert_eq!(a.key(), same(samples.clone(), 1, 48_000.0, 0.31));
    assert_ne!(a.key(), same(samples.clone(), 1, 47_999.9, 0.31));
    assert_ne!(a.key(), same(samples.clone(), 1, 48_000.0, 0.32));
    let mut keys = std::collections::HashSet::from([a.key()]);
    for at in [0, 1, 2, 3, 1999, 3999, 4000] {
        let mut other = samples.clone();
        other[at] ^= 1;
        assert!(keys.insert(same(other.clone(), 1, 48_000.0, 0.31)));
        other.pop();
        assert!(keys.insert(same(other, 1, 48_000.0, 0.31)));
    }
    let silent = |n: usize, channels| same(vec![0; n], channels, 48_000.0, 1.0);
    assert!(keys.insert(silent(8, 1)) && keys.insert(silent(8, 2)) && keys.insert(silent(10, 2)));
}

#[test]
fn a_recording_can_wait_for_its_sound() {
    let whole = recording("r1", 5000, 2, 48_000.0);
    let waiting = Recording::missing(whole.key(), 48_000.0, 2, 0.31, 5000);
    assert!(waiting.is_missing() && waiting.packed().is_none());
    assert_eq!(
        (waiting.key(), waiting.seconds()),
        (whole.key(), whole.seconds())
    );
    // Half of it, then all: the same recording, whatever has come of it.
    let half = waiting.with_samples(Arc::new(whole.samples[..5000].to_vec()));
    assert!(!half.is_missing());
    assert_eq!((half.key(), half.frames), (whole.key(), 5000));
    let mut there = half.with_samples(whole.samples.clone());
    assert!(Arc::ptr_eq(&there.samples, &whole.samples));
    assert_eq!(there.packed(), whole.packed());
    (there.id, there.name) = (whole.id.clone(), whole.name.clone());
    assert_eq!(there, *whole);
    // Nobody knows the key: the sound says it once it is there.
    let unknown = Recording::missing(0, 48_000.0, 2, 0.31, 5000);
    assert_eq!(unknown.key(), 0);
    assert_eq!(
        unknown.with_samples(whole.samples.clone()).key(),
        whole.key()
    );
}

#[test]
fn what_comes_in_is_made_as_large_as_16_bits_allow() {
    let quiet: Vec<f32> = (0..1000).map(|i| 0.003 * (i as f32 * 0.1).sin()).collect();
    let r = Recording::from_frames("quiet", &quiet, 1, 48_000.0).unwrap();
    assert_eq!(
        r.samples.iter().map(|s| s.unsigned_abs()).max(),
        Some(32_767)
    );
    for (s, x) in r.samples.iter().zip(&quiet) {
        let back = *s as f32 / 32_768.0 * r.gain;
        assert!((back - x).abs() < 0.003 / 60_000.0, "{back} {x}");
    }
    // Over full scale, no numbers, and nothing.
    let odd = [2.5, -5.0, f32::NAN, 1.25];
    let r = Recording::from_frames("loud", &odd, 2, 44_100.0).unwrap();
    assert_eq!(
        (&r.samples[..], r.frames),
        (&[16_384, -32_767, 0, 8192][..], 2)
    );
    assert!((r.gain - 5.0).abs() < 0.001);
    let r = Recording::from_frames("silence", &[0.0; 10], 1, 48_000.0).unwrap();
    assert_eq!((&r.samples[..], r.gain), (&[0; 10][..], 1.0));
    let r = Recording::from_frames("no sound", &[f32::INFINITY, 0.0], 1, 48_000.0).unwrap();
    assert!(r.samples[0] == 32_767 && r.gain.is_finite());
    // 16 bits stay what they are.
    let samples = sound(5000, 3);
    let floats: Vec<f32> = samples.iter().map(|&s| s as f32 / 32_768.0).collect();
    let r = Recording::from_frames("exact", &floats, 2, 48_000.0).unwrap();
    assert_eq!((&r.samples[..], r.gain), (&samples[..], 1.0));
    // What cannot be a recording.
    for (samples, channels, rate) in [
        (&[][..], 1, 48_000.0),
        (&[0.0; 3], 2, 48_000.0),
        (&[0.0; 3], 3, 48_000.0),
        (&[0.0; 3], 1, 10.0),
        (&[0.0; 3], 1, f64::NAN),
    ] {
        assert!(Recording::from_frames("no", samples, channels, rate).is_err());
    }
    let long = vec![0i16; 1_800_001];
    assert!(Recording::new("long", long, 1, 1000.0, 1.0).is_err());
}

#[test]
fn a_sound_that_is_lost_leaves_the_song_as_it_is() {
    let song = song();
    let good = write_cmod_stored(&song).unwrap();
    let (list, places) = entries(&good);
    // Damaged in the archive, so that its checksum does not fit.
    let mut bytes = good.clone();
    bytes[places[1] + 500] ^= 4;
    let read = read_cmod(&bytes).unwrap();
    let audio = read.audio.as_ref().unwrap();
    assert!(audio.recordings[0].is_missing() && !audio.recordings[1].is_missing());
    assert_eq!(audio.recordings[0].key(), 0);
    assert_eq!(audio.clips.len(), 2);
    assert!(write_cmod(&read).is_ok());

    // An archive that is whole with a FLAC file that is not: it is kept as it is.
    let mut broken = list[1].1.clone();
    broken[600] ^= 1;
    let mut parts: Vec<(&str, &[u8])> = list.iter().map(|(n, d)| (&n[..], &d[..])).collect();
    parts[1].1 = &broken;
    let read = read_cmod(&archive(&parts, false)).unwrap();
    let audio = read.audio.as_ref().unwrap();
    assert!(audio.recordings[0].is_missing());
    let again = write_cmod_stored(&read).unwrap();
    assert_eq!(entries(&again).0[1].1, broken);

    // Not there; and packed again by another program.
    parts.remove(1);
    let read = read_cmod(&archive(&parts, true)).unwrap();
    let audio = read.audio.as_ref().unwrap();
    let missing: Vec<bool> = audio.recordings.iter().map(|r| r.is_missing()).collect();
    assert_eq!(missing, [true, false, false]);
    // JSON alone has none of them.
    let json = to_json(&song, WriteMode::Lossless).unwrap();
    let read = read_cmod_json(&json).unwrap();
    assert!(read
        .audio
        .unwrap()
        .recordings
        .iter()
        .all(|r| r.is_missing()));
}

#[test]
fn a_sound_of_another_length_is_taken_as_it_is_and_of_another_kind_is_not() {
    let recording = |channels| {
        json!({
            "tracks": [[0, 1]],
            "recordings": [{"id": "r1", "name": "", "rate": 48000, "channels": channels, "frames": 999, "gain": 1}],
            "clips": [{"track": 0, "order": 0, "tick": 0, "seconds": 0.01, "takes": [["r1", 0]]}],
        })
    };
    let packed = flac::encode(&sound(700, 9), 1, 48_000);
    let entry: &[(&str, &[u8])] = &[("audio/r1.flac", &packed)];
    let song = read_cmod(&file(recording(1), entry)).unwrap();
    let audio = song.audio.unwrap();
    assert_eq!(
        (
            audio.recordings[0].frames,
            audio.recordings[0].samples.len()
        ),
        (700, 700)
    );
    let song = read_cmod(&file(recording(2), entry)).unwrap();
    assert!(song.audio.unwrap().recordings[0].is_missing());
}

#[test]
fn an_audio_that_is_not_well_formed_is_kept_with_its_sounds() {
    let recording =
        json!({"id": "r1", "name": "a", "rate": 48000, "channels": 1, "frames": 700, "gain": 1});
    let clip = json!({"track": 1, "order": 0, "tick": 0, "seconds": 0.01, "takes": [["r1", 0]]});
    let audio = |change: &dyn Fn(&mut Value)| {
        let mut audio =
            json!({"tracks": [[1, 5]], "recordings": [recording.clone()], "clips": [clip.clone()]});
        change(&mut audio);
        audio
    };
    let packed = flac::encode(&sound(700, 9), 1, 48_000);
    let sounds: &[(&str, &[u8])] = &[("audio/r1.flac", &packed), ("audio/other.bin", b"any")];
    let set = |path: &'static str, value: Value| {
        move |a: &mut Value| {
            let (at, key) = path.rsplit_once('/').unwrap();
            match (a.pointer_mut(at).unwrap(), key.parse::<usize>()) {
                (Value::Array(list), Ok(i)) => list[i] = value.clone(),
                (at, _) => at[key] = value.clone(),
            }
        }
    };
    let good = file(audio(&|_| ()), sounds);
    assert!(read_cmod(&good).unwrap().kept_audio().is_none());

    let bad: Vec<(Value, &str)> = vec![
        (json!("text"), "invalid type"),
        (json!([1]), "expected"),
        (audio(&set("/x", json!(1))), "unknown field `x`"),
        (
            audio(&set("/clips/0/reverse", json!(true))),
            "clip 0: unknown field `reverse`",
        ),
        (
            audio(&set("/clips/0/track", json!(2))),
            "track 2 plays no recordings",
        ),
        (audio(&set("/clips/0/track", json!(1.5))), "whole"),
        (audio(&set("/clips/0/tick", json!(61_440))), "tick 61440"),
        (
            audio(&set("/clips/0/seconds", json!(0.004))),
            "seconds 0.004",
        ),
        (audio(&set("/clips/0/seconds", json!(1e300))), "seconds"),
        (audio(&set("/clips/0/gain", json!(-1))), "gain -1"),
        (audio(&set("/clips/0/fadeIn", json!(0.02))), "fadeIn"),
        (audio(&set("/clips/0/take", json!(1))), "take 1"),
        (audio(&set("/clips/0/takes", json!([]))), "no take"),
        (
            audio(&set("/clips/0/takes", json!([["r2", 0]]))),
            "no recording 'r2'",
        ),
        (
            audio(&set("/clips/0/takes", json!([["r1", -0.1]]))),
            "start -0.1",
        ),
        (
            audio(&set("/clips/0/takes", json!([["r1", 0, 0]]))),
            "clip 0",
        ),
        (audio(&set("/tracks/0", json!([1, 131]))), "instrument 131"),
        (
            audio(&set("/tracks", json!([[1, 5], [1, 6]]))),
            "track 1 is there twice",
        ),
        (audio(&set("/recordings/0/id", json!("../r1"))), "its id"),
        (audio(&set("/recordings/0/rate", json!(0))), "rate 0"),
        (
            audio(&set("/recordings/0/channels", json!(3))),
            "channels 3",
        ),
        (audio(&set("/recordings/0/frames", json!(1e12))), "frames"),
        (audio(&set("/recordings/0/key", json!("12"))), "hex"),
        (
            audio(&set("/recordings/0/name", json!("x".repeat(201)))),
            "name",
        ),
        (
            json!({"tracks": vec![json!([1, 1]); 33]}),
            "more than 32 tracks",
        ),
    ];
    for (audio, why) in bad {
        let bytes = file(audio.clone(), sounds);
        let song = read_cmod(&bytes).unwrap();
        assert!(song.audio.is_none(), "{audio}");
        let kept = song.kept_audio().unwrap();
        let said = kept.why().unwrap();
        assert!(said.contains(why), "{audio}: {said}");
        // Written back as it was, the sounds too.
        let again = write_cmod_stored(&song).unwrap();
        assert_eq!(audio_json(&again), audio);
        let (list, _) = entries(&again);
        assert_eq!(list[1].1, packed);
        assert_eq!(
            (&list[2].0[..], &list[2].1[..]),
            ("audio/other.bin", &b"any"[..])
        );
        assert_eq!(
            write_cmod_stored(&read_cmod(&again).unwrap()).unwrap(),
            again
        );
    }
    // A `null` says nothing and stays.
    let song = read_cmod(&file(Value::Null, &[])).unwrap();
    assert!(song.audio.is_none() && song.kept_audio().unwrap().why().is_none());
    assert_eq!(audio_json(&write_cmod_stored(&song).unwrap()), Value::Null);
}

/// A file whose sounds are far larger than it is: what is over the limit is missing, quickly.
#[test]
fn a_file_cannot_ask_for_all_memory() {
    // Half an hour of silence at 192,000 frames is 345,600,000 samples, in 80 KB.
    let block = flac::encode(&[0; 4096], 1, 192_000);
    let frames = 192_000 * 1800u32;
    let mut packed = block[..42].to_vec();
    packed[21..26].copy_from_slice(&[0xF0, 0, 0, 0, 0]);
    packed[22..26].copy_from_slice(&frames.to_be_bytes());
    let sum = |frame: &[u8]| {
        frame.iter().fold(0u16, |c, &b| {
            (0..8).fold(c ^ (b as u16) << 8, |c, _| {
                if c & 0x8000 != 0 {
                    c << 1 ^ 0x8005
                } else {
                    c << 1
                }
            })
        })
    };
    // The same frame over and over: who numbers them is not asked.
    let frame = &block[42..block.len() - 2];
    assert_eq!(sum(frame).to_be_bytes(), block[block.len() - 2..]);
    for _ in 0..frames / 4096 {
        packed.extend(&block[42..]);
    }
    let whole = |id: &str| json!({"id": id, "name": "", "rate": 192000, "channels": 1, "frames": frames, "gain": 1});
    let names: Vec<String> = (0..40).map(|i| format!("r{i}")).collect();
    let entries: Vec<(String, &[u8])> = names
        .iter()
        .map(|id| (format!("audio/{id}.flac"), &packed[..]))
        .collect();
    let entries: Vec<(&str, &[u8])> = entries.iter().map(|(n, d)| (&n[..], *d)).collect();
    let audio = json!({
        "tracks": [[0, 1]],
        "recordings": names.iter().map(|id| whole(id)).collect::<Vec<_>>(),
        "clips": [{"track": 0, "order": 0, "tick": 0, "seconds": 1, "takes": names[1..].iter().map(|id| json!([id, 0])).collect::<Vec<_>>()}],
    });
    let bytes = file(audio, &entries);
    assert!(bytes.len() < 50_000_000);
    let start = std::time::Instant::now();
    let song = read_cmod(&bytes).unwrap();
    assert!(start.elapsed().as_secs() < 30);
    let audio = song.audio.as_ref().unwrap();
    assert!(audio.samples() <= audio::MAX_SONG_SAMPLES);
    let there = audio.recordings.iter().filter(|r| !r.is_missing()).count();
    assert_eq!((there, audio.recordings.len()), (1, 40));
    // And saving the song loses none of those that had no room.
    let (saved, _) = self::entries(&write_cmod_stored(&song).unwrap());
    assert_eq!(saved.len(), 40);
    for (name, data) in &saved[1..] {
        assert!(name != "audio/r0.flac" && *data == packed, "{name}");
    }
}

#[test]
fn a_damaged_file_never_breaks_the_reader() {
    let good = write_cmod_stored(&song()).unwrap();
    let mut x = 5u64;
    let mut below = |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        ((x >> 20) as usize) % n
    };
    let (_, places) = entries(&good);
    for round in 0..600 {
        let mut bytes = good.clone();
        for _ in 0..1 + below(4) {
            let at = match round % 3 {
                0 => below(bytes.len()),
                1 => places[1] + below(bytes.len() - places[1]),
                _ => bytes.len() - 1 - below(300),
            };
            bytes[at] = below(256) as u8;
        }
        if round % 5 == 0 {
            bytes.truncate(below(good.len()));
        }
        if let Ok(song) = read_cmod(&bytes) {
            assert!(write_cmod_stored(&song).is_ok());
        }
    }
}
