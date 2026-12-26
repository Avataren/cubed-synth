//! What a General MIDI sound module keeps for its sixteen channels.
//!
//! [`Channels`] is the state alone, a plain value: feed it messages and system
//! exclusives and read what a synth needs, such as [`Channels::gain`] and
//! [`Channels::pitch`]. [`Receiver`] is that state with the keys and pedals: it
//! also says which notes start, stop and are held.
//!
//! The model is General MIDI 1 and 2, with the parts of Roland's GS and
//! Yamaha's XG that change which notes play and how: their resets, drum parts,
//! master tuning and volume. Controllers are kept with 7 bits: the fine halves
//! (controllers 33 to 63) are ignored except for the bank and for data entry.

mod keys;
mod sysex;

pub use keys::{KeyEvent, Keys, Receiver};
pub use sysex::SysExEffect;

use std::ops::Index;

use crate::message::{cc, Message};

/// The channels of a MIDI port.
pub const CHANNELS: usize = 16;

/// The channel that plays drums unless told otherwise: number 10, counted
/// from 0.
pub const DRUM_CHANNEL: u8 = 9;

/// The rules a module plays by, set by the reset message a song starts with.
/// They differ in how a channel becomes a drum channel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum System {
    /// No reset has come. As GS, and bank 127 makes a channel play drums: a
    /// song that uses it was written for XG.
    #[default]
    Unset,
    /// General MIDI 1: 128 programs, so banks are ignored, and drums on
    /// channel 10.
    Gm,
    /// General MIDI 2: bank 120 is drums and 121 melodic.
    Gm2,
    /// A system exclusive says which channels are drums.
    Gs,
    /// Banks 126 and 127 are drums and every other is not, on any channel; a
    /// system exclusive can say so too.
    Xg,
}

/// The parameter that data entry sets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Parameter {
    /// None is selected ("RPN null"), or one this crate does not have.
    #[default]
    None,
    /// A registered parameter, by its two halves. 127 stands for a half that
    /// has not come yet.
    Registered { msb: u8, lsb: u8 },
}

/// One channel. The fields hold what the messages said, 0-127 unless noted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Channel {
    pub program: u8,
    /// The bank the program is from: what the bank select controllers said when
    /// the program change came.
    pub bank_msb: u8,
    pub bank_lsb: u8,
    /// The bank the next program change takes.
    next_bank: (u8, u8),
    /// The channel plays a drum kit: a key is an instrument.
    pub drums: bool,

    pub volume: u8,
    pub expression: u8,
    /// 64 is the centre. See [`pan_gains`](Self::pan_gains).
    pub pan: u8,
    pub modulation: u8,
    /// Breath control, which a module has no rule for: a wind controller's
    /// player routes it.
    pub breath: u8,
    /// Channel aftertouch.
    pub pressure: u8,

    /// The sustain pedal; down from 64. (A synth with half-pedalling can use
    /// the values between.)
    pub sustain: u8,
    pub sostenuto: bool,
    pub soft: bool,

    pub portamento: bool,
    /// How long a glide takes, by a scale each synth has its own of; 0 is the
    /// shortest.
    pub portamento_time: u8,
    /// One note at a time.
    pub mono: bool,

    pub reverb: u8,
    pub chorus: u8,
    pub delay: u8,

    /// Changes to the program's own sound: -64 to 63, 0 leaves it as it is.
    pub cutoff: i8,
    pub resonance: i8,
    pub attack: i8,
    pub decay: i8,
    pub release: i8,
    pub vibrato_rate: i8,
    pub vibrato_depth: i8,
    pub vibrato_delay: i8,

    /// The pitch wheel, -8192 to 8191.
    pub bend: i16,
    /// How far the wheel reaches: semitones and cents (RPN 0).
    pub bend_range: (u8, u8),
    /// A message has set it, so a program's own range does not count.
    pub bend_range_set: bool,
    /// Fine tuning, 14 bits: 0 is a semitone down, 8192 none (RPN 1).
    pub fine_tune: u16,
    /// Coarse tuning in semitones, -64 to 63 (RPN 2).
    pub coarse_tune: i8,
    /// How much vibrato the modulation wheel gives when all the way up:
    /// semitones and 128ths of one (RPN 5, General MIDI 2).
    pub modulation_range: (u8, u8),
    parameter: Parameter,
}

