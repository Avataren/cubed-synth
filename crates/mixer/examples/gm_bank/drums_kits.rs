//! The kits, drum by drum. How to read them is at the top of `drums.rs`.

/// Every kit: its number, its name and its drums.
pub const KITS: &[(u8, &str, &str)] = &[
    (0, "Standard", STANDARD),
    (8, "Room", ROOM),
    (16, "Power", POWER),
    (24, "Electronic", ELECTRONIC),
    (25, "Analog", ANALOG),
    (26, "Dance", DANCE),
    (32, "Jazz", JAZZ),
    (40, "Brush", BRUSH),
    (48, "Orchestra", ORCHESTRA),
];

/// The Standard kit: GM's 35 to 81, and what GM2 has below and above. From the
/// listener's side: the hi-hats and the high toms are on the right, the ride and the
/// floor toms on the left. Three pairs of toms are three engines, the larger ones
/// ringing longer.
const STANDARD: &str = "
# A felt beater on a slack skin with a pillow behind it: the pitch falls two octaves in its
# first 40 ms, and that and the slap are what a small speaker has of it.
KICK skins
  Skins pitch=46 other_head=1.35 air=0.1 uneven=0.4 overtones=0.5 position=0.23 decay=0.53
    damping=0.12 punch=0.75 bend=21 bend_time=0.017 hardness=0.24 slap=0.1 slap_color=1350
    slap_decay=0.05 click=0.58 click_color=3100 click_decay=0.022 wires=0 drive=0.3
    vel_tone=0.7
35 KICK gain=0.854 reverb=0.25
  Skins pitch=35 air=0.28 overtones=0.44 decay=0.58 bend=23 bend_time=0.023 click=0.15
    click_color=3400 click_decay=0.035
36 KICK gain=0.902 reverb=0.25
# The crack first, then a cluster of modes, and the wires behind them.
SNARE skins
  Skins pitch=155 other_head=1.6 air=0.4 uneven=0.62 overtones=0.55 position=0.24 decay=0.95
    damping=0.5 punch=0.65 bend=2.4 bend_time=0.017 hardness=0.63 slap=0.4 slap_color=1650
    slap_decay=0.044 click=0.4 click_color=6500 click_decay=0.013 wires=0.2 wires_color=4000
    wires_decay=0.68 loose=0.38 drive=0.15 vel_tone=0.85
38 SNARE gain=0.5
SNARE_2 skins
  Skins pitch=184 other_head=1.32 air=0.58 uneven=0.7 overtones=0.6 position=0.24 decay=1
    damping=0.4 punch=0.85 bend=0.6 bend_time=0.012 hardness=0.63 slap=0.28 slap_color=1500
    slap_decay=0.025 click=0.62 click_color=5200 click_decay=0.01 wires=0.25 wires_color=3600
    wires_decay=0.5 loose=0.5 drive=0.15 vel_tone=0.85
40 SNARE_2 gain=0.644
# 42, 44 and 46 cut each other off: that is the group GM gives these keys.
HAT metal
  Plate kind=Hi-hat strike=0.8 decay=0.2 damping=0.5 bloom=0.3 sizzle=0.8 hold=0.08 grain=0.2
    stick=0.5 stick_color=9000 vel_tone=0.55 width=0.4
42 HAT gain=0.254 pan=0.3 reverb=0.5
HAT_FOOT HAT
  Plate decay=0.2 stick=0 swell=0.012 hold=0.05 sizzle=0.6 strike=0.4
44 HAT_FOOT gain=0.57 pan=0.3 reverb=0.5
HAT_OPEN HAT
  Plate decay=1.1 sizzle=0.6 hold=0.4 brightness=0.42 damping=0.55
46 HAT_OPEN gain=0.321 pan=0.3 reverb=0.5
CRASH metal
  Plate kind=Crash strike=1 decay=3.4 damping=0.5 ping=0.2 bloom=0.5 punch=0.8 stick=0.25 stick_color=5000
    vel_tone=0.55 width=0.6
49 CRASH gain=0.74 pan=0.25 reverb=0.8
RIDE metal
  Plate kind=Ride strike=0.6 decay=3.4 ping=0.8 bloom=0.1 stick=0.7 stick_color=9000
    vel_tone=0.55 width=0.4
