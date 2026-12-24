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
27 one gain=0.262
  Drum tone_type=Two_modes tone_ratio=3 tone_mix=1 tone_freq=90 tone_decay=0.0807 sweep=60
    sweep_time=0.00602 click=0.659 click_color=832 noise_level=0.496 noise_color=4000
    noise_decay=0.005 vel_tone=0.2 hold=0.00718 drive=0.124
28 one gain=0.585
  Drum tone_level=0.0933 click=0.737 click_color=1000 noise_level=1 noise_color=4190
    noise_res=0.122 noise_sweep=-5.5 noise_decay=0.482 hold=0.02 strikes=2 strike_gap=8.55
    strike_swell=0.162 noise_tail=0.0378 strike_rush=0.669 vel_tone=0.55 drive=0.12
    tone_freq=84.6 tone_decay=0.397 tone_mix=0.726
# The hand moves the record on and back within the length of a stroke.
29 slide gain=0.328
  Drum tone_type=Two_modes tone_ratio=2 tone_mix=0.499 tone_freq=79.3 sweep=0 click=0
    tone_decay=0.0133 tone_level=0.971 noise_level=0.351 noise_color=316 noise_res=0.179
    noise_decay=0.0648 attack=0.00275 hold=0.0677 drive=0.465 vel_tone=0.55
  Bend count=2 level1=-0.517 time1=0.108 curve1=-2 level2=-0.73 time2=0.0244 curve2=-3
30 slide gain=0.408
  Drum tone_type=Two_modes tone_ratio=2 tone_mix=0.0803 tone_freq=60 sweep=0 click=0
    tone_decay=0.0219 tone_level=0.863 noise_level=0.245 noise_color=640 noise_res=0.32
    noise_decay=0.0931 attack=0.00557 hold=0.0629 drive=0.0528 vel_tone=0.55
  Bend count=2 level1=0.321 time1=0.0262 curve1=-2 level2=0.506 time2=0.12 curve2=-2
31 one gain=0.429
  Drum tone_type=Wood tone_freq=1880 tone_mix=0.748 tone_decay=0.0564 sweep=0 click=0.704
    click_color=9110 noise_level=0.523 noise_color=4190 noise_res=0.273 noise_decay=0.0527
    noise_tail=0.269 tone_level=0.717 vel_tone=0.55 drive=0.207 hold=0.00441
32 one gain=0.667 reverb=0.3
  Drum tone_level=0.234 tone_type=Two_modes tone_ratio=6.69 tone_mix=0.34 tone_freq=360
    tone_decay=0.0161 sweep=0 click=0.662 click_color=1600 vel_tone=0.386 noise_level=0.476
    noise_color=500 noise_decay=0.0359
33 one gain=0.161 reverb=0.3
  Drum tone_type=Wood tone_freq=987 tone_mix=1 tone_decay=0.0211 sweep=0 click=0.507
    click_color=8250 noise_level=0.935 noise_color=6700 noise_decay=0.00611 tone_level=0.874
    noise_res=0 noise_tail=0.0733 vel_tone=0.408 drive=0.0042 hold=0.0044
34 two gain=0.489 reverb=0.3
  Drum tone_type=Two_modes sweep=0 click=0.555 tone_freq=5560 tone_ratio=1.89 tone_mix=0.129
    tone_decay=0.646 click_color=3260 noise_level=0.303 noise_color=11800 noise_decay=0.0731
    vel_tone=0.331
  Top tone_type=Two_modes sweep=0 click=0 tone_level=0.05 tone_freq=2080 tone_ratio=5.85
    tone_mix=0.658 tone_decay=0.605 vel_tone=0.361
  Air cutoff=18600
35 two gain=0.624 reverb=0.25
  Drum tone_type=Two_modes tone_freq=38 tone_ratio=2.73 tone_mix=0.0627 tone_decay=0.552
    sweep=24 sweep_time=0.0284 click=0 drive=0.342 vel_tone=0.5 variation=0.12
  Top tone_level=0.106 tone_freq=102 tone_mix=0.455 tone_decay=0.0225 sweep=1
    sweep_time=0.01 noise_level=0.452 noise_color=5700 noise_res=0 noise_decay=0.138
    noise_tail=0.44 click=0.594 click_color=5350 vel_tone=0.8 variation=0.12
  Air cutoff=3000
# The tone falls nearly two octaves in its first 30 ms: that and the beater are what a
# small speaker has of it.
36 two gain=0.499 reverb=0.25
  Drum tone_type=Two_modes tone_freq=55.4 tone_ratio=2.54 tone_mix=0.0866 tone_decay=0.499
    sweep=21 sweep_time=0.0308 noise_level=0.5 noise_filter=Low_pass noise_color=80
    noise_res=0 noise_decay=0.364 click=0 drive=0.000126 vel_tone=0.5 variation=0.12
  Top tone_level=0.151 tone_freq=260 tone_mix=0.781 tone_decay=0.0463 sweep=8.8
    sweep_time=0.01 noise_level=0.345 noise_color=3740 noise_res=0 noise_decay=0.194
    noise_tail=0.00779 click=0.262 click_color=7000 vel_tone=0.8 variation=0.12
  Air cutoff=4330
37 one gain=0.272
  Drum tone_level=0.33 tone_type=Wood tone_freq=946 tone_mix=0.632 tone_decay=0.0845 sweep=0
    click=0.495 click_color=4460 noise_level=0.905 noise_color=1720 noise_decay=0.215
    noise_res=0.014 noise_tail=0.454 vel_tone=0.55 drive=0.247 hold=0.018
# The crack first, the body of the shell some 6 ms after it.
SNARE two
  Drum tone_freq=181 tone_mix=0.495 tone_decay=0.551 tone_level=0.61 sweep=5.28
    sweep_time=0.00936 noise_level=0.857 noise_color=6250 noise_res=0 noise_decay=0.214
    noise_tail=0.827 rattle=0.415 click=0.149 click_color=3460 vel_tone=0.65 drive=0.359
  Top tone_type=Two_modes tone_level=0.879 tone_freq=205 tone_mix=0.275 tone_decay=0.0598
    sweep=0.409 noise_level=0.885 noise_color=588 noise_res=0.115 noise_decay=0.263 click=0
    vel_tone=0.7 sweep_time=0.01 attack=0.00566
  Air cutoff=4910
