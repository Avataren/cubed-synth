//! What is struck, shaken or scraped with the hands, and the small sounds under the kit,
//! drum by drum. Written as `drums_kits.rs` is, and added to its kits.

/// By kit.
pub const KITS: &[(u8, &str)] = &[(0, STANDARD), (25, ANALOG), (26, DANCE), (48, ORCHESTRA)];

/// From the listener's side: bongos, maracas and claves on the right, congas, timbales,
/// guiro and blocks on the left.
const STANDARD: &str = "
27 one gain=0.3223
  Drum tone_type=Two_modes tone_ratio=3 tone_mix=1 tone_freq=90 tone_decay=0.0807 sweep=60
    sweep_time=0.00602 click=0.659 click_color=832 noise_level=0.496 noise_color=4000
    noise_decay=0.005 vel_tone=0.2 hold=0.00718 drive=0.124
28 one gain=0.4337
  Drum tone_level=0.0933 click=0.737 click_color=1000 noise_level=1 noise_color=4190
    noise_res=0.122 noise_sweep=-5.5 noise_decay=0.482 hold=0.02 strikes=2 strike_gap=8.55
    strike_swell=0.162 noise_tail=0.0378 strike_rush=0.669 vel_tone=0.55 drive=0.12
    tone_freq=84.6 tone_decay=0.397 tone_mix=0.726
# The hand moves the record on and back within the length of a stroke.
29 slide gain=0.5969
  Drum tone_type=Two_modes tone_ratio=2 tone_mix=0.499 tone_freq=79.3 sweep=0 click=0
    tone_decay=0.0133 tone_level=0.971 noise_level=0.351 noise_color=316 noise_res=0.179
    noise_decay=0.0648 attack=0.00275 hold=0.0677 drive=0.465 vel_tone=0.55
  Bend count=2 level1=-0.517 time1=0.108 curve1=-2 level2=-0.73 time2=0.0244 curve2=-3
30 slide gain=0.7172
  Drum tone_type=Two_modes tone_ratio=2 tone_mix=0.0803 tone_freq=60 sweep=0 click=0
    tone_decay=0.0219 tone_level=0.863 noise_level=0.245 noise_color=640 noise_res=0.32
    noise_decay=0.0931 attack=0.00557 hold=0.0629 drive=0.0528 vel_tone=0.55
  Bend count=2 level1=0.321 time1=0.0262 curve1=-2 level2=0.506 time2=0.12 curve2=-2
31 wood gain=1.01 note=100
  Wood hardness=0.32 decay=1.7 damping=0.4 brightness=0.6 noise=0.6 position=0.45
    vel_hardness=1 variation=0.4 width=0.2
32 one gain=0.4458 reverb=0.3
  Drum tone_level=0.234 tone_type=Two_modes tone_ratio=6.69 tone_mix=0.34 tone_freq=360
    tone_decay=0.0161 sweep=0 click=0.662 click_color=1600 vel_tone=0.386 noise_level=0.476
    noise_color=500 noise_decay=0.0359
33 one gain=0.2494 reverb=0.3
  Drum tone_type=Wood tone_freq=987 tone_mix=1 tone_decay=0.0211 sweep=0 click=0.507
    click_color=8250 noise_level=0.935 noise_color=6700 noise_decay=0.00611 tone_level=0.874
    noise_res=0 noise_tail=0.0733 vel_tone=0.408 drive=0.0042 hold=0.0044
34 two gain=0.2596 reverb=0.3
  Drum tone_type=Two_modes sweep=0 click=0.555 tone_freq=5560 tone_ratio=1.89 tone_mix=0.129
    tone_decay=0.646 click_color=3260 noise_level=0.303 noise_color=11800 noise_decay=0.0731
    vel_tone=0.331
  Top tone_type=Two_modes sweep=0 click=0 tone_level=0.05 tone_freq=2080 tone_ratio=5.85
    tone_mix=0.658 tone_decay=0.605 vel_tone=0.361
  Air cutoff=18600
37 wood gain=0.604 note=54.5
  Wood model=Cross_stick hardness=0.55 decay=1 damping=0.42 brightness=0.55 noise=0.7
    vel_hardness=1 variation=0.4 width=0.15
39 shaken gain=0.652
  Beads model=Hands pitch=1000 spread=2 ring=2.5 density=125 grain=2.5 swell=0 hold=0.036
    rest=-3 decay=0.4 brightness=0.45 lows=0.15 vel_tone=0.4 chance=0.5 variation=0.4
    width=0.5
58 shaken gain=0.567 pan=-0.2
  Beads model=Comb pitch=1000 spread=2.8 ring=12 density=42 grain=0.6 swell=0 hold=1.3
    rush=-0.4 rest=-26 decay=1.8 brightness=0.53 lows=0.05 vel_tone=0.5 chance=0.45
