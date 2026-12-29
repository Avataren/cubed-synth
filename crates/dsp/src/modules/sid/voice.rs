//! A chip and its player, frame by frame in time with the note or with the song.

use cubed_sid::instrument::{Hands, Player, Program, Start, REGISTERS};
use cubed_sid::revision::R3;
use cubed_sid::{Chip, SidModel};

use super::panel::*;
use super::settings;
use crate::beat::Beat;
use crate::modules::kit::Rng;
use crate::modules::Context;

/// What the chip's output is multiplied by: one oscillator at its full level is between -1 and 1
/// then, as other nodes are at a gain of 1. (The chip leaves room for three, and for its filter.)
const LEVEL: f32 = 5.88;
/// Octaves by which the softest touch has the cutoff lower than the hardest, with `vel_cutoff` at 1.
pub const TOUCH: f64 = 5.0;
/// Where `tracking` leaves the cutoff alone, as in the synth's own filter: the A below middle C.
const TRACK_HZ: f64 = 220.0;
/// The most and the fewest frames a second. (A song's tempo may ask for others.)
const MOST_FRAMES: f64 = 1000.0;
const FEWEST_FRAMES: f64 = 0.1;
/// Seconds between two steps of a pitch that does not wait for the frames.
const BEND_SECONDS: f64 = 0.0007;
/// Seconds in which the sound of a note fades that another takes over from nothing.
const FADE_SECONDS: f32 = 0.003;
/// Below this nothing is heard of the chip's output, and after so many seconds of it it sleeps.
const QUIET: f32 = 2e-6;
const QUIET_SECONDS: f32 = 0.005;

/// `restart`: what a note does on a voice that still sounds.
const AS_THE_CHIP: f32 = 1.0;
const HARD: f32 = 2.0;

/// What reaches the voice in a block, frame by frame.
pub struct Around<'a> {
    /// The pulse width, the cutoff, the resonance and the vibrato's depth.
    pub lanes: [&'a [f32]; 4],
    pub hz: &'a [f32],
    /// What moves the third oscillator: to be added, and to be multiplied by.
    pub third: Option<(&'a mut [f32], &'a mut [f32])>,
    pub outside: Option<&'a [f32]>,
}

pub struct Core {
    chip: Chip,
    player: Player,
    program: Program,
    pub beat: Beat,
    rate: f64,
    restart: f32,
    /// Seconds between two frames; in time with the song, how many of them are a beat.
    seconds: f64,
    in_time: Option<f64>,
    tracking: f64,
    vel_level: f32,
    vel_cutoff: f64,

    /// Samples until the next frame, and between two.
    to_frame: f64,
    length: f64,
    /// Samples until the pitch moves between the frames.
    to_bend: usize,
    bend_every: usize,
    /// How hard the key was struck, and the level that makes, on its way there.
    velocity: f32,
    level: f32,
    level_step: f32,
    /// After a hard restart: by how many samples the note began later than its key went down, so
    /// far. If the key is up, how many more the note has: it comes up for the player as much later.
    late: Option<usize>,
    let_go: Option<usize>,

    /// The chip runs; there is a note that is not over.
    awake: bool,
    sounds: bool,
    /// Samples for which nothing was heard.
    quiet: usize,
    settle: usize,
    /// The end of a note that another took over, and where in it it is.
    fade: Vec<f32>,
    faded: usize,
}

impl Core {
    pub fn new(ctx: &Context) -> Core {
        let rate = ctx.sample_rate as f64;
        let mut chip = Chip::at_any_rate(SidModel::Sid6581, &R3, rate);
        chip.open_filter();
        let mut dice = Rng::new(ctx.seed);
        chip.set_phases([(); 3].map(|_| dice.next_u32()));
        let fade = (FADE_SECONDS * ctx.sample_rate) as usize + 1;
        Core {
            chip,
            player: Player::new(),
            program: Program::default(),
            beat: Beat::untold(ctx.sample_rate),
            rate,
            restart: 0.0,
            seconds: settings::frame_seconds(0.0),
            in_time: None,
            tracking: 0.0,
            vel_level: 0.0,
            vel_cutoff: 0.0,
            to_frame: 0.0,
            length: settings::frame_seconds(0.0) * rate,
            to_bend: 0,
            bend_every: ((BEND_SECONDS * rate) as usize).max(1),
            velocity: 1.0,
            level: 1.0,
            level_step: 1.0 / fade as f32,
            late: None,
            let_go: None,
            awake: false,
            sounds: false,
            quiet: 0,
            settle: (QUIET_SECONDS * ctx.sample_rate) as usize,
            fade: vec![0.0; fade],
            faded: fade,
        }
    }

