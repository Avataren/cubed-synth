//! Keys and tunings by their names: `E4` is the thinnest string of a guitar, MIDI key 64.

/// The tunings that have a name, the thinnest string first.
pub const TUNINGS: &[(&str, &[u8])] = &[
    ("standard", &[64, 59, 55, 50, 45, 40]),
    ("drop d", &[64, 59, 55, 50, 45, 38]),
    ("half step down", &[63, 58, 54, 49, 44, 39]),
    ("whole step down", &[62, 57, 53, 48, 43, 38]),
    ("drop c", &[62, 57, 53, 48, 43, 36]),
    ("dadgad", &[62, 57, 55, 50, 45, 38]),
    ("open g", &[62, 59, 55, 50, 43, 38]),
    ("open d", &[62, 57, 54, 50, 45, 38]),
    ("open e", &[64, 59, 56, 52, 47, 40]),
    ("7 strings", &[64, 59, 55, 50, 45, 40, 35]),
    ("8 strings", &[64, 59, 55, 50, 45, 40, 35, 30]),
    ("bass", &[43, 38, 33, 28]),
    ("bass 5", &[43, 38, 33, 28, 23]),
    ("bass 6", &[48, 43, 38, 33, 28, 23]),
    ("ukulele", &[69, 64, 60, 67]),
    ("banjo", &[62, 59, 55, 50, 67]),
];

/// The semitone of a letter with its signs, 0-11 and beyond for `Cb`; and what is left.
pub(super) fn letter(text: &str) -> Option<(i32, &str)> {
    let mut chars = text.chars();
    let step = match chars.next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest = chars.as_str();
    if let Some(rest) = rest.strip_prefix(['#', '♯']) {
        return Some((step + 1, rest));
    }
    if let Some(rest) = rest.strip_prefix(['b', '♭']) {
        return Some((step - 1, rest));
    }
    Some((step, rest))
}

/// A key's number or name: `64`, `E4`, `F#2`, `Eb3`.
pub(super) fn read(text: &str) -> Option<u8> {
    let key = match text.parse::<i32>() {
        Ok(key) => key,
        Err(_) => {
            let (step, octave) = letter(text)?;
            let octave: i32 = octave.parse().ok().filter(|o| (-1..=9).contains(o))?;
            step + 12 * (octave + 1)
        }
    };
    u8::try_from(key).ok().filter(|key| *key < 128)
}

/// `F#2`.
pub fn key_name(key: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    format!("{}{}", NAMES[key as usize % 12], key as i32 / 12 - 1)
}

/// The strings of `1=E4 2=B3 ..`, of a tuning's name, or of keys in a row.
pub(super) fn tuning(text: &str) -> Result<Vec<u8>, String> {
    let name = text.trim().to_ascii_lowercase().replace(['-', '_'], " ");
    if let Some((_, tuning)) = TUNINGS.iter().find(|t| t.0 == name) {
        return Ok(tuning.to_vec());
    }
    let wrong = || {
        let names: Vec<&str> = TUNINGS.iter().map(|t| t.0).collect();
        format!(
            "the strings are given as 1=E4 2=B3 3=G3 4=D3 5=A2 6=E2, the thinnest first, or by \
             one of the names {}",
            names.join(", ")
        )
    };
    let words = text.split([' ', '\t', ',']).filter(|w| !w.is_empty());
    let words: Vec<&str> = words.collect();
    if words.iter().any(|w| w.contains('=')) {
        let mut out = vec![None; words.len()];
        for word in &words {
            let (string, key) = word.split_once('=').ok_or_else(wrong)?;
            let string: usize = string.parse().map_err(|_| wrong())?;
            let place = string.checked_sub(1).and_then(|i| out.get_mut(i));
            *place.ok_or_else(wrong)? = Some(read(key).ok_or_else(wrong)?);
        }
        return out.into_iter().collect::<Option<_>>().ok_or_else(wrong);
    }
    let keys: Option<Vec<u8>> = words.iter().map(|w| read(w)).collect();
    let mut keys = keys.filter(|k| !k.is_empty()).ok_or_else(wrong)?;
    // As people say it, `E2 A2 D3 G3 B3 E4`: from the thickest.
    if keys[0] < keys[keys.len() - 1] {
        keys.reverse();
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_their_names() {
        for key in 0..128 {
            assert_eq!(read(&key_name(key)), Some(key));
        }
        assert_eq!(read("Eb4"), Some(63));
        assert_eq!(read("cb4"), Some(59));
        assert_eq!(read("64"), Some(64));
        assert_eq!((read("H2"), read("E"), read("G#9")), (None, None, None));
    }

    #[test]
    fn strings_are_given_in_three_ways() {
        let standard = Ok(vec![64, 59, 55, 50, 45, 40]);
        for text in [
            "1=E4 2=B3 3=G3 4=D3 5=A2 6=E2",
            "Standard",
            "E2 A2 D3 G3 B3 E4",
            "E4, B3, G3, D3, A2, E2",
        ] {
            assert_eq!(tuning(text), standard);
        }
        assert_eq!(tuning("drop-d").unwrap()[5], 38);
        for wrong in ["", "1=E4 3=B3", "E B G D A E", "1=E4 B3"] {
            assert!(tuning(wrong).unwrap_err().contains("1=E4"), "{wrong}");
        }
    }
}
