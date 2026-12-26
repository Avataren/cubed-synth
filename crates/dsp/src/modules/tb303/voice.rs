//! The voice: what the keys or the pattern do, and the way from the oscillator to the amplifier.

use cubed_simd::fast;

use super::circuit::{Circuit, Knobs};
use super::ladder::Ladder;
use super::pattern::{Event, Pattern};
use super::wave::Wave;
use super::*;
use crate::modules::kit::{self, exp2, tanh, Oversample2, Rng};
use crate::Beat;

/// The envelopes are worked out this often, counted from the note's start.
const TICK: usize = 8;
/// `slide` is the time the instrument's makers say; 22 ms, its circuit's time, is 60 over this.
const SLIDE_TIMES: f32 = 2.727;
/// How much wider the oscillator's jumps are drawn for a drive that makes them so much steeper.
const SPREAD: f32 = 0.5;
/// The pitch has to jump by this much for a new note, in octaves: a bend comes in smaller steps.
const JUMP: f32 = 0.03;
/// The key at which `tracking` leaves the filter alone (a low C; a choice, the instrument has none).
const TRACKED_FROM: f32 = 65.406;
/// The ends of the instrument's cutoff knob, in Hz: what the parts of the service notes make of it,
/// set to the 500 Hz in the middle that the notes have one adjust.
const CUTOFF_ENDS: [f32; 2] = [292.0, 2_580.0];
/// What the amplifier's input takes from the filter and from the resonance knob, in units of 2VT at
/// the filter's loudest: 5.45 V over 220k and over 100k, into 2.2k. So a filter turned to full
/// resonance loses little of its loudness, though the ladder behind it lets a fourth through.
const FROM_FILTER: f32 = 1.02;
const FROM_KNOB: f32 = 2.245;
/// The capacitors before those two and after the amplifier, in radians per second: 0.01 uF with 220k
/// and with 100k, 1 uF with 50k.
const THINNED: [f32; 3] = [455.0, 1_000.0, 20.0];
/// A plain note's level behind the amplifier: an accent may be three and a half times as loud.
const LEVEL: f32 = 2.5;

/// What the node hears over a block, one value for each frame.
pub struct Heard<'a> {
    pub lane: [&'a [f32]; LANES.len()],
    /// The pitch with the node's tuning and modulation, and as the key has it.
    pub hz: &'a [f32],
    pub note: &'a [f32],
    pub inputs: &'a Inputs<'a>,
}

impl Heard<'_> {
    /// The key's pitch at a frame.
    fn key(&self, frame: usize) -> f32 {
        let last = self.note.len() - 1;
        fast::max(self.note[frame.min(last)], 1.0)
    }
}

/// What it plays.
pub struct Played<'a> {
    pub sound: &'a mut [f32],
    pub gate: &'a mut [f32],
    pub accent: &'a mut [f32],
}

/// A value on its way over a tick.
#[derive(Clone, Copy, Default)]
struct Way {
    now: f32,
    by: f32,
}

impl Way {
    fn to(&mut self, value: f32) {
        self.by = (value - self.now) * (1.0 / TICK as f32);
    }

    fn jump(&mut self, value: f32) {
        (self.now, self.by) = (value, 0.0);
    }

    #[inline(always)]
    fn next(&mut self) -> f32 {
        self.now += self.by;
        self.now
    }
}

/// What a hand at 0 to 1 does to a knob: nothing in the middle, `ends` at the ends.
fn by_hand(hand: f32, ends: [f32; 2]) -> f32 {
    let turn = 2.0 * hand - 1.0;
    if turn < 0.0 {
        -turn * ends[0]
    } else {
        turn * ends[1]
    }
}

pub struct Core {
    rate: f32,
    pub set: [f32; PARAMS],
    pub pattern: Pattern,
    /// Where the song's beat is in the block.
    pub beat: Beat,
    wave: Wave,
    ladder: Ladder,
    circuit: Circuit,
    down: Oversample2,
    pub sounding: bool,
    /// The key is down and its pattern goes round.
    playing: bool,
    /// The gate of the note that sounds, and whether it is an accent.
    up: bool,
    accented: bool,
    /// The key as it was a frame ago, the pattern's semitones, and in octaves what a slide has left.
    key: f32,
    semitones: f32,
    slide: f32,
    /// Frames until the next tick.
    left: usize,
    ratio: Way,
    tuned: Way,
    level: Way,
    /// What a hand on the resonance adds to where its knob is set.
    turned: Way,
    /// The octaves from the cutoff's setting to either end of the instrument's knob.
    reach: [f32; 2],
    loudness: f32,
    /// What the capacitors at the amplifier hold.
    thinned: [f32; 3],
    thin: [f32; 3],
}

