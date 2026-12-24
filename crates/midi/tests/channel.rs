//! A module's channels, and which notes sound.

mod common;
use common::*;
use cubed_midi::channel::{curve, SysExEffect};
use cubed_midi::message::cc;
use cubed_midi::{Channel, Channels, Event, KeyEvent, Message, Receiver, System};

fn after(messages: &[Message]) -> Channels {
    let mut channels = Channels::default();
    for message in messages {
        channels.message(*message);
    }
    channels
}

fn close(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-5, "{a} is not {b}");
}

const GM_ON: [u8; 4] = [0x7E, 0x7F, 0x09, 0x01];
const GM2_ON: [u8; 4] = [0x7E, 0x7F, 0x09, 0x03];
const GS_RESET: [u8; 9] = [0x41, 0x10, 0x42, 0x12, 0x40, 0x00, 0x7F, 0x00, 0x41];
const XG_ON: [u8; 7] = [0x43, 0x10, 0x4C, 0x00, 0x00, 0x7E, 0x00];

/// A GS message with its checksum.
fn gs(address: [u8; 3], data: &[u8]) -> Vec<u8> {
    let sum: u32 = address.iter().chain(data).map(|b| *b as u32).sum();
    let mut message = vec![0x41, 0x10, 0x42, 0x12];
    message.extend(address);
    message.extend(data);
    message.push((128 - sum % 128) as u8 % 128);
    message
}

fn xg(address: [u8; 3], data: &[u8]) -> Vec<u8> {
    [&[0x43, 0x10, 0x4C][..], &address, data].concat()
}

/// The channels that play drums.
fn drums(channels: &Channels) -> Vec<usize> {
    (0..16).filter(|c| channels[*c as u8].drums).collect()
}

// ---- Controllers ----

#[test]
fn a_channel_starts_as_the_standard_says() {
    let channels = Channels::default();
    let c = channels[0];
    assert_eq!((c.volume, c.expression, c.pan), (100, 127, 64));
    assert_eq!((c.reverb, c.chorus, c.delay), (40, 0, 0));
    assert_eq!((c.bend, c.bend_range, c.modulation), (0, (2, 0), 0));
    assert_eq!((c.program, c.bank_msb, c.bank_lsb), (0, 0, 0));
    assert_eq!(channels.pitch(0), 0.0);
    assert_eq!(drums(&channels), [9]);
}

#[test]
fn each_controller_sets_its_own_field() {
    let channels = after(&[
        control(2, 1, 11),
        control(2, 2, 19),
        control(2, 5, 12),
        control(2, 7, 13),
        control(2, 10, 14),
        control(2, 11, 15),
        control(2, 64, 90),
        control(2, 65, 64),
        control(2, 66, 127),
        control(2, 67, 63),
        control(2, 91, 16),
        control(2, 93, 17),
        control(2, 94, 18),
        // Sounds: resonance, release, attack, cutoff, decay, vibrato.
        control(2, 71, 0),
        control(2, 72, 65),
        control(2, 73, 66),
        control(2, 74, 127),
        control(2, 75, 67),
        control(2, 76, 68),
        control(2, 77, 69),
        control(2, 78, 70),
    ]);
    let mut expected = Channel::default();
    expected.modulation = 11;
    expected.breath = 19;
    expected.portamento_time = 12;
    expected.volume = 13;
    expected.pan = 14;
    expected.expression = 15;
    expected.sustain = 90;
    expected.portamento = true;
    expected.sostenuto = true;
    expected.soft = false;
    expected.reverb = 16;
    expected.chorus = 17;
    expected.delay = 18;
    expected.resonance = -64;
    expected.release = 1;
    expected.attack = 2;
    expected.cutoff = 63;
    expected.decay = 3;
    expected.vibrato_rate = 4;
    expected.vibrato_depth = 5;
    expected.vibrato_delay = 6;
    assert_eq!(channels[2], expected);
    // And nobody else's.
    assert_eq!(channels[1], Channel::default());
    assert_eq!(channels[3], Channel::default());
}

#[test]
fn a_bank_waits_for_the_program_change() {
    let mut channels = after(&[control(0, 0, 8), control(0, 32, 2)]);
    assert_eq!((channels[0].bank_msb, channels[0].bank_lsb), (0, 0));
    channels.message(program(0, 40));
    let c = channels[0];
    assert_eq!((c.bank_msb, c.bank_lsb, c.program), (8, 2, 40));
    // And it stays for the next one.
    channels.message(program(0, 41));
    assert_eq!((channels[0].bank_msb, channels[0].program), (8, 41));
}

#[test]
fn volume_and_expression_follow_the_recommended_curve() {
    // 40 log10(v / 127) dB each.
    for (volume, expression) in [(127, 127), (100, 127), (64, 80), (1, 1)] {
        let channels = after(&[control(0, 7, volume), control(0, 11, expression)]);
        let db = |v: u8| 40.0 * (v as f32 / 127.0).log10();
        let expected = 10f32.powf((db(volume) + db(expression)) / 20.0);
        close(channels.gain(0) / expected, 1.0);
    }
    assert_eq!(after(&[control(0, 7, 0)]).gain(0), 0.0);
    assert_eq!(curve(127), 1.0);
}