60 hand gain=0.273 pan=0.2
  Skin pitch=420 hardness=0.72 position=0.65 decay=0.45 damping=0.4 slap=0.6 slap_color=2000
    slap_length=25 air=0 bend=0.4 vel_tone=0.6 variation=0.2
61 hand gain=0.341 pan=0.2
  Skin pitch=315 hardness=0.66 position=0.6 decay=0.5 damping=0.4 slap=0.55 slap_color=1700
    slap_length=28 air=0 bend=0.4 vel_tone=0.6
62 hand gain=0.114 pan=-0.15
  Skin pitch=350 hardness=0.8 position=0.85 decay=0.3 damping=0.3 press=0.65 slap=0.7
    slap_color=1500 slap_length=25 air=0.05 bend=0.4 vel_tone=0.35 variation=0.12
63 hand gain=0.333 pan=-0.15
  Skin pitch=268 hardness=0.5 position=0.42 decay=0.8 damping=0.5 slap=0.42 slap_color=1500
    slap_length=30 air=0.05 air_pitch=95 bend=0.4 vel_tone=0.6
64 hand gain=0.471 pan=-0.15
  Skin pitch=203 hardness=0.5 position=0.4 decay=0.85 damping=0.5 slap=0.42 slap_color=1300
    slap_length=35 air=0.06 air_pitch=85 bend=0.4 vel_tone=0.6
65 hand gain=0.374 pan=-0.2
  Skin pitch=320 hardness=0.95 position=0.7 decay=0.8 damping=0.2 slap=0.9 slap_color=2600
    slap_length=70 air=0 bend=0.5 uneven=0.6 vel_tone=0.6
66 hand gain=0.415 pan=-0.2
  Skin pitch=235 hardness=0.93 position=0.68 decay=1 damping=0.2 slap=0.9 slap_color=2200
    slap_length=80 air=0 bend=0.5 uneven=0.6 vel_tone=0.6
69 shaken gain=0.351 pan=0.2
  Beads pitch=8300 spread=0.55 ring=2.2 density=14000 swell=0.014 hold=0.036 rest=-18
    decay=0.3 brightness=0.48 lows=0.25 vel_tone=0.55 chance=0.5
70 shaken gain=0.616 pan=0.2
  Beads pitch=6200 spread=0.75 ring=1.1 density=8000 swell=0.0015 hold=0.007 rest=-14
    decay=0.2 brightness=0.5 lows=0.12 vel_tone=0.55 chance=0.6
# A pea whistle: two stages that go round shake its pitch 80 times a second.
71 slide gain=0.1998 pan=0.1
  Drum tone_type=Two_modes tone_ratio=2 tone_mix=0.13 tone_freq=3030 sweep=-1
    sweep_time=0.01 click=0 tone_decay=0.0245 noise_level=0.121 noise_color=9000
    noise_res=0.2 noise_decay=0.0659 attack=0.00344 hold=0.102 vel_tone=0.1
  Bend count=2 loop=1 level1=0.0439 level2=-0.03 time1=0.0061 time2=0.0061 curve1=0 curve2=0
72 slide gain=0.2592 pan=0.1
  Drum tone_type=Two_modes tone_ratio=2 tone_mix=0.0414 tone_freq=2780 sweep=-1
    sweep_time=0.01 click=0 tone_decay=0.12 noise_level=0.0368 noise_color=6910
    noise_res=0.2 noise_decay=0.1 attack=0.005 hold=0.3 vel_tone=0.1
  Bend count=2 loop=1 level1=0.04 level2=-0.04 time1=0.0063 time2=0.0063 curve1=0 curve2=0
73 shaken gain=0.232 pan=-0.2
  Beads model=Comb pitch=1350 spread=2.5 ring=1.8 density=270 grain=0.7 swell=0.015
    hold=0.05 rush=0.3 rest=-22 decay=0.35 brightness=0.52 lows=0.15 vel_tone=0.5
    chance=0.35
74 shaken gain=0.161 pan=-0.2
  Beads model=Comb pitch=1500 spread=2.4 ring=1.8 density=95 grain=0.7 swell=0.2 hold=0.17
    rush=0.7 rest=-22 decay=3 brightness=0.52 lows=0.15 vel_tone=0.5 chance=0.35
75 wood gain=0.253 pan=0.1 note=97
  Wood model=Claves hardness=0.3 decay=1 damping=0.4 brightness=0.6 noise=0.4 vel_hardness=1
    variation=0.3 width=0.15
76 wood gain=0.142 note=80 pan=-0.25
  Wood hardness=0.38 decay=1.1 damping=0.4 brightness=0.6 noise=0.5 position=0.6
    vel_hardness=1 variation=0.35 width=0.2
77 wood gain=0.154 note=75 pan=-0.25
  Wood hardness=0.4 decay=1.1 damping=0.4 brightness=0.6 noise=0.5 position=0.6
    vel_hardness=1 variation=0.35 width=0.2