38 SNARE gain=0.291
39 one gain=0.703
  Drum tone_level=0 click=0.0877 noise_level=1 noise_color=1890 noise_res=0.0638
    noise_sweep=-11.2 noise_decay=0.0719 noise_tail=0.914 strikes=4 strike_gap=8.97
    drive=0.409 width=0.6 strike_swell=0.548 strike_rush=-1 click_color=1300 vel_tone=0.55
SNARE_2 two
  Drum tone_freq=196 tone_mix=0.628 tone_decay=0.581 tone_level=0.663 sweep=3.19
    sweep_time=0.024 noise_level=0.517 noise_color=3370 noise_res=0 noise_decay=0.194
    noise_tail=0.942 rattle=0.309 click=0.521 click_color=3430 vel_tone=0.65 drive=0.0838
  Top tone_type=Two_modes tone_level=0.869 tone_freq=216 tone_mix=0.18 tone_decay=0.0878
    sweep=0 noise_level=0.941 noise_color=814 noise_res=0.025 noise_decay=0.27 click=0
    vel_tone=0.7 sweep_time=0.01 attack=0.00597
  Air cutoff=7560
40 SNARE_2 gain=0.264
# 42, 44 and 46 cut each other off: that is the group GM gives these keys.
HAT one
  Drum tone_level=0.275 tone_type=Bell tone_freq=331 tone_mix=0.61 tone_decay=0.4 sweep=0
    click=0.454 click_color=2450 metal_level=1 metal_freq=699 metal_color=11600
    metal_decay=0.328 metal_damp=0.223 metal_sizzle=0.855 hold=0.0378 metal_bloom=0.528
    noise_level=0.732 noise_color=3540 noise_decay=0.0795 vel_tone=0.55 width=0.6
42 HAT gain=0.0908 pan=0.3 reverb=0.5
HAT_FOOT one
  Drum tone_level=0.432 tone_type=Bell tone_freq=320 tone_mix=0.471 tone_decay=0.253 sweep=0
    click=0.459 metal_level=1 metal_freq=1040 metal_color=14000 metal_decay=0.3
    metal_damp=0.207 metal_sizzle=0.376 attack=0.008 hold=0.0201 metal_bloom=0.651
    noise_level=0.366 noise_color=1500 noise_decay=0.181 click_color=4340 vel_tone=0.582
    width=0.6
44 HAT_FOOT gain=0.129 pan=0.3 reverb=0.5
HAT_OPEN one
  Drum tone_level=0.422 tone_type=Bell tone_freq=315 tone_mix=0.683 tone_decay=1.05 sweep=0
    click=0.561 click_color=6110 metal_level=1 metal_freq=421 metal_color=8480
    metal_decay=4.24 metal_damp=0.446 metal_bloom=0.455 metal_sizzle=0.918 hold=0.00632
    play=Damped damp_time=0.12 noise_level=0.506 noise_color=5720 noise_decay=0.283
    vel_tone=0.55 noise_tail=0.213 width=0.6
46 HAT_OPEN gain=0.0856 pan=0.3 reverb=0.5
49 one gain=0.237 pan=0.25 reverb=0.8
  Drum tone_level=0 metal_level=1 metal_freq=430 metal_color=5130 metal_decay=5
    metal_damp=0.0662 metal_bloom=0.374 metal_sizzle=0.794 hold=0.05 click=0.545
    click_color=2780 width=0.6 noise_level=0.723 noise_color=1570 noise_decay=0.8
    vel_tone=0.55 noise_tail=1
RIDE one
  Drum tone_level=0 metal_level=0.25 metal_freq=757 metal_color=3170 metal_decay=3.3
    metal_damp=0.213 noise_level=0.45 noise_filter=High_pass noise_color=4350
    noise_decay=0.329 click=0.573 click_color=5500 width=0.4 metal_bloom=0.143
    metal_sizzle=0.415 hold=0.0168 vel_tone=0.55
51 RIDE gain=0.304 pan=-0.25 reverb=0.8
52 one gain=0.184 pan=-0.35 reverb=0.8
  Drum tone_level=0 metal_level=1 metal_freq=392 metal_color=4920 metal_decay=3.37
    metal_damp=0.436 metal_bloom=1 metal_sizzle=0.874 hold=0.034 click=0.351
    click_color=4820 width=0.6 noise_level=0.943 noise_color=3400 noise_decay=0.277
    vel_tone=0.55 noise_tail=0.342
53 one gain=0.337 pan=-0.25 reverb=0.8
  Drum tone_level=0.286 tone_type=Bell tone_freq=2900 tone_mix=0.0858 tone_decay=1.06
    sweep=0 metal_level=0.35 metal_freq=791 metal_color=3610 metal_decay=4.13
    metal_damp=0.468 noise_level=0.281 noise_filter=High_pass noise_color=2660
    noise_decay=0.293 click=0.53 click_color=10700 width=0.4 metal_bloom=0.16
    metal_sizzle=0.459 hold=0.0147 vel_tone=0.55
54 one gain=0.269 pan=0.1
  Drum tone_level=0 click=0.118 click_color=7460 metal_level=1 metal_type=Jingles
    metal_freq=5000 metal_decay=0.555 metal_spread=0.809 metal_damp=0.335 noise_level=0.932
    noise_color=12400 noise_res=0.2 noise_decay=0.382 density=0.936 grain=0.349
    vel_tone=0.55
55 one gain=0.15 pan=0.1 reverb=0.8
  Drum tone_level=0 metal_level=1 metal_freq=673 metal_color=6410 metal_decay=1.26
    metal_damp=0.034 metal_bloom=1 metal_sizzle=0.622 click=0.544 click_color=8140 width=0.6
    hold=0.0441 noise_level=0.705 noise_color=2510 noise_decay=0.4 vel_tone=0.55
    noise_tail=0.661
56 two gain=0.267 pan=0.2
  Drum tone_type=Two_modes sweep=0 click=0 tone_freq=471 tone_ratio=5.3 tone_mix=0.917
    tone_decay=0.445 noise_level=0.573 noise_color=2930 noise_decay=0.188 vel_tone=0.55
    drive=0.174
  Top tone_type=Two_modes sweep=0 click=0 tone_level=0.128 tone_freq=579 tone_ratio=3.55
    tone_mix=0.793 tone_decay=0.272 vel_tone=0.55 noise_level=0.499 noise_color=5740
    noise_decay=0.112
  Air cutoff=9550