#[test]
fn pan_has_equal_power_an_exact_centre_and_silent_ends() {
    let pan = |value| after(&[control(0, 10, value)])[0].pan_gains();
    assert_eq!(pan(0), (1.0, 0.0));
    assert_eq!(pan(1), (1.0, 0.0));
    assert_eq!(pan(127), (0.0, 1.0));
    let (left, right) = pan(64);
    close(left, right);
    close(left, std::f32::consts::FRAC_1_SQRT_2);
    let mut before = 2.0;
    for value in 1..=127 {
        let (left, right) = pan(value);
        close(left * left + right * right, 1.0);
        assert!(left < before, "pan {value}");
        before = left;
    }
}

#[test]
fn a_bend_reaches_as_far_as_its_range() {
    let mut channels = after(&[bend(0, -8192)]);
    assert_eq!(channels.pitch(0), -2.0);
    channels.message(bend(0, 4096));
    assert_eq!(channels.pitch(0), 1.0);
    for message in rpn(0, 0, 12, 50) {
        channels.message(message);
    }
    assert_eq!(channels[0].bend_range, (12, 50));
    close(channels.pitch(0), 6.25);
}

#[test]
fn the_registered_parameters_tune_a_channel() {
    // Fine tuning up a quarter tone, coarse down an octave.
    let tuning = [rpn(1, 1, 0x60, 0), rpn(1, 2, 64 - 12, 0)].concat();
    let channels = after(&tuning);
    close(channels.pitch(1), -11.5);
    // On the drums only the fine half counts.
    let drums: Vec<Message> = tuning.iter().map(|m| m.on_channel(9)).collect();
    close(after(&drums).pitch(9), 0.5);
    // The fine half of fine tuning.
    let fine = after(&rpn(0, 1, 0x40, 0x41));
    close(fine.pitch(0), 65.0 / 8192.0);
    // How deep the modulation wheel goes.
    let mut depth = after(&rpn(0, 5, 1, 64));
    depth.message(control(0, 1, 127));
    close(depth[0].modulation_semitones(), 1.5);
}

#[test]
fn a_coarse_value_sets_the_fine_one_back() {
    let mut channels = after(&rpn(0, 0, 2, 50));
    channels.message(control(0, cc::DATA_MSB, 3));
    assert_eq!(channels[0].bend_range, (3, 0));
}

#[test]
fn data_goes_nowhere_without_a_registered_parameter() {
    let data = [
        control(0, cc::DATA_MSB, 24),
        control(0, cc::DATA_LSB, 1),
        control(0, cc::DATA_INCREMENT, 0),
        control(0, cc::DATA_DECREMENT, 0),
    ];
    let untouched = Channel::default().bend_range;
    let bend_range = |select: &[(u8, u8)]| {
        let mut messages: Vec<Message> = select.iter().map(|(c, v)| control(0, *c, *v)).collect();
        messages.extend(data);
        after(&messages)[0].bend_range
    };
    let select = [(101, 0), (100, 0)];
    assert_eq!(bend_range(&select), (24, 1));
    // Nothing selected; half of a number; null; a maker's parameter after it;
    // one this crate does not have.
    assert_eq!(bend_range(&[]), untouched);
    assert_eq!(bend_range(&[(101, 0)]), untouched);
    assert_eq!(
        bend_range(&[(101, 0), (100, 0), (101, 127), (100, 127)]),
        untouched
    );
    assert_eq!(
        bend_range(&[(101, 0), (100, 0), (99, 1), (98, 8)]),
        untouched
    );
    assert_eq!(bend_range(&[(101, 0), (100, 0), (98, 0)]), untouched);
    assert_eq!(bend_range(&[(101, 0), (100, 3)]), untouched);
    // In either order, and back from a maker's.
    assert_eq!(bend_range(&[(100, 0), (101, 0)]), (24, 1));
    assert_eq!(bend_range(&[(99, 1), (98, 8), (101, 0), (100, 0)]), (24, 1));
}

#[test]
fn data_increments_step_as_rp_018_says() {
    let step = |lsb: u8, start: (u8, u8), controller: u8, times: usize| {
        let mut channels = after(&rpn(0, lsb, start.0, start.1));
        for _ in 0..times {
            // The value byte means nothing.
            channels.message(control(0, controller, 77));
        }
        channels[0]
    };
    let (up, down) = (cc::DATA_INCREMENT, cc::DATA_DECREMENT);
    // The bend range by a cent, carrying at 100.
    assert_eq!(step(0, (2, 0), up, 2).bend_range, (2, 2));
    assert_eq!(step(0, (2, 99), up, 1).bend_range, (3, 0));
    assert_eq!(step(0, (2, 0), down, 1).bend_range, (1, 99));
    assert_eq!(step(0, (0, 0), down, 1).bend_range, (0, 0));
    assert_eq!(step(0, (127, 99), up, 5).bend_range, (127, 99));
    // Fine tuning by the smallest step, coarse by a semitone.
    assert_eq!(step(1, (64, 0), down, 1).fine_tune, 8191);
    assert_eq!(step(1, (127, 127), up, 3).fine_tune, 16_383);
    assert_eq!(step(2, (64, 0), up, 3).coarse_tune, 3);
    assert_eq!(step(2, (0, 0), down, 1).coarse_tune, -64);
}