    /// The setting `index` has changed.
    pub fn set(&mut self, index: usize, set: &[f32; PARAMS_LEN]) {
        let value = set[index];
        match index {
            CHIP => {
                let (model, profile) = settings::chip(value);
                // Under a note one chip fades and the other comes in: a 6581's waves are not
                // centred as an 8580's are, and the way from one to the other would be a click.
                let sounds = self.awake && self.chip.model() != model;
                if sounds {
                    self.fade_out();
                }
                self.chip.set_profile(profile);
                // (Both chips there are can be built.)
                let _ = self.chip.set_model(model);
                if sounds {
                    self.chip.settle();
                    self.level = 0.0;
                }
            }
            FRAMES => self.seconds = settings::frame_seconds(value),
            TEMPO_SYNC | BEAT_FRAMES => {
                self.in_time = (set[TEMPO_SYNC] != 0.0).then_some(f64::from(set[BEAT_FRAMES]));
            }
            RESTART => self.restart = value,
            TRACKING => self.tracking = f64::from(value),
            VEL_LEVEL => self.vel_level = value,
            VEL_CUTOFF => self.vel_cutoff = f64::from(value),
            _ => settings::apply(&mut self.program, index, set),
        }
    }

    /// The frequency register of an oscillator, and its control register.
    #[cfg(test)]
    pub fn written(&self, oscillator: u8) -> (u16, u8) {
        let at = |reg: u8| self.chip.written(7 * oscillator + reg);
        (u16::from_le_bytes([at(0), at(1)]), at(4))
    }

    /// Where the filter stands.
    #[cfg(test)]
    pub fn cutoff_hz(&self) -> f64 {
        let [low, high] = [21, 22].map(|reg| u16::from(self.chip.written(reg)));
        self.chip.cutoff_hz_of(high << 3 | low)
    }

    /// Whether there is something to render.
    pub fn runs(&self) -> bool {
        self.awake
    }

    /// Whether there is a note that is not over, or the rest of one.
    pub fn sounds(&self) -> bool {
        self.sounds
    }

    pub fn silence(&mut self) {
        self.sleep();
        self.player = Player::new();
        self.faded = self.fade.len();
        self.let_go = None;
    }

    fn sleep(&mut self) {
        self.player.release(&mut self.chip);
        self.chip.close();
        self.chip.settle();
        (self.awake, self.sounds, self.quiet) = (false, false, 0);
    }

    pub fn key_down(&mut self, velocity: f32) {
        // (The sound from outside goes on; its level does not jump.)
        let beside = self.awake && !self.sounds;
        let how = match self.restart {
            _ if !self.sounds => Start::Clean,
            HARD => Start::Hard,
            AS_THE_CHIP => Start::Gate,
            // (A note that lasted no longer than the fading of the one before has hardly begun.)
            _ if self.faded < self.fade.len() => Start::Gate,
            _ => {
                self.fade_out();
                Start::Clean
            }
        };
        self.player.start(how, &mut self.chip);
        self.velocity = velocity;
        if how == Start::Clean && !beside {
            self.level = self.loudness();
        }
        (self.late, self.let_go) = ((how == Start::Hard).then_some(0), None);
        (self.awake, self.sounds, self.quiet) = (true, true, 0);
        self.to_frame = 0.0;
    }

    pub fn key_up(&mut self) {
        match self.late {
            Some(late) if self.sounds => self.let_go = Some(late),
            _ => self.release(),
        }
    }

    fn release(&mut self) {
        self.let_go = None;
        self.player.release(&mut self.chip);
        if self.restart == 0.0 {
            self.chip.close_unstruck();
        }
    }

    /// Keeps what would be heard next of the note that ends here, falling to nothing: it is added
    /// to the one that begins.
    fn fade_out(&mut self) {
        let n = self.fade.len();
        self.chip.run(&mut self.fade, None);
        let gain = LEVEL * self.level;
        for (i, x) in self.fade.iter_mut().enumerate() {
            let left = 1.0 - (i + 1) as f32 / n as f32;
            *x *= gain * left * left * (3.0 - 2.0 * left);
        }
        self.faded = 0;
    }

    fn loudness(&self) -> f32 {
        self.velocity.max(1e-3).powf(2.0 * self.vel_level)
    }