57 one gain=0.206 pan=-0.3 reverb=0.8
  Drum tone_level=0 metal_level=1 metal_freq=450 metal_color=5350 metal_decay=3.96
    metal_damp=0.0294 metal_bloom=0.99 metal_sizzle=1 hold=0.0449 click=0.215
    click_color=12000 width=0.6 noise_level=0.768 noise_color=1500 noise_decay=0.8
    vel_tone=0.55 noise_tail=1
58 one gain=0.302 pan=-0.2
  Drum tone_level=0.202 tone_type=Wood tone_freq=1010 tone_mix=0.108 tone_decay=0.463
    sweep=0 click=0 noise_level=1 noise_color=4920 noise_res=0.224 noise_decay=0.337
    noise_tail=0.807 strikes=28 strike_gap=31.3 strike_swell=-0.281 strike_rush=-0.405
    noise_sweep=1.28 vel_tone=0.55 drive=0.0265
59 one gain=0.173 pan=0.3 reverb=0.8
  Drum tone_level=0 metal_level=0.25 metal_freq=679 metal_color=2320 metal_decay=3.01
    metal_damp=0.119 noise_level=0.85 noise_filter=High_pass noise_color=5160
    noise_decay=0.4 click=0.452 click_color=8790 width=0.4 metal_bloom=0.162
    metal_sizzle=0.925 hold=0.0357 vel_tone=0.55
BONGO pair
  Drum tone_freq=701 tone_mix=0.443 tone_decay=0.396 sweep=0.273 sweep_time=0.0127
    noise_level=0.542 noise_color=736 noise_res=0.05 noise_decay=0.184 click=0 drive=0.0344
    width=0.25 noise_tail=0.271 vel_tone=0.55 keytrack=1
  Top tone_level=0.0258 tone_freq=2680 tone_mix=0.604 tone_decay=0.0911 sweep=2
    noise_level=0.191 noise_color=3330 noise_res=0 noise_decay=0.00642 click=0.176
    click_color=4320 width=0.25 vel_tone=0.624 keytrack=1
60 BONGO gain=0.294 note=60.39 pan=0.2
61 BONGO gain=0.36 note=53.66 pan=0.2
62 one gain=0.327 pan=-0.15
  Drum tone_freq=432 tone_mix=0.491 tone_decay=0.133 sweep=13.4 sweep_time=0.0879
    click=0.258 click_color=7050 noise_level=0.936 noise_color=675 noise_res=0.257
    noise_decay=0.12 vel_tone=0.55 drive=0.443 noise_tail=0.297
CONGA pair
  Drum tone_freq=271 tone_mix=0.501 tone_decay=0.978 sweep=3.55 sweep_time=0.0157
    noise_level=0.628 noise_color=293 noise_res=0.05 noise_decay=0.12 click=0.237
    drive=0.492 width=0.25 vel_tone=0.55 keytrack=1
  Top tone_level=0 noise_level=0.192 noise_color=937 noise_res=0 noise_decay=0.0876
    click=0.05 click_color=991 width=0.25 vel_tone=0.55 keytrack=1
63 CONGA gain=0.377 note=58.1 pan=-0.15
64 CONGA gain=0.464 note=55.9 pan=-0.15
TIMBALE pair
  Drum tone_freq=225 tone_mix=0.189 tone_decay=0.547 sweep=1.14 sweep_time=0.0346
    noise_level=0.581 noise_color=983 noise_res=0.05 noise_decay=0.386 click=0.135
    drive=0.123 width=0.25 noise_tail=0.378 vel_tone=0.55 keytrack=1
  Top tone_type=Bell tone_level=0.363 tone_freq=655 tone_mix=0.886 tone_decay=0.757 sweep=2
    noise_level=0.285 noise_color=1800 noise_res=0 noise_decay=0.0804 click=0.415
    click_color=8270 width=0.25 vel_tone=0.55 keytrack=1
65 TIMBALE gain=0.417 note=59.47 pan=-0.2
66 TIMBALE gain=0.492 note=54.47 pan=-0.2
AGOGO pair
  Drum tone_type=Two_modes sweep=0 tone_freq=1250 tone_ratio=5.13 tone_mix=0.826
    tone_decay=0.839 noise_level=0.598 noise_color=9210 click=0.534 click_color=2970
    vel_tone=0.55 keytrack=1
  Top tone_type=Two_modes sweep=0 click=0 tone_level=0.585 tone_freq=4660 tone_ratio=1.74
    tone_mix=0.46 tone_decay=0.263 vel_tone=0.55 noise_level=0.24 noise_color=3660
    noise_decay=0.264 keytrack=1
67 AGOGO gain=0.17 note=60.16 pan=0.2
68 AGOGO gain=0.179 note=53.14 pan=0.2
69 one gain=0.27 pan=0.2
  Drum tone_level=0 click=0 noise_level=1 noise_filter=High_pass noise_color=5990
    noise_res=0.0116 noise_decay=0.0532 attack=0.0161 hold=0.0288 density=0.961 grain=0.561
    vel_tone=0.55 noise_tail=0.267
70 one gain=0.228 pan=0.2
  Drum tone_level=0 click=0 noise_level=1 noise_filter=High_pass noise_color=10400
    noise_res=0.301 noise_decay=0.0503 attack=0.0148 density=0.806 grain=0.644 hold=0.0408
    vel_tone=0.55
# A pea whistle: two stages that go round shake its pitch 80 times a second.
71 slide gain=0.463 pan=0.1
  Drum tone_type=Two_modes tone_ratio=2 tone_mix=0.13 tone_freq=3030 sweep=-1
    sweep_time=0.01 click=0 tone_decay=0.0245 noise_level=0.121 noise_color=9000
    noise_res=0.2 noise_decay=0.0659 attack=0.00344 hold=0.102 vel_tone=0.1
  Bend count=2 loop=1 level1=0.0439 level2=-0.03 time1=0.0061 time2=0.0061 curve1=0 curve2=0
72 slide gain=0.362 pan=0.1
  Drum tone_type=Two_modes tone_ratio=2 tone_mix=0.0414 tone_freq=2780 sweep=-1
    sweep_time=0.01 click=0 tone_decay=0.12 noise_level=0.0368 noise_color=6910
    noise_res=0.2 noise_decay=0.1 attack=0.005 hold=0.3 vel_tone=0.1
  Bend count=2 loop=1 level1=0.04 level2=-0.04 time1=0.0063 time2=0.0063 curve1=0 curve2=0