#[test]
fn reset_all_controllers_is_rp_015() {
    let mut messages = vec![program(0, 9), bend(0, 100)];
    messages.push(Message::ChannelPressure {
        channel: 0,
        pressure: 50,
    });
    messages.extend(rpn(0, 0, 7, 0));
    messages.extend(rpn(0, 1, 70, 0));
    // Every controller there is short of the mode messages, and then a
    // parameter that stays selected.
    messages.extend((0..98).filter(|c| *c != 6).map(|c| control(0, c, 100)));
    messages.push(control(0, cc::MONO, 1));
    messages.extend(rpn(0, 2, 70, 0));
    let before = after(&messages);

    // What it resets, and to what. (Selecting a maker's parameter is another
    // way to leave no registered one selected.)
    let mut expected = before;
    expected.message(control(0, cc::NRPN_LSB, 0));
    for (controller, value) in [(11, 127), (1, 0), (64, 0), (65, 0), (66, 0), (67, 0)] {
        expected.message(control(0, controller, value));
    }
    expected.message(bend(0, 0));
    expected.message(Message::ChannelPressure {
        channel: 0,
        pressure: 0,
    });
    assert_ne!(expected, before);

    let mut channels = before;
    channels.message(control(0, cc::RESET_CONTROLLERS, 0));
    assert_eq!(channels, expected);
    // What it leaves alone was really set to something.
    let c = channels[0];
    assert_eq!((c.volume, c.pan, c.reverb, c.cutoff), (100, 100, 100, 36));
    assert_eq!((c.program, c.coarse_tune, c.mono), (9, 6, true));
    assert_eq!((c.bend_range.0, c.fine_tune), (7, 70 << 7 | 100));
}

// ---- System exclusives ----

#[test]
fn the_resets_put_everything_back_and_set_the_rules() {
    for (message, system) in [
        (&GM_ON[..], System::Gm),
        (&GM2_ON, System::Gm2),
        (&GS_RESET, System::Gs),
        (&gs([0, 0, 0x7F], &[1]), System::Gs),
        (&XG_ON, System::Xg),
        (&xg([0, 0, 0x7F], &[0]), System::Xg),
    ] {
        let mut channels = after(&[control(0, 7, 5), program(3, 9), bend(1, 7)]);
        channels.sysex(&[0x7F, 0x7F, 4, 1, 0, 10]);
        assert_eq!(channels.sysex(message), SysExEffect::Reset);
        assert_eq!(channels, Channels::reset(system), "{message:02X?}");
        assert_eq!(channels[0].volume, 100);
        assert_eq!(channels.master.volume, 127);
        assert_eq!(drums(&channels), [9]);
    }
    // Framed, for any device number, all the same.
    let mut channels = Channels::default();
    let framed = [0xF0, 0x7E, 0x05, 0x09, 0x01, 0xF7];
    assert_eq!(channels.sysex(&framed), SysExEffect::Reset);
}

#[test]
fn master_volume_and_tuning_come_three_ways() {
    let mut channels = Channels::default();
    let volume = channels.gain(0);
    for message in [
        &[0x7F, 0x7F, 4, 1, 0x55, 64][..],
        &gs([0x40, 0, 4], &[64]),
        &xg([0, 0, 4], &[64]),
    ] {
        channels.master.volume = 127;
        assert_eq!(channels.sysex(message), SysExEffect::Changed);
        close(channels.gain(0), volume * curve(64));
    }

    // Up 50 cents: 14 bits of 100 cents, or four nibbles of tenths.
    let nibbles = [0, 5, 15, 4];
    for message in [
        &[0x7F, 0x7F, 4, 3, 0, 0x60][..],
        &gs([0x40, 0, 0], &nibbles),
        &xg([0, 0, 0], &nibbles),
    ] {
        channels.master.tune_cents = 0.0;
        assert_eq!(channels.sysex(message), SysExEffect::Changed);
        close(channels.pitch(0), 0.5);
        // The drums are tuned with the rest.
        close(channels.pitch(9), 0.5);
    }
    channels.master.tune_cents = 0.0;

    for message in [
        &[0x7F, 0x7F, 4, 4, 0, 61][..],
        &gs([0x40, 0, 5], &[61]),
        &xg([0, 0, 6], &[61]),
    ] {
        channels.master.transpose = 0;
        assert_eq!(channels.sysex(message), SysExEffect::Changed);
        assert_eq!(channels.pitch(0), -3.0);
        // But not transposed.
        assert_eq!(channels.pitch(9), 0.0);
    }
}