impl Core {
    pub fn new(ctx: &Context) -> Core {
        let rate = ctx.sample_rate;
        let mut set = [0.0; PARAMS];
        for (set, param) in set.iter_mut().zip(Acid::SPEC.params) {
            *set = param.default as f32;
        }
        let mut core = Core {
            rate,
            set,
            pattern: Pattern::new(),
            beat: Beat::untold(rate),
            // (The oscillator of the instrument never stops: a note finds it anywhere.)
            wave: Wave::new(2.0 * rate, Rng::new(ctx.seed).unit()),
            ladder: Ladder::new(2.0 * rate),
            circuit: Circuit::new(),
            down: Oversample2::new(),
            sounding: false,
            playing: false,
            up: false,
            accented: false,
            key: 440.0,
            semitones: 0.0,
            slide: 0.0,
            left: 0,
            ratio: Way { now: 1.0, by: 0.0 },
            tuned: Way::default(),
            level: Way::default(),
            turned: Way::default(),
            reach: [0.0; 2],
            loudness: 1.0,
            thinned: [0.0; 3],
            thin: std::array::from_fn(|k| {
                let rate = if k == 2 { rate } else { 2.0 * rate };
                1.0 - (-THINNED[k] / rate).exp()
            }),
        };
        core.set_reach();
        core
    }

    /// The cutoff was set: how far a hand can turn it from there. One that is set beyond the
    /// instrument's ends stays where it is.
    pub fn set_reach(&mut self) {
        let set = fast::max(self.set[CUTOFF], 1.0);
        let [low, high] = CUTOFF_ENDS;
        self.reach = [
            fast::min((low / set).log2(), 0.0),
            fast::max((high / set).log2(), 0.0),
        ];
    }

    /// What a hand on the resonance adds at a frame: up to the instrument's most, unless it is set
    /// beyond that, and down to nothing.
    fn resonance_turned(&self, heard: &Heard<'_>, at: usize) -> f32 {
        let set = self.set[RESONANCE];
        by_hand(heard.lane[10][at], [-set, fast::max(1.0 - set, 0.0)])
    }

    /// The knobs at a frame.
    fn knobs(&self, heard: &Heard<'_>, at: usize) -> Knobs {
        Knobs {
            depth: heard.lane[3][at],
            resonance: fast::min(
                fast::max(heard.lane[2][at] + self.resonance_turned(heard, at), 0.0),
                1.0,
            ),
            accent: heard.lane[5][at],
            decay: heard.lane[4][at],
            accent_decay: self.set[ACCENT_DECAY],
            sweep: self.set[SWEEP],
            volume_decay: self.set[VOLUME_DECAY],
            attack: self.set[ATTACK],
            release: self.set[RELEASE],
        }
    }

    /// The gate of the key goes up or down.
    pub fn key(&mut self, heard: &Heard<'_>, at: usize, down: bool) {
        self.key = heard.key(at);
        if !down {
            self.playing = false;
            self.pattern.stop();
            return self.let_go();
        }
        let velocity = kit::velocity(heard.inputs, at);
        let felt = self.set[VELOCITY];
        self.loudness = 1.0 - felt + felt * velocity;
        if self.set[PATTERN] >= 0.5 {
            self.playing = true;
            match self.place_in_song(at) {
                Some(place) => self.pattern.join(place),
                None if self.set[TEMPO_SYNC] > 0.0 => self.pattern.start_in_time(),
                None => self.pattern.start(),
            }
            if !self.sounding {
                self.wake(heard, at, self.pattern.pitch());
            }
        } else {
            self.playing = false;
            self.start(heard, at, 0.0, self.hard(heard, at));
        }
    }

    /// Steps of the pattern in a beat.
    fn steps_a_beat(&self) -> f64 {
        if self.set[DIVISION] >= 0.5 {
            3.0
        } else {
            4.0
        }
    }

    fn steps_a_frame(&self, heard: &Heard<'_>, at: usize) -> f64 {
        if self.set[TEMPO_SYNC] > 0.0 {
            return self.beat.pace(at) * self.steps_a_beat();
        }
        f64::from(heard.lane[7][at]) * self.steps_a_beat() / (60.0 * f64::from(self.rate))
    }

    /// How many steps a frame is from the start of the song, if the pattern stands on its beat.
    fn place_in_song(&self, at: usize) -> Option<f64> {
        let stands = self.set[TEMPO_SYNC] == ON_BEAT && self.beat.runs(at);
        stands.then(|| self.beat.place(at) * self.steps_a_beat())
    }