51 RIDE gain=0.251 pan=-0.25 reverb=0.8
52 metal gain=0.283 pan=-0.35 reverb=0.8
  Plate kind=China decay=2 ping=0.3 bloom=0.6 punch=0.4 stick=0.2 vel_tone=0.55 width=0.6
53 RIDE gain=0.435 pan=-0.25 reverb=0.8
  Plate strike=0 decay=2.4 ping=0.5 stick=0.5 stick_color=8000
54 metal gain=0.124 pan=0.1
  Plate kind=Jingles decay=0.32 sizzle=1 hold=0.05 grain=0.5 stick=0.1 stick_color=6000
    vel_tone=0.55 width=0.4
55 metal gain=0.356 pan=0.1 reverb=0.8
  Plate kind=Splash decay=1.2 stick=0.2 vel_tone=0.55 width=0.6
56 metal gain=0.229 pan=0.2
  Plate kind=Cowbell decay=0.4 size=1.1 strike=0.4 stick=0.5 stick_color=2500 vel_tone=0.55
    width=0.2
57 CRASH gain=0.604 pan=-0.3 reverb=0.8
  Plate size=0.86 decay=3.1
59 RIDE gain=0.246 pan=0.3 reverb=0.8
  Plate size=0.88 decay=3.1 stick_color=10000
AGOGO metal
  Plate kind=Agogo decay=0.6 stick=0.3 stick_color=5000 vel_tone=0.55 width=0.2
67 AGOGO gain=0.26 pan=0.2
  Plate size=0.75 decay=0.55
68 AGOGO gain=0.321 pan=0.2
80 metal gain=0.13 pan=-0.2
  Plate kind=Triangle decay=0.35 stick=0.2 stick_color=9000 vel_tone=0.55 width=0.4
81 80 gain=0.153 pan=-0.2
  Plate decay=2.2 ping=0.3
83 metal gain=0.0893 pan=0.1
  Plate kind=Sleigh_bells decay=0.8 sizzle=1 hold=0.15 grain=0.5 swell=0.04 stick=0 vel_tone=0.55
    width=0.6
84 one gain=0.41
  Drum tone_level=0 click=0 metal_level=1 metal_type=Bells metal_freq=3040 metal_spread=0.83
    metal_decay=6 metal_damp=0.00143 strikes=28 strike_gap=20.2 strike_swell=1
    strike_rush=0.528 width=0.6 vel_tone=0.55 attack=0.000532
TOM skins
  Skins keytrack=1 pitch=220 other_head=1.4 air=0.28 uneven=0.42 overtones=0.4 position=0.14
    decay=1.6 damping=0.55 punch=0.1 bend=3.5 bend_time=0.07 hardness=0.55 slap=0.45
    slap_color=3000 slap_decay=0.12 click=0.1 click_color=2500 click_decay=0.006 wires=0
    drive=0.2 vel_tone=0.8
41 TOM gain=0.48 note=38.8 pan=-0.3
  Skins decay=2.3
43 TOM gain=0.528 note=42.8 pan=-0.3
  Skins decay=2.0
45 TOM gain=0.508 note=46.5
47 TOM gain=0.516 note=49.3
  Skins decay=1.3
48 TOM gain=0.455 note=51.9 pan=0.25
  Skins decay=1.1
50 TOM gain=0.399 note=55.8 pan=0.25
  Skins decay=0.88
";

/// The Standard kit in a room: the shells ring longer, and more of them goes to the
/// reverb.
const ROOM: &str = "
35 KICK gain=0.819 reverb=0.4
  Skins pitch=35 air=0.28 overtones=0.44 decay=0.65 bend=23 bend_time=0.023 click=0.15
    click_color=3400 click_decay=0.035
36 KICK gain=1.05 reverb=0.4
  Skins decay=0.62
38 SNARE gain=0.537 reverb=1.6
  Skins decay=1.15 wires_decay=0.78
40 SNARE_2 gain=0.622 reverb=1.6
  Skins decay=1.2 wires_decay=0.58
41 TOM gain=0.621 note=36.4 pan=-0.3 reverb=1.6
  Skins decay=2.3 slap_decay=0.16
43 TOM gain=0.55 note=40.5 pan=-0.3 reverb=1.6
  Skins decay=2.1 slap_decay=0.16