#[test]
fn one_message_can_set_several_parameters_in_a_row() {
    let mut channels = Channels::default();
    let data = [0, 4, 0, 10, 99, 65];
    assert_eq!(
        channels.sysex(&gs([0x40, 0, 0], &data)),
        SysExEffect::Changed
    );
    assert_eq!(channels.master.tune_cents, 1.0);
    assert_eq!((channels.master.volume, channels.master.transpose), (99, 1));
}

#[test]
fn gs_says_which_parts_are_drums() {
    let mut channels = Channels::default();
    channels.sysex(&GS_RESET);
    // The manual's own example, checksum and all: part 11.
    let example = [0x41, 0x10, 0x42, 0x12, 0x40, 0x1A, 0x15, 0x02, 0x0F];
    assert_eq!(channels.sysex(&example), SysExEffect::Changed);
    assert_eq!(drums(&channels), [9, 10]);
    // Part 1 is block 1, and part 10 block 0.
    channels.sysex(&gs([0x40, 0x11, 0x15], &[1]));
    channels.sysex(&gs([0x40, 0x10, 0x15], &[0]));
    channels.sysex(&gs([0x40, 0x19, 0x15], &[1]));
    channels.sysex(&gs([0x40, 0x1F, 0x15], &[1]));
    assert_eq!(drums(&channels), [0, 8, 10, 15]);
    // A program change and a bank do not change it back.
    channels.message(control(0, 0, 127));
    channels.message(program(0, 1));
    channels.message(control(1, 0, 127));
    channels.message(program(1, 1));
    assert_eq!(drums(&channels), [0, 8, 10, 15]);
}

#[test]
fn a_damaged_or_foreign_exclusive_does_nothing() {
    let mut channels = Channels::default();
    let mut wrong_sum = GS_RESET;
    wrong_sum[8] = 0x40;
    for message in [
        &[][..],
        &[0x7E],
        &[0x7E, 0x7F, 9],
        &[0x7E, 0x7F, 9, 2],
        &[0x41, 0x10, 0x42, 0x12],
        &[0x41, 0x10, 0x42, 0x12, 0x40, 0, 0x7F],
        &wrong_sum,
        // GS "data request", a D-50, an XG bulk dump, a part of port B.
        &[0x41, 0x10, 0x42, 0x11, 0x40, 0, 0x7F, 0, 0x41],
        &[0x41, 0x10, 0x14, 0x12, 0x40, 0, 0x7F, 0, 0x41],
        &[0x43, 0x00, 0x4C, 0, 0, 0x7E, 0],
        &xg([8, 20, 7], &[1]),
        &xg([0, 0, 0], &[0, 4]),
        &[0x7E, 0xFF, 9, 1],
    ] {
        assert_eq!(channels.sysex(message), SysExEffect::None, "{message:02X?}");
        assert_eq!(channels, Channels::default());
    }
}

// ---- Which channels are drums ----

#[test]
fn banks_make_drum_channels_by_the_rules_of_the_system() {
    let select = |channels: &mut Channels, channel, bank| {
        channels.message(control(channel, 0, bank));
        // Not yet: the program change does it.
        let before = channels[channel].drums;
        channels.message(program(channel, 0));
        before
    };
    // XG: 127 and 126 on any channel, and any other bank ends it.
    let mut xg = Channels::reset(System::Xg);
    assert!(!select(&mut xg, 3, 127));
    select(&mut xg, 4, 126);
    assert_eq!(drums(&xg), [3, 4, 9]);
    select(&mut xg, 3, 0);
    select(&mut xg, 4, 64);
    select(&mut xg, 9, 0);
    assert!(drums(&xg).is_empty());
    // A drum part by system exclusive.
    xg.sysex(&self::xg([8, 5, 7], &[2]));
    assert_eq!(drums(&xg), [5]);
    // Channel 10 stays drums when no bank is said.
    let mut xg = Channels::reset(System::Xg);
    xg.message(program(9, 25));
    assert_eq!((drums(&xg), xg[9].bank_msb), (vec![9], 127));

    // GM2: 120 and 121.
    let mut gm2 = Channels::reset(System::Gm2);
    select(&mut gm2, 10, 120);
    select(&mut gm2, 3, 127);
    assert_eq!(drums(&gm2), [9, 10]);
    select(&mut gm2, 10, 121);
    assert_eq!(drums(&gm2), [9]);

    // GM: no banks at all.
    let mut gm = Channels::reset(System::Gm);
    select(&mut gm, 3, 127);
    select(&mut gm, 9, 0);
    assert_eq!(drums(&gm), [9]);
    assert_eq!(gm[3].bank_msb, 0);

    // With no reset, 127 still means drums; channel 10 always is.
    let mut unset = Channels::default();
    select(&mut unset, 3, 127);
    select(&mut unset, 9, 0);
    assert_eq!(drums(&unset), [3, 9]);
    select(&mut unset, 3, 0);
    select(&mut unset, 9, 127);
    select(&mut unset, 9, 0);
    assert_eq!(drums(&unset), [9]);
}