    /// Whether the note at a frame is struck hard enough for an accent.
    fn hard(&self, heard: &Heard<'_>, at: usize) -> bool {
        kit::velocity(heard.inputs, at) >= self.set[ACCENT_FROM]
    }

    /// A note with a start of its own.
    fn start(&mut self, heard: &Heard<'_>, at: usize, semitones: f32, accented: bool) {
        if !self.sounding {
            self.wake(heard, at, semitones);
        }
        (self.semitones, self.slide) = (semitones, 0.0);
        self.ratio.jump(kit::semitones(semitones));
        self.circuit.strike(accented);
        (self.up, self.accented, self.left) = (true, accented, 0);
    }

    /// A note that is tied to the one before: its pitch is reached by a slide.
    fn tie(&mut self, octaves: f32, accented: bool) {
        self.slide -= octaves;
        self.circuit.slide(accented);
        (self.accented, self.left) = (accented, 0);
    }

    fn let_go(&mut self) {
        self.circuit.let_go();
        (self.up, self.left) = (false, 0);
    }

    /// The first note after a silence.
    fn wake(&mut self, heard: &Heard<'_>, at: usize, semitones: f32) {
        self.sounding = true;
        self.ladder.silence();
        self.down.reset();
        self.thinned = [0.0; 3];
        self.level.jump(0.0);
        self.turned.jump(self.resonance_turned(heard, at));
        self.semitones = semitones;
        self.wave.settle(heard.hz[at] * kit::semitones(semitones));
        let says = self.circuit.step(&self.knobs(heard, at), 0.0);
        self.tuned.jump(self.aim(heard, at, says.octaves));
    }

    /// The ladder's coefficient for the cutoff at a frame, `octaves` from where the knob is.
    fn aim(&self, heard: &Heard<'_>, at: usize, octaves: f32) -> f32 {
        let mut octaves = octaves + by_hand(heard.lane[9][at], self.reach);
        if self.set[TRACKING] > 0.0 {
            let key = heard.key(at) * (1.0 / TRACKED_FROM);
            octaves += self.set[TRACKING] * (key.log2() + self.semitones / 12.0);
        }
        let hz = heard.lane[1][at] * exp2(octaves);
        self.ladder.tuned(fast::min(fast::max(hz, 10.0), 20_000.0))
    }

    fn tick(&mut self, heard: &Heard<'_>, at: usize) {
        self.left = TICK;
        let seconds = TICK as f32 / self.rate;
        let knobs = self.knobs(heard, at);
        let says = self.circuit.step(&knobs, seconds);
        self.tuned.to(self.aim(heard, at, says.octaves));
        self.level.to(says.level * self.loudness * LEVEL);
        self.turned.to(self.resonance_turned(heard, at));
        if self.slide != 0.0 {
            let slide = self.set[SLIDE];
            self.slide *= if slide > 0.0 {
                exp2(-std::f32::consts::LOG2_E * SLIDE_TIMES * seconds / slide)
            } else {
                0.0
            };
            if self.slide.abs() < 1e-6 {
                self.slide = 0.0;
            }
        }
        self.ratio.to(exp2(self.semitones / 12.0 + self.slide));
        if self.circuit.is_over() {
            // What the last capacitor still holds would only keep the voice busy.
            self.thinned[2] *= 0.97;
        }
    }

    /// What the pattern does at a frame.
    fn follow(&mut self, heard: &Heard<'_>, at: usize) {
        while let Some(event) = self.pattern.event() {
            match event {
                Event::Off => self.let_go(),
                Event::Note {
                    semitones,
                    accented,
                    tied: false,
                } => self.start(heard, at, semitones, accented),
                Event::Note {
                    semitones,
                    accented,
                    ..
                } => {
                    let by = (semitones - self.semitones) / 12.0;
                    self.semitones = semitones;
                    self.tie(by, accented);
                }
            }
        }
    }