45 TOM gain=0.506 note=43.9 reverb=1.6
  Skins decay=1.9 slap_decay=0.16
47 TOM gain=0.46 note=47.4 reverb=1.6
  Skins decay=1.7 slap_decay=0.16
48 TOM gain=0.421 note=51.3 pan=0.25 reverb=1.6
  Skins decay=1.5 slap_decay=0.16
50 TOM gain=0.368 note=55.3 pan=0.25 reverb=1.6
  Skins decay=1.3 slap_decay=0.16
";

/// Deep and long, for loud music.
const POWER: &str = "
POWER_KICK skins
  Skins pitch=47 other_head=1.3 air=0.2 uneven=0.48 overtones=0.4 position=0.1 decay=1
    damping=0.05 punch=0.45 bend=22 bend_time=0.019 hardness=0.38 slap=0.26 slap_color=2600
    slap_decay=0.13 click=0.1 click_color=4700 click_decay=0.01 wires=0
    drive=0.2 vel_tone=0.7
35 POWER_KICK gain=0.524 reverb=0.25
  Skins pitch=40 slap=0.18
36 POWER_KICK gain=0.83 reverb=0.25
POWER_SNARE skins
  Skins pitch=174 other_head=1.6 air=0.9 uneven=0.6 overtones=0.48 position=0.45 decay=1.5
    damping=0.15 punch=0.1 bend=1 bend_time=0.012 hardness=0.95 slap=0.42 slap_color=3000
    slap_decay=0.035 click=0.35 click_color=5400 click_decay=0.045 wires=0.48 wires_color=3500
    wires_decay=1.35 loose=0.36 drive=0.12 vel_tone=0.85
38 POWER_SNARE gain=0.771
40 SNARE_2 gain=0.52
  Skins decay=1.2 wires=0.32 wires_decay=0.7 slap=0.4 drive=0.2
41 TOM gain=0.538 note=36.4 pan=-0.3
  Skins decay=2.6 slap=0.5 slap_color=3500 slap_decay=0.17 drive=0.3
43 TOM gain=0.538 note=40.5 pan=-0.3
  Skins decay=2.4 slap=0.5 slap_color=3500 slap_decay=0.17 drive=0.3
45 TOM gain=0.522 note=43.9
  Skins decay=2.1 slap=0.5 slap_color=3500 slap_decay=0.17 drive=0.3
47 TOM gain=0.42 note=47.4
  Skins decay=1.9 slap=0.5 slap_color=3500 slap_decay=0.17 drive=0.3
48 TOM gain=0.38 note=51.3 pan=0.25
  Skins decay=1.7 slap=0.5 slap_color=3500 slap_decay=0.17 drive=0.3
50 TOM gain=0.33 note=55.3 pan=0.25
  Skins decay=1.5 slap=0.5 slap_color=3500 slap_decay=0.17 drive=0.3
";

/// Drums with a synthesizer's body: toms that fall by an octave, noise in everything.
const ELECTRONIC: &str = "
ELECTRIC_KICK two
  Drum tone_type=Two_modes tone_freq=50 tone_ratio=2.69 tone_mix=0.181 tone_decay=0.84
    sweep=22.2 sweep_time=0.0193 noise_level=0.0993 noise_color=117 noise_res=0
    noise_decay=0.0396 click=0 drive=0.0752 vel_tone=0.5 variation=0.12
  Top tone_level=0.273 tone_freq=49.8 tone_mix=0.325 tone_decay=0.113 sweep=6.81
    sweep_time=0.01 noise_level=0.276 noise_color=1410 noise_res=0 noise_decay=0.12
    noise_tail=0.101 click=0.0566 click_color=5320 vel_tone=0.8 variation=0.12
  Air cutoff=20500
35 ELECTRIC_KICK gain=0.412 reverb=0.25
36 ELECTRIC_KICK gain=0.858 reverb=0.25
  Drum tone_freq=58.8 tone_decay=0.6
  Top click=0.0808
38 skins gain=0.606
  Skins pitch=160 other_head=1.28 air=0.62 uneven=0.55 overtones=0.57 position=0.36 decay=0.57
    damping=0.65 punch=0.3 bend=4 bend_time=0.017 hardness=0.62 slap=0.06 slap_color=1500
    slap_decay=0.023 click=0.52 click_color=5000 click_decay=0.049 wires=0.13 wires_color=4400
    wires_decay=0.33 loose=0.3 drive=0.05 vel_tone=0.7