73 one gain=0.674 pan=-0.2
  Drum tone_level=0 click=0.307 click_color=6870 noise_level=1 noise_color=3320
    noise_res=0.335 noise_decay=0.0387 strikes=9 strike_gap=3.18 strike_rush=-0.799
    noise_sweep=-1.11 noise_tail=0.594 strike_swell=0.284 vel_tone=0.55 drive=0.331
74 one gain=0.174 pan=-0.2
  Drum tone_level=0 click=0.178 click_color=1600 noise_level=1 noise_color=3170
    noise_res=0.17 noise_decay=0.103 strikes=32 strike_gap=11.4 strike_swell=-0.329
    strike_rush=0.152 noise_sweep=-2.91 noise_tail=0.956 vel_tone=0.55 drive=0.504
75 one gain=0.43 pan=0.1
  Drum tone_type=Wood tone_freq=2170 tone_mix=0 tone_decay=0.12 sweep=0 click=0.0634
    click_color=12000 hold=0.00622 noise_level=0.118 noise_color=5120 noise_decay=0.0306
    tone_level=0.954 noise_res=0.145 noise_tail=0.014 vel_tone=0.55 drive=0.146
BLOCK pair
  Drum tone_type=Two_modes sweep=0 tone_freq=650 tone_ratio=1.97 tone_mix=0.558
    tone_decay=0.247 noise_level=0.572 noise_color=2690 noise_decay=0.15 click=0.1
    click_color=2640 vel_tone=0.55 drive=0.144 keytrack=1
  Top tone_type=Two_modes sweep=0 click=0 tone_level=0.257 tone_freq=569 tone_ratio=2.42
    tone_mix=0.314 tone_decay=0.702 noise_level=0.457 noise_color=2380 noise_decay=0.205
    vel_tone=0.55 keytrack=1
76 BLOCK gain=0.33 note=59.55 pan=-0.25
77 BLOCK gain=0.356 note=54.48 pan=-0.25
78 one gain=0.737 pan=0.15
  Drum tone_type=Two_modes tone_ratio=1.98 tone_mix=0.458 sweep=-7.94 sweep_time=0.0193
    click=0 noise_level=0.067 noise_color=742 noise_decay=0.0212 drive=0.179 vel_tone=0.349
    tone_freq=616 attack=0.00728 hold=0.11 tone_decay=0.892
79 one gain=1.05 pan=0.15
  Drum tone_type=Two_modes tone_ratio=1.95 tone_mix=0.348 sweep=-1.81 sweep_time=0.00823
    click=0 drive=0.376 vel_tone=0.444 tone_freq=288 attack=0.0128 hold=0.161
    tone_decay=0.731
80 two gain=0.47 pan=-0.2
  Drum tone_type=Two_modes sweep=0 tone_freq=2160 tone_ratio=5.18 tone_mix=0.978
    tone_decay=0.477 tone_level=0.21 click=0.538 click_color=9000 metal_level=0.05
    metal_type=Triangle metal_freq=1310 metal_decay=0.171 metal_damp=0.246 noise_level=0.474
    noise_filter=High_pass noise_color=7980 vel_tone=0.55
  Top tone_type=Two_modes sweep=0 click=0 tone_level=0.136 tone_freq=5960 tone_ratio=1.77
    tone_mix=0.883 tone_decay=0.727 vel_tone=0.55
81 two gain=0.521 pan=-0.2
  Drum tone_type=Two_modes sweep=0 tone_freq=2160 tone_ratio=5.18 tone_mix=0.808
    tone_decay=1.72 tone_level=0.21 click=0.49 click_color=9000 metal_level=0.0999
    metal_type=Triangle metal_freq=1790 metal_decay=2.49 metal_damp=0.147 noise_level=0.445
    noise_filter=High_pass noise_color=8440 vel_tone=0.55
  Top tone_type=Two_modes sweep=0 click=0 tone_level=0.418 tone_freq=5960 tone_ratio=1.77
    tone_mix=0.908 tone_decay=0.834 vel_tone=0.55
82 one gain=0.24 pan=0.2
  Drum tone_level=0 click=0 noise_level=1 noise_filter=High_pass noise_color=8470
    noise_res=0.319 noise_decay=0.136 attack=0.0326 hold=0.00802 grain=0.504 vel_tone=0.55
    noise_tail=0.263
83 one gain=0.181 pan=0.1
  Drum tone_level=0 click=0.103 metal_level=1 metal_type=Bells metal_freq=2340
    metal_spread=0.574 metal_decay=1.49 metal_damp=0 noise_level=0.587 noise_decay=0.158
    attack=0.00346 hold=0.175 density=0.584 width=0.6 noise_color=8020 vel_tone=0.55
    grain=0.621
84 one gain=0.41
  Drum tone_level=0 click=0 metal_level=1 metal_type=Bells metal_freq=3040 metal_spread=0.83
    metal_decay=6 metal_damp=0.00143 strikes=28 strike_gap=20.2 strike_swell=1
    strike_rush=0.528 width=0.6 vel_tone=0.55 attack=0.000532
CASTANETS one
  Drum tone_type=Wood tone_freq=1930 tone_mix=0.938 tone_decay=0.015 sweep=0 click=0.665
    click_color=2480 noise_level=0.142 noise_color=4150 noise_decay=0.0453 strikes=2
    strike_gap=4.46 strike_swell=0.358 vel_tone=0.608
85 CASTANETS gain=0.67 pan=-0.1
86 one gain=0.658
  Drum tone_type=Two_modes tone_ratio=3.35 tone_mix=0.881 tone_freq=72 tone_decay=0.471
    sweep=0.605 sweep_time=0.0384 click=0 noise_level=0.42 noise_color=150 noise_decay=0.271
    hold=0.01 drive=0.342 noise_res=0.377 vel_tone=0.55 noise_tail=0.699
87 pair gain=0.757 note=57
  Drum tone_freq=92.2 tone_mix=0 tone_decay=2.07 sweep=1.89 sweep_time=0.0403
    noise_level=0.0616 noise_color=174 noise_res=0.05 noise_decay=0.349 click=0.151
    drive=0.0703 width=0.25 noise_tail=0.603 vel_tone=0.55 keytrack=1
  Top tone_level=0.276 tone_freq=211 tone_mix=0.763 tone_decay=0.8 sweep=2
    noise_level=0.0359 noise_color=700 noise_res=0 noise_decay=0.00736 click=0.166
    click_color=8130 width=0.25 vel_tone=0.552 keytrack=1