    pub fn run(&mut self, heard: &Heard<'_>, played: &mut Played<'_>, from: usize, to: usize) {
        if !self.sounding {
            played.sound[from..to].fill(0.0);
            played.gate[from..to].fill(0.0);
            played.accent[from..to].fill(0.0);
            return self.rest(to - from);
        }
        let mut at = from;
        while at < to {
            // A key under a held one: its pitch jumps.
            let key = heard.key(at);
            if key != self.key {
                let octaves = (key / self.key).log2();
                self.key = key;
                if octaves.abs() > JUMP && self.circuit.is_up() {
                    let accented = if self.playing {
                        self.accented
                    } else {
                        self.hard(heard, at)
                    };
                    self.tie(octaves, accented);
                }
            }
            let mut until = to;
            let mut rate = 0.0;
            if self.playing {
                rate = self.steps_a_frame(heard, at);
                match self.place_in_song(at) {
                    // (It is looked at once a tick at least.)
                    Some(place) => self.pattern.stand(place, (2 * TICK) as f64 * rate),
                    None => self.pattern.leave(),
                }
                if self.set[TEMPO_SYNC] > 0.0 {
                    until = self.beat.next_turn(at).map_or(to, |turn| turn.min(to));
                }
                self.follow(heard, at);
                until = until.min(at + self.pattern.wait(rate).max(1));
            }
            if self.left == 0 {
                self.tick(heard, at);
            }
            until = until.min(at + self.left);
            // (Up to where the key changes.)
            until = (at + 1..until)
                .find(|i| heard.key(*i) != key)
                .unwrap_or(until);
            self.sound(heard, &mut played.sound[at..until], at);
            played.gate[at..until].fill(if self.up { 1.0 } else { 0.0 });
            played.accent[at..until].fill(if self.up && self.accented { 1.0 } else { 0.0 });
            self.left -= until - at;
            if self.playing {
                self.pattern.pass(until - at, rate);
            }
            at = until;
        }
        if !self.playing && self.circuit.is_over() && self.thinned[2].abs() < 1e-4 {
            self.sounding = false;
        }
    }

    /// The frames from `at` on, within a tick.
    #[inline]
    fn sound(&mut self, heard: &Heard<'_>, out: &mut [f32], at: usize) {
        for (i, out) in out.iter_mut().enumerate() {
            let i = at + i;
            let hz = fast::min(heard.hz[i] * self.ratio.next(), 0.45 * self.rate);
            let (g, level) = (self.tuned.next(), self.level.next());
            let (square, knob) = (heard.lane[0][i], heard.lane[2][i] + self.turned.next());
            let knob = fast::max(knob, 0.0);
            // The wiper of the resonance knob is loaded: half way up it gives two fifths.
            let resonance = if knob < 1.0 {
                knob / (1.0 + knob * (1.0 - knob))
            } else {
                knob
            };
            let drive = heard.lane[6][i];
            let drive = 1.0 + 15.0 * drive * drive;
            // (Taken back by about what it makes louder.)
            let level = level / (0.5 + 0.5 * drive);
            let corner = 1.0 + SPREAD * (drive - 1.0);
            let two = std::array::from_fn(|_| {
                let x = self
                    .ladder
                    .next(self.wave.next(hz, square, corner) * drive, g, resonance);
                // The filter's sound and that at the resonance knob go to the amplifier side by side.
                let (a, b) = (x * FROM_FILTER, x * resonance * FROM_KNOB);
                self.thinned[0] += self.thin[0] * (a - self.thinned[0]);
                self.thinned[1] += self.thin[1] * (b - self.thinned[1]);
                tanh(a - self.thinned[0] + b - self.thinned[1])
            });
            let x = self.down.down(two) * level;
            self.thinned[2] += self.thin[2] * (x - self.thinned[2]);
            *out = x - self.thinned[2];
        }
    }

    /// Time that passed in silence: the oscillator runs on, the charge of the accents drains.
    pub fn rest(&mut self, samples: usize) {
        let seconds = samples as f32 / self.rate;
        self.wave.rest(seconds, self.key);
        self.circuit.rest(self.set[DECAY], self.set[SWEEP], seconds);
    }

    pub fn silence(&mut self) {
        (self.sounding, self.playing, self.up, self.accented) = (false, false, false, false);
        (self.slide, self.semitones, self.left) = (0.0, 0.0, 0);
        self.pattern.stop();
        self.circuit.silence();
        self.ladder.silence();
        self.down.reset();
        self.thinned = [0.0; 3];
        self.level.jump(0.0);
        self.ratio.jump(1.0);
    }

    pub fn flush(&mut self) {
        self.ladder.flush();
        self.circuit.flush();
        self.down.flush();
        kit::flush(&mut self.thinned);
    }

    /// What a slide has left, in octaves.
    #[cfg(test)]
    pub fn octaves(&self) -> f32 {
        self.slide
    }

    #[cfg(test)]
    pub fn envelope(&self) -> f32 {
        self.circuit.main()
    }

    /// Where the filter stands.
    #[cfg(test)]
    pub fn filter_hz(&self) -> f32 {
        let turn = (self.tuned.now * super::ladder::SINGS_AT).atan();
        turn / std::f32::consts::PI * 2.0 * self.rate
    }
}
