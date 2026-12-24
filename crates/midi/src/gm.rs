//! The names General MIDI gives to its sounds: the 128 programs of level 1 in
//! their 16 families, and the drums of the percussion channel.
//!
//! The drums are the level 1 key map (35 to 81) and the keys Roland's GS put
//! around it, which General MIDI 2 took over (27 to 34 and 82 to 87). Sounds
//! of one instrument that cannot ring together (an open hi-hat and a closed
//! one) share an exclusive group: a strike of one silences the others.

/// The programs, by the number a program change carries (0-127; the standard's
/// own list counts from 1).
pub const PROGRAMS: [&str; 128] = [
    // Piano
    "Acoustic Grand Piano",
    "Bright Acoustic Piano",
    "Electric Grand Piano",
    "Honky-tonk Piano",
    "Electric Piano 1",
    "Electric Piano 2",
    "Harpsichord",
    "Clavi",
    // Chromatic Percussion
    "Celesta",
    "Glockenspiel",
    "Music Box",
    "Vibraphone",
    "Marimba",
    "Xylophone",
    "Tubular Bells",
    "Dulcimer",
    // Organ
    "Drawbar Organ",
    "Percussive Organ",
    "Rock Organ",
    "Church Organ",
    "Reed Organ",
    "Accordion",
    "Harmonica",
    "Tango Accordion",
    // Guitar
    "Acoustic Guitar (nylon)",
    "Acoustic Guitar (steel)",
    "Electric Guitar (jazz)",
    "Electric Guitar (clean)",
    "Electric Guitar (muted)",
    "Overdriven Guitar",
    "Distortion Guitar",
    "Guitar harmonics",
    // Bass
    "Acoustic Bass",
    "Electric Bass (finger)",
    "Electric Bass (pick)",
    "Fretless Bass",
    "Slap Bass 1",
    "Slap Bass 2",
    "Synth Bass 1",
    "Synth Bass 2",
    // Strings
    "Violin",
    "Viola",
    "Cello",
    "Contrabass",
    "Tremolo Strings",
    "Pizzicato Strings",
    "Orchestral Harp",
    "Timpani",
    // Ensemble
    "String Ensemble 1",
    "String Ensemble 2",
    "SynthStrings 1",
    "SynthStrings 2",
    "Choir Aahs",
    "Voice Oohs",
    "Synth Voice",
    "Orchestra Hit",
    // Brass
    "Trumpet",
    "Trombone",
    "Tuba",
    "Muted Trumpet",
    "French Horn",
    "Brass Section",
    "SynthBrass 1",
    "SynthBrass 2",
    // Reed
    "Soprano Sax",
    "Alto Sax",
    "Tenor Sax",
    "Baritone Sax",
    "Oboe",
    "English Horn",
    "Bassoon",
    "Clarinet",
    // Pipe
    "Piccolo",
    "Flute",
    "Recorder",
    "Pan Flute",
    "Blown Bottle",
    "Shakuhachi",
    "Whistle",
    "Ocarina",
    // Synth Lead
    "Lead 1 (square)",
    "Lead 2 (sawtooth)",
    "Lead 3 (calliope)",
    "Lead 4 (chiff)",
    "Lead 5 (charang)",
    "Lead 6 (voice)",
    "Lead 7 (fifths)",
    "Lead 8 (bass + lead)",
    // Synth Pad
    "Pad 1 (new age)",
    "Pad 2 (warm)",
    "Pad 3 (polysynth)",
    "Pad 4 (choir)",
    "Pad 5 (bowed)",
    "Pad 6 (metallic)",
    "Pad 7 (halo)",
    "Pad 8 (sweep)",
    // Synth Effects
    "FX 1 (rain)",
    "FX 2 (soundtrack)",
    "FX 3 (crystal)",
    "FX 4 (atmosphere)",
    "FX 5 (brightness)",
    "FX 6 (goblins)",
    "FX 7 (echoes)",
    "FX 8 (sci-fi)",
    // Ethnic
    "Sitar",
    "Banjo",
    "Shamisen",
    "Koto",
    "Kalimba",
    "Bag pipe",
    "Fiddle",
    "Shanai",
    // Percussive
    "Tinkle Bell",
    "Agogo",
    "Steel Drums",
    "Woodblock",
    "Taiko Drum",
    "Melodic Tom",
    "Synth Drum",
    "Reverse Cymbal",
    // Sound Effects
    "Guitar Fret Noise",
    "Breath Noise",
    "Seashore",
    "Bird Tweet",
    "Telephone Ring",
    "Helicopter",
    "Applause",
    "Gunshot",
];

