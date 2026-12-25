//! What a comparison with a Roland SC-55 changed.
//!
//! The families say how a sound is made; the numbers here were found by a search that
//! turned their settings until notes over the instrument's range came nearest to the same
//! notes of that module, and were kept where other notes, which the search had not heard,
//! came nearer as well. Settings that move the pitch were left alone, and so were those that
//! say what a harder stroke does: the module plays one recording however hard a key is
//! struck, and ours is to get brighter. Nothing of the module's sound is in here, only how
//! far to turn ours.

use serde_json::{json, Value};

/// A node, its setting, the value.
type Settings = &'static [(&'static str, &'static str, f64)];

/// By program: the dB that make up for what the settings change of its loudness, and the
/// settings. Both are for the program alone: its variations have settings of their own.
#[rustfmt::skip]
#[allow(clippy::approx_constant)]
const PROGRAMS: &[(u64, f64, Settings)] = &[
    // Electric Grand Piano
    (2, 0.8, &[("String", "hardness", 0.4131), ("String", "decay", 20.94), ("String", "noise", 0.1203), ("String", "mute", 0.0), ("String", "damping", 0.6621), ("Swell", "delay", 0.0), ("String", "pickup", 0.293), ("Knock", "noise_color", 8605.0), ("Swell", "attack", 0.0), ("Swell", "attackCurve", -8.206), ("String", "position", 0.1902), ("Knock", "gain", 0.3291), ("String", "stiffness", 0.6476), ("String", "buzz", 0.2615)]),
    // Electric Piano 1
    (4, -0.3, &[("Tines", "mod_shift", 0.07682), ("Tines", "mod_depth", 0.4453), ("Tines", "op4_key_above", -55.6), ("Tines", "op4_key_below", 39.71), ("Tines", "op3_key_below", -17.53), ("Tines", "op2_key_below", -6.037), ("Tines", "op3_key_above", 99.0), ("Tines", "op1_key_below", 73.67), ("Tines", "eg_time", 0.8898), ("Tines", "op4_key_rate", 2.904), ("Tines", "op1_key_above", -61.96), ("Tines", "op3_key_rate", 4.101), ("Tines", "op2_key_rate", 0.9842)]),
    // Harpsichord
    (6, -0.5, &[("String", "mute", 0.0), ("String", "hardness", 1.0), ("String", "noise", 0.7708), ("String", "buzz", 0.0), ("String", "decay", 10.36), ("String", "pickup", 0.0), ("String", "damping", 0.1679), ("String", "position", 0.3858), ("String", "stiffness", 0.0), ("String", "coupling", 0.1017), ("String", "body_size", 0.3481), ("String", "knock", 0.0009908), ("String", "release", 0.6736), ("String", "release_noise", 0.1125)]),
    // Clavi
    (7, -1.9, &[("String", "mute", 0.005542), ("String", "pickup", 0.3886), ("String", "decay", 9.704), ("String", "hardness", 0.1004), ("String", "damping", 0.09776), ("String", "buzz", 0.0), ("String", "position", 0.02), ("String", "release_noise", 0.02679), ("String", "knock", 0.01897), ("String", "stiffness", 0.1816), ("String", "body_size", 0.7655), ("String", "noise", 0.3214), ("String", "decay_key", 0.1461), ("String", "coupling", 0.1377)]),
    // Celesta
    (8, -2.3, &[("Thump", "noise_color", 1935.0), ("Thump", "noise_decay", 0.3912), ("Thump", "gain", 0.1857), ("Thump", "hold", 0.03746), ("Bar", "decay", 0.3485), ("Bar", "release", 1.69), ("Bar", "damping", 0.7439), ("Thump", "noise_res", 0.01622), ("Bar", "brightness", 0.6011), ("Thump", "keytrack", 0.5539), ("Bar", "gain", 0.6089), ("Bar", "beat", 0.0), ("Thump", "noise_tail", 0.01074), ("Bar", "noise", 0.09545)]),
    // Glockenspiel
    (9, -5.4, &[("Bar", "brightness", 0.6061), ("Bar", "beat", 0.0), ("Bar", "hardness", 0.4304), ("Thump", "gain", 0.1717), ("Bar", "decay", 0.4771), ("Thump", "noise_color", 4709.0), ("Bar", "gain", 0.6824), ("Thump", "keytrack", 0.804), ("Thump", "hold", 0.0), ("Bar", "damping", 0.02711), ("Thump", "drive", 0.1727), ("Thump", "noise_decay", 3.684), ("Thump", "width", 0.5983), ("Bar", "strike", 1.0)]),
    // Music Box
    (10, -1.3, &[("Thump", "noise_color", 7802.0), ("Thump", "noise_decay", 1.387), ("Bar", "decay", 0.7558), ("Bar", "gain", 0.6502), ("Thump", "keytrack", 0.2808), ("Bar", "release", 2.471), ("Thump", "noise_res", 0.1937), ("Bar", "strike", 0.7084), ("Thump", "gain", 0.0373), ("Thump", "noise_tail", 0.0), ("Bar", "brightness", 0.5152), ("Thump", "hold", 0.02663), ("Thump", "density", 1.0), ("Bar", "beat", 0.0)]),
    // Vibraphone
    (11, -2.8, &[("Thump", "noise_color", 3273.0), ("Thump", "noise_decay", 0.07824), ("Bar", "decay", 2.35), ("Bar", "hardness", 0.5545), ("Thump", "hold", 0.0), ("Bar", "damping", 0.4554), ("Bar", "brightness", 0.5039), ("Thump", "gain", 0.1714), ("Thump", "keytrack", 0.2375), ("Bar", "beat", 0.0), ("Thump", "noise_tail", 0.4689), ("Bar", "release", 0.6866), ("Thump", "density", 1.0), ("Thump", "variation", 0.4523)]),
    // Marimba
    (12, -3.7, &[("Thump", "noise_color", 6104.0), ("Bar", "hardness", 0.7726), ("Thump", "gain", 0.6076), ("Bar", "brightness", 0.4886), ("Thump", "keytrack", 0.1142), ("Bar", "decay", 1.57), ("Thump", "noise_decay", 0.08663), ("Thump", "hold", 0.0), ("Bar", "noise", 0.4105), ("Thump", "density", 0.8113), ("Bar", "gain", 0.7747), ("Thump", "noise_res", 0.03806), ("Bar", "strike", 0.8765), ("Bar", "beat", 0.0)]),
    // Xylophone
    (13, -3.3, &[("Thump", "gain", 0.7222), ("Thump", "noise_decay", 0.07094), ("Thump", "noise_color", 4887.0), ("Bar", "gain", 0.7451), ("Thump", "hold", 0.007686), ("Bar", "decay", 1.213), ("Bar", "brightness", 0.6967), ("Bar", "strike", 1.0), ("Thump", "density", 0.94), ("Thump", "keytrack", 0.5655), ("Thump", "noise_tail", 0.1508), ("Bar", "damping", 0.6291), ("Bar", "hardness", 0.5826), ("Thump", "width", 0.704)]),
    // Dulcimer
    (15, -1.2, &[("Swell", "delay", 0.0), ("Swell", "attack", 0.0), ("String", "position", 0.1749), ("String", "buzz", 0.0), ("String", "pickup", 0.0013), ("String", "hardness", 0.443), ("String", "mute", 0.0), ("String", "noise", 0.2972), ("Swell", "attackCurve", 3.86), ("String", "knock", 0.1029), ("String", "decay", 14.45), ("String", "release", 4.626), ("String", "body_size", 1.164), ("String", "damping", 0.5889)]),
    // Drawbar Organ
    (16, 3.5, &[("Wheels", "drawbar_1", 3.626), ("Tone", "cutoff", 796.6), ("Wheels", "click", 0.8106), ("Wheels", "release", 0.005859), ("Wheels", "drawbar_2", 5.496), ("Wheels", "attack", 0.001), ("Tone", "resonance", 0.1924), ("Tone", "drive", 0.1583), ("Wheels", "gain", 0.7148), ("Tone", "gain", 0.4936), ("Wheels", "drawbar_2_2_3", 0.0), ("Wheels", "drawbar_1_3_5", 0.0), ("Wheels", "drawbar_5_1_3", 0.0), ("Wheels", "drawbar_16", 7.123)]),
    // Percussive Organ
    (17, 3.1, &[("Tone", "cutoff", 4958.0), ("Wheels", "click", 1.0), ("Wheels", "release", 0.005369), ("Wheels", "gain", 0.3876), ("Tone", "gain", 0.8208), ("Wheels", "drawbar_2", 5.104), ("Wheels", "attack", 0.001017), ("Wheels", "drawbar_2_2_3", 0.3536), ("Wheels", "drawbar_1_1_3", 0.0), ("Tone", "drive", 0.3073), ("Wheels", "drawbar_4", 7.836), ("Tone", "resonance", 0.1696), ("Wheels", "drawbar_5_1_3", 7.154), ("Wheels", "drawbar_1_3_5", 0.1223)]),
    // Rock Organ
    (18, -10.3, &[("Tone", "cutoff", 18690.0), ("Wheels", "gain", 0.9), ("Tone", "gain", 2.0), ("Tone", "drive", 0.6396), ("Tone", "resonance", 0.4224), ("Wheels", "release", 0.004528), ("Wheels", "click", 0.9477), ("Wheels", "drawbar_1", 1.471), ("Wheels", "drawbar_1_1_3", 0.5273), ("Wheels", "attack", 0.001), ("Wheels", "drawbar_5_1_3", 7.05), ("Wheels", "drawbar_2_2_3", 7.414), ("Wheels", "drawbar_2", 7.733), ("Wheels", "damping", 1.023)]),
    // Reed Organ
    (20, -0.5, &[("Reed", "tilt", 2.178), ("Reed", "release", 0.2428), ("Reed", "comb_phase", 0.708), ("Second", "tilt", 9.624), ("Reed", "attack", 0.08957), ("Second", "attack", 0.07461), ("Reed", "comb_spacing", 15.89), ("Reed", "bloom", -0.3829), ("Second", "release", 0.03723), ("Reed", "gain", 0.5043), ("Reed", "partials", 14.53), ("Second", "gain", 0.4402), ("Reed", "comb_depth", 0.8561), ("Second", "bloom", -0.3336)]),
    // Accordion
    (21, 0.4, &[("Reed", "partials", 52.58), ("Second", "partials", 31.06), ("Second", "attack", 0.003784), ("Reed", "attack", 0.219), ("Reed", "release", 0.008296), ("Second", "tilt", 6.868), ("Second", "bloom", 0.9539), ("Reed", "bloom", 0.4053), ("Second", "release", 0.01501), ("Reed", "tilt", 5.262), ("Reed", "comb_spacing", 6.671), ("Second", "odd_even", -0.5968), ("Second", "comb_phase", 0.3741), ("Second", "decay", 2.755)]),
    // Harmonica
    (22, 4.6, &[("Reed", "attack", 0.0306), ("Reed", "noise", 0.07619), ("Reed", "release", 0.02549), ("Reed", "pressure", 0.547), ("Reed", "brightness", 0.8232), ("Reed", "size", 0.5969), ("Reed", "bite", 0.3514), ("Reed", "position", 0.9216)]),
    // Tango Accordion
    (23, 3.2, &[("Reed", "release", 0.005769), ("Reed", "attack", 0.03215), ("Second", "release", 0.003548), ("Second", "attack", 0.01487), ("Second", "partials", 40.2), ("Reed", "bloom", 0.6822), ("Second", "tilt", 6.21), ("Second", "bloom", 0.5353), ("Reed", "tilt", 0.5394), ("Second", "damping", 0.0), ("Reed", "partials", 17.8), ("Reed", "damping", 0.2756), ("Second", "sustain", 0.4446), ("Reed", "sustain", 0.2959)]),
    // Acoustic Guitar (nylon)
    (24, -2.0, &[("String", "buzz", 0.0), ("String", "hardness", 0.9582), ("String", "pickup", 0.0), ("String", "noise", 0.25), ("String", "decay", 29.71), ("String", "mute", 0.0), ("String", "position", 0.188), ("String", "damping", 0.5121), ("String", "release", 0.05787), ("String", "release_noise", 0.2341), ("String", "body_size", 0.5545), ("String", "stiffness", 0.06711), ("String", "decay_key", 0.1765), ("String", "coupling", 0.1077)]),
    // Acoustic Guitar (steel)
    (25, 0.0, &[("String", "mute", 0.0), ("String", "position", 0.4028), ("String", "noise", 0.9298), ("String", "pickup", 0.0), ("String", "decay", 20.44), ("String", "damping", 0.2303), ("String", "hardness", 0.8803), ("String", "release", 0.02), ("String", "coupling", 0.4981), ("String", "body_size", 0.7927), ("String", "knock", 0.3458), ("String", "release_noise", 0.04923), ("String", "buzz", 0.0), ("String", "stiffness", 0.0)]),
    // Electric Guitar (jazz)
    (26, -0.8, &[("String", "pickup", 0.224), ("Tone", "cutoff", 529.4), ("String", "buzz", 0.0), ("String", "hardness", 0.3089), ("String", "position", 0.2114), ("Tone", "resonance", 0.1691), ("String", "noise", 0.1278), ("String", "knock", 0.1582), ("String", "release", 0.02), ("String", "mute", 0.1294), ("Tone", "drive", 0.705), ("String", "decay", 6.865), ("Tone", "gain", 1.039), ("String", "gain", 0.8415)]),
    // Electric Guitar (clean)
    (27, -4.9, &[("Tone", "cutoff", 20480.0), ("String", "position", 0.02), ("String", "hardness", 0.4725), ("String", "noise", 0.9876), ("String", "mute", 0.0), ("String", "buzz", 0.0), ("Tone", "resonance", 0.4755), ("String", "decay", 2.095), ("String", "damping", 0.0), ("Tone", "gain", 1.316), ("Tone", "drive", 1.0), ("String", "gain", 0.9822), ("String", "release", 0.02), ("Tone", "key_track", 0.8921)]),
    // Electric Guitar (muted)
    (28, 3.4, &[("Tone", "cutoff", 3446.0), ("String", "mute", 0.1521), ("String", "buzz", 0.0), ("String", "decay", 14.27), ("String", "noise", 0.7808), ("String", "release_noise", 0.0), ("String", "pickup", 0.008786), ("Tone", "gain", 1.061), ("Tone", "resonance", 0.7369), ("String", "damping", 0.5712), ("String", "gain", 0.6118), ("String", "position", 0.1009), ("String", "knock", 0.0), ("String", "hardness", 0.2779)]),
    // Overdriven Guitar
    (29, -0.8, &[("String", "buzz", 0.0), ("String", "mute", 0.04449), ("String", "position", 0.0452), ("String", "pickup", 0.1926), ("String", "hardness", 0.2747), ("String", "release", 0.02062), ("String", "stiffness", 0.568), ("Tone", "resonance", 0.8588), ("String", "knock", 0.07516), ("Tone", "cutoff", 20480.0), ("String", "decay", 15.14), ("String", "damping", 0.2743), ("Tone", "gain", 1.103), ("Tone", "drive", 0.8366)]),
    // Distortion Guitar
    (30, -1.0, &[("String", "mute", 0.001463), ("String", "knock", 0.5219), ("String", "release", 0.02), ("String", "position", 0.04689), ("Tone", "gain", 1.32), ("String", "buzz", 0.0), ("Tone", "cutoff", 6475.0), ("String", "gain", 0.7578), ("String", "decay", 43.64), ("Tone", "resonance", 0.3593), ("String", "hardness", 0.5315), ("String", "release_noise", 0.1101), ("String", "pickup", 0.09963), ("String", "stiffness", 0.3929)]),
    // Guitar harmonics
    (31, -4.0, &[("String", "stiffness", 0.0), ("String", "pickup", 0.03777), ("String", "buzz", 0.1302), ("String", "position", 0.0587), ("Tone", "cutoff", 5596.0), ("String", "hardness", 0.3474), ("String", "release_noise", 0.0), ("String", "knock", 0.8422), ("String", "release", 0.02), ("Tone", "drive", 0.7148), ("String", "mute", 0.0), ("String", "coupling", 0.05887), ("String", "noise", 0.0), ("Tone", "gain", 1.833)]),
    // Acoustic Bass
    (32, -2.3, &[("String", "decay", 4.387), ("Tone", "cutoff", 173.1), ("String", "hardness", 0.7839), ("String", "buzz", 0.0), ("String", "position", 0.376), ("String", "pickup", 0.0), ("String", "mute", 0.05069), ("String", "release_noise", 0.04768), ("Tone", "resonance", 0.1398), ("Tone", "drive", 0.5116), ("String", "body_size", 1.515), ("String", "release", 0.02473), ("Tone", "key_track", 0.5212), ("String", "noise", 0.377)]),
    // Electric Bass (finger)
    (33, 1.2, &[("Tone", "cutoff", 1765.0), ("String", "hardness", 0.6947), ("String", "buzz", 0.0), ("Tone", "key_track", 0.1027), ("String", "release", 0.04857), ("String", "decay", 5.413), ("String", "pickup", 0.003925), ("String", "coupling", 0.1785), ("String", "mute", 0.1261), ("Tone", "resonance", 0.08549), ("String", "noise", 0.4892), ("String", "release_noise", 0.0), ("String", "position", 0.3463), ("String", "decay_key", 0.6821)]),
    // Electric Bass (pick)
    (34, -0.8, &[("Tone", "cutoff", 1044.0), ("String", "mute", 0.0), ("String", "pickup", 0.1064), ("String", "position", 0.4487), ("String", "release", 0.02), ("String", "hardness", 1.0), ("String", "buzz", 0.0), ("Tone", "key_track", 1.0), ("String", "decay", 47.64), ("String", "knock", 0.0), ("String", "release_noise", 0.1053), ("String", "damping", 0.09924), ("String", "body", 0.0), ("String", "noise", 0.2593)]),
    // Fretless Bass
    (35, 0.9, &[("Tone", "cutoff", 121.4), ("String", "pickup", 0.2787), ("Tone", "key_track", 1.0), ("String", "mute", 0.0), ("String", "decay", 60.0), ("String", "release", 0.06054), ("String", "clearance", 0.3353), ("String", "stiffness", 0.06751), ("String", "knock", 0.04299), ("String", "coupling", 0.3023), ("String", "noise", 0.6868), ("Tone", "resonance", 0.1148), ("String", "release_noise", 0.0), ("String", "damping", 0.6999)]),
    // Slap Bass 1
    (36, -0.2, &[("Tone", "cutoff", 2291.0), ("String", "mute", 0.04049), ("Treble", "drive", 0.0), ("String", "pickup", 0.4461), ("String", "decay", 6.288), ("String", "release_noise", 0.0), ("String", "damping", 0.3355), ("String", "noise", 1.0), ("Tone", "key_track", 0.0), ("Tone", "resonance", 0.01632), ("Treble", "cutoff", 2319.0), ("String", "stiffness", 0.09051), ("String", "release", 0.02), ("Treble", "gain", 1.318)]),
    // Synth Bass 2
    (39, -0.2, &[("Amp", "delay", 0.0), ("Tone", "cutoff", 1240.0), ("Depth", "a_amount", 0.2853), ("Depth", "b_amount", 0.7769), ("Depth", "offset", -0.1583), ("Sweep", "hold", 0.05248), ("Sweep", "decay", 1.049), ("Tone", "key_track", 0.4707), ("Sweep", "delay", 0.0), ("Sweep", "attack", 0.0), ("Amp", "attack", 0.0), ("Sweep", "decayCurve", -10.0), ("Sweep", "sustain", 0.1154), ("Amp", "attackCurve", 10.0)]),
    // Violin
    (40, 2.7, &[("Bow", "attack", 0.03039), ("Bow", "size", 0.9382), ("Lean", "attack", 0.0), ("Bow", "brightness", 0.407), ("Bow", "bite", 0.9634), ("Bow", "pressure", 0.2851), ("Bow", "noise", 0.1196), ("Hand", "fade", 1.545), ("Bow", "position", 0.9339), ("Lean", "delay", 0.0), ("Lean", "attackCurve", 2.321), ("Bow", "release", 0.7774), ("Hand", "rate", 3.47), ("Lean", "sustain", 0.8438)]),
    // Viola
    (41, -6.9, &[("Bow", "attack", 0.09497), ("Bow", "pressure", 0.7981), ("Bow", "size", 0.8449), ("Bow", "body", 0.0), ("Lean", "attack", 1.237), ("Hand", "fade", 1.861), ("Lean", "release", 4.33), ("Bow", "position", 0.7314), ("Bow", "bite", 0.816), ("Bow", "brightness", 0.1693), ("Lean", "attackCurve", 4.624), ("Bow", "noise", 0.1279), ("Hand", "depth", 0.3715), ("Hand", "delay", 0.6515)]),
    // Cello
    (42, -6.4, &[("Bow", "attack", 0.05157), ("Bow", "noise", 0.1164), ("Lean", "attack", 1.266), ("Lean", "delay", 0.0), ("Bow", "size", 2.085), ("Bow", "bite", 0.6184), ("Hand", "fade", 1.356), ("Bow", "brightness", 0.2031), ("Bow", "pressure", 0.7385), ("Lean", "attackCurve", 5.124), ("Bow", "position", 0.7154), ("Bow", "release", 0.3266), ("Lean", "sustain", 0.9789), ("Hand", "rate", 2.279)]),
    // Contrabass
    (43, -6.5, &[("Bow", "attack", 0.03008), ("Bow", "noise", 0.07174), ("Bow", "bite", 0.3399), ("Lean", "attack", 0.309), ("Bow", "body", 0.02585), ("Bow", "brightness", 0.1303), ("Bow", "pressure", 0.8358), ("Lean", "delay", 5.0), ("Bow", "size", 5.622), ("Bow", "position", 0.4839), ("Bow", "release", 0.5185), ("Lean", "release", 2.19), ("Lean", "attackCurve", -8.918), ("Lean", "sustain", 0.6894)]),
    // Tremolo Strings
    (44, -1.0, &[("Amp", "delay", 0.0), ("Amp", "attack", 0.0), ("Bodies", "cutoff", 574.3), ("Amp", "attackCurve", 1.511), ("Hair", "gain", 0.1251), ("Amp", "release", 1.546), ("Strokes", "delay", 0.2993), ("Strokes", "fade", 1.348), ("Amp", "sustain", 0.9306), ("Players", "sub", 0.01426), ("Strokes", "bias", -0.02416), ("Bodies", "key_track", 0.4537), ("Strokes", "rate", 2.622), ("Amp", "releaseCurve", -10.0)]),
    // Pizzicato Strings
    (45, 0.8, &[("String", "hardness", 0.7858), ("String", "spread", 0.0), ("String", "noise", 0.2266), ("String", "position", 0.361), ("String", "buzz", 0.01593), ("String", "decay", 12.53), ("String", "pickup", 0.0), ("String", "mute", 0.3396), ("String", "release_noise", 0.01293), ("String", "release", 2.366), ("String", "knock", 0.1499), ("String", "body_size", 0.716), ("String", "coupling", 0.6636)]),
    // Timpani
    (47, -0.7, &[("Skin", "noise_decay", 1.129), ("Skin", "gain", 1.145), ("Skin", "noise_color", 569.8), ("Drum", "beat", 0.0), ("Drum", "decay", 6.439), ("Skin", "density", 0.9906), ("Drum", "damping", 0.2932), ("Drum", "brightness", 0.3044), ("Skin", "noise_tail", 0.2244), ("Drum", "gain", 0.3385), ("Drum", "release", 2.786), ("Drum", "strike", 0.8727), ("Drum", "hardness", 0.5926), ("Skin", "variation", 0.1763)]),
    // SynthStrings 1
    (50, 0.5, &[("Amp", "delay", 0.0), ("Filter", "cutoff", 390.5), ("Amp", "release", 1.632), ("Amp", "attack", 0.9574), ("Amp", "releaseCurve", -10.0), ("Amp", "attackCurve", -10.0), ("Osc", "sub", 0.0), ("Amp", "sustain", 0.8756), ("Filter", "key_track", 0.655), ("Filter", "resonance", 0.005007), ("Amp", "hold", 0.4907), ("Amp", "decay", 3.049), ("Width", "gain", 1.787), ("Osc", "pulse", 0.1996)]),
    // SynthStrings 2
    (51, 0.6, &[("Amp", "delay", 0.0), ("Filter", "cutoff", 597.2), ("Amp", "attackCurve", -9.409), ("Amp", "releaseCurve", -10.0), ("Amp", "attack", 0.4853), ("Amp", "release", 2.013), ("Width", "gain", 0.6012), ("Osc", "sub", 0.0), ("Osc", "pulse_width", 0.7318), ("Amp", "sustain", 0.7991), ("Filter", "resonance", 0.0), ("Filter", "key_track", 0.328), ("Width", "frequency", 0.4662), ("Width", "delay", 1.466)]),
    // Choir Aahs
    (52, 0.0, &[("Amp", "delay", 0.0), ("Amp", "attackCurve", -7.72), ("Amp", "release", 0.5014), ("Amp", "attack", 0.4528), ("Throat", "vowel", 2.222), ("Amp", "releaseCurve", -10.0), ("Throat", "shift", -1.61), ("Throat", "breath", 0.05264), ("Singers", "sub", 0.0), ("Throat", "voice", 0.4598), ("Amp", "sustain", 0.6563), ("Throat", "mix", 0.8638), ("Throat", "variation", 1.0), ("Throat", "resonance", 0.2895)]),
    // Voice Oohs
    (53, 5.4, &[("Amp", "delay", 0.0), ("Amp", "attackCurve", 5.98), ("Amp", "attack", 0.01319), ("Throat", "mix", 0.5954), ("Throat", "vowel", 3.324), ("Throat", "shift", -12.0), ("Amp", "sustain", 0.4241), ("Singers", "pulse_width", 0.7228), ("Amp", "hold", 0.0), ("Singers", "blend", 0.5018), ("Singers", "sub", 0.09608), ("Amp", "release", 0.7256), ("Singers", "pulse", 0.7917), ("Throat", "variation", 0.7491)]),
    // Synth Voice
    (54, 0.7, &[("Amp", "delay", 0.0), ("Amp", "attackCurve", -3.515), ("Amp", "attack", 0.04346), ("Throat", "mix", 0.8447), ("Throat", "vowel", 1.009), ("Amp", "release", 1.615), ("Throat", "shift", -5.567), ("Amp", "sustain", 0.4944), ("Throat", "breath", 0.01122), ("Cords", "sub", 0.0), ("Cords", "triangle", 0.4475), ("Amp", "releaseCurve", -10.0), ("Amp", "hold", 0.0), ("Cords", "saw", 0.8443)]),
    // Trumpet
    (56, 6.0, &[("Blow", "attack", 0.0171), ("Blow", "release", 0.02), ("Blow", "pressure", 0.346), ("Blow", "bite", 0.4116), ("Blow", "size", 0.932), ("Blow", "noise", 0.08758), ("Blow", "brightness", 0.02148), ("Blow", "gain", 0.234), ("Blow", "position", 0.9334)]),
    // Trombone
    (57, 0.4, &[("Blow", "pressure", 0.4206), ("Blow", "attack", 0.04946), ("Blow", "noise", 0.1724), ("Blow", "size", 1.258), ("Blow", "position", 1.0), ("Blow", "brightness", 0.06189), ("Blow", "release", 0.1378), ("Blow", "gain", 0.4194), ("Blow", "body", 0.9471), ("Blow", "bite", 0.1247)]),
    // Tuba
    (58, 7.0, &[("Blow", "noise", 0.1782), ("Blow", "attack", 0.1345), ("Blow", "bite", 0.4505), ("Blow", "position", 0.6681), ("Blow", "brightness", 0.0), ("Blow", "release", 0.245), ("Blow", "size", 4.025), ("Blow", "pressure", 0.0), ("Blow", "body", 1.0), ("Blow", "gain", 0.3799)]),
    // Muted Trumpet
    (59, -2.6, &[("Tone", "cutoff", 11360.0), ("Blow", "noise", 0.0431), ("Blow", "attack", 0.06402), ("Blow", "pressure", 0.4542), ("Blow", "brightness", 1.0), ("Blow", "size", 3.529), ("Blow", "position", 0.992), ("Tone", "key_track", 0.2202), ("Blow", "release", 0.04526), ("Tone", "resonance", 0.1144), ("Blow", "body", 0.0), ("Tone", "drive", 0.02748), ("Tone", "gain", 1.263), ("Blow", "gain", 0.4838)]),
    // French Horn
    (60, 0.4, &[("Amp", "delay", 0.0), ("Blow", "attack", 0.04133), ("Amp", "attack", 0.0), ("Amp", "attackCurve", 6.851), ("Blow", "pressure", 0.182), ("Blow", "size", 5.484), ("Blow", "noise", 0.05071), ("Amp", "sustain", 0.8736), ("Blow", "bite", 0.04275), ("Blow", "release", 0.3065), ("Amp", "releaseCurve", -8.843), ("Amp", "release", 3.934), ("Blow", "brightness", 0.6879), ("Blow", "position", 0.8695)]),
    // Brass Section
    (61, 1.2, &[("Amp", "delay", 0.0), ("Open", "delay", 0.0), ("Amp", "attack", 0.3033), ("Open", "attack", 0.0), ("Tone", "cutoff", 94.77), ("Amp", "release", 0.0), ("Amp", "releaseCurve", -9.572), ("Open", "attackCurve", -6.822), ("Tone", "resonance", 0.05421), ("Tone", "key_track", 0.2017), ("Amp", "attackCurve", -10.0), ("Osc", "sub", 0.03195), ("Open", "releaseCurve", -3.873), ("Open", "sustain", 0.9383)]),
    // SynthBrass 1
    (62, -0.2, &[("Amp", "delay", 0.0), ("Tone", "cutoff", 564.1), ("Open", "delay", 0.0), ("Open", "attack", 0.0), ("Amp", "attack", 0.0), ("Open", "hold", 1.414), ("Open", "sustain", 1.0), ("Amp", "release", 0.0), ("Open", "attackCurve", 7.099), ("Open", "decay", 4.388), ("Open", "release", 0.0), ("Open", "decayCurve", -2.453), ("Osc", "sub", 0.0), ("Tone", "key_track", 0.8359)]),
    // SynthBrass 2
    (63, 0.0, &[("Amp", "delay", 0.0), ("Open", "delay", 0.0), ("Tone", "cutoff", 195.7), ("Open", "attack", 0.05904), ("Amp", "attack", 0.002395), ("Tone", "key_track", 1.0), ("Amp", "release", 0.0), ("Open", "decay", 1.69), ("Osc", "sub", 0.0), ("Open", "release", 1.825), ("Amp", "releaseCurve", -7.274), ("Osc", "pulse_width", 0.339), ("Open", "decayCurve", -5.329), ("Open", "sustain", 0.9595)]),
    // Soprano Sax
    (64, -2.2, &[("Tone", "cutoff", 4103.0), ("Blow", "attack", 0.06957), ("Blow", "size", 0.7155), ("Tone", "key_track", 0.09263), ("Blow", "noise", 0.05775), ("Blow", "position", 0.04508), ("Blow", "pressure", 0.6459), ("Tone", "resonance", 0.2681), ("Blow", "release", 0.02), ("Blow", "body", 0.1496), ("Blow", "brightness", 0.3513), ("Tone", "drive", 0.374), ("Blow", "bite", 0.8949)]),
    // Alto Sax
    (65, -2.5, &[("Tone", "cutoff", 1580.0), ("Blow", "attack", 0.07403), ("Blow", "size", 0.7054), ("Blow", "pressure", 0.5978), ("Blow", "release", 0.02269), ("Blow", "brightness", 0.7046), ("Blow", "noise", 0.0), ("Blow", "bite", 0.9102), ("Tone", "key_track", 0.5522), ("Tone", "resonance", 0.0), ("Blow", "body", 0.1797)]),
    // Tenor Sax
    (66, -0.6, &[("Tone", "cutoff", 1195.0), ("Blow", "attack", 0.03585), ("Blow", "noise", 0.1936), ("Blow", "size", 0.5233), ("Blow", "pressure", 0.5175), ("Blow", "brightness", 1.0), ("Blow", "release", 0.02), ("Blow", "bite", 0.4016), ("Blow", "body", 0.3629), ("Tone", "resonance", 0.105), ("Blow", "position", 0.1362), ("Tone", "key_track", 0.5887), ("Tone", "drive", 0.0)]),
    // Baritone Sax
    (67, -2.9, &[("Tone", "cutoff", 5609.0), ("Blow", "attack", 0.02562), ("Blow", "pressure", 0.429), ("Blow", "brightness", 0.1445), ("Blow", "release", 0.05051), ("Blow", "size", 0.5), ("Blow", "bite", 0.6858), ("Blow", "position", 0.0), ("Blow", "noise", 0.1171), ("Tone", "key_track", 0.3474), ("Tone", "resonance", 0.1543), ("Blow", "body", 0.6414), ("Tone", "drive", 0.5588), ("Blow", "gain", 0.6486)]),
    // Oboe
    (68, 2.2, &[("Blow", "attack", 0.03835), ("Blow", "noise", 0.01733), ("Blow", "bite", 0.6166), ("Blow", "release", 0.03703), ("Blow", "size", 0.9344), ("Blow", "pressure", 0.1289), ("Blow", "brightness", 0.3403), ("Blow", "body", 0.5921), ("Blow", "position", 0.9268), ("Blow", "gain", 0.5282)]),
    // English Horn
    (69, -3.7, &[("Blow", "pressure", 0.4508), ("Blow", "brightness", 0.3826), ("Blow", "noise", 0.1199), ("Blow", "size", 0.5), ("Blow", "attack", 0.05545), ("Blow", "release", 0.02368), ("Blow", "bite", 0.6257), ("Blow", "body", 0.3537), ("Blow", "position", 0.223), ("Blow", "gain", 0.6166)]),
    // Bassoon
    (70, -6.2, &[("Tone", "cutoff", 585.5), ("Blow", "noise", 0.0), ("Blow", "pressure", 0.1953), ("Blow", "size", 6.808), ("Blow", "attack", 0.03583), ("Blow", "brightness", 0.9619), ("Blow", "release", 0.02), ("Blow", "bite", 0.4244), ("Tone", "resonance", 0.4858), ("Blow", "position", 0.7864), ("Blow", "body", 0.1263), ("Tone", "gain", 1.296), ("Blow", "gain", 0.833), ("Tone", "key_track", 0.3181)]),
    // Clarinet
    (71, 0.0, &[("Tone", "cutoff", 17100.0), ("Blow", "attack", 0.01477), ("Blow", "size", 0.5), ("Blow", "pressure", 0.3471), ("Blow", "bite", 0.0813), ("Tone", "resonance", 0.4959), ("Tone", "key_track", 0.0), ("Blow", "noise", 0.03452), ("Blow", "brightness", 0.01369), ("Blow", "release", 0.1401), ("Blow", "body", 1.0), ("Blow", "position", 0.8307), ("Tone", "drive", 0.172), ("Tone", "gain", 0.7944)]),
    // Piccolo
    (72, -5.4, &[("Jet", "attack", 0.05629), ("Jet", "noise", 0.0), ("Jet", "release", 0.02), ("Puff", "gain", 0.2417), ("Jet", "bite", 0.4936), ("Player", "key_amount", 0.1833), ("Jet", "brightness", 1.0), ("Puff", "time2", 0.03166), ("Jet", "pressure", 0.7545), ("Jet", "size", 0.6694), ("Jet", "position", 0.06361), ("Puff", "time_scale", 0.0778), ("Puff", "curve2", -3.515), ("Jet", "body", 0.4003)]),
    // Flute
    (73, -6.8, &[("Jet", "attack", 0.06095), ("Jet", "size", 1.722), ("Jet", "pressure", 1.0), ("Jet", "brightness", 0.8325), ("Jet", "noise", 0.1582), ("Jet", "bite", 0.394), ("Jet", "position", 0.6379), ("Puff", "gain", 0.0), ("Jet", "release", 0.282), ("Jet", "body", 0.9595), ("Puff", "time2", 1.367), ("Puff", "curve2", -7.619), ("Puff", "time_scale", 0.1402), ("Player", "key_amount", -2.0)]),
    // Recorder
    (74, -0.8, &[("Jet", "position", 0.05479), ("Jet", "release", 0.02), ("Jet", "attack", 0.06307), ("Jet", "noise", 0.07618), ("Jet", "body", 0.01026), ("Jet", "size", 4.133), ("Jet", "pressure", 1.0), ("Jet", "brightness", 0.758), ("Jet", "bite", 0.4037), ("Player", "key_amount", 0.9398), ("Jet", "gain", 0.5317), ("Puff", "gain", 0.0), ("Puff", "time_scale", 0.3985)]),
    // Pan Flute
    (75, -5.9, &[("Jet", "attack", 0.03236), ("Jet", "noise", 0.1786), ("Jet", "position", 0.03194), ("Jet", "release", 0.02377), ("Puff", "time2", 0.004201), ("Puff", "time_scale", 0.05), ("Jet", "body", 0.1572), ("Puff", "gain", 0.7404), ("Jet", "bite", 0.4346), ("Jet", "brightness", 0.956), ("Player", "key_amount", 0.1342), ("Puff", "curve2", 2.949), ("Jet", "pressure", 1.0), ("Jet", "size", 2.82)]),
    // Blown Bottle
    (76, 3.1, &[("Jet", "attack", 0.07754), ("Jet", "noise", 0.01141), ("Puff", "time_scale", 0.3233), ("Jet", "position", 0.01151), ("Jet", "size", 7.076), ("Player", "key_amount", 1.785), ("Jet", "pressure", 0.4486), ("Jet", "bite", 0.8215), ("Puff", "curve2", -4.871), ("Puff", "time2", 0.0006069), ("Puff", "time1", 0.003053), ("Puff", "level2", 0.4613), ("Jet", "body", 0.04891), ("Puff", "gain", 0.01363)]),
    // Shakuhachi
    (77, -9.6, &[("Jet", "size", 0.7871), ("Jet", "pressure", 0.9339), ("Jet", "attack", 0.04434), ("Jet", "vel_pressure", 0.1851), ("Jet", "body", 0.8095), ("Jet", "release", 0.104), ("Player", "fade", 0.5092), ("Player", "depth", 0.4289), ("Player", "bias", -0.6351), ("Jet", "position", 0.4576), ("Jet", "noise", 0.1), ("Puff", "gain", 0.3), ("Puff", "level2", 0.0), ("Jet", "brightness", 0.45)]),
    // Whistle
    (78, 0.7, &[("Swell", "attack", 1.639), ("Swell", "attackCurve", -8.35), ("Puff", "hold", 4.058), ("Breath", "gain", 0.1224), ("Swell", "delay", 0.0), ("Puff", "decay", 0.0), ("Lips", "gain", 0.1084), ("Swell", "release", 0.5636), ("Tone", "gain", 0.5987), ("Swell", "releaseCurve", -10.0), ("Twelfth", "gain", 0.0), ("Puff", "sustain", 0.161), ("Cavity", "gain", 0.1015), ("Tone", "feedback_amount", 0.0)]),
    // Ocarina
    (79, 3.3, &[("Jet", "noise", 0.0), ("Jet", "bite", 0.08364), ("Jet", "release", 0.02427), ("Puff", "gain", 0.1094), ("Jet", "body", 0.2713), ("Puff", "time2", 0.0147), ("Jet", "attack", 0.03804), ("Puff", "time_scale", 0.6189), ("Player", "key_amount", 0.6253), ("Puff", "curve2", 10.0), ("Jet", "pressure", 0.4663), ("Jet", "brightness", 0.05113), ("Jet", "size", 4.681)]),
    // Lead 1 (square)
    (80, 0.3, &[("Amp", "delay", 0.0), ("Amp", "attack", 0.0), ("Filter", "cutoff", 277.7), ("OscA", "saw", 0.1879), ("Slow", "gain", 0.3936), ("Sweep", "delay", 0.0), ("OscA", "sub", 0.04395), ("Slow", "delay", 0.2853), ("Slow", "phaseOffset", 0.31), ("OscA", "pulse_width", 0.5349), ("Slow", "fade", 1.124), ("Slow", "frequency", 0.3403), ("Sweep", "sustain", 0.4193), ("Amp", "attackCurve", -9.619)]),
    // Lead 2 (sawtooth)
    (81, -0.6, &[("Amp", "delay", 0.0), ("Sweep", "delay", 0.0), ("Filter", "cutoff", 1255.0), ("Sweep", "attack", 0.0), ("Amp", "attack", 0.0), ("Slow", "gain", -0.188), ("Sweep", "hold", 1.122), ("Sweep", "sustain", 0.876), ("Amp", "release", 0.0), ("Sweep", "decay", 2.76), ("Sweep", "decayCurve", -10.0), ("Amp", "releaseCurve", -7.434), ("OscA", "sub", 0.0), ("OscA", "blend", 0.1185)]),
    // Lead 3 (calliope)
    (82, 1.4, &[("Pipe", "pressure", 1.0), ("Pipe", "body", 0.4112), ("Pipe", "size", 1.167), ("Pipe", "gain", 0.2912), ("Second", "saw", 0.2175), ("Second", "gain", 0.6254), ("Pipe", "release", 0.03249), ("Air", "delay", 4.674), ("Pipe", "noise", 0.152), ("Air", "sustain", 0.9872), ("Air", "decay", 7.546), ("Air", "attack", 0.6194), ("Pipe", "bite", 0.1112), ("Air", "decayCurve", -5.347)]),
    // Lead 4 (chiff)
    (83, 27.1, &[("Pipe", "attack", 0.05341), ("Pipe", "noise", 0.1669), ("Pipe", "position", 0.237), ("Pipe", "bite", 0.8632), ("Pipe", "size", 8.0), ("Pipe", "brightness", 0.01257), ("Pipe", "body", 0.09655), ("Pipe", "pressure", 0.0469), ("Pipe", "release", 0.02976), ("Pipe", "gain", 1.0)]),
    // Lead 5 (charang)
    (84, 2.0, &[("Amp", "delay", 0.002476), ("Amp", "attack", 0.0), ("Amp", "release", 0.0), ("Pick", "release", 1.457), ("Osc", "blend", 0.0), ("Pick", "attack", 0.08105), ("Drive", "tone", 548.1), ("Amp", "releaseCurve", -7.826), ("Drive", "bias", 0.9865), ("Amp", "decay", 2.103), ("Osc", "gain", 0.7077), ("Amp", "hold", 0.7106), ("Pick", "delay", 0.0), ("Drive", "mix", 1.0)]),
    // Lead 6 (voice)
    (85, 0.6, &[("Amp", "delay", 0.0), ("Amp", "attack", 0.0), ("Throat", "breath", 0.2751), ("Mouth", "cutoff", 98.07), ("Throat", "resonance", 0.277), ("Throat", "voice", 0.9137), ("Throat", "shift", 11.15), ("Open", "attackCurve", -5.893), ("Open", "delay", 0.0), ("Amp", "releaseCurve", -7.862), ("Throat", "vowel", 3.456), ("Osc", "sub", 0.0), ("Amp", "attackCurve", -8.21), ("Amp", "release", 0.2292)]),
    // Lead 7 (fifths)
    (86, -1.4, &[("Amp", "delay", 0.0), ("Amp", "release", 3.43), ("OscB", "sub", 0.261), ("Sweep", "attack", 0.4741), ("Filter", "cutoff", 1288.0), ("Sweep", "delay", 0.0), ("OscA", "sub", 0.3349), ("Slow", "gain", 2.819), ("Amp", "attack", 0.01857), ("OscA", "gain", 0.6381), ("OscB", "gain", 0.3284), ("Amp", "releaseCurve", -8.321), ("Filter", "resonance", 0.04299), ("Sweep", "hold", 0.0)]),
    // Pad 1 (new age)
    (88, 4.7, &[("Swell", "delay", 0.02684), ("Bell", "tilt", 11.27), ("Swell", "release", 2.672), ("Bell", "comb_spacing", 2.761), ("Slow", "gain", 0.7612), ("Bell", "gain", 0.05795), ("Swell", "releaseCurve", -10.0), ("Bell", "partials", 40.5), ("Slow", "frequency", 0.01), ("Bell", "damping", 0.7666), ("Bell", "decay", 10.44), ("Filter", "cutoff", 129.7), ("Pad", "gain", 1.0), ("Filter", "gain", 0.3178)]),
    // Pad 2 (warm)
    (89, -0.9, &[("Amp", "delay", 0.0), ("Amp", "releaseCurve", -8.169), ("Sweep", "delay", 0.0), ("Filter", "cutoff", 121.4), ("Amp", "release", 3.002), ("Amp", "attack", 0.2964), ("Slow", "gain", 0.3801), ("Sweep", "release", 0.6439), ("OscA", "sub", 0.0), ("Amp", "attackCurve", -1.109), ("Sweep", "releaseCurve", 4.756), ("Sweep", "attack", 0.4999), ("Slow", "frequency", 0.1853), ("Filter", "key_track", 0.2673)]),
    // Pad 3 (polysynth)
    (90, -0.1, &[("Amp", "delay", 0.0), ("Filter", "cutoff", 589.8), ("Sweep", "delay", 0.0), ("Sweep", "attack", 0.0), ("Slow", "gain", 4.443), ("Amp", "attack", 0.0), ("Slow", "delay", 0.2935), ("Slow", "fade", 1.823), ("Amp", "attackCurve", 9.003), ("Sweep", "release", 4.429), ("Slow", "frequency", 1.359), ("Sweep", "attackCurve", -8.678), ("Sweep", "decay", 4.196), ("Sweep", "sustain", 0.0)]),
    // Pad 4 (choir)
    (91, -0.2, &[("Amp", "delay", 0.0), ("Air", "cutoff", 0.8718), ("Filter", "cutoff", 9725.0), ("Filter", "gain", 0.6314), ("Crowd", "gain", 0.8207), ("Amp", "attack", 0.1897), ("Slow", "gain", -2.638), ("Amp", "release", 1.032), ("Slow", "phaseOffset", 0.2815), ("Amp", "attackCurve", -10.0), ("Crowd", "bandwidth", 0.1776), ("Slow", "delay", 0.2904), ("Slow", "fade", 1.507), ("Slow", "frequency", 2.642)]),
    // Pad 5 (bowed)
    (92, 1.9, &[("Glass", "tilt", 17.1), ("Glass", "release", 1.643), ("Glass", "attack", 0.7201), ("Glass", "comb_depth", 0.2443), ("Glass", "comb_spacing", 51.29), ("Glass", "partials", 56.55), ("Glass", "bloom", -0.7064), ("Glass", "sustain", 0.423), ("Glass", "decay", 10.89), ("Glass", "odd_even", 0.3259), ("Glass", "comb_phase", 0.4787), ("Glass", "damping", 0.1478), ("Glass", "shimmer_rate", 0.3695), ("Glass", "width", 1.0)]),
    // Pad 6 (metallic)
    (93, -0.3, &[("Swell", "delay", 0.003052), ("Filter", "cutoff", 541.3), ("Swell", "release", 2.773), ("Slow", "gain", 0.5362), ("Swell", "attackCurve", 2.001), ("Bell", "attack", 0.2813), ("Bell", "gain", 0.0), ("Bell", "release", 0.07931), ("Slow", "delay", 0.4778), ("Pad", "sub", 0.0), ("Swell", "releaseCurve", -10.0), ("Slow", "fade", 0.01274), ("Swell", "attack", 0.2201), ("Filter", "gain", 1.076)]),
    // Pad 7 (halo)
    (94, 1.2, &[("Amp", "delay", 0.0), ("Amp", "release", 0.7482), ("Air", "gain", 0.5871), ("Amp", "attackCurve", -10.0), ("Amp", "releaseCurve", -5.496), ("Filter", "cutoff", 260.3), ("Air", "cutoff", 0.0), ("Amp", "attack", 0.3138), ("Crowd", "tilt", 1.844), ("Slow", "gain", 0.453), ("Crowd", "odd_even", -0.4202), ("Amp", "sustain", 0.5961), ("Slow", "fade", 0.0), ("Slow", "frequency", 20.0)]),
    // Pad 8 (sweep)
    (95, 0.1, &[("Amp", "delay", 0.0), ("Filter", "cutoff", 896.7), ("Sweep", "delay", 0.4657), ("Amp", "release", 4.035), ("Slow", "frequency", 0.1245), ("Sweep", "release", 0.0), ("Sweep", "hold", 1.224), ("Slow", "gain", 1.116), ("Sweep", "releaseCurve", -2.68), ("Slow", "phaseOffset", 0.162), ("Sweep", "sustain", 0.6064), ("Amp", "attack", 0.8181), ("Amp", "attackCurve", -1.137), ("Sweep", "decayCurve", -6.186)]),
    // FX 1 (rain)
    (96, -0.8, &[("Amp", "delay", 0.0), ("Amp", "attack", 0.0), ("Tone", "cutoff", 185.8), ("Amp", "release", 0.4893), ("Saws", "sub", 0.0), ("Amp", "attackCurve", -6.294), ("Amp", "releaseCurve", 0.1262), ("Drops", "gain", 0.0), ("Saws", "blend", 0.04051), ("Drops", "tone_freq", 146.3), ("Amp", "hold", 0.0), ("Amp", "decayCurve", -6.691), ("Drops", "tone_decay", 0.08134), ("Tone", "drive", 0.1428)]),
    // FX 2 (soundtrack)
    (97, -0.1, &[("Amp", "delay", 0.0), ("Tone", "cutoff", 542.7), ("Amp", "release", 3.411), ("Amp", "attack", 1.626), ("Amp", "attackCurve", -8.122), ("Amp", "decay", 0.1447), ("Amp", "releaseCurve", -10.0), ("Saws", "blend", 0.0), ("Amp", "hold", 0.8473), ("Saws", "sub", 0.009328), ("Amp", "decayCurve", -4.896), ("Amp", "sustain", 0.4981), ("Tone", "resonance", 0.0), ("Fifth", "sub", 0.0)]),
    // FX 3 (crystal)
    (98, 1.9, &[("Bells", "mod_shift", 9.865), ("Bells", "mod_depth", 0.6997), ("Bells", "op2_key_below", 23.77), ("Bells", "eg_time", 0.7996), ("Bells", "op4_key_below", 10.28), ("Bells", "op2_key_above", 3.074), ("Bells", "op4_key_above", 56.91), ("Bells", "op1_key_below", -12.35), ("Bells", "op3_key_rate", 1.005), ("Bells", "op3_key_below", 94.97), ("Bells", "op4_key_rate", 4.186), ("Bells", "op6_key_below", 79.29), ("Bells", "op5_key_below", -25.29), ("Bells", "op1_key_rate", 5.321)]),
    // FX 5 (brightness)
    (100, -0.8, &[("Amp", "delay", 0.0), ("Amp", "attack", 0.0), ("Amp", "attackCurve", -3.412), ("Tone", "cutoff", 297.6), ("Saws", "sub", 0.01705), ("Amp", "release", 6.026), ("Amp", "releaseCurve", -6.213), ("Octave", "gain", 0.5533), ("Saws", "gain", 0.4906), ("Amp", "decayCurve", -9.063), ("Amp", "sustain", 0.5998), ("Saws", "saw", 0.6431), ("Amp", "hold", 0.0), ("Amp", "decay", 8.321)]),
    // FX 6 (goblins)
    (101, -4.9, &[("Amp", "release", 3.459), ("Tone", "partials", 2.146), ("Amp", "delay", 0.0), ("Mouth", "cutoff", 5017.0), ("Amp", "releaseCurve", -6.974), ("Mouth", "resonance", 0.0), ("Tone", "odd_even", 0.7627), ("Words", "bias", -0.557), ("Words", "rate", 3.507), ("Amp", "attack", 0.8326), ("Amp", "attackCurve", -7.199), ("Voice", "sub", 0.05879), ("Voice", "gain", 0.412), ("Mouth", "drive", 0.3136)]),
    // FX 7 (echoes)
    (102, -4.3, &[("Amp", "delay", 0.0), ("Drop", "delay", 3.76), ("Drop", "attack", 0.6058), ("Amp", "attack", 0.0), ("Amp", "hold", 1.67), ("Drop", "hold", 0.4522), ("Saws", "sub", 0.1774), ("Tone", "cutoff", 274.7), ("Drop", "release", 1.253), ("Amp", "sustain", 0.5477), ("Drop", "decay", 0.0), ("Amp", "decay", 1.639), ("Amp", "decayCurve", -6.602), ("Drop", "decayCurve", 2.578)]),
    // FX 8 (sci-fi)
    (103, 0.6, &[("Amp", "delay", 0.0), ("Amp", "attack", 0.1506), ("Amp", "releaseCurve", -10.0), ("Amp", "release", 4.865), ("Tone", "cutoff", 268.5), ("Amp", "decayCurve", -8.16), ("Saws", "blend", 0.0522), ("Amp", "hold", 0.0), ("Saws", "sub", 5.32e-05), ("Star", "cutoff", 3045.0), ("Amp", "sustain", 0.4443), ("Star", "resonance", 0.8778), ("Amp", "decay", 1.375), ("Amp", "attackCurve", -10.0)]),
    // Sitar
    (104, 0.1, &[("String", "mute", 0.0), ("String", "clearance", 0.0106), ("String", "buzz", 0.5123), ("String", "position", 0.04668), ("String", "decay", 46.31), ("String", "pickup", 0.0), ("String", "hardness", 0.5936), ("String", "stiffness", 0.1948), ("String", "release", 2.803), ("String", "knock", 0.07961), ("String", "coupling", 0.1116), ("String", "noise", 0.1933), ("String", "release_noise", 0.0), ("String", "body_size", 0.3902)]),
    // Banjo
    (105, -1.1, &[("String", "mute", 0.0), ("String", "decay", 15.66), ("String", "hardness", 0.7052), ("Treble", "cutoff", 20480.0), ("String", "damping", 0.0941), ("String", "noise", 0.5629), ("Treble", "drive", 0.1939), ("String", "position", 0.07785), ("String", "release_noise", 0.1191), ("String", "buzz", 0.0), ("String", "coupling", 0.6625), ("String", "pickup", 0.2099), ("String", "body_size", 0.3145), ("String", "knock", 0.1522)]),
    // Shamisen
    (106, 0.8, &[("Skin", "cutoff", 1512.0), ("Skin", "drive", 0.6008), ("Treble", "drive", 0.2563), ("Treble", "cutoff", 589.7), ("String", "hardness", 0.8958), ("String", "pickup", 0.0), ("String", "position", 0.02), ("String", "noise", 0.5847), ("String", "mute", 0.04066), ("String", "decay", 4.473), ("String", "damping", 0.4871), ("Skin", "resonance", 0.1014), ("Treble", "gain", 1.738), ("String", "clearance", 0.02743)]),
    // Koto
    (107, 2.7, &[("String", "position", 0.02), ("String", "mute", 0.05396), ("String", "pickup", 0.0), ("String", "hardness", 0.6694), ("String", "decay", 11.82), ("String", "stiffness", 0.006143), ("String", "release", 3.882), ("String", "knock", 0.03272), ("String", "noise", 0.2024), ("String", "coupling", 0.4258), ("String", "release_noise", 0.0), ("String", "damping", 0.07348), ("String", "body_size", 1.744), ("String", "buzz", 0.0)]),
    // Kalimba
    (108, -2.1, &[("Box", "decay", 2.081), ("Tongue", "decay", 1.034), ("Tongue", "beat", 0.0), ("Box", "damping", 0.04126), ("Key", "key_amount", -0.1166), ("Tongue", "brightness", 0.3476), ("Tongue", "hardness", 0.5826), ("Box", "hardness", 0.3604), ("Box", "gain", 0.4365), ("Tongue", "damping", 0.4555), ("Tongue", "variation", 0.0), ("Tongue", "strike", 1.0), ("Tongue", "gain", 1.0), ("Box", "brightness", 0.8666)]),
    // Bag pipe
    (109, -0.8, &[("Player", "attack", 0.004125), ("Bag", "delay", 0.03232), ("Bag", "release", 2.719), ("Player", "size", 0.7583), ("Player", "release", 0.09233), ("Bag", "attack", 2.411), ("Player", "brightness", 0.9906), ("Player", "position", 0.1781), ("Bore", "gain", 0.5599), ("Drone", "gain", 0.2607), ("Bag", "attackCurve", 9.839), ("Player", "pressure", 0.7033), ("Drone", "pulse_width", 0.07079), ("Player", "gain", 0.6454)]),
    // Fiddle
    (110, 3.2, &[("Slide", "hold", 0.5739), ("Slide", "decay", 4.197), ("Slide", "attack", 0.7919), ("Player", "noise", 0.08213), ("Player", "pressure", 0.4065), ("Player", "size", 0.6811), ("Player", "position", 0.8344), ("Player", "brightness", 0.5574), ("Player", "attack", 0.06105), ("Slide", "sustain", 0.005081), ("Player", "body", 0.1991), ("Player", "release", 0.3568), ("Slide", "delay", 2.903), ("Player", "bite", 1.0)]),
    // Shanai
    (111, -1.8, &[("Player", "size", 0.6193), ("Player", "brightness", 0.7516), ("Slide", "delay", 1.501), ("Slide", "hold", 1.033), ("Player", "attack", 0.03404), ("Player", "pressure", 0.896), ("Slide", "attack", 0.7926), ("Slide", "decayCurve", -2.516), ("Slide", "decay", 2.764), ("Player", "noise", 0.08222), ("Player", "release", 0.02047), ("Player", "position", 0.6895), ("Slide", "sustain", 0.2658), ("Player", "body", 0.2917)]),
    // Tinkle Bell
    (112, -11.4, &[("Felt", "cutoff", 175.2), ("Felt", "drive", 1.0), ("Body", "op3_key_above", 99.0), ("Body", "op1_key_rate", 5.749), ("Body", "op4_key_above", 49.48), ("Body", "eg_time", 1.86), ("Body", "op3_key_rate", 7.0), ("Body", "op2_key_rate", 5.433), ("Felt", "key_track", 0.7082), ("Body", "op2_key_above", -15.41), ("Body", "op3_key_below", 70.15), ("Body", "op6_key_above", 89.55), ("Body", "op4_key_below", -64.97), ("Body", "op6_key_below", -97.83)]),
    // Steel Drums
    (114, -5.5, &[("Body", "eg_time", 1.039), ("Felt", "cutoff", 5469.0), ("Felt", "drive", 0.539), ("Body", "op2_key_rate", 4.391), ("Body", "op1_key_rate", 1.65), ("Body", "op4_key_rate", 2.834), ("Body", "op6_key_rate", 4.685), ("Felt", "key_track", 0.6755), ("Body", "op2_key_above", 99.0), ("Body", "op6_key_above", -99.0), ("Felt", "resonance", 0.2376), ("Body", "op4_key_above", 14.38), ("Body", "op6_key_below", 25.75), ("Body", "op1_key_above", 80.02)]),
    // Reverse Cymbal
    (119, -7.0, &[("Swell", "delay", 0.0), ("Swell", "release", 0.0), ("Metal", "metal_freq", 100.0), ("Metal", "keytrack", 0.8518), ("Swell", "attackCurve", -4.875), ("Metal", "metal_color", 1731.0), ("Metal", "metal_damp", 0.1736), ("Metal", "metal_bloom", 0.148), ("Metal", "variation", 0.1627), ("Swell", "attack", 2.46), ("Swell", "releaseCurve", -6.156), ("Key", "key_amount", 1.559)]),
];