TOM two
  Drum tone_freq=98.3 tone_mix=0.211 tone_decay=1.75 sweep=11.5 sweep_time=0.00993
    noise_level=0.765 noise_color=214 noise_res=0.05 noise_decay=0.17 click=0.0712
    drive=0.424 vel_tone=0.55 keytrack=1
  Top tone_level=0.365 tone_freq=300 tone_mix=0.218 tone_decay=0.479 sweep=2
    noise_level=0.573 noise_color=7620 noise_res=0 noise_decay=0.126 click=0.45
    click_color=2530 vel_tone=0.55 keytrack=1
  Air cutoff=4070
41 TOM gain=0.547 note=48.2 pan=-0.3
43 TOM gain=0.485 note=52.2 pan=-0.3
45 TOM gain=0.436 note=54.8
  Drum tone_decay=1.52
47 TOM gain=0.392 note=57.3
  Drum tone_decay=1.52
48 TOM gain=0.368 note=59.7 pan=0.25
  Drum tone_decay=1.29
50 TOM gain=0.329 note=62.2 pan=0.25
  Drum tone_decay=1.29
";

/// The Standard kit in a room: the shells ring longer, and more of them goes to the
/// reverb.
const ROOM: &str = "
ROOM_KICK two
  Drum tone_type=Two_modes tone_freq=47 tone_ratio=2.78 tone_mix=0.6 tone_decay=0.455
    sweep=3.53 sweep_time=0.0154 noise_level=0.215 noise_color=1500 noise_res=0
    noise_decay=0.244 click=0 drive=0.4 vel_tone=0.558 variation=0.12
  Top tone_level=0.118 tone_freq=84.7 tone_mix=0.457 tone_decay=0.0496 sweep=3.5
    sweep_time=0.01 noise_level=0.787 noise_color=6000 noise_res=0 noise_decay=0.006
    noise_tail=0.381 click=0.09 click_color=2280 vel_tone=0.8 variation=0.12
  Air cutoff=3000
35 ROOM_KICK gain=0.628 reverb=0.4
36 ROOM_KICK gain=0.66 reverb=0.4
  Drum tone_freq=52.2 tone_decay=0.379
  Top click=0.15
38 SNARE gain=0.304 reverb=1.6
  Drum noise_decay=0.268 noise_tail=0.9
  Top noise_decay=0.342
40 SNARE_2 gain=0.262 reverb=1.6
  Drum noise_decay=0.242 noise_tail=0.9
  Top noise_decay=0.351
41 TOM gain=0.517 note=48.2 pan=-0.3 reverb=1.6
  Drum tone_decay=1.92 noise_decay=0.272
43 TOM gain=0.456 note=52.2 pan=-0.3 reverb=1.6
  Drum tone_decay=1.92 noise_decay=0.272
45 TOM gain=0.417 note=54.8 reverb=1.6
  Drum tone_decay=1.67 noise_decay=0.272
47 TOM gain=0.368 note=57.3 reverb=1.6
  Drum tone_decay=1.67 noise_decay=0.272
48 TOM gain=0.349 note=59.7 pan=0.25 reverb=1.6
  Drum tone_decay=1.42 noise_decay=0.272
50 TOM gain=0.317 note=62.2 pan=0.25 reverb=1.6
  Drum tone_decay=1.42 noise_decay=0.272
";

/// Deep and long, for loud music.
const POWER: &str = "
POWER_KICK two
  Drum tone_type=Two_modes tone_freq=60.7 tone_ratio=1.83 tone_mix=0 tone_decay=0.66
    sweep=18.2 sweep_time=0.00613 noise_level=0.046 noise_filter=Low_pass noise_color=231
    noise_res=0 noise_decay=0.133 click=0 drive=0.4 vel_tone=0.5 variation=0.12
  Top tone_level=0.1 tone_freq=260 tone_mix=0.774 tone_decay=0.228 sweep=14.5
    sweep_time=0.01 noise_level=0.38 noise_color=6000 noise_res=0 noise_decay=0.242
    noise_tail=0.561 click=0.356 click_color=6240 vel_tone=0.8 variation=0.12
  Air cutoff=6850
35 POWER_KICK gain=0.57 reverb=0.25
36 POWER_KICK gain=0.591 reverb=0.25
  Drum tone_freq=67.4 tone_decay=0.6
  Top click=0.509
38 two gain=0.318
  Drum tone_freq=209 tone_mix=0.229 tone_decay=0.517 tone_level=0.317 sweep=5.93
    sweep_time=0.0133 noise_level=1 noise_color=7710 noise_res=0 noise_decay=0.5
    noise_tail=0.594 rattle=0.332 click=0.129 click_color=1610 vel_tone=0.65 drive=0.399
  Top tone_type=Two_modes tone_level=0.865 tone_freq=173 tone_mix=0.414 tone_decay=0.0503
    sweep=0.182 noise_level=0.991 noise_color=882 noise_res=0.0327 noise_decay=0.294 click=0
    vel_tone=0.715 sweep_time=0.01 attack=0.00908
  Air cutoff=7440
40 two gain=0.243
  Drum tone_freq=220 tone_mix=1 tone_decay=0.6 tone_level=0.867 sweep=7.63 sweep_time=0.0122
    noise_level=0.978 noise_color=1500 noise_res=0 noise_decay=0.486 noise_tail=0.99
    rattle=0.386 click=0.193 click_color=1440 vel_tone=0.65 drive=0.0708
  Top tone_type=Two_modes tone_level=0.865 tone_freq=167 tone_mix=0.593 tone_decay=0.0324
    sweep=4.62 noise_level=1 noise_color=4950 noise_res=0.073 noise_decay=0.3 click=0
    vel_tone=0.7 sweep_time=0.01 attack=0.00655
  Air cutoff=7750
POWER_TOM two
  Drum tone_freq=123 tone_mix=0.0818 tone_decay=1.39 sweep=7.76 noise_level=0.483
    noise_color=176 noise_res=0.05 noise_decay=0.4 click=0.352 drive=0.149 vel_tone=0.56
    keytrack=1
  Top tone_level=0.16 tone_freq=278 tone_mix=0.658 tone_decay=0.0926 sweep=2
    noise_level=0.482 noise_color=2130 noise_res=0 noise_decay=0.183 click=0.328
    click_color=3050 vel_tone=0.55 keytrack=1
  Air cutoff=9080