/// The families, eight programs each in order.
pub const FAMILIES: [&str; 16] = [
    "Piano",
    "Chromatic Percussion",
    "Organ",
    "Guitar",
    "Bass",
    "Strings",
    "Ensemble",
    "Brass",
    "Reed",
    "Pipe",
    "Synth Lead",
    "Synth Pad",
    "Synth Effects",
    "Ethnic",
    "Percussive",
    "Sound Effects",
];

/// The name of a program (0-127; the top bit is ignored).
pub fn program_name(program: u8) -> &'static str {
    PROGRAMS[(program & 0x7F) as usize]
}

/// The family a program (0-127; the top bit is ignored) belongs to.
pub fn family_name(program: u8) -> &'static str {
    FAMILIES[(program & 0x7F) as usize / 8]
}

/// A key of the percussion channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drum {
    pub key: u8,
    pub name: &'static str,
    /// The exclusive group (1-7, the numbers the GS drum charts use), or 0 for
    /// a sound that rings with any other.
    pub group: u8,
}

impl Drum {
    /// Whether the key is in the level 1 map; the others came with GS and
    /// General MIDI 2.
    pub fn is_level_1(&self) -> bool {
        (35..=81).contains(&self.key)
    }
}

const fn drum(key: u8, name: &'static str, group: u8) -> Drum {
    Drum { key, name, group }
}

/// The first key of [`DRUMS`].
pub const FIRST_DRUM: u8 = 27;

/// The drums of the standard kit, one per key from 27 to 87.
pub const DRUMS: [Drum; 61] = [
    drum(27, "High Q", 0),
    drum(28, "Slap", 0),
    drum(29, "Scratch Push", 7),
    drum(30, "Scratch Pull", 7),
    drum(31, "Sticks", 0),
    drum(32, "Square Click", 0),
    drum(33, "Metronome Click", 0),
    drum(34, "Metronome Bell", 0),
    drum(35, "Acoustic Bass Drum", 0),
    drum(36, "Bass Drum 1", 0),
    drum(37, "Side Stick", 0),
    drum(38, "Acoustic Snare", 0),
    drum(39, "Hand Clap", 0),
    drum(40, "Electric Snare", 0),
    drum(41, "Low Floor Tom", 0),
    drum(42, "Closed Hi Hat", 1),
    drum(43, "High Floor Tom", 0),
    drum(44, "Pedal Hi-Hat", 1),
    drum(45, "Low Tom", 0),
    drum(46, "Open Hi-Hat", 1),
    drum(47, "Low-Mid Tom", 0),
    drum(48, "Hi-Mid Tom", 0),
    drum(49, "Crash Cymbal 1", 0),
    drum(50, "High Tom", 0),
    drum(51, "Ride Cymbal 1", 0),
    drum(52, "Chinese Cymbal", 0),
    drum(53, "Ride Bell", 0),
    drum(54, "Tambourine", 0),
    drum(55, "Splash Cymbal", 0),
    drum(56, "Cowbell", 0),
    drum(57, "Crash Cymbal 2", 0),
    drum(58, "Vibraslap", 0),
    drum(59, "Ride Cymbal 2", 0),
    drum(60, "Hi Bongo", 0),
    drum(61, "Low Bongo", 0),
    drum(62, "Mute Hi Conga", 0),
    drum(63, "Open Hi Conga", 0),
    drum(64, "Low Conga", 0),
    drum(65, "High Timbale", 0),
    drum(66, "Low Timbale", 0),
    drum(67, "High Agogo", 0),
    drum(68, "Low Agogo", 0),
    drum(69, "Cabasa", 0),
    drum(70, "Maracas", 0),
    drum(71, "Short Whistle", 2),
    drum(72, "Long Whistle", 2),
    drum(73, "Short Guiro", 3),
    drum(74, "Long Guiro", 3),
    drum(75, "Claves", 0),
    drum(76, "Hi Wood Block", 0),
    drum(77, "Low Wood Block", 0),
    drum(78, "Mute Cuica", 4),
    drum(79, "Open Cuica", 4),
    drum(80, "Mute Triangle", 5),
    drum(81, "Open Triangle", 5),
    drum(82, "Shaker", 0),
    drum(83, "Jingle Bell", 0),
    drum(84, "Belltree", 0),
    drum(85, "Castanets", 0),
    drum(86, "Mute Surdo", 6),
    drum(87, "Open Surdo", 6),
];

/// The drum on a key, if the map has one there.
pub fn drum_at(key: u8) -> Option<&'static Drum> {
    DRUMS.get(key.checked_sub(FIRST_DRUM)? as usize)
}

/// The other keys of `key`'s exclusive group: what a strike of `key` silences.
pub fn silenced_by(key: u8) -> impl Iterator<Item = u8> {
    let group = drum_at(key).map_or(0, |drum| drum.group);
    DRUMS
        .iter()
        .filter(move |drum| group != 0 && drum.group == group && drum.key != key)
        .map(|drum| drum.key)
}