// ---- Keys and pedals ----

fn starts(channel: u8, key: u8, velocity: u8) -> KeyEvent {
    KeyEvent::On {
        channel,
        key,
        velocity,
        glide_from: None,
    }
}

fn ends(channel: u8, key: u8) -> KeyEvent {
    KeyEvent::Off {
        channel,
        key,
        velocity: 64,
    }
}

fn held(channel: u8, key: u8) -> KeyEvent {
    KeyEvent::Held { channel, key }
}

fn slides(from: u8, to: u8, velocity: u8, glide: bool) -> KeyEvent {
    KeyEvent::Slide {
        channel: 0,
        from,
        to,
        velocity,
        glide,
    }
}

const PEDAL: u8 = cc::SUSTAIN;
const SOSTENUTO: u8 = cc::SOSTENUTO;

#[test]
fn a_note_starts_and_ends() {
    let mut r = Receiver::new();
    let events = keys(
        &mut r,
        &[
            on(3, 60, 100),
            Message::NoteOff {
                channel: 3,
                key: 60,
                velocity: 9,
            },
        ],
    );
    assert_eq!(
        events,
        [
            starts(3, 60, 100),
            KeyEvent::Off {
                channel: 3,
                key: 60,
                velocity: 9
            }
        ]
    );
    // The end of a note that is not there is nothing, and velocity 0 an end.
    assert!(keys(&mut r, &[off(3, 60), off(3, 61), on(3, 60, 0)]).is_empty());
}

#[test]
fn a_key_struck_again_ends_its_first_note() {
    let mut r = Receiver::new();
    let events = keys(&mut r, &[on(0, 60, 100), on(0, 60, 50), off(0, 60)]);
    assert_eq!(
        events,
        [
            starts(0, 60, 100),
            ends(0, 60),
            starts(0, 60, 50),
            ends(0, 60)
        ]
    );
    assert_eq!(r.keys().sounding(0), 0);
}

#[test]
fn the_sustain_pedal_holds_what_is_let_go() {
    let mut r = Receiver::new();
    let events = keys(
        &mut r,
        &[
            on(0, 60, 100),
            on(1, 60, 100),
            control(0, PEDAL, 64),
            off(0, 60),
            off(1, 60),
            on(0, 64, 90),
            // Half up is still down from 64, and not below.
            control(0, PEDAL, 100),
            control(0, PEDAL, 63),
            off(0, 64),
        ],
    );
    assert_eq!(
        events,
        [
            starts(0, 60, 100),
            starts(1, 60, 100),
            held(0, 60),
            ends(1, 60),
            starts(0, 64, 90),
            ends(0, 60),
            ends(0, 64),
        ]
    );
}

#[test]
fn a_held_key_struck_again_starts_anew() {
    let mut r = Receiver::new();
    let events = keys(
        &mut r,
        &[
            control(0, PEDAL, 127),
            on(0, 60, 100),
            off(0, 60),
            on(0, 60, 80),
            off(0, 60),
            control(0, PEDAL, 0),
        ],
    );
    assert_eq!(
        events,
        [
            starts(0, 60, 100),
            held(0, 60),
            ends(0, 60),
            starts(0, 60, 80),
            held(0, 60),
            ends(0, 60),
        ]
    );
}

#[test]
fn the_sostenuto_pedal_holds_only_the_keys_down_when_it_goes_down() {
    let mut r = Receiver::new();
    let events = keys(
        &mut r,
        &[
            on(0, 60, 100),
            control(0, SOSTENUTO, 127),
            on(0, 64, 100),
            off(0, 60),
            off(0, 64),
            // Pressed on while down, it catches nothing more.
            on(0, 67, 100),
            control(0, SOSTENUTO, 100),
            off(0, 67),
            control(0, SOSTENUTO, 0),
        ],
    );
    assert_eq!(
        events,
        [
            starts(0, 60, 100),
            starts(0, 64, 100),
            held(0, 60),
            ends(0, 64),
            starts(0, 67, 100),
            ends(0, 67),
            ends(0, 60),
        ]
    );
}

#[test]
fn the_sostenuto_pedal_does_not_catch_what_only_the_sustain_pedal_holds() {
    let mut r = Receiver::new();
    keys(
        &mut r,
        &[
            control(0, PEDAL, 127),
            on(0, 60, 100),
            on(0, 64, 100),
            off(0, 60),
            control(0, SOSTENUTO, 127),
            off(0, 64),
        ],
    );
    assert_eq!(keys(&mut r, &[control(0, PEDAL, 0)]), [ends(0, 60)]);
    assert_eq!(keys(&mut r, &[control(0, SOSTENUTO, 0)]), [ends(0, 64)]);
}