41 POWER_TOM gain=0.527 note=48.1 pan=-0.3
43 POWER_TOM gain=0.521 note=50.6 pan=-0.3
45 POWER_TOM gain=0.521 note=54
  Drum tone_decay=1.21
47 POWER_TOM gain=0.505 note=57
  Drum tone_decay=1.21
48 POWER_TOM gain=0.522 note=59.2 pan=0.25
  Drum tone_decay=1.03
50 POWER_TOM gain=0.528 note=61.6 pan=0.25
  Drum tone_decay=1.03
";

/// Drums with a synthesizer's body: toms that fall by an octave, noise in everything.
const ELECTRONIC: &str = "
ELECTRIC_KICK two
  Drum tone_type=Two_modes tone_freq=50 tone_ratio=2.69 tone_mix=0.181 tone_decay=0.84
    sweep=22.2 sweep_time=0.0193 noise_level=0.0993 noise_color=117 noise_res=0
    noise_decay=0.0396 click=0 drive=0.0752 vel_tone=0.5 variation=0.12
  Top tone_level=0.273 tone_freq=49.8 tone_mix=0.325 tone_decay=0.113 sweep=6.81
    sweep_time=0.01 noise_level=0.276 noise_color=1410 noise_res=0 noise_decay=0.25
    noise_tail=0.101 click=0.0566 click_color=5320 vel_tone=0.8 variation=0.12
  Air cutoff=20500
35 ELECTRIC_KICK gain=0.493 reverb=0.25
36 ELECTRIC_KICK gain=0.437 reverb=0.25
  Drum tone_freq=58.8 tone_decay=0.6
  Top click=0.0808
38 two gain=0.294
  Drum tone_freq=166 tone_mix=0.139 tone_decay=0.516 tone_level=0.805 sweep=0.372
    sweep_time=0.00493 noise_level=0.971 noise_color=3520 noise_res=0 noise_decay=0.307
    noise_tail=0.3 rattle=0.191 click=0.438 click_color=3680 vel_tone=0.65 drive=0.381
  Top tone_type=Two_modes tone_level=0.908 tone_freq=140 tone_mix=0.0758 tone_decay=0.172
    sweep=5.92 noise_level=0.458 noise_color=667 noise_res=0.0394 noise_decay=0.0716 click=0
    vel_tone=0.7 sweep_time=0.01 attack=0.0108
  Air cutoff=12600
40 two gain=0.274
  Drum tone_freq=163 tone_mix=0.348 tone_decay=0.595 tone_level=0.885 sweep=2.93
    sweep_time=0.00436 noise_level=0.801 noise_color=2640 noise_res=0 noise_decay=0.303
    noise_tail=0.256 rattle=0.378 click=0 vel_tone=0.65 drive=0.358
  Top tone_type=Two_modes tone_level=0.966 tone_freq=221 tone_mix=0.163 tone_decay=0.235
    sweep=5.15 noise_level=0.809 noise_color=3470 noise_res=0.213 noise_decay=0.011 click=0
    vel_tone=0.7 sweep_time=0.01 attack=0.00768
  Air cutoff=14400
ELECTRIC_TOM two
  Drum tone_type=Two_modes tone_freq=97.9 tone_mix=0.144 tone_decay=3.44 sweep=13.5
    sweep_time=0.12 noise_level=0.956 noise_color=4520 noise_res=0.05 noise_decay=0.459
    click=0.268 drive=0.0117 tone_ratio=2.03 keytrack=1 noise_tail=0.803 vel_tone=0.45
  Top tone_level=0 noise_level=0.384 noise_color=5950 noise_res=0 noise_decay=0.373
    click=0.481 click_color=2950 keytrack=1 vel_tone=0.465
  Air cutoff=7830
41 ELECTRIC_TOM gain=0.332 note=54.2 pan=-0.3
43 ELECTRIC_TOM gain=0.312 note=55.9 pan=-0.3
45 ELECTRIC_TOM gain=0.296 note=57
  Drum tone_decay=2.99
47 ELECTRIC_TOM gain=0.281 note=58.8
  Drum tone_decay=2.99
48 ELECTRIC_TOM gain=0.278 note=62.6 pan=0.25
  Drum tone_decay=2.54
50 ELECTRIC_TOM gain=0.278 note=66.7 pan=0.25
  Drum tone_decay=2.54
# It grows for a second and ends at once.
52 one gain=0.0748 name=Reverse_Cymbal
  Drum tone_level=0 click=0 metal_level=1 metal_freq=420 metal_color=6000 metal_decay=0.22
    metal_damp=0.05 metal_bloom=0.4 attack=1.3 width=0.6 vel_tone=0.45
";

/// The TR-808: sines, six squares for metal, and hardly an answer to the velocity.
const ANALOG: &str = "
ANALOG_KICK one
  Drum tone_type=Two_modes tone_freq=47.1 tone_mix=0.399 tone_ratio=2.43 tone_decay=0.45
    sweep=20 sweep_time=0.0123 click=0.127 click_color=600 drive=0.383 vel_tone=0.27
    hold=0.0135
35 ANALOG_KICK gain=0.823 reverb=0.2
# The bass drum rings on; the first is the short one.
36 ANALOG_KICK gain=0.886 reverb=0.2
  Drum tone_freq=50.1 tone_decay=0.75
37 one gain=0.868 reverb=0.6
  Drum tone_type=Two_modes tone_ratio=3.66 tone_mix=0.9 tone_freq=455 tone_decay=0.04
    sweep=0 click=0.6 click_color=3000 drive=0.45 vel_tone=0.15 variation=0.05 width=0.1
38 one gain=0.376
  Drum tone_type=Two_modes sweep=2.44 tone_freq=156 tone_ratio=1.78 tone_mix=0.551
    tone_decay=0.127 click=0.304 noise_level=0.986 noise_filter=High_pass noise_color=1170
    noise_decay=0.211 vel_tone=0.15 sweep_time=0.00443 click_color=1850 noise_res=0.175
    noise_tail=0.0158 drive=0.0398
39 one gain=0.445
  Drum tone_level=0 click=0.045 noise_level=1 noise_color=1920 noise_res=0.223
    noise_decay=0.132 noise_tail=0.991 strikes=4 strike_gap=8.21 variation=0.1 width=0.5
    vel_tone=0.15 strike_swell=0.146 noise_sweep=-6.78 drive=0.375