impl Default for Channel {
    /// A melodic channel after a reset, as GM, GS and XG agree on it.
    fn default() -> Channel {
        Channel {
            program: 0,
            bank_msb: 0,
            bank_lsb: 0,
            next_bank: (0, 0),
            drums: false,
            volume: 100,
            expression: 127,
            pan: 64,
            modulation: 0,
            breath: 0,
            pressure: 0,
            sustain: 0,
            sostenuto: false,
            soft: false,
            portamento: false,
            portamento_time: 0,
            mono: false,
            reverb: 40,
            chorus: 0,
            delay: 0,
            cutoff: 0,
            resonance: 0,
            attack: 0,
            decay: 0,
            release: 0,
            vibrato_rate: 0,
            vibrato_depth: 0,
            vibrato_delay: 0,
            bend: 0,
            bend_range: (2, 0),
            bend_range_set: false,
            fine_tune: CENTRE,
            coarse_tune: 0,
            modulation_range: (0, 64),
            parameter: Parameter::None,
        }
    }
}

/// The middle of a 14-bit value.
const CENTRE: u16 = 0x2000;

/// The gain for a volume, expression or velocity of 0-127 by the curve General
/// MIDI recommends: 40 log10(value / 127) dB, which is the square.
pub fn curve(value: u8) -> f32 {
    let x = value.min(127) as f32 / 127.0;
    x * x
}

impl Channel {
    /// The channel's gain, 0 to 1: volume and expression, each by the
    /// recommended [`curve`].
    pub fn gain(&self) -> f32 {
        curve(self.volume) * curve(self.expression)
    }

    /// The gains of the left and the right side, by General MIDI 2's rule:
    /// equal power, 0 and 1 both hard left, 64 the exact centre, 127 hard right.
    pub fn pan_gains(&self) -> (f32, f32) {
        let angle = self.pan.clamp(1, 127) as f32 - 1.0;
        match angle as u8 {
            // Exactly silent, which a rounded cosine is not.
            126 => (0.0, 1.0),
            _ => {
                let (right, left) = (angle / 126.0 * std::f32::consts::FRAC_PI_2).sin_cos();
                (left, right)
            }
        }
    }

    /// The wheel's reach, in semitones.
    pub fn bend_semitones(&self) -> f32 {
        self.bend_range.0 as f32 + self.bend_range.1 as f32 / 100.0
    }

    /// How far off its keys the channel plays, in semitones: the wheel and the
    /// channel's tuning. Coarse tuning does not touch drums, where it would
    /// turn one instrument into another. [`Channels::pitch`] adds the master
    /// tuning.
    pub fn pitch(&self) -> f32 {
        self.pitch_of(None)
    }

    /// The same with a program that bends as many semitones as `own` says, until a message sets
    /// the channel's range.
    pub fn pitch_of(&self, own: Option<f32>) -> f32 {
        let own = own.filter(|_| !self.bend_range_set);
        let bend = self.bend as f32 / 8192.0 * own.unwrap_or(self.bend_semitones());
        let fine = (self.fine_tune as f32 - CENTRE as f32) / CENTRE as f32;
        let coarse = if self.drums { 0 } else { self.coarse_tune };
        bend + fine + coarse as f32
    }

    /// The depth in semitones of the vibrato the modulation wheel asks for now.
    pub fn modulation_semitones(&self) -> f32 {
        let (semitones, part) = self.modulation_range;
        (semitones as f32 + part as f32 / 128.0) * self.modulation as f32 / 127.0
    }

    pub fn sustained(&self) -> bool {
        self.sustain >= 64
    }

    /// RP-015, "Response to Reset All Controllers", to the letter. The
    /// controllers it leaves to the maker (portamento time, and the program's
    /// own sound) stay as they are too.
    fn reset_controllers(&mut self) {
        self.expression = 127;
        self.modulation = 0;
        self.sustain = 0;
        self.portamento = false;
        self.sostenuto = false;
        self.soft = false;
        self.parameter = Parameter::None;
        self.bend = 0;
        self.pressure = 0;
    }