40 skins gain=0.684
  Skins pitch=216 other_head=1.7 air=0.43 uneven=0.43 overtones=0.47 position=0.26 decay=1.15
    damping=0.88 punch=0.1 bend=1.8 bend_time=0.036 hardness=0.62 slap=0.07 slap_color=3900
    slap_decay=0.035 click=0.7 click_color=5000 click_decay=0.048 wires=0.5 wires_color=3300
    wires_decay=0.8 loose=0.55 drive=0.07 vel_tone=0.7
ELECTRIC_TOM two
  Drum tone_type=Two_modes tone_freq=97.9 tone_mix=0.144 tone_decay=1.7 sweep=13.5
    sweep_time=0.12 noise_level=0.6 noise_color=4520 noise_res=0.05 noise_decay=0.05
    click=0.268 drive=0.0117 tone_ratio=2.03 keytrack=1 noise_tail=0.1 vel_tone=0.45
  Top tone_level=0 noise_level=0.384 noise_color=5950 noise_res=0 noise_decay=0.06
    click=0.481 click_color=2950 keytrack=1 vel_tone=0.465
  Air cutoff=7830
41 ELECTRIC_TOM gain=0.408 note=54.2 pan=-0.3
43 ELECTRIC_TOM gain=0.44 note=55.9 pan=-0.3
45 ELECTRIC_TOM gain=0.516 note=57
  Drum tone_decay=1.5
47 ELECTRIC_TOM gain=0.465 note=58.8
  Drum tone_decay=1.5
48 ELECTRIC_TOM gain=0.443 note=62.6 pan=0.25
  Drum tone_decay=1.3
50 ELECTRIC_TOM gain=0.417 note=66.7 pan=0.25
  Drum tone_decay=1.3
# It grows for a second and ends at once.
42 HAT gain=0.278 pan=0.3 reverb=0.5
  Plate decay=0.13 hold=0.05 brightness=0.6
44 HAT_FOOT gain=0.82 pan=0.3 reverb=0.5
  Plate decay=0.15 hold=0.03 brightness=0.6
52 metal gain=0.0082 name=Reverse_Cymbal
  Plate kind=Crash strike=1 decay=0.3 bloom=0 swell=1.3 stick=0 vel_tone=0.45 width=0.6
";

/// The TR-808: sines, six squares for metal, and hardly an answer to the velocity.
const ANALOG: &str = "
ANALOG_KICK one
  Drum tone_type=Two_modes tone_freq=47.1 tone_mix=0.15 tone_ratio=2.43 tone_decay=0.45
    sweep=20 sweep_time=0.0123 click=0.2 click_color=1800 drive=0.3 vel_tone=0.27
    hold=0.0135
35 ANALOG_KICK gain=0.488 reverb=0.2
# The bass drum rings on; the first is the short one.
36 ANALOG_KICK gain=0.959 reverb=0.2
  Drum tone_freq=50.1 tone_decay=0.75
38 one gain=0.218
  Drum tone_type=Two_modes sweep=2.44 tone_freq=236 tone_ratio=1.98 tone_mix=0.4
    tone_decay=0.127 click=0.304 noise_level=0.986 noise_filter=High_pass noise_color=1170
    noise_decay=0.17 vel_tone=0.15 sweep_time=0.00443 click_color=1850 noise_res=0.175
    noise_tail=0.0158 drive=0.0398
40 one gain=0.26
  Drum tone_type=Two_modes sweep=4.13 tone_freq=202 tone_ratio=1.8 tone_mix=0.471
    tone_decay=0.102 click=0.254 noise_level=0.894 noise_filter=High_pass noise_color=1490
    noise_decay=0.196 vel_tone=0.18 sweep_time=0.00704 click_color=3740 noise_res=0.293
    noise_tail=0.0319 drive=0.0152
42 one gain=0.308 pan=0.2 reverb=0.5
  Drum tone_level=0 click=0.124 metal_level=1 metal_type=808 metal_color=11600
    metal_decay=0.119 metal_damp=0.18 vel_tone=0.15 noise_level=0.311 noise_filter=High_pass
    noise_color=5520 noise_decay=0.142 width=0.2 metal_freq=400 metal_spread=0.962
    click_color=4620
