//! How loud the patches of the bank are for each velocity, and what they do when a key comes up.
//!
//! Written by a test: `LAWS_WRITE=1 cargo test --release -p cubed-mixer --features songs laws`.

use super::After;

/// A patch's [`print`](super::table::print), the two numbers of its
/// [`loudness`](super::table::Patch::loudness) and its what it does [after](After) a note.
#[rustfmt::skip]
pub(super) const LAWS: &[(u32, f32, f32, After)] = &[
    (0x002cc12d, 0.97, 0.18, After::Falls), // 22 Harmonica
    (0x00ab9060, 0.23, 0.07, After::Rings), // Standard, 54 Tambourine
    (0x0209693b, 0.01, -0.03, After::Rings), // Standard, 34 Metronome Bell
    (0x026392e7, 0.90, 0.16, After::Falls), // 23 Tango Accordion
    (0x029bf377, 1.24, -0.14, After::Falls), // 37 Slap Bass 2
    (0x02dd94b1, -0.03, -0.02, After::Rings), // Standard, 57 Crash Cymbal 2
    (0x0353dd00, -0.05, -0.02, After::Rings), // Analog, 36 Bass Drum 1
    (0x03895888, 0.27, 0.08, After::Falls), // 125 Train
    (0x03c1d22f, 0.06, 0.03, After::Rings), // Power, 45 Low Tom
    (0x07262991, 0.89, 0.15, After::Falls), // 65 Sax Section
    (0x08fcbc06, 0.02, 0.00, After::Rings), // Analog, 40 Electric Snare
    (0x091d44cb, -0.06, -0.02, After::Rings), // 112 Tinkle Bell
    (0x0c0cace9, 0.21, -0.15, After::Falls), // 15 Dulcimer
    (0x0c71105c, 0.11, 0.03, After::Rings), // Jazz, 38 Acoustic Snare
    (0x0c7854e5, 0.14, 0.03, After::Rings), // Standard, 66 Low Timbale
    (0x0cd1b5b4, 1.42, 0.07, After::Falls), // 122 Stream
    (0x0f0b5a94, -0.00, -0.00, After::Rings), // Analog, 48 Hi-Mid Tom
    (0x11365c86, -0.13, -0.06, After::Rings), // Standard, 60 Hi Bongo
    (0x135daf78, -0.07, -0.03, After::Falls), // 8 Celesta
    (0x13b21610, 1.09, 0.03, After::Rings), // 127 Explosion
    (0x14afb120, -0.10, -0.02, After::Falls), // 119 Reverse Cymbal
    (0x150d82db, 0.47, -0.18, After::Falls), // 122 Bubble
    (0x15ffa831, 1.17, 0.19, After::Falls), // 59 Muted Trumpet
    (0x164f5146, -0.27, -0.05, After::Rings), // Standard, 85 Castanets
    (0x166067fc, -0.38, -0.14, After::Rings), // Standard, 77 Low Wood Block
    (0x16f607cb, 1.00, -0.16, After::Falls), // 31 Guitar Feedback
    (0x18c5b1b5, -0.42, -0.11, After::Rings), // Standard, 31 Sticks
    (0x18edfce3, 1.47, 0.24, After::Falls), // 56 Flugelhorn
    (0x1995c8d6, 0.06, 0.02, After::Falls), // 25 Mandolin
    (0x1d823741, -0.07, -0.03, After::Rings), // Analog, 42 Closed Hi Hat
    (0x1d8ada73, 0.04, 0.01, After::Falls), // 63 Slow Synth Brass
    (0x1dba5b09, 0.29, 0.06, After::Rings), // Standard, 73 Short Guiro
    (0x1dd5a729, 0.11, 0.03, After::Rings), // Room, 40 Electric Snare
    (0x1f98482d, 2.17, -0.01, After::Falls), // 33 Tapped Stick
    (0x1fb02558, 0.71, 0.14, After::Falls), // 70 Contrabassoon
    (0x1fc5a3d9, 0.02, -0.00, After::Falls), // 53 Humming
    (0x205f8bb9, 0.00, 0.00, After::Falls), // 78 Whistle
    (0x20e1aa81, 0.07, 0.04, After::Rings), // Standard, 53 Ride Bell
    (0x2250a1cb, 0.05, 0.02, After::Rings), // Standard, 49 Crash Cymbal 1
    (0x23057026, -0.08, -0.05, After::Rings), // 120 Guitar Cut Noise
    (0x2384067a, -0.06, -0.02, After::Rings), // Electronic, 48 Hi-Mid Tom
    (0x24402c36, 0.07, 0.03, After::Rings), // Power, 47 Low-Mid Tom
    (0x2448ce81, 0.01, 0.01, After::Rings), // Electronic, 36 Bass Drum 1
    (0x24a76a79, -0.01, -0.01, After::Rings), // Analog, 75 Claves
    (0x258df384, -0.01, -0.01, After::Rings), // Standard, 71 Short Whistle
    (0x25a0e102, -0.03, 0.01, After::Falls), // 46 Kora
    (0x264ce810, 0.80, 0.16, After::Falls), // 21 Accordion
    (0x27338011, 0.80, -0.10, After::Rings), // 125 Car Crash
    (0x286db20c, 1.99, -0.04, After::Falls), // 27 Electric 12-string
    (0x2957d8ca, -0.31, -0.11, After::Falls), // 38 Acid Bass
    (0x29a4efdf, 1.83, -0.09, After::Falls), // 35 Fretless Bass
    (0x29b148bb, 0.05, 0.01, After::Rings), // 117 Melodic Tom
    (0x2adb16ae, 0.08, 0.03, After::Rings), // Standard, 38 Acoustic Snare
    (0x2b8e9b11, 0.16, 0.04, After::Falls), // 127 Machine Gun
    (0x2b97eee2, 0.01, 0.00, After::Falls), // 19 Church Organ
    (0x2c0f7a04, -0.01, -0.01, After::Rings), // Dance, 45 Low Tom
    (0x2d236ea8, 1.96, -0.04, After::Falls), // 33 Electric Bass (finger)
    (0x2d39833b, 0.02, 0.01, After::Rings), // Analog, 49 Crash Cymbal 1
    (0x2d5875ab, -0.08, -0.03, After::Rings), // Standard, 29 Scratch Push
    (0x2f2f696b, 1.08, 0.00, After::Rings), // 127 Gunshot
    (0x30c2b653, -0.01, 0.01, After::Rings), // Standard, 41 Low Floor Tom
    (0x3103166e, 0.98, -0.03, After::Falls), // 104 Tanpura
    (0x323f2489, 0.35, 0.22, After::Falls), // 84 Lead 5 (charang)
    (0x32e36e01, 0.05, 0.03, After::Rings), // 121 Flute Key Click
    (0x33b28901, -0.04, -0.02, After::Falls), // 52 Choir Aahs 2
    (0x345be25e, 0.12, 0.05, After::Rings), // Room, 38 Acoustic Snare
    (0x348ff410, -0.09, -0.04, After::Rings), // Analog, 51 Ride Cymbal 1
    (0x35f58836, -0.12, -0.04, After::Rings), // Standard, 59 Ride Cymbal 2
    (0x3644c3e9, 0.01, 0.01, After::Falls), // 52 Choir Aahs
    (0x36aa2e60, -0.14, -0.13, After::Rings), // 125 Car Stop
    (0x37a0b907, 0.41, 0.10, After::Rings), // 121 Breath Noise
    (0x3944a3bf, 0.21, 0.11, After::Rings), // Standard, 32 Square Click
    (0x39e4cad6, -0.02, -0.00, After::Falls), // 62 Jump Brass
    (0x3b77e1dc, 0.24, 0.06, After::Rings), // Standard, 74 Long Guiro
    (0x3c419d2f, 1.68, 0.26, After::Falls), // 56 Trumpet
    (0x3d7cf30d, 0.00, -0.00, After::Falls), // 125 Car Engine
    (0x3f15e052, 0.08, 0.01, After::Falls), // 40 Violin
    (0x400d9931, 1.07, 0.19, After::Falls), // 60 War Horn
    (0x404f3001, 0.75, 0.15, After::Falls), // 66 Tenor Sax
    (0x41a24b5d, 0.01, -0.01, After::Rings), // Orchestra, 59 Concert Cymbal 1
    (0x42bfac45, -0.00, 0.01, After::Rings), // Room, 43 High Floor Tom
    (0x43a3edd5, -0.01, -0.00, After::Rings), // Dance, 35 Acoustic Bass Drum
    (0x456dca80, 0.02, -0.01, After::Rings), // Standard, 46 Open Hi-Hat
    (0x45b10b52, 1.96, -0.20, After::Falls), // 31 Guitar harmonics
    (0x4662542f, 0.15, 0.05, After::Falls), // 46 Aeolian Harp
    (0x46a9444e, 1.82, 0.40, After::Falls), // 123 Bird 2
    (0x46deec9d, 0.02, 0.00, After::Rings), // Orchestra, 41 Timpani F
    (0x46e8e354, -0.39, -0.04, After::Rings), // 124 Door Creaking
    (0x470ba20b, 1.71, 0.31, After::Rings), // 122 Thunder
    (0x47a8e462, 0.87, 0.17, After::Falls), // 126 Laughing
    (0x482052df, -0.52, 0.03, After::Rings), // 12 Balafon
    (0x4a55bceb, 0.29, 0.05, After::Falls), // 125 Burst Noise
    (0x4b1f57c9, -0.22, -0.06, After::Rings), // 13 Xylophone
    (0x4ba9dbe4, 1.90, -0.06, After::Falls), // 30 Palm-muted Metal
    (0x4bfb4804, 0.01, 0.00, After::Falls), // 101 FX 6 (goblins)
    (0x4cc846c3, -0.20, -0.05, After::Falls), // 11 Vibraphone
    (0x4cdcd80e, 1.12, 0.19, After::Falls), // 58 Tuba
    (0x4d12fdfa, 0.01, 0.01, After::Rings), // Room, 45 Low Tom
    (0x4d46ed48, -0.28, -0.08, After::Falls), // 124 Telephone Ring
    (0x4e059bd8, 1.05, 0.17, After::Falls), // 68 Oboe
    (0x4e9d4557, -0.01, -0.01, After::Rings), // 101 Waterphone
    (0x503b1b0e, -0.01, 0.01, After::Rings), // Standard, 55 Splash Cymbal
    (0x51231e1a, 1.05, 0.17, After::Falls), // 21 Musette
    (0x5144e255, 1.62, 0.30, After::Falls), // 61 Brass in Octaves
    (0x53039595, -0.18, -0.03, After::Falls), // 5 Electric Piano 2
    (0x551b1ebe, -0.18, -0.09, After::Falls), // 92 Pad 5 (bowed)
    (0x55624470, -0.01, -0.01, After::Rings), // Standard, 30 Scratch Pull
    (0x55ca1b32, 0.03, 0.00, After::Rings), // Dance, 39 Hand Clap
    (0x55ea1363, -0.25, -0.05, After::Rings), // 115 Castanets
    (0x56bd077f, 0.24, 0.06, After::Falls), // 44 Tremolo Strings
    (0x56d4f567, 0.03, 0.00, After::Falls), // 96 FX 1 (rain)
    (0x56dff444, -0.00, -0.00, After::Rings), // Analog, 38 Acoustic Snare
    (0x57308513, 0.05, -0.00, After::Falls), // 25 Acoustic Guitar (steel)
    (0x578b9fc1, -0.01, -0.01, After::Rings), // 115 Woodblock
    (0x5821bb2b, 0.09, 0.04, After::Falls), // 107 Guzheng
    (0x58624f5e, 0.10, 0.04, After::Rings), // Room, 48 Hi-Mid Tom
    (0x58d01b82, 0.18, 0.06, After::Rings), // Power, 50 High Tom
    (0x5a022cf8, 0.14, 0.03, After::Rings), // 116 Concert Bass Drum
    (0x5a61e190, 1.09, 0.18, After::Falls), // 73 Flute
    (0x5aee44d8, 0.95, -0.21, After::Falls), // 36 Slap Bass 1
    (0x5c047655, -0.03, -0.01, After::Falls), // 7 Clavi
    (0x5c5b7361, 0.07, 0.02, After::Falls), // 85 Lead 6 (voice)
    (0x5c5f9136, 0.57, -0.11, After::Falls), // 105 Berimbau
    (0x5c77c7e1, 1.21, 0.07, After::Falls), // 122 Wind
    (0x5d27b58c, 0.06, 0.04, After::Rings), // Room, 35 Acoustic Bass Drum
    (0x5ede3814, -0.59, -0.14, After::Rings), // 12 Marimba
    (0x5f1c5079, 0.90, -0.06, After::Falls), // 126 Applause
    (0x5f4811e9, 0.21, -0.00, After::Rings), // Standard, 39 Hand Clap
    (0x6114c5ef, 0.00, 0.00, After::Falls), // 17 Percussive Organ
    (0x611f925d, -0.16, -0.09, After::Falls), // 102 FX 7 (echoes)
    (0x61759316, 0.05, 0.00, After::Falls), // 106 Tsugaru Shamisen
    (0x61e8cdfa, 0.14, 0.02, After::Falls), // 48 String Ensemble 1
    (0x643f4945, -0.02, -0.01, After::Falls), // 19 Church Organ, 16'
    (0x64769ed9, 0.36, 0.09, After::Falls), // 71 Clarinet
    (0x6490f9cc, 0.08, 0.04, After::Rings), // Standard, 47 Low-Mid Tom
    (0x64ae1d37, -0.04, -0.01, After::Rings), // 118 Synth Drum
    (0x64c242e4, -0.05, -0.02, After::Rings), // Standard, 78 Mute Cuica
    (0x65108d2f, -0.01, -0.01, After::Rings), // Analog, 35 Acoustic Bass Drum
    (0x65f479e1, 0.08, 0.04, After::Rings), // Jazz, 36 Bass Drum 1
    (0x66c14397, -0.01, 0.01, After::Rings), // Room, 41 Low Floor Tom
    (0x66c6033b, 0.11, 0.02, After::Falls), // 25 12-string Guitar
    (0x676e4812, -0.82, -0.16, After::Rings), // 12 Boomwhackers
    (0x67d2076c, -0.13, -0.02, After::Falls), // 123 Horse Gallop
    (0x686a283e, 0.13, 0.04, After::Rings), // Standard, 50 High Tom
    (0x68821e81, 0.00, 0.00, After::Falls), // 18 Rock Organ
    (0x68ef9958, -0.24, -0.06, After::Rings), // Analog, 56 Cowbell
    (0x692f05f6, 0.08, 0.02, After::Rings), // 117 Power Tom
    (0x69b0f787, 0.77, 0.15, After::Falls), // 71 Bass Clarinet
    (0x6bb83245, 0.80, 0.09, After::Falls), // 123 Wolves
    (0x6cbbcce6, -0.11, -0.03, After::Falls), // 4 Detuned Electric Piano 1
    (0x6dadee0b, 0.04, 0.01, After::Rings), // Dance, 38 Acoustic Snare
    (0x6e5b8acb, 1.61, 0.10, After::Same), // 32 Acoustic Bass
    (0x6f9b93ee, 0.07, 0.02, After::Rings), // Orchestra, 35 Concert Bass Drum 2
    (0x710dc997, -0.01, -0.01, After::Rings), // Standard, 72 Long Whistle
    (0x720e99d4, 0.66, -0.09, After::Falls), // 124 Wind Chimes
    (0x72b4e07e, -0.02, -0.01, After::Rings), // Analog, 41 Low Floor Tom
    (0x73028471, 2.21, -0.04, After::Falls), // 37 Bridge Cable
    (0x74194bcb, -0.05, -0.01, After::Falls), // 0 Mellow Piano
    (0x74278bf1, -0.10, -0.02, After::Falls), // 2 Electric Grand Piano
    (0x747b78ef, -0.12, -0.05, After::Rings), // Analog, 44 Pedal Hi-Hat
    (0x74a58a99, 0.07, 0.04, After::Rings), // Standard, 45 Low Tom
    (0x74a9c1b6, -0.01, -0.01, After::Rings), // Standard, 28 Slap
    (0x7586936b, 0.00, -0.00, After::Falls), // 16 Drawbar Organ
    (0x78d3454b, 0.07, -0.01, After::Rings), // Standard, 58 Vibraslap
    (0x78d947c4, 0.05, 0.03, After::Rings), // Power, 43 High Floor Tom
    (0x79a2ccc0, -0.06, -0.03, After::Rings), // Electronic, 45 Low Tom
    (0x79b50352, -0.07, -0.02, After::Falls), // 4 Electric Piano 1
    (0x7a8157e1, 0.19, 0.05, After::Falls), // 41 Viola
    (0x7c13ff7c, 0.08, 0.04, After::Rings), // Room, 47 Low-Mid Tom
    (0x7ca0b3fd, 0.00, 0.00, After::Falls), // 92 Glass Harmonica
    (0x7ccef295, 0.38, 0.12, After::Falls), // 125 Jetplane
    (0x7d5ff7ee, -0.01, -0.00, After::Rings), // Dance, 37 Side Stick
    (0x7d714594, 1.14, 0.17, After::Falls), // 70 Bassoon
    (0x7d9993e9, -0.14, -0.02, After::Rings), // Electronic, 52 Reverse Cymbal
    (0x7e0b4837, 0.12, 0.03, After::Rings), // Power, 40 Electric Snare
    (0x7e198a3a, 0.12, 0.06, After::Falls), // 25 Resonator Guitar
    (0x8008a098, -0.04, -0.02, After::Rings), // Standard, 52 Chinese Cymbal
    (0x801d01b1, -0.04, -0.01, After::Falls), // 1 Bright Acoustic Piano
    (0x806d1644, -0.01, 0.01, After::Rings), // 14 Carillon
    (0x807860d2, 0.35, 0.08, After::Falls), // 69 English Horn
    (0x8155458a, -0.13, -0.02, After::Falls), // 125 Starship
    (0x8171f277, 0.18, 0.04, After::Rings), // Brush, 39 Brush Slap
    (0x81b122a3, 0.07, 0.03, After::Rings), // Jazz, 35 Acoustic Bass Drum
    (0x81ff9dbf, 0.04, 0.01, After::Rings), // Standard, 87 Open Surdo
    (0x828011c4, -0.03, 0.00, After::Rings), // Standard, 69 Cabasa
    (0x83ba9ab5, -0.01, -0.02, After::Falls), // 43 Contrabass
    (0x83cbb837, -0.00, -0.00, After::Rings), // Analog, 37 Side Stick
    (0x841d71a3, -0.10, -0.03, After::Rings), // 108 Kalimba
    (0x85abe95e, 0.09, 0.01, After::Rings), // Dance, 46 Open Hi-Hat
    (0x86441d91, 0.01, 0.01, After::Falls), // 54 Synth Voice
    (0x86ca6286, 0.97, 0.19, After::Falls), // 83 Lead 4 (chiff)
    (0x86df1b23, 1.80, 0.38, After::Falls), // 60 Alphorn
    (0x86f97ba6, 0.84, 0.24, After::Falls), // 85 Talking Lead
    (0x87124fd3, 0.78, 0.15, After::Falls), // 75 Pan Flute
    (0x87bb1ac2, 0.87, 0.16, After::Falls), // 67 Baritone Sax
    (0x881430f2, 0.04, 0.03, After::Falls), // 24 Ukulele
    (0x89d02d8a, 0.44, 0.11, After::Falls), // 68 Shawm
    (0x8e701198, -0.06, -0.01, After::Rings), // 9 Crotales
    (0x8f6ccaa8, -0.22, -0.04, After::Rings), // 120 String Slap
    (0x90797e88, 0.04, -0.00, After::Falls), // 42 Cello
    (0x907fce21, 0.05, 0.02, After::Rings), // Standard, 61 Low Bongo
    (0x90b09007, 1.39, 0.24, After::Falls), // 58 Euphonium
    (0x90d5952d, -0.08, -0.02, After::Rings), // 10 Music Box
    (0x91672d60, 1.15, 0.31, After::Falls), // 84 Lead 5a (wire lead)
    (0x91e5cd9f, 0.12, 0.01, After::Falls), // 125 Helicopter
    (0x91f66dc6, 0.00, -0.02, After::Falls), // 38 Synth Bass 1
    (0x9383c0f3, -0.00, 0.01, After::Rings), // Power, 36 Bass Drum 1
    (0x93a57d77, 1.95, -0.11, After::Falls), // 27 Electric Guitar (clean)
    (0x95530ace, 0.04, 0.03, After::Rings), // Power, 41 Low Floor Tom
    (0x957f521c, 0.03, 0.01, After::Falls), // 109 Bag pipe
    (0x96bf9de4, -0.02, -0.01, After::Falls), // 91 Pad 4a (itopia)
    (0x96c2f629, 0.13, 0.04, After::Falls), // 68 Crumhorn
    (0x97e43ef3, 0.19, 0.05, After::Rings), // Standard, 65 High Timbale
    (0x98351b0e, -0.10, -0.02, After::Rings), // 14 Tubular Bells
    (0x98953d0c, 0.07, 0.01, After::Rings), // Standard, 62 Mute Hi Conga
    (0x989839b2, -0.39, -0.15, After::Rings), // Brush, 38 Brush Tap
    (0x9983abb8, 0.20, 0.05, After::Rings), // 116 Taiko Drum
    (0x99e144d9, -0.14, -0.05, After::Rings), // Standard, 67 High Agogo
    (0x9b6702c6, -0.09, -0.03, After::Rings), // Standard, 68 Low Agogo
    (0x9bc5829d, 1.02, 0.21, After::Falls), // 61 Brass Section
    (0x9bf5ccde, -0.06, -0.01, After::Falls), // 0 Acoustic Grand Piano
    (0x9bf9ef55, 0.11, 0.05, After::Rings), // Standard, 36 Bass Drum 1
    (0x9c2ca097, 1.13, 0.18, After::Falls), // 60 Stopped Horn
    (0x9d12b01f, -0.18, -0.05, After::Rings), // Standard, 76 Hi Wood Block
    (0x9d6b63a8, 0.23, -0.15, After::Falls), // 15 Santoor
    (0x9dc8f9c6, 0.01, 0.00, After::Rings), // 126 Punch
    (0xa005d257, 0.97, 0.21, After::Rings), // 120 Guitar Fret Noise
    (0xa00f90d7, 0.03, 0.01, After::Rings), // Standard, 86 Mute Surdo
    (0xa05f1387, -0.02, -0.00, After::Rings), // 9 Glockenspiel
    (0xa25f9c97, -0.31, -0.08, After::Falls), // 126 Footsteps
    (0xa26c318e, 0.07, 0.04, After::Falls), // 99 FX 4 (atmosphere)
    (0xa5b712c5, -0.00, -0.00, After::Rings), // 127 Lasergun
    (0xa5ebff84, 1.29, 0.13, After::Falls), // 57 Bright Trombone
    (0xa86c83c3, -0.11, -0.04, After::Rings), // Standard, 81 Open Triangle
    (0xa889daf8, 0.19, 0.06, After::Rings), // Orchestra, 36 Concert Bass Drum 1
    (0xa90ed738, 1.96, -0.13, After::Falls), // 26 Pedal Steel
    (0xaaa291db, 0.67, 0.13, After::Falls), // 61 Braam
    (0xad315cc7, 1.01, 0.18, After::Falls), // 76 Blown Bottle
    (0xada087c0, -0.02, -0.03, After::Falls), // 55 Orchestra Hit
    (0xada78b51, -0.04, -0.01, After::Rings), // 125 Car Pass
    (0xae28e257, 0.35, 0.09, After::Falls), // 70 Foghorn
    (0xae669f41, 0.16, 0.06, After::Falls), // 24 Lute
    (0xaf11f54b, 0.78, 0.14, After::Falls), // 126 Screaming
    (0xaf40fd0c, 0.17, 0.06, After::Rings), // Electronic, 40 Electric Snare
    (0xafe7bbb2, -0.00, 0.01, After::Rings), // Standard, 43 High Floor Tom
    (0xb00ba49e, 0.43, 0.09, After::Falls), // 49 String Ensemble 2
    (0xb14908f3, 1.64, 0.40, After::Falls), // 123 Bird Tweet
    (0xb21e72b7, 1.60, 0.17, After::Falls), // 122 Rain
    (0xb289aaca, 0.51, 0.11, After::Rings), // Standard, 44 Pedal Hi-Hat
    (0xb2f21d58, 1.83, -0.15, After::Falls), // 32 Slapped Upright Bass
    (0xb37b0924, 0.24, 0.07, After::Falls), // 48 60s Strings
    (0xb3fcd7a6, 0.03, 0.02, After::Falls), // 24 Acoustic Guitar (nylon)
    (0xb4483e93, -0.02, -0.01, After::Falls), // 53 Voice Oohs
    (0xb48f72d5, -0.05, 0.01, After::Falls), // 45 Pizzicato Strings
    (0xb48f75ed, 1.10, 0.16, After::Falls), // 60 Hunting Horns
    (0xb5de4934, 0.02, 0.01, After::Falls), // 46 Concert Harp
    (0xb6167e3b, 0.03, 0.00, After::Falls), // 63 SynthBrass 2
    (0xb69b53b5, -0.18, -0.03, After::Rings), // 12 Stone Marimba
    (0xb7b22b2f, -0.32, -0.09, After::Rings), // Standard, 75 Claves
    (0xb7fc8073, -0.01, -0.00, After::Falls), // 20 Reed Organ
    (0xb8505f84, 0.06, 0.04, After::Rings), // Standard, 35 Acoustic Bass Drum
    (0xb982295f, 0.04, 0.04, After::Falls), // 105 Banjo
    (0xb9a8e0ae, -0.04, -0.02, After::Rings), // Electronic, 41 Low Floor Tom
    (0xb9cb6c0f, 0.14, -0.06, After::Falls), // 82 Lead 3 (calliope)
    (0xba437700, 0.13, 0.05, After::Rings), // Room, 50 High Tom
    (0xba4ec008, -0.01, -0.01, After::Rings), // Dance, 41 Low Floor Tom
    (0xbb718d1d, -0.08, -0.19, After::Falls), // 39 Rubber Bass
    (0xbc0dc0c0, 0.14, 0.02, After::Falls), // 25 Bouzouki
    (0xbc32a720, 1.60, 0.32, After::Falls), // 60 Warm French Horn
    (0xbc55f4d0, 0.22, 0.01, After::Falls), // 98 FX 3 (crystal)
    (0xbc935dd7, 0.02, 0.02, After::Rings), // Power, 35 Acoustic Bass Drum
    (0xbcbb164c, -0.05, -0.02, After::Rings), // Standard, 79 Open Cuica
    (0xbdc4df47, 0.00, -0.01, After::Rings), // Analog, 39 Hand Clap
    (0xbe718573, 0.35, 0.08, After::Falls), // 72 Piccolo
    (0xbe7f80f6, 1.99, -0.02, After::Falls), // 27 Between Two Pickups
    (0xbfc2c730, -0.08, -0.01, After::Rings), // Standard, 37 Side Stick
    (0xbfe5868a, 0.02, 0.01, After::Falls), // 62 SynthBrass 1
    (0xc0183692, 0.48, 0.10, After::Falls), // 22 Sho
    (0xc0197e46, -0.12, -0.03, After::Rings), // 113 Agogo
    (0xc085cc46, -0.17, -0.04, After::Rings), // 124 Door
    (0xc0eece01, -0.07, -0.02, After::Rings), // Standard, 64 Low Conga
    (0xc270c781, 0.00, 0.03, After::Falls), // 46 Glass Strings
    (0xc2be2e78, -0.01, -0.00, After::Rings), // Dance, 36 Bass Drum 1
    (0xc362dec9, 0.76, 0.22, After::Rings), // Electronic, 44 Pedal Hi-Hat
    (0xc3877ffd, 0.05, 0.02, After::Falls), // 97 FX 2 (soundtrack)
    (0xc4a20c28, 1.32, 0.08, After::Falls), // 122 Seashore
    (0xc4bd7274, -0.09, -0.03, After::Rings), // Standard, 80 Mute Triangle
    (0xc51e17d5, 1.94, -0.06, After::Falls), // 27 Surf Guitar
    (0xc6edf59f, 0.80, 0.24, After::Rings), // Dance, 44 Pedal Hi-Hat
    (0xc8f36f4f, 0.99, 0.16, After::Falls), // 123 Bird on the Keys
    (0xc9cbca44, 0.22, 0.06, After::Rings), // Dance, 42 Closed Hi Hat
    (0xca2f4575, 0.07, 0.04, After::Rings), // 118 Electric Percussion
    (0xca6d39a6, 0.10, 0.04, After::Rings), // Jazz, 40 Electric Snare
    (0xcac698ae, 0.31, 0.07, After::Falls), // 124 Creaking Hinge
    (0xcaf0fd4d, 0.57, 0.08, After::Falls), // 52 Overtone Monk
    (0xcd0bb523, 0.43, -0.09, After::Falls), // 74 Recorder
    (0xcd487927, -0.07, -0.03, After::Rings), // Standard, 70 Maracas
    (0xcec78d09, 0.73, 0.13, After::Falls), // 110 Fiddle
    (0xcf7f690b, 1.02, 0.18, After::Falls), // 58 Ship's Tuba
    (0xcf7f991a, -0.02, -0.02, After::Rings), // 100 FX 5 (brightness)
    (0xcfbf874c, -0.01, -0.01, After::Rings), // Analog, 62 Mute Hi Conga
    (0xd061feb4, -0.09, -0.27, After::Falls), // 29 Overdriven Guitar
    (0xd16a30c8, 0.02, 0.01, After::Rings), // Standard, 63 Open Hi Conga
    (0xd1d9ec90, 1.68, -0.04, After::Falls), // 28 Funk Guitar
    (0xd22b0e20, -0.01, -0.00, After::Falls), // 6 Harpsichord
    (0xd2b0050c, -0.08, -0.00, After::Rings), // Standard, 82 Shaker
    (0xd3422bd3, 1.74, 0.34, After::Falls), // 60 Horn Section
    (0xd34ffe67, 2.03, -0.02, After::Falls), // 34 Electric Bass (pick)
    (0xd4624b72, 0.08, 0.02, After::Rings), // Dance, 40 Electric Snare
    (0xd7056307, 0.18, 0.05, After::Rings), // Orchestra, 38 Concert Snare
    (0xd77822d2, 1.52, 0.24, After::Falls), // 56 Cornet
    (0xd7adcd09, 0.21, 0.03, After::Rings), // Standard, 83 Jingle Bell
    (0xd9269c6d, 1.48, 0.23, After::Falls), // 57 Trombone
    (0xd9af92be, 0.32, 0.09, After::Falls), // 40 Slow Violin
    (0xda42075b, -0.08, -0.04, After::Falls), // 38 Synth Bass 101
    (0xdb34c5d3, -0.00, 0.00, After::Falls), // 8 Toy Piano
    (0xdc80f23c, 0.04, 0.02, After::Falls), // 46 Orchestral Harp
    (0xdd8a96b8, 1.77, 0.36, After::Falls), // 60 French Horn
    (0xde65f212, -0.08, -0.03, After::Rings), // Analog, 46 Open Hi-Hat
    (0xde752626, 0.03, -0.07, After::Falls), // 107 Koto
    (0xdee7080b, -0.00, -0.20, After::Falls), // 30 Distortion Guitar
    (0xdef1b7d7, 0.12, 0.03, After::Rings), // Standard, 40 Electric Snare
    (0xdef5b6ed, 0.64, 0.02, After::Falls), // 85 Mumbling Voice
    (0xdf0b29b9, 2.01, -0.01, After::Falls), // 34 Gritty Picked Bass
    (0xdf6c6e72, -0.06, -0.00, After::Rings), // 112 Gong Ageng
    (0xe08939fa, 0.20, 0.07, After::Rings), // 124 Scratch
    (0xe0a34258, 0.13, 0.04, After::Rings), // Electronic, 38 Acoustic Snare
    (0xe103870c, 0.00, 0.00, After::Falls), // 11 Bowed Vibraphone
    (0xe20dda64, 0.78, 0.15, After::Falls), // 65 Alto Sax
    (0xe2aaf620, -0.04, -0.01, After::Falls), // 3 Honky-tonk Piano
    (0xe384cc8e, 0.10, 0.04, After::Rings), // Standard, 48 Hi-Mid Tom
    (0xe5095e3f, 0.25, -0.02, After::Falls), // 106 Shamisen
    (0xe629c33a, -0.03, -0.02, After::Falls), // 91 Pad 4 (choir)
    (0xe6a14e5a, 0.64, 0.14, After::Falls), // 111 Shanai
    (0xe6f05085, -0.01, -0.01, After::Rings), // Dance, 48 Hi-Mid Tom
    (0xe8d77dcb, -0.06, -0.03, After::Rings), // Orchestra, 57 Concert Cymbal 2
    (0xe8df4297, 1.89, -0.03, After::Falls), // 104 Sitar
    (0xe93d9deb, 0.01, 0.00, After::Falls), // 124 Telephone 2
    (0xe95f65c9, 1.53, 0.08, After::Falls), // 104 Sitar with Taraf
    (0xeac7dfe4, 0.89, 0.18, After::Falls), // 79 Ocarina
    (0xeafff604, -0.04, -0.01, After::Rings), // 118 808 Tom
    (0xeb7ffc01, 0.65, 0.15, After::Rings), // Standard, 84 Belltree
    (0xebb038ab, 0.01, 0.00, After::Falls), // 39 Synth Bass 2
    (0xec1ab15d, -0.02, -0.00, After::Rings), // 114 Tongue Drum
    (0xecdfe919, 0.02, 0.00, After::Falls), // 103 FX 8 (sci-fi)
    (0xed1c0a9d, 2.11, 0.02, After::Falls), // 36 Growling Slap Bass
    (0xed84bb60, 2.03, -0.05, After::Falls), // 26 Electric Guitar (jazz)
    (0xeda69664, 0.50, 0.11, After::Falls), // 77 Shakuhachi
    (0xeeff277b, -0.03, 0.00, After::Rings), // 14 Church Bell
    (0xefe13fa0, -0.01, 0.00, After::Rings), // Standard, 56 Cowbell
    (0xf0519bb1, 0.09, 0.02, After::Falls), // 125 Siren
    (0xf099a611, 0.10, 0.04, After::Rings), // 114 Handpan
    (0xf1510674, -0.01, -0.01, After::Rings), // Analog, 70 Maracas
    (0xf33bb7c5, -0.02, -0.00, After::Rings), // 112 Singing Bowl
    (0xf4f0494d, 0.10, 0.05, After::Rings), // Room, 36 Bass Drum 1
    (0xf661eac6, 0.07, 0.03, After::Falls), // 105 Oud
    (0xf7552378, 0.15, 0.06, After::Rings), // Power, 48 Hi-Mid Tom
    (0xf7e75540, -0.01, 0.00, After::Rings), // Standard, 33 Metronome Click
    (0xf902b9ec, -0.01, 0.01, After::Rings), // Standard, 51 Ride Cymbal 1
    (0xf91332a1, 0.11, 0.05, After::Rings), // Power, 38 Acoustic Snare
    (0xf935b692, -0.05, -0.01, After::Falls), // 112 Gender
    (0xf972523a, -0.16, -0.10, After::Rings), // 114 Steel Drums
    (0xfa0baf72, 0.00, 0.00, After::Rings), // Analog, 45 Low Tom
    (0xfa21265e, 0.30, 0.06, After::Rings), // 47 Timpani
    (0xfae51a93, -0.06, -0.01, After::Falls), // 126 Heart Beat
    (0xfb046ae4, 0.65, 0.05, After::Rings), // 123 Dog
    (0xfb4bb247, -0.12, -0.02, After::Rings), // 98 Bell of Ice
    (0xfb5a4d0a, 0.15, 0.03, After::Rings), // Standard, 42 Closed Hi Hat
    (0xfb7ecb45, 2.06, 0.45, After::Falls), // 60 Conch
    (0xfbd00ea1, -0.11, -0.03, After::Falls), // 4 60s Electric Piano
    (0xfbe9adf1, 0.90, 0.15, After::Falls), // 64 Soprano Sax
    (0xfc1001b8, 0.14, 0.03, After::Rings), // Electronic, 42 Closed Hi Hat
    (0xfcc2311a, -0.01, -0.01, After::Rings), // Standard, 27 High Q
    (0xfd07fd7e, -0.24, -0.13, After::Falls), // Orchestra, 88 Applause
    (0xfe25ed5d, 1.54, -0.09, After::Falls), // 28 Electric Guitar (muted)
    (0xfe979d16, -0.02, -0.01, After::Rings), // Electronic, 35 Acoustic Bass Drum
    (0xff90f5f6, -0.30, -0.09, After::Rings), // 12 Log Drum
    (0xffd38947, 0.07, 0.02, After::Rings), // Brush, 40 Brush Swirl
];