    fn control(&mut self, controller: u8, value: u8) {
        let value = value & 0x7F;
        let on = value >= 64;
        let offset = value as i8 - 64;
        match controller {
            cc::BANK_MSB => self.next_bank.0 = value,
            cc::BANK_LSB => self.next_bank.1 = value,
            cc::MODULATION => self.modulation = value,
            cc::BREATH => self.breath = value,
            cc::PORTAMENTO_TIME => self.portamento_time = value,
            cc::VOLUME => self.volume = value,
            cc::PAN => self.pan = value,
            cc::EXPRESSION => self.expression = value,
            cc::SUSTAIN => self.sustain = value,
            cc::PORTAMENTO => self.portamento = on,
            cc::SOSTENUTO => self.sostenuto = on,
            cc::SOFT => self.soft = on,
            cc::RESONANCE => self.resonance = offset,
            cc::RELEASE => self.release = offset,
            cc::ATTACK => self.attack = offset,
            cc::CUTOFF => self.cutoff = offset,
            cc::DECAY => self.decay = offset,
            cc::VIBRATO_RATE => self.vibrato_rate = offset,
            cc::VIBRATO_DEPTH => self.vibrato_depth = offset,
            cc::VIBRATO_DELAY => self.vibrato_delay = offset,
            cc::REVERB => self.reverb = value,
            cc::CHORUS => self.chorus = value,
            cc::DELAY => self.delay = value,
            cc::DATA_MSB => self.data_msb(value),
            cc::DATA_LSB => self.data_lsb(value),
            cc::DATA_INCREMENT => self.data_step(1),
            cc::DATA_DECREMENT => self.data_step(-1),
            // Data entry now belongs to a maker's own parameter.
            cc::NRPN_LSB | cc::NRPN_MSB => self.parameter = Parameter::None,
            cc::RPN_LSB => {
                let msb = self.registered().0;
                self.parameter = Parameter::Registered { msb, lsb: value };
            }
            cc::RPN_MSB => {
                let lsb = self.registered().1;
                self.parameter = Parameter::Registered { msb: value, lsb };
            }
            cc::RESET_CONTROLLERS => self.reset_controllers(),
            cc::MONO => self.mono = true,
            cc::POLY => self.mono = false,
            _ => {}
        }
    }

    /// The registered parameter selected; 127, 127 is none.
    fn registered(&self) -> (u8, u8) {
        match self.parameter {
            Parameter::Registered { msb, lsb } => (msb, lsb),
            Parameter::None => (127, 127),
        }
    }

    /// The coarse half of a parameter's value. As the standard has it, the fine
    /// half goes back to 0 with it and follows if it matters.
    fn data_msb(&mut self, value: u8) {
        match self.registered() {
            (0, 0) => (self.bend_range, self.bend_range_set) = ((value, 0), true),
            (0, 1) => self.fine_tune = (value as u16) << 7,
            (0, 2) => self.coarse_tune = value as i8 - 64,
            (0, 5) => self.modulation_range = (value, 0),
            _ => {}
        }
    }

    fn data_lsb(&mut self, value: u8) {
        match self.registered() {
            (0, 0) => (self.bend_range.1, self.bend_range_set) = (value, true),
            (0, 1) => self.fine_tune = (self.fine_tune & 0x3F80) | value as u16,
            (0, 5) => self.modulation_range.1 = value,
            _ => {}
        }
    }

    /// Data increment and decrement, by RP-018: one step of the fine half (a
    /// cent of bend range, a step of fine tuning), or of the coarse half where
    /// there is no fine one (coarse tuning).
    fn data_step(&mut self, step: i16) {
        let carry = |(high, low): (u8, u8), base: i16| {
            let sum = high as i16 * base + low as i16 + step;
            let sum = sum.clamp(0, 127 * base + base - 1);
            ((sum / base) as u8, (sum % base) as u8)
        };
        match self.registered() {
            (0, 0) => {
                self.bend_range = carry(self.bend_range, 100);
                self.bend_range_set = true;
            }
            (0, 1) => self.fine_tune = self.fine_tune.saturating_add_signed(step).min(0x3FFF),
            (0, 2) => self.coarse_tune = (self.coarse_tune as i16 + step).clamp(-64, 63) as i8,
            (0, 5) => self.modulation_range = carry(self.modulation_range, 128),
            _ => {}
        }
    }
}