#[test]
fn the_pressure_on_a_key_is_gone_when_it_is_struck_again() {
    let touch = Message::PolyPressure {
        channel: 2,
        key: 60,
        pressure: 90,
    };
    let mut r = Receiver::new();
    keys(&mut r, &[on(2, 60, 100), touch]);
    assert_eq!(
        (r.keys().pressure(2, 60), r.keys().pressure(1, 60)),
        (90, 0)
    );
    keys(&mut r, &[off(2, 60), on(2, 60, 100)]);
    assert_eq!(r.keys().pressure(2, 60), 0);
}

#[test]
fn a_note_goes_on_until_both_pedals_have_let_go() {
    for (first, second) in [(PEDAL, SOSTENUTO), (SOSTENUTO, PEDAL)] {
        let mut r = Receiver::new();
        keys(
            &mut r,
            &[
                on(0, 60, 100),
                control(0, SOSTENUTO, 127),
                control(0, PEDAL, 127),
                off(0, 60),
            ],
        );
        assert!(keys(&mut r, &[control(0, first, 0)]).is_empty());
        assert_eq!(keys(&mut r, &[control(0, second, 0)]), [ends(0, 60)]);
    }
}

#[test]
fn all_notes_off_respects_the_pedals_and_all_sound_off_does_not() {
    for mode in [
        cc::ALL_NOTES_OFF,
        cc::OMNI_OFF,
        cc::OMNI_ON,
        cc::MONO,
        cc::POLY,
    ] {
        let mut r = Receiver::new();
        keys(&mut r, &[on(0, 60, 100), on(0, 64, 100), on(1, 60, 100)]);
        assert_eq!(
            keys(&mut r, &[control(0, mode, 0)]),
            [ends(0, 60), ends(0, 64)],
            "controller {mode}"
        );
        keys(&mut r, &[on(0, 60, 100), control(0, PEDAL, 127)]);
        assert_eq!(keys(&mut r, &[control(0, mode, 0)]), [held(0, 60)]);
        assert_eq!(keys(&mut r, &[control(0, PEDAL, 0)]), [ends(0, 60)]);
        assert!(r.keys().is_down(1, 60));
    }
    let mut r = Receiver::new();
    keys(
        &mut r,
        &[on(0, 60, 100), control(0, PEDAL, 127), off(0, 60)],
    );
    assert_eq!(
        keys(&mut r, &[control(0, cc::ALL_SOUND_OFF, 0)]),
        [KeyEvent::Silence { channel: 0 }]
    );
    assert!(keys(&mut r, &[control(0, PEDAL, 0)]).is_empty());
}

#[test]
fn reset_all_controllers_lets_the_pedals_up() {
    let mut r = Receiver::new();
    let touch = Message::PolyPressure {
        channel: 0,
        key: 60,
        pressure: 5,
    };
    keys(
        &mut r,
        &[
            on(0, 60, 100),
            on(0, 64, 100),
            touch,
            control(0, PEDAL, 127),
            off(0, 64),
        ],
    );
    assert_eq!(r.keys().pressure(0, 60), 5);
    // The key that is down plays on.
    assert_eq!(
        keys(&mut r, &[control(0, cc::RESET_CONTROLLERS, 0)]),
        [ends(0, 64)]
    );
    assert_eq!(r.keys().pressure(0, 60), 0);
    assert!(r.keys().is_down(0, 60));
}

#[test]
fn a_reset_silences_every_channel() {
    let silence: Vec<KeyEvent> = (0..16)
        .map(|channel| KeyEvent::Silence { channel })
        .collect();
    let mut r = Receiver::new();
    keys(&mut r, &[on(0, 60, 100)]);
    let mut events = Vec::new();
    r.sysex(&GS_RESET, |event| events.push(event));
    assert_eq!(events, silence);
    assert_eq!(r.keys().sounding(0), 0);
    assert_eq!(keys(&mut r, &[Message::Reset]), silence);
    assert_eq!(r.channels, Channels::default());
    // A setting is not a reset.
    r.sysex(&gs([0x40, 0, 4], &[1]), |event| panic!("{event:?}"));
}

#[test]
fn a_release_lets_go_of_held_notes_as_well() {
    let mut r = Receiver::new();
    keys(
        &mut r,
        &[
            control(0, PEDAL, 127),
            on(0, 60, 100),
            off(0, 60),
            on(0, 64, 100),
            on(1, 60, 100),
        ],
    );
    let mut events = Vec::new();
    r.event(Event::Release { channels: 1 }, |event| events.push(event));
    assert_eq!(events, [ends(0, 60), ends(0, 64)]);
    assert!(r.keys().is_down(1, 60));
    // The pedal is still down: for the notes to come.
    assert!(r.channels[0].sustained());
}