44 one gain=0.342 pan=0.2 reverb=0.5
  Drum tone_level=0 click=0.174 metal_level=1 metal_type=808 metal_color=8950
    metal_decay=0.24 metal_damp=0.132 vel_tone=0.15 width=0.2 metal_freq=502
    metal_spread=0.98 click_color=3240
46 one gain=0.27 pan=0.2 reverb=0.5
  Drum tone_level=0 click=0.231 metal_level=1 metal_type=808 metal_color=8980
    metal_decay=1.38 metal_damp=0.207 vel_tone=0.15 noise_level=0.0262
    noise_filter=High_pass noise_color=9020 noise_decay=0.0169 width=0.2 metal_freq=478
    metal_spread=0.988 click_color=4930
49 one gain=0.248 pan=0.2
  Drum tone_level=0 click=0.1 click_color=6000 metal_level=1 metal_type=808 metal_color=6500
    metal_decay=2.6 metal_damp=0.4 noise_level=0.25 noise_filter=High_pass noise_color=7500
    noise_decay=1.2 vel_tone=0.15 variation=0.1
51 one gain=0.262 pan=-0.2
  Drum tone_level=0 click=0.38 metal_level=1 metal_type=808 metal_color=9270
    metal_decay=1.26 metal_damp=0.447 vel_tone=0.15 noise_level=0.0482
    noise_filter=High_pass noise_color=7250 noise_decay=0.0137 width=0.2 metal_freq=536
    metal_spread=0.997 click_color=3040
56 one gain=0.323 pan=0.2
  Drum tone_level=0 click=0.327 metal_level=1 metal_type=808 metal_spread=0 metal_freq=505
    metal_color=1160 metal_decay=0.252 metal_damp=0.195 vel_tone=0.174 click_color=4290
ANALOG_TOM one
  Drum tone_type=Two_modes tone_freq=169 tone_mix=0.016 tone_ratio=1.6 tone_decay=0.585
    sweep=8.33 sweep_time=0.00419 click=0 noise_level=0.349 noise_filter=Low_pass
    noise_color=893 noise_decay=0.0308 vel_tone=0.15 drive=0.134 keytrack=1
41 ANALOG_TOM gain=0.781 note=46.35 pan=-0.3
43 ANALOG_TOM gain=0.741 note=50.18 pan=-0.3
45 ANALOG_TOM gain=0.724 note=52.81
  Drum tone_decay=0.509
47 ANALOG_TOM gain=0.688 note=57
  Drum tone_decay=0.509
48 ANALOG_TOM gain=0.686 note=60.21 pan=0.25
  Drum tone_decay=0.433
50 ANALOG_TOM gain=0.671 note=64.15 pan=0.25
  Drum tone_decay=0.433
";

/// The TR-909: a sine that falls into place behind a click, two tones and noise for the
/// snare, and real metal for the hi-hats.
const DANCE: &str = "
DANCE_KICK two
  Drum tone_type=Two_modes tone_mix=0.03 tone_ratio=2 tone_freq=46 tone_decay=0.65 sweep=24
    sweep_time=0.014 click=0 drive=0.35 vel_tone=0.3 variation=0.08
  Top tone_type=Two_modes tone_mix=0 tone_freq=170 tone_decay=0.05 tone_level=0.35 sweep=18
    sweep_time=0.008 click=0.5 click_color=3200 noise_level=0.18 noise_filter=Low_pass
    noise_color=5000 noise_decay=0.02 vel_tone=0.35 variation=0.08
  Air cutoff=12000
35 DANCE_KICK gain=0.587 reverb=0.2
36 DANCE_KICK gain=0.547 reverb=0.2
  Drum tone_freq=49 tone_decay=0.55 sweep=30
  Top click=0.9
DANCE_SNARE two
  Drum tone_type=Two_modes tone_ratio=1.72 tone_mix=0.75 tone_freq=185 tone_decay=0.22
    sweep=7 click=0.6 click_color=3000 noise_level=0.55 noise_color=5200 noise_decay=0.32
    vel_tone=0.3 drive=0.2 variation=0.12
  Top tone_level=0 click=0 noise_level=0.45 noise_color=1700 noise_decay=0.13 vel_tone=0.3
  Air cutoff=14000
