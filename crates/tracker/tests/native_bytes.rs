//! Songs made before clips, lanes and the studio existed read and write the same bytes as
//! they did then: every song file under the crates' `fixtures` folders, the ones broken on
//! purpose too, against a table of hashes taken on the code of that time
//! (`fixtures/native_bytes.txt`: file, hash of the lossless JSON, hash of the DAW's
//! canonical JSON, or the hash of the message a file is refused with).
//!
//! `CUBED_BLESS_BYTES=1` writes the table again. That is only right after a deliberate
//! change of what an OLD song is written as.
#![cfg(feature = "native")]

use std::path::{Path, PathBuf};

use cubed_tracker::native::{read_cmod, to_json, WriteMode};

/// FNV-1a, 64 bit.
fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(list) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in list.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, out);
        } else if path.extension().is_some_and(|e| e == "cmod" || e == "json") {
            out.push(path);
        }
    }
}

fn table() -> String {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    for dir in [
        "tracker/tests/fixtures",
        "mixer/tests/fixtures",
        "worklet/test/fixtures",
    ] {
        collect(&crates.join(dir), &mut files);
    }
    let mut lines = Vec::new();
    for path in files {
        let name = path
            .strip_prefix(crates)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let bytes = std::fs::read(&path).unwrap();
        match read_cmod(&bytes) {
            Ok(song) => {
                let of = |mode| hash(to_json(&song, mode).unwrap().as_bytes());
                lines.push(format!(
                    "{name} {:016x} {:016x}",
                    of(WriteMode::Lossless),
                    of(WriteMode::DawCanonical)
                ));
            }
            // A `.json` that is no song at all is some other fixture.
            Err(e) if name.ends_with(".cmod") => {
                lines.push(format!("{name} refused {:016x}", hash(e.as_bytes())));
            }
            Err(_) => {}
        }
    }
    lines.sort();
    lines.join("\n") + "\n"
}

#[test]
fn old_songs_read_and_write_the_bytes_they_always_did() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native_bytes.txt");
    let now = table();
    if std::env::var_os("CUBED_BLESS_BYTES").is_some() {
        std::fs::write(&path, &now).unwrap();
        return;
    }
    let was = std::fs::read_to_string(&path).unwrap();
    // A fixture added later is not in the table; every one that is must be the same.
    let mut differ = Vec::new();
    for line in was.lines() {
        if !now.lines().any(|l| l == line) {
            differ.push(line);
        }
    }
    assert!(was.lines().count() >= 200, "{} files", was.lines().count());
    assert!(
        differ.is_empty(),
        "{} files differ: {differ:#?}",
        differ.len()
    );
}