40 one gain=0.377
  Drum tone_type=Two_modes sweep=4.13 tone_freq=178 tone_ratio=1.8 tone_mix=0.471
    tone_decay=0.102 click=0.254 noise_level=0.894 noise_filter=High_pass noise_color=1490
    noise_decay=0.196 vel_tone=0.18 sweep_time=0.00704 click_color=3740 noise_res=0.293
    noise_tail=0.0319 drive=0.0152
42 one gain=0.308 pan=0.2 reverb=0.5
  Drum tone_level=0 click=0.124 metal_level=1 metal_type=808 metal_color=11600
    metal_decay=0.119 metal_damp=0.18 vel_tone=0.15 noise_level=0.311 noise_filter=High_pass
    noise_color=5520 noise_decay=0.142 width=0.2 metal_freq=400 metal_spread=0.962
    click_color=4620
44 one gain=0.275 pan=0.2 reverb=0.5
  Drum tone_level=0 click=0.174 metal_level=1 metal_type=808 metal_color=8950
    metal_decay=0.628 metal_damp=0.132 vel_tone=0.15 width=0.2 metal_freq=502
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
ANALOG_CONGA one
  Drum tone_type=Two_modes tone_freq=263 tone_mix=0.00149 tone_ratio=1.6 tone_decay=0.335
    sweep=1.66 sweep_time=0.00401 click=0.0326 click_color=1870 vel_tone=0.15 drive=0.138
    keytrack=1
62 ANALOG_CONGA gain=0.415 note=64.68 pan=-0.15
63 ANALOG_CONGA gain=0.445 note=57 pan=-0.15
64 ANALOG_CONGA gain=0.607 note=51.24 pan=-0.15
70 one gain=0.368 pan=0.2
  Drum tone_level=0 click=0 noise_level=1 noise_filter=High_pass noise_color=7500
    noise_res=0.15 noise_decay=0.045 attack=0.003 hold=0.004 vel_tone=0.15 variation=0.08
    width=0.15
75 one gain=0.221 pan=0.1
  Drum tone_type=Two_modes sweep=0 tone_freq=2220 tone_mix=0.00181 tone_decay=0.02
    click=0.362 vel_tone=0.186 click_color=6740 hold=0.0185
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
37 one gain=0.936 reverb=0.6
  Drum tone_type=Two_modes tone_ratio=1.9 tone_mix=0.8 tone_freq=880 tone_decay=0.035
    sweep=0 click=0.8 click_color=2600 noise_level=0.15 noise_color=3000 noise_decay=0.02
    drive=0.4 vel_tone=0.3 variation=0.08
DANCE_SNARE two
  Drum tone_type=Two_modes tone_ratio=1.72 tone_mix=0.75 tone_freq=185 tone_decay=0.22
    sweep=7 click=0.6 click_color=3000 noise_level=0.55 noise_color=5200 noise_decay=0.32
    vel_tone=0.3 drive=0.2 variation=0.12
  Top tone_level=0 click=0 noise_level=0.45 noise_color=1700 noise_decay=0.13 vel_tone=0.3
  Air cutoff=14000
38 DANCE_SNARE gain=0.345
39 one gain=0.536
  Drum tone_level=0 click=0 noise_level=1 noise_color=1350 noise_res=0.28 noise_decay=0.1
    noise_tail=0.8 strikes=4 strike_swell=0.15 drive=0.25 width=0.5 vel_tone=0.3
    variation=0.12
40 DANCE_SNARE gain=0.324
  Drum tone_freq=215 tone_decay=0.15 noise_level=0.7 noise_color=6200 noise_decay=0.24
  Top noise_decay=0.09
DANCE_HAT one
  Drum tone_level=0 metal_level=1 metal_freq=820 metal_color=11500 metal_damp=0.1
    metal_bloom=0.3 metal_sizzle=0.6 click_color=6000 noise_level=0.35
    noise_filter=High_pass noise_color=9000 vel_tone=0.3 variation=0.15 metal_decay=0.19
    noise_decay=0.06 hold=0.006
42 DANCE_HAT gain=0.114 pan=0.2 reverb=0.5
44 DANCE_HAT gain=0.145 pan=0.2 reverb=0.5
  Drum metal_decay=0.15 noise_decay=0.05 hold=0.002 attack=0.004
46 DANCE_HAT gain=0.1 pan=0.2 reverb=0.5
  Drum metal_decay=1.6 noise_decay=0.6 hold=0.02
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
JAZZ_KICK two
  Drum tone_type=Two_modes tone_freq=44.4 tone_ratio=2.07 tone_mix=0.177 tone_decay=0.659
    sweep=22.4 sweep_time=0.0236 noise_level=0.5 noise_filter=Low_pass noise_color=80
    noise_res=0 noise_decay=0.377 click=0 drive=0.0496 vel_tone=0.5 variation=0.12
  Top tone_level=0.239 tone_freq=171 tone_mix=0.999 tone_decay=0.0775 sweep=15.6
    sweep_time=0.01 noise_level=0.217 noise_color=3420 noise_res=0 noise_decay=0.199
    noise_tail=0.314 click=0.231 click_color=5120 vel_tone=0.8 variation=0.12
  Air cutoff=3000
35 JAZZ_KICK gain=0.541 reverb=0.4
36 JAZZ_KICK gain=0.477 reverb=0.4
  Drum tone_freq=50.5 tone_decay=0.573
  Top click=0.33
38 SNARE_2 gain=0.221
  Drum tone_freq=186 noise_decay=0.213
  Top tone_freq=205
40 SNARE gain=0.259
";

/// Brushes: the tap, the slap and the swirl on the snare's skin, with the Jazz kit's
/// bass drums.
const BRUSH: &str = "
35 JAZZ_KICK gain=0.482 reverb=0.4
36 JAZZ_KICK gain=0.425 reverb=0.4
  Drum tone_freq=50.5 tone_decay=0.573
  Top click=0.33
38 two gain=0.14 name=Brush_Tap
  Drum tone_freq=190 tone_mix=0.463 tone_decay=0.306 tone_level=0.57 sweep=0.379
    sweep_time=0.00979 noise_level=0.84 noise_color=1760 noise_res=0 noise_decay=0.21
    noise_tail=0.636 rattle=0.283 click=0.312 click_color=2170 vel_tone=0.65 drive=0.112
  Top tone_level=0.989 tone_freq=271 tone_mix=0.598 tone_decay=0.232 sweep=6.87
    noise_level=0.437 noise_color=5180 noise_res=0.136 noise_decay=0.223 click=0
    vel_tone=0.73
  Air cutoff=11500