/// The settings of the module as a whole.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Master {
    /// 0-127.
    pub volume: u8,
    /// -100 to 100 cents, about (XG goes a little further).
    pub tune_cents: f32,
    /// Semitones, for every channel but the drums.
    pub transpose: i8,
}

impl Default for Master {
    fn default() -> Master {
        Master {
            volume: 127,
            tune_cents: 0.0,
            transpose: 0,
        }
    }
}

/// The state of a module: its sixteen channels and its master settings.
///
/// Index it with a channel, 0-15 (the high bits are ignored, as in a status
/// byte). It holds no notes, so two songs that got here in different ways can
/// be compared; for the notes see [`Receiver`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Channels {
    pub system: System,
    pub master: Master,
    channels: [Channel; CHANNELS],
}

impl Default for Channels {
    /// The state at power-on.
    fn default() -> Channels {
        Channels::reset(System::Unset)
    }
}

impl Index<u8> for Channels {
    type Output = Channel;

    fn index(&self, channel: u8) -> &Channel {
        &self.channels[(channel & 0x0F) as usize]
    }
}

impl Channels {
    /// The state after a system's reset message.
    pub fn reset(system: System) -> Channels {
        let (melodic, drums) = match system {
            System::Gm2 => ((121, 0), (120, 0)),
            System::Xg => ((0, 0), (127, 0)),
            _ => ((0, 0), (0, 0)),
        };
        let channel = |drum: bool| {
            let bank = if drum { drums } else { melodic };
            Channel {
                bank_msb: bank.0,
                bank_lsb: bank.1,
                next_bank: bank,
                drums: drum,
                ..Channel::default()
            }
        };
        Channels {
            system,
            master: Master::default(),
            channels: std::array::from_fn(|c| channel(c == DRUM_CHANNEL as usize)),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Channel> {
        self.channels.iter()
    }

    /// Takes a message. Notes, and the other messages that are about keys, make
    /// no difference here.
    pub fn message(&mut self, message: Message) {
        match message {
            Message::ControlChange {
                channel,
                controller,
                value,
            } => self.at(channel).control(controller, value),
            Message::ProgramChange { channel, program } => self.program(channel, program & 0x7F),
            Message::ChannelPressure { channel, pressure } => {
                self.at(channel).pressure = pressure & 0x7F;
            }
            Message::PitchBend { channel, value } => {
                self.at(channel).bend = value.clamp(-8192, 8191);
            }
            Message::Reset => *self = Channels::default(),
            _ => {}
        }
    }

    fn at(&mut self, channel: u8) -> &mut Channel {
        &mut self.channels[(channel & 0x0F) as usize]
    }

    fn program(&mut self, channel: u8, program: u8) {
        let system = self.system;
        let c = self.at(channel);
        let before = c.bank_msb;
        let bank = if system == System::Gm {
            (0, 0)
        } else {
            c.next_bank
        };
        (c.bank_msb, c.bank_lsb) = bank;
        c.program = program;
        c.drums = match (system, bank.0) {
            (System::Xg, msb) => msb == 126 || msb == 127,
            (System::Gm2, 120) => true,
            (System::Gm2, 121) => false,
            (System::Unset, 127) => true,
            // Only what bank 127 made a drum channel is one no longer.
            (System::Unset, _) if before == 127 => channel & 0x0F == DRUM_CHANNEL,
            _ => c.drums,
        };
    }

    /// The gain of a channel with the master volume, 0 to 1. The master volume
    /// follows the same curve.
    pub fn gain(&self, channel: u8) -> f32 {
        curve(self.master.volume) * self[channel].gain()
    }

    /// How far off its keys a channel plays, in semitones: bend, tuning and
    /// master tuning. The master's transposition, like coarse tuning, leaves the
    /// drums alone.
    pub fn pitch(&self, channel: u8) -> f32 {
        self.pitch_of(channel, None)
    }

    /// The same with a program's own reach of the wheel, as in [`Channel::pitch_of`].
    pub fn pitch_of(&self, channel: u8, own: Option<f32>) -> f32 {
        let c = &self[channel];
        let transpose = if c.drums { 0 } else { self.master.transpose };
        c.pitch_of(own) + self.master.tune_cents / 100.0 + transpose as f32
    }
}