38 DANCE_SNARE gain=0.345
40 DANCE_SNARE gain=0.324
  Drum tone_freq=215 tone_decay=0.15 noise_level=0.7 noise_color=6200 noise_decay=0.24
  Top noise_decay=0.09
DANCE_HAT HAT
  Plate decay=0.15 hold=0.06 brightness=0.62 vel_tone=0.3 stick_color=11000 variation=0.15
42 DANCE_HAT gain=0.261 pan=0.2 reverb=0.5
44 DANCE_HAT gain=0.625 pan=0.2 reverb=0.5
  Plate decay=0.13 hold=0.03 stick=0 swell=0.015
46 DANCE_HAT gain=0.314 pan=0.2 reverb=0.5
  Plate decay=0.9 hold=0.4 sizzle=0.6 brightness=0.55
DANCE_TOM one
  Drum tone_type=Two_modes tone_freq=169 tone_mix=0.016 tone_ratio=1.6 tone_decay=0.673
    sweep=9 sweep_time=0.035 click=0.6 click_color=2500 noise_level=0.16 noise_color=1800
    noise_decay=0.06 vel_tone=0.3 drive=0.25 keytrack=1
41 DANCE_TOM gain=0.762 note=46.35 pan=-0.3
43 DANCE_TOM gain=0.726 note=50.18 pan=-0.3
45 DANCE_TOM gain=0.718 note=52.81
  Drum tone_decay=0.585
47 DANCE_TOM gain=0.697 note=57
  Drum tone_decay=0.585
48 DANCE_TOM gain=0.696 note=60.21 pan=0.25
  Drum tone_decay=0.498
50 DANCE_TOM gain=0.682 note=64.15 pan=0.25
  Drum tone_decay=0.498
";

/// Small drums with open skins, softly tuned.
const JAZZ: &str = "
# No pillow in it: the front head answers.
JAZZ_KICK skins
  Skins pitch=52 other_head=1.3 air=0.35 uneven=0.45 overtones=0.45 position=0.25 decay=0.7
    damping=0.05 punch=0.5 bend=14 bend_time=0.018 hardness=0.26 slap=0.13 slap_color=1000
    slap_decay=0.09 click=0.1 click_color=3500 click_decay=0.01 wires=0
    drive=0.25 vel_tone=0.7
35 JAZZ_KICK gain=0.611 reverb=0.4
  Skins pitch=45 decay=0.85
36 JAZZ_KICK gain=1.33 reverb=0.4
38 SNARE_2 gain=0.496
  Skins pitch=170 click=0.45 wires_decay=0.55
40 SNARE gain=0.424
  Skins pitch=190 other_head=1.35 slap=0.3
";

/// Brushes: the tap, the slap and the swirl on the snare's skin, with the Jazz kit's
/// bass drums.
const BRUSH: &str = "
35 JAZZ_KICK gain=0.693 reverb=0.4
  Skins pitch=45 decay=0.85
36 JAZZ_KICK gain=1.33 reverb=0.4
38 skins gain=0.0577 name=Brush_Tap
  Skins brush=0.3 pitch=205 other_head=1.38 air=0.7 uneven=0.6 overtones=0.4 position=0.35
    decay=0.4 damping=0.7 punch=0.8 bend=0.7 bend_time=0.019 hardness=0.67 slap=0.75
    slap_color=2600 slap_decay=0.045 click=0.8 click_color=4500 click_decay=0.02 wires=0.5
    wires_color=4000 wires_decay=0.2 loose=0.3 drive=0.05 vel_tone=0.8
39 skins gain=0.238 name=Brush_Slap
  Skins brush=0.05 pitch=178 other_head=1.45 air=0.5 uneven=0.7 overtones=0.7 position=0.3
    decay=0.5 damping=0.5 punch=0.8 bend=1 bend_time=0.015 hardness=0.8 slap=0.55
    slap_color=2300 slap_decay=0.05 click=0.75 click_color=5000 click_decay=0.03 wires=0.5
    wires_color=4500 wires_decay=0.28 loose=0.3 drive=0.1 vel_tone=0.8
    variation=0.15
# Wires drawn over the skin: it comes up slowly and has no blow in it.
40 one gain=0.0869 name=Brush_Swirl
  Drum tone_level=0 click=0 noise_level=1 noise_color=3300 noise_res=0 noise_decay=0.75
    attack=0.075 hold=0.06 density=0.85 grain=2.4 noise_sweep=1.5 noise_tail=0.2 vel_tone=0.65
    width=0.3