39 two gain=0.173 name=Brush_Slap
  Drum tone_freq=173 tone_mix=0.783 tone_decay=0.421 tone_level=0.979 sweep=0.725
    sweep_time=0.0108 noise_level=0.855 noise_color=2460 noise_res=0 noise_decay=0.417
    noise_tail=0.0923 rattle=0.234 click=0.893 click_color=4340 vel_tone=0.55 drive=0.0783
  Top tone_level=0 noise_level=0.0702 noise_color=5400 noise_res=0.129 noise_decay=0.0116
    click=0 vel_tone=0.55
  Air cutoff=7760
40 one gain=0.128 name=Brush_Swirl
  Drum tone_level=0.128 tone_freq=171 tone_mix=0.5 tone_decay=0.0652 sweep=2 click=0
    noise_level=0.8 noise_color=1000 noise_res=0.00219 noise_decay=0.572 attack=0.013
    hold=0.0113 density=0.803 grain=3.66 vel_tone=0.65 noise_sweep=-1.59 noise_tail=0.297
";

/// The orchestra's percussion. The hi-hats have moved down to make room for the
/// timpani, so the two groups of hi-hats are named here and the timpani's keys leave
/// theirs.
const ORCHESTRA: &str = "
27 HAT gain=0.0908 pan=0.3 reverb=0.5 group=1 name=Closed_Hi-Hat
28 HAT_FOOT gain=0.129 pan=0.3 reverb=0.5 group=1 name=Pedal_Hi-Hat
29 HAT_OPEN gain=0.0856 pan=0.3 reverb=0.5 group=1 name=Open_Hi-Hat
30 RIDE gain=0.304 pan=-0.25 reverb=0.8 group=0 name=Ride_Cymbal
CONCERT_DRUM two
  Drum tone_type=Two_modes tone_freq=34.5 tone_ratio=1.85 tone_mix=0.00969 tone_decay=0.69
    sweep=12.6 sweep_time=0.0589 noise_level=0.5 noise_color=80 noise_res=0 noise_decay=0.4
    click=0 drive=0.4 vel_tone=0.5 variation=0.12
  Top tone_level=0.197 tone_freq=189 tone_mix=0.456 tone_decay=0.0418 sweep=12.7
    sweep_time=0.01 noise_level=0.02 noise_color=1560 noise_res=0 noise_decay=0.0531
    noise_tail=0.444 click=0.0721 click_color=3140 vel_tone=0.8 variation=0.12
  Air cutoff=3000
35 CONCERT_DRUM gain=0.951 name=Concert_Bass_Drum_2
36 CONCERT_DRUM gain=0.899 name=Concert_Bass_Drum_1
  Drum tone_freq=38.3 tone_decay=0.6
CONCERT_SNARE two
  Drum tone_freq=237 tone_mix=0.14 tone_decay=0.6 tone_level=0.343 sweep=7.58
    sweep_time=0.00662 noise_level=0.459 noise_color=4700 noise_res=0 noise_decay=0.5
    noise_tail=0.562 rattle=0.484 click=0.207 click_color=2690 vel_tone=0.65 drive=0.312
  Top tone_type=Two_modes tone_level=0.956 tone_freq=197 tone_mix=0.283 tone_decay=0.14
    sweep=2.58 noise_level=0.562 noise_color=524 noise_res=0.31 noise_decay=0.3 click=0
    vel_tone=0.7 sweep_time=0.01 attack=0.00617
  Air cutoff=9430
38 CONCERT_SNARE gain=0.275 name=Concert_Snare
39 CASTANETS gain=0.67 pan=-0.1 name=Castanets
40 CONCERT_SNARE gain=0.275 name=Concert_Snare_2
TIMPANI kettle
  Bell model=Timpani hardness=0.823 position=0.628 decay=1.3 damping=0.383 brightness=0.518
    noise=0.0193 bend=0.26 vel_hardness=0.819 gain=0.8
  Stick tone_level=0 click=0.252 click_color=1680 noise_level=0.514 noise_color=333
    noise_decay=0.5 vel_tone=0.55
41 TIMPANI gain=0.381 note=41 group=0 name=Timpani_F
42 TIMPANI gain=0.379 note=42 group=0 name=Timpani_F_sharp
43 TIMPANI gain=0.275 note=43 group=0 name=Timpani_G
44 TIMPANI gain=0.273 note=44 group=0 name=Timpani_G_sharp
45 TIMPANI gain=0.268 note=45 group=0 name=Timpani_A
46 TIMPANI gain=0.264 note=46 group=0 name=Timpani_A_sharp
47 TIMPANI gain=0.262 note=47 group=0 name=Timpani_B
48 TIMPANI gain=0.258 note=48 group=0 name=Timpani_C
49 TIMPANI gain=0.25 note=49 group=0 name=Timpani_C_sharp
50 TIMPANI gain=0.249 note=50 group=0 name=Timpani_D
51 TIMPANI gain=0.243 note=51 group=0 name=Timpani_D_sharp
52 TIMPANI gain=0.243 note=52 group=0 name=Timpani_E
53 TIMPANI gain=0.239 note=53 group=0 name=Timpani_F
57 one gain=0.342 reverb=1.2 name=Concert_Cymbal_2
  Drum tone_level=0 metal_level=1 metal_freq=482 metal_color=7350 metal_decay=4.15
    metal_damp=0.375 metal_bloom=0.795 metal_sizzle=0.926 hold=0.08 click=0.328
    click_color=3260 width=0.8 noise_level=0.236 noise_color=1570 noise_decay=0.0336
    vel_tone=0.55 attack=0.000246
59 one gain=0.522 reverb=1.2 name=Concert_Cymbal_1
  Drum tone_level=0 metal_level=1 metal_freq=530 metal_color=12600 metal_decay=1.7
    metal_damp=0.483 metal_bloom=0.286 metal_sizzle=0.523 hold=0.0753 click=0.106
    click_color=4460 width=0.8 noise_level=0.375 noise_color=1500 noise_decay=0.715
    vel_tone=0.607 attack=0.0191
# Many grains, for as long as the key is held.
88 one gain=0.456 one_shot=false name=Applause
  Drum tone_level=0 click=0 noise_level=1 noise_color=1300 noise_res=0.399 noise_decay=1.64
    attack=0.0167 density=0.874 grain=2.65 variation=0.7 play=Held width=1 vel_tone=0.1
    noise_tail=0.175
";