#[test]
fn a_jump_takes_the_state_over_and_ends_the_notes() {
    let state = after(&[program(0, 5)]);
    for cut in [true, false] {
        let mut r = Receiver::new();
        keys(&mut r, &[on(0, 60, 100), control(0, 7, 1)]);
        let mut events = Vec::new();
        r.event(Event::Jump { state: &state, cut }, |event| {
            events.push(event)
        });
        assert_eq!(r.channels, state);
        assert_eq!(r.keys().sounding(0), 0);
        if cut {
            assert_eq!(events.len(), 16);
            assert_eq!(events[0], KeyEvent::Silence { channel: 0 });
        } else {
            assert_eq!(events, [ends(0, 60)]);
        }
    }
}

// ---- Mono mode and glides ----

#[test]
fn a_mono_channel_slides_to_the_latest_key_and_back() {
    let mut r = Receiver::new();
    let events = keys(
        &mut r,
        &[
            control(0, cc::MONO, 1),
            on(0, 60, 100),
            on(0, 64, 90),
            on(0, 67, 80),
            // Not the one that sounds: nothing to hear.
            off(0, 64),
            off(0, 67),
            off(0, 60),
        ],
    );
    assert_eq!(
        events,
        [
            starts(0, 60, 100),
            slides(60, 64, 90, false),
            slides(64, 67, 80, false),
            slides(67, 60, 80, false),
            ends(0, 60),
        ]
    );
}

#[test]
fn a_mono_note_the_pedal_holds_gives_way_to_the_next() {
    let mut r = Receiver::new();
    let events = keys(
        &mut r,
        &[
            control(0, cc::MONO, 1),
            control(0, PEDAL, 127),
            on(0, 60, 100),
            off(0, 60),
            on(0, 64, 100),
            on(0, 64, 90),
        ],
    );
    assert_eq!(
        events,
        [
            starts(0, 60, 100),
            held(0, 60),
            ends(0, 60),
            starts(0, 64, 100),
            ends(0, 64),
            starts(0, 64, 90),
        ]
    );
}

#[test]
fn mono_mode_survives_more_keys_than_it_remembers() {
    let mut r = Receiver::new();
    keys(&mut r, &[control(0, cc::MONO, 1)]);
    for key in 0..128 {
        keys(&mut r, &[on(0, key, 100)]);
        assert_eq!(r.keys().sounding(0), 1 << key);
    }
    for key in (0..128).rev() {
        keys(&mut r, &[off(0, key)]);
        assert!(r.keys().sounding(0).count_ones() <= 1);
    }
    assert_eq!(r.keys().sounding(0), 0);
}

#[test]
fn a_mono_note_ends_what_a_pedal_still_holds_from_before() {
    let mut r = Receiver::new();
    keys(
        &mut r,
        &[
            control(0, PEDAL, 127),
            on(0, 60, 100),
            on(0, 64, 100),
            control(0, cc::MONO, 1),
            control(0, cc::PORTAMENTO_CONTROL, 60),
        ],
    );
    assert_eq!(
        keys(&mut r, &[on(0, 67, 100), off(0, 67)]),
        [ends(0, 64), slides(60, 67, 100, true), held(0, 67)]
    );
}

#[test]
fn a_mono_channel_that_becomes_a_drum_channel_slides_no_more() {
    let mut r = Receiver::new();
    r.channels = Channels::reset(System::Gs);
    keys(&mut r, &[control(0, cc::MONO, 1), on(0, 60, 100)]);
    r.sysex(&gs([0x40, 0x11, 0x15], &[1]), |event| panic!("{event:?}"));
    assert_eq!(
        keys(&mut r, &[on(0, 36, 100), off(0, 36), off(0, 60)]),
        [starts(0, 36, 100), ends(0, 36), ends(0, 60)]
    );
}

#[test]
fn drums_have_no_mono_mode_and_no_portamento() {
    let mut r = Receiver::new();
    let events = keys(
        &mut r,
        &[
            control(9, cc::MONO, 1),
            control(9, cc::PORTAMENTO, 127),
            on(9, 36, 100),
            control(9, cc::PORTAMENTO_CONTROL, 36),
            on(9, 38, 100),
        ],
    );
    assert_eq!(events, [starts(9, 36, 100), starts(9, 38, 100)]);
}

#[test]
fn portamento_glides_from_the_last_key() {
    let mut r = Receiver::new();
    let glides = |key, from| KeyEvent::On {
        channel: 0,
        key,
        velocity: 100,
        glide_from: from,
    };
    let events = keys(
        &mut r,
        &[
            on(0, 60, 100),
            off(0, 60),
            control(0, cc::PORTAMENTO, 127),
            on(0, 64, 100),
            on(0, 67, 100),
            control(0, cc::PORTAMENTO, 0),
            on(0, 72, 100),
        ],
    );
    assert_eq!(
        events,
        [
            glides(60, None),
            ends(0, 60),
            glides(64, Some(60)),
            glides(67, Some(64)),
            glides(72, None),
        ]
    );
    // In mono mode the slide itself glides.
    keys(
        &mut r,
        &[control(0, cc::MONO, 1), control(0, cc::PORTAMENTO, 127)],
    );
    let events = keys(&mut r, &[on(0, 60, 100), on(0, 62, 90)]);
    assert_eq!(events, [glides(60, Some(72)), slides(60, 62, 90, true)]);
}