78 one gain=0.2469 pan=0.15
  Drum tone_type=Two_modes tone_ratio=1.98 tone_mix=0.458 sweep=-7.94 sweep_time=0.0193
    click=0 noise_level=0.067 noise_color=742 noise_decay=0.0212 drive=0.179 vel_tone=0.349
    tone_freq=616 attack=0.00728 hold=0.11 tone_decay=0.892
79 one gain=0.105 pan=0.15
  Drum tone_type=Two_modes tone_ratio=1.95 tone_mix=0.348 sweep=-1.81 sweep_time=0.00823
    click=0 drive=0.376 vel_tone=0.444 tone_freq=288 attack=0.0128 hold=0.161
    tone_decay=0.731
82 shaken gain=0.278 pan=0.2
  Beads pitch=6500 spread=0.75 ring=1.2 density=14000 swell=0.026 hold=0.008 rest=-13
    decay=0.35 brightness=0.5 lows=0.12 vel_tone=0.55 chance=0.5
CASTANETS wood
  Wood model=Claves hardness=0.32 decay=0.25 damping=0.25 brightness=0.75 noise=0.7
    vel_hardness=1 variation=0.4 width=0.2
85 CASTANETS gain=0.291 note=92 pan=-0.1
86 hand gain=0.244
  Skin pitch=84 hardness=0.6 position=0.45 decay=0.9 damping=0.35 press=0.4 slap=0.6
    slap_color=700 slap_length=60 air=0.1 air_pitch=50 bend=1 vel_tone=0.6
87 hand gain=0.56
  Skin pitch=84 hardness=0.6 position=0.45 decay=1.6 damping=0.35 slap=0.6 slap_color=700
    slap_length=70 air=0.1 air_pitch=50 bend=1 vel_tone=0.6
";

/// The TR-808's.
const ANALOG: &str = "
37 one gain=0.3188 reverb=0.6
  Drum tone_type=Two_modes tone_ratio=3.66 tone_mix=0.9 tone_freq=455 tone_decay=0.04
    sweep=0 click=0.6 click_color=3000 drive=0.45 vel_tone=0.15 variation=0.05 width=0.1
39 one gain=0.3009
  Drum tone_level=0 click=0.045 noise_level=1 noise_color=1920 noise_res=0.223
    noise_decay=0.132 noise_tail=0.991 strikes=4 strike_gap=8.21 variation=0.1 width=0.5
    vel_tone=0.15 strike_swell=0.146 noise_sweep=-6.78 drive=0.375
ANALOG_CONGA one
  Drum tone_type=Two_modes tone_freq=263 tone_mix=0.00149 tone_ratio=1.6 tone_decay=0.335
    sweep=1.66 sweep_time=0.00401 click=0.0326 click_color=1870 vel_tone=0.15 drive=0.138
    keytrack=1
62 ANALOG_CONGA gain=0.6138 note=64.68 pan=-0.15
63 ANALOG_CONGA gain=0.7557 note=57 pan=-0.15
64 ANALOG_CONGA gain=0.9082 note=51.24 pan=-0.15
70 one gain=0.2322 pan=0.2
  Drum tone_level=0 click=0 noise_level=1 noise_filter=High_pass noise_color=7500
    noise_res=0.15 noise_decay=0.045 attack=0.003 hold=0.004 vel_tone=0.15 variation=0.08
    width=0.15
75 one gain=0.116 pan=0.1
  Drum tone_type=Two_modes sweep=0 tone_freq=2220 tone_mix=0.00181 tone_decay=0.02
    click=0.362 vel_tone=0.186 click_color=6740 hold=0.0185
";

/// The TR-909's.
const DANCE: &str = "
37 one gain=0.3947 reverb=0.6
  Drum tone_type=Two_modes tone_ratio=1.9 tone_mix=0.8 tone_freq=880 tone_decay=0.035
    sweep=0 click=0.8 click_color=2600 noise_level=0.15 noise_color=3000 noise_decay=0.02
    drive=0.4 vel_tone=0.3 variation=0.08
39 one gain=0.3973
  Drum tone_level=0 click=0 noise_level=1 noise_color=1350 noise_res=0.28 noise_decay=0.1
    noise_tail=0.8 strikes=4 strike_swell=0.15 drive=0.25 width=0.5 vel_tone=0.3
    variation=0.12
";

const ORCHESTRA: &str = "
39 CASTANETS gain=0.2285 note=92 pan=-0.1 name=Castanets
# Many grains, for as long as the key is held.
88 one gain=0.456 one_shot=false name=Applause
  Drum tone_level=0 click=0 noise_level=1 noise_color=1300 noise_res=0.399 noise_decay=1.64
    attack=0.0167 density=0.874 grain=2.65 variation=0.7 play=Held width=1 vel_tone=0.1
    noise_tail=0.175
";