";

/// The orchestra's percussion. The hi-hats have moved down to make room for the
/// timpani, so the two groups of hi-hats are named here and the timpani's keys leave
/// theirs.
const ORCHESTRA: &str = "
27 HAT gain=0.236 pan=0.3 reverb=0.5 group=1 name=Closed_Hi-Hat
28 HAT_FOOT gain=0.59 pan=0.3 reverb=0.5 group=1 name=Pedal_Hi-Hat
29 HAT_OPEN gain=0.34 pan=0.3 reverb=0.5 group=1 name=Open_Hi-Hat
30 RIDE gain=0.2 pan=-0.25 reverb=0.8 group=0 name=Ride_Cymbal
CONCERT_DRUM skins
  Skins pitch=47 other_head=1.15 air=0.5 uneven=0.45 overtones=0.75 position=0.32 decay=2.4
    damping=0.35 punch=0.3 bend=2.5 bend_time=0.03 hardness=0.3 slap=0.4 slap_color=480
    slap_decay=0.32 click=0.12 click_color=2000 click_decay=0.03 wires=0
    drive=0.15 vel_tone=0.7
35 CONCERT_DRUM gain=0.374 name=Concert_Bass_Drum_2
  Skins pitch=41 decay=2.8
36 CONCERT_DRUM gain=0.608 name=Concert_Bass_Drum_1
CONCERT_SNARE skins
  Skins pitch=192 other_head=1.3 air=0.7 uneven=0.55 overtones=0.6 position=0.33 decay=0.6
    damping=0.35 punch=0.4 bend=1.2 bend_time=0.03 hardness=0.65 slap=0.2 slap_color=1400
    slap_decay=0.03 click=0.36 click_color=4800 click_decay=0.015 wires=0.27 wires_color=3500
    wires_decay=0.42 loose=0.55 drive=0.1 vel_tone=0.85
38 CONCERT_SNARE gain=0.729 name=Concert_Snare
40 CONCERT_SNARE gain=0.78 name=Concert_Snare_2
TIMPANI skins
  Skins body=Kettle keytrack=1 pitch=220 uneven=0.35 overtones=0.45 position=0.76 decay=2.2
    damping=0.3 bend=0.2 bend_time=0.08 hardness=0.68 slap=0.4 slap_color=700 slap_decay=0.7
    click=0.08 click_color=1500 click_decay=0.05 wires=0 drive=0 variation=0.15
    vel_tone=1
41 TIMPANI gain=0.419 note=41 group=0 name=Timpani_F
42 TIMPANI gain=0.447 note=42 group=0 name=Timpani_F_sharp
43 TIMPANI gain=0.457 note=43 group=0 name=Timpani_G
44 TIMPANI gain=0.431 note=44 group=0 name=Timpani_G_sharp
45 TIMPANI gain=0.441 note=45 group=0 name=Timpani_A
46 TIMPANI gain=0.399 note=46 group=0 name=Timpani_A_sharp
47 TIMPANI gain=0.424 note=47 group=0 name=Timpani_B
48 TIMPANI gain=0.382 note=48 group=0 name=Timpani_C
49 TIMPANI gain=0.365 note=49 group=0 name=Timpani_C_sharp
50 TIMPANI gain=0.375 note=50 group=0 name=Timpani_D
51 TIMPANI gain=0.346 note=51 group=0 name=Timpani_D_sharp
52 TIMPANI gain=0.346 note=52 group=0 name=Timpani_E
53 TIMPANI gain=0.332 note=53 group=0 name=Timpani_F
57 CRASH gain=0.296 pan=0 reverb=1.2 name=Concert_Cymbal_2
  Plate kind=Hand_cymbals size=1.15 decay=3.8 bloom=0.6 punch=0.6 sizzle=0.3 hold=0.15 stick=0 width=0.7 ping=0
59 CRASH gain=0.338 pan=0 reverb=1.2 name=Concert_Cymbal_1
  Plate kind=Hand_cymbals decay=2.5 bloom=0.6 punch=0.6 sizzle=0.35 hold=0.1 stick=0 width=0.7 ping=0
";