/// By kit and key: what the level of a drum is changed by, in dB. The small percussion had
/// stood 10 to 20 dB over the drums.
#[rustfmt::skip]
const DRUMS: &[(u64, u64, f64)] = &[
    (0, 27, 1.8), (0, 28, -2.6), (0, 29, 5.2), (0, 30, 4.9), (0, 31, 2.4), (0, 32, -3.5), (0, 33, 3.8), 
    (0, 34, -5.5), (0, 35, -2.8), (0, 36, -2.3), (0, 37, -7.0), (0, 39, -3.7), (0, 42, 4.7), (0, 44, 3.0), 
    (0, 46, 9.9), (0, 49, 5.8), (0, 53, 4.5), (0, 54, -11.8), (0, 55, 1.6), (0, 56, -7.8), (0, 57, 4.5), 
    (0, 58, -11.7), (0, 60, -2.8), (0, 61, -2.5), (0, 62, -7.1), (0, 63, -4.0), (0, 64, -2.6), (0, 65, -2.8), 
    (0, 66, -3.2), (0, 67, -3.7), (0, 68, -1.8), (0, 69, -9.6), (0, 70, -12.5), (0, 71, -7.3), (0, 72, -2.9), 
    (0, 73, -19.5), (0, 74, -18.0), (0, 75, -11.0), (0, 76, -17.2), (0, 77, -16.8), (0, 78, -9.5), (0, 79, -20.0), 
    (0, 80, -9.7), (0, 81, -6.5), (0, 82, -16.1), (0, 83, -12.0), (0, 84, -22.1), (0, 85, -7.3), (0, 86, -10.4), 
    (0, 87, -4.6), (0, 41, -1.9), (8, 35, -1.8), (16, 35, -3.6), (16, 38, 6.7), (16, 40, -2.7), (16, 47, -1.9), 
    (16, 48, -3.3), (16, 50, -4.4), (24, 35, -1.8), (24, 36, 5.6), (24, 38, -2.2), (24, 40, 7.8), (24, 41, -2.9), 
    (24, 43, -1.7), (24, 52, -23.2), (25, 35, -5.1), (25, 37, -8.7), (25, 38, -5.3), (25, 39, -3.4), (25, 40, -3.2), 
    (25, 42, 3.5), (25, 46, 5.1), (25, 49, 2.9), (25, 51, -4.0), (25, 56, 2.2), (25, 41, -6.4), (25, 43, -6.5), 
    (25, 45, -6.7), (25, 47, -6.6), (25, 48, -7.0), (25, 50, -7.2), (25, 62, 3.4), (25, 63, 4.6), (25, 64, 3.5), 
    (25, 70, -4.0), (25, 75, -5.6), (26, 35, -2.5), (26, 37, -7.5), (26, 39, -2.6), (26, 40, 1.5), (26, 42, 2.9), 
    (26, 46, 7.1), (26, 41, -1.7), (26, 43, -1.8), (26, 45, -2.2), (26, 47, -2.6), (26, 48, -3.1), (26, 50, -3.9), 
    (32, 35, -2.1), (32, 36, 4.3), (40, 36, 5.3), (40, 38, -5.3), (40, 39, -2.1), (48, 27, 4.2), (48, 28, 2.7), 
    (48, 29, 9.8), (48, 30, -1.7), (48, 35, -7.2), (48, 36, -2.7), (48, 38, 2.8), (48, 39, -9.4), (48, 40, 2.8), 
    (48, 43, 3.6), (48, 44, 3.6), (48, 45, 3.5), (48, 46, 3.5), (48, 47, 3.5), (48, 48, 3.4), (48, 49, 3.4), 
    (48, 50, 3.3), (48, 51, 3.4), (48, 52, 3.4), (48, 53, 3.1),
];