    /// Fills `out`, which begins at `from` in the block.
    pub fn run(&mut self, around: &Around, from: usize, out: &mut [f32]) {
        let (mut at, end) = (0, out.len());
        while at < end {
            let now = from + at;
            if !self.awake {
                // It wakes at the first sample from outside.
                let mut outside = around.outside.iter().flat_map(|x| &x[now..from + end]);
                let still = outside.position(|x| *x != 0.0).unwrap_or(end - at);
                out[at..at + still].fill(0.0);
                at += still;
                (self.awake, self.quiet) = (at < end, 0);
                continue;
            }
            self.keep_time(now);
            if self.to_frame <= 0.0 {
                if self.has_settled() {
                    self.sleep();
                    continue;
                }
                let hands = self.hands(around, now);
                self.player.frame(&self.program, &hands, &mut self.chip);
                self.to_frame += self.length;
                self.to_bend = self.bend_every;
            } else if self.program.smooth && self.to_bend == 0 {
                let hands = self.hands(around, now);
                let part = (1.0 - self.to_frame / self.length).clamp(0.0, 1.0);
                self.player
                    .bend(&self.program, &hands, part, &mut self.chip);
                self.to_bend = self.bend_every;
            }
            let mut n = (self.to_frame.ceil() as usize).clamp(1, end - at);
            // (Whether it may sleep is looked at when it has been quiet for just long enough, and at
            // every frame: not at a block's end, or the next note would depend on the blocks.)
            if self.quiet <= self.settle {
                n = n.min(self.settle + 1 - self.quiet);
            }
            if self.program.smooth {
                n = n.min(self.to_bend.max(1));
            }
            if let Some(turn) = self.in_time.and(self.beat.next_turn(now)) {
                n = n.min(turn - now);
            }
            // (The silence before a note is as long as its frames are, whatever the tempo does
            // meanwhile; the key comes up after it.)
            let waits = self.late.is_some() && self.player.waits();
            if let Some(left) = self.let_go.filter(|_| !waits) {
                n = n.min(left.max(1));
            }
            let outside = around.outside.map(|x| &x[now..now + n]);
            self.sound(outside, &mut out[at..at + n]);
            self.to_frame -= n as f64;
            self.to_bend = self.to_bend.saturating_sub(n);
            if waits {
                self.late = self.late.map(|late| late + n);
            } else if let Some(left) = &mut self.let_go {
                *left = left.saturating_sub(n);
                if *left == 0 {
                    self.release();
                }
            }
            at += n;
            if self.quiet == self.settle + 1 && self.has_settled() {
                self.sleep();
            }
        }
    }

    /// One frame by itself, and the registers after it.
    pub fn frame(&mut self, around: &Around) -> [u8; REGISTERS] {
        let hands = self.hands(around, 0);
        self.player.frame(&self.program, &hands, &mut self.chip);
        self.chip.flush_writes();
        std::array::from_fn(|reg| self.chip.written(reg as u8))
    }

    /// The length of a frame may change with the song's tempo: what is left of the one that stands
    /// changes with it.
    fn keep_time(&mut self, now: usize) {
        let length = match self.in_time {
            Some(frames) => 1.0 / (self.beat.pace(now) * frames),
            None => self.seconds * self.rate,
        };
        let length = length.clamp(self.rate / MOST_FRAMES, self.rate / FEWEST_FRAMES);
        if length != self.length {
            self.to_frame *= length / self.length;
            self.length = length;
        }
    }

    /// What the hands do at a frame of the block.
    fn hands(&self, around: &Around, now: usize) -> Hands {
        let [pulse, cutoff, resonance, vibrato] = (around.lanes).map(|lane| f64::from(lane[now]));
        let hz = f64::from(around.hz[now]);
        let mut octaves = -TOUCH * self.vel_cutoff * f64::from(1.0 - self.velocity);
        if self.tracking > 0.0 {
            octaves += self.tracking * (hz / TRACK_HZ).log2().clamp(-10.0, 10.0);
        }
        let third = match &around.third {
            Some((add, mul)) => f64::from(add[now] * mul[now]),
            None => 0.0,
        };
        Hands {
            hz,
            pulse,
            cutoff,
            octaves,
            resonance,
            vibrato,
            third: if third.is_finite() {
                third.clamp(-10.0, 10.0)
            } else {
                0.0
            },
            outside: around.outside.is_some(),
        }
    }

    /// The chip's sound, at the level of the touch, with what is left of the note before.
    fn sound(&mut self, outside: Option<&[f32]>, out: &mut [f32]) {
        self.chip.run(out, outside);
        // Up to where something is heard: of the chip, of the note before, from outside.
        let until = |i: Option<usize>| i.map_or(0, |i| i + 1);
        let heard = until(out.iter().rposition(|x| x.abs() > QUIET))
            .max((self.fade.len() - self.faded).min(out.len()))
            .max(until(
                outside.and_then(|x| x.iter().rposition(|x| *x != 0.0)),
            ));
        self.quiet = match heard {
            0 => self.quiet + out.len(),
            _ => out.len() - heard,
        };

        let loudness = self.loudness();
        if self.level == loudness {
            out.iter_mut().for_each(|x| *x *= LEVEL * loudness);
        } else {
            for x in out.iter_mut() {
                let way = loudness - self.level;
                self.level = if way.abs() <= self.level_step {
                    loudness
                } else {
                    self.level + self.level_step.copysign(way)
                };
                *x *= LEVEL * self.level;
            }
        }
        if self.faded < self.fade.len() {
            for (x, fade) in out.iter_mut().zip(&self.fade[self.faded..]) {
                *x += fade;
            }
            self.faded = (self.faded + out.len()).min(self.fade.len());
        }

        if outside.is_some() && self.is_over() {
            // What is heard from now on is not the note.
            self.sounds = false;
        }
    }

    fn is_over(&self) -> bool {
        self.let_go.is_none() && self.player.is_over(&self.program, &self.chip)
    }

    /// Whether nothing is heard any more, and nothing will be unless a key is struck.
    fn has_settled(&self) -> bool {
        self.quiet > self.settle && self.is_over()
    }
}