#[test]
fn portamento_control_ties_the_next_note_to_the_key_it_names() {
    // The SC-88 Pro manual's two examples. First, over a note that sounds.
    let mut r = Receiver::new();
    let events = keys(
        &mut r,
        &[
            on(0, 60, 64),
            control(0, cc::PORTAMENTO_CONTROL, 60),
            on(0, 64, 64),
            off(0, 60),
            off(0, 64),
        ],
    );
    assert_eq!(
        events,
        [starts(0, 60, 64), slides(60, 64, 64, true), ends(0, 64)]
    );
    // Second, with none: a note of its own that glides. And only one note.
    let events = keys(
        &mut r,
        &[
            control(0, cc::PORTAMENTO_CONTROL, 60),
            on(0, 64, 64),
            on(0, 67, 64),
        ],
    );
    assert_eq!(
        events,
        [
            KeyEvent::On {
                channel: 0,
                key: 64,
                velocity: 64,
                glide_from: Some(60)
            },
            starts(0, 67, 64),
        ]
    );
}

// ---- Drums ----

#[test]
fn a_closed_hi_hat_cuts_the_open_one() {
    let mut r = Receiver::new();
    let cut = |key| KeyEvent::Cut { channel: 9, key };
    let events = keys(
        &mut r,
        &[on(9, 46, 100), off(9, 46), on(9, 42, 100), on(9, 49, 100)],
    );
    assert_eq!(
        events,
        [
            cut(42),
            cut(44),
            starts(9, 46, 100),
            ends(9, 46),
            // Also when its key is long up: the sound rings on.
            cut(44),
            cut(46),
            starts(9, 42, 100),
            starts(9, 49, 100),
        ]
    );
    // On a melodic channel those are just notes.
    let events = keys(&mut r, &[on(0, 46, 100), on(0, 42, 100)]);
    assert_eq!(events, [starts(0, 46, 100), starts(0, 42, 100)]);
}

#[test]
fn every_note_that_starts_ends_whatever_is_played() {
    // Follow the events as a voice allocator would, one voice per key.
    let mut random = Random(5);
    let mut r = Receiver::new();
    let mut voices = [0u128; 16];
    let mut seen = 0;
    for step in 0..60_000 {
        let channel = [0, 1, 9][random.below(3)];
        let key = 40 + random.below(20) as u8;
        let value = [0, 127][random.below(2)];
        let message = match random.below(12) {
            0..=4 => on(channel, key, 1 + random.below(127) as u8),
            5..=8 => off(channel, key),
            9 => control(channel, [64, 66, 65][random.below(3)], value),
            10 => control(channel, 84, key),
            _ if random.below(8) == 0 => control(channel, 120 + random.below(8) as u8, 0),
            _ => continue,
        };
        r.message(message, |event| {
            seen += 1;
            let bit = |key: u8| 1u128 << key;
            match event {
                KeyEvent::On { channel, key, .. } => {
                    let voices = &mut voices[channel as usize];
                    assert_eq!(*voices & bit(key), 0, "step {step}: started twice");
                    *voices |= bit(key);
                }
                KeyEvent::Slide {
                    channel, from, to, ..
                } => {
                    let voices = &mut voices[channel as usize];
                    assert_ne!(*voices & bit(from), 0, "step {step}: slid from nothing");
                    assert_eq!(*voices & bit(to), 0, "step {step}: slid onto a note");
                    *voices = *voices & !bit(from) | bit(to);
                }
                KeyEvent::Held { channel, key } => {
                    assert_ne!(voices[channel as usize] & bit(key), 0);
                }
                KeyEvent::Off { channel, key, .. } => {
                    let voices = &mut voices[channel as usize];
                    assert_ne!(*voices & bit(key), 0, "step {step}: ended twice");
                    *voices &= !bit(key);
                }
                KeyEvent::Cut { channel, key } => voices[channel as usize] &= !bit(key),
                KeyEvent::Silence { channel } => voices[channel as usize] = 0,
            }
        });
        for channel in 0..16 {
            assert_eq!(
                r.keys().sounding(channel),
                voices[channel as usize],
                "step {step}"
            );
        }
    }
    assert!(seen > 20_000);
    // All keys up, all pedals up: nothing is left hanging.
    for channel in [0, 1, 9] {
        let lift: Vec<Message> = (0..128)
            .map(|key| off(channel, key))
            .chain([control(channel, 64, 0), control(channel, 66, 0)])
            .collect();
        keys(&mut r, &lift);
        assert_eq!(r.keys().sounding(channel), 0);
    }
}