/// Puts a program's numbers over those of its family.
pub fn program(number: u64, entry: &mut Value) {
    let Some((_, db, settings)) = PROGRAMS.iter().find(|(n, ..)| *n == number) else {
        return;
    };
    let mut set = entry["set"].as_array().cloned().unwrap_or_default();
    set.retain(|s| {
        !settings
            .iter()
            .any(|(node, key, _)| s[0] == *node && s[1] == *key)
    });
    set.extend(settings.iter().map(|(node, key, v)| json!([node, key, v])));
    entry["set"] = json!(set);
    let gain = entry["gain"].as_f64().unwrap_or(1.0) * 10f64.powf(db / 20.0);
    entry["gain"] = json!((gain * 1e4).round() / 1e4);
}

/// Sets the levels of a kit's drums.
pub fn kit(entry: &mut Value) {
    let number = entry["program"].as_u64().unwrap_or(0);
    for drum in entry["keys"].as_array_mut().into_iter().flatten() {
        let key = drum["key"].as_u64();
        let found = DRUMS
            .iter()
            .find(|(kit, k, _)| *kit == number && Some(*k) == key);
        if let Some((_, _, db)) = found {
            let gain = drum["gain"].as_f64().unwrap_or(1.0) * 10f64.powf(db / 20.0);
            drum["gain"] = json!((gain * 1e4).round() / 1e4);
        }
    }
}
