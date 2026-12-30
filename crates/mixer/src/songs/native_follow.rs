//! Bringing a native song that plays to where its document is, whatever an edit did to it.
//!
//! Most edits of a playing song are one block or one control ([`SongData`], [`LiveControl`]).
//! The others ask for something the player has not got: another pattern, a track, an
//! instrument for a clip. For those a [`SongFollow`] keeps what the player was built with and
//! given since, compares the edited song with it, and says what is missing as a list of
//! [`SongStep`]s: engines to be built, then the song's cells, clips and lanes in one block. The
//! engines that are there play on, so nothing that sounds is cut off.
//!
//! The work is done off the audio thread (natively on a thread of its own), or, where that is
//! the only thread there is (a browser's worklet), a step at a time.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use cubed_tracker::native::{read_cmod, Chain, NativeProgram, NativeSong, SongTimes, MAX_TRACKS};

use super::native_audio::AudioPlay;
use super::native_bank::{BankSlot, CellEngine, NativeBuild};
use super::native_chain::{chain_plans, ChainPlan, ChainStep, ChainsGiven, Place};
use super::native_engine::EngineNeed;
use super::native_live::{LiveControl, SongData, SongProgram};
use super::native_moves::TrackNames;
use super::native_play::{LeftOver, SongNeeds, SongPlay};
use super::native_strips::slot_users;
use super::native_strips::SongSends;

/// How much longer an engine that was replaced takes to fade out than the player needs for it,
/// in seconds: it is fetched after that ([`SongStep::Fetch`]).
pub const FETCH_AFTER_SECONDS: f32 = 0.05;

/// What a player has, and how it was built. See the module docs.
pub struct SongFollow {
    rate: f32,
    build: NativeBuild,
    /// The song it was opened with, until its needs are asked for.
    opened: Option<NativeSong>,
    needs: Option<SongNeeds>,
    chains: ChainsGiven,
    tracks: TrackNames,
}

/// An edited song, and what a host knows of it that is not in it.
#[derive(Clone, Debug)]
pub struct SongUpdate {
    pub song: NativeSong,
    /// The tracks and slots that keys play by hand ([`NativeBuild::armed`]).
    pub armed: Vec<(u8, u8)>,
    /// The slots a preview asked for ([`NativeBuild::extra_slots`]).
    pub extra_slots: Vec<u8>,
    /// The slots whose patch or volume differs from the last update's only by parameters that
    /// the player was told as they changed (`SongControl::SetPatchParam`): their engines are as
    /// they should be.
    pub heard: Vec<u8>,
    /// The slots of which the player was told parameters since the last update, too, but whose
    /// patch changed otherwise as well: their engines are built anew, whatever they were built of.
    pub turned: Vec<u8>,
}

/// One thing to do for an update, in the order they come in.
pub enum SongStep {
    /// To be delivered as it is.
    Give(SongData),
    /// To be set.
    Set(LiveControl),
    /// To be built: an engine for the cells of a slot, or of a track on it.
    Cells(BankSlot, Option<u8>),
    /// To be built: an instrument of a track.
    Engine(EngineNeed),
    /// To be built: the reverb and the chorus.
    Sends,
    /// To be built: the effects of a track or of the song, one new one at most.
    Chain(ChainStep),
    /// An engine that was replaced has faded out [`FETCH_AFTER_SECONDS`] after the last step
    /// before it: [`SongData::Nothing`] is to be delivered to get it back.
    Fetch,
}

impl SongStep {
    /// Whether it takes milliseconds.
    pub fn builds(&self) -> bool {
        matches!(
            self,
            SongStep::Cells(..) | SongStep::Engine(_) | SongStep::Sends
        ) || matches!(self, SongStep::Chain(step) if step.builds())
    }
}

/// A step that was taken: what to send the player.
pub enum StepDone {
    Data(SongData),
    Control(LiveControl),
}

impl SongFollow {
    /// For a player of `song` at `rate`, built with `build`.
    pub fn new(song: NativeSong, build: NativeBuild, rate: f32) -> SongFollow {
        SongFollow {
            rate,
            build,
            chains: ChainsGiven::of_song(&song),
            tracks: TrackNames::of(&song),
            opened: Some(song),
            needs: None,
        }
    }

    pub fn build(&self) -> &NativeBuild {
        &self.build
    }

    /// What brings the player to the song of `update`. An error says why it cannot be played;
    /// the player is as it was then. **Allocates, and reads the whole song.**
    pub fn update(&mut self, update: SongUpdate) -> Result<VecDeque<SongStep>, String> {
        let SongUpdate {
            song,
            armed,
            extra_slots,
            heard,
            turned,
        } = update;
        if self.needs.is_none() {
            let opened = self.opened.as_ref().unwrap_or(&song);
            let program = NativeProgram::build(opened)?;
            self.needs = Some(SongNeeds::of(opened, &program, &self.build));
        }
        let program = NativeProgram::build(&song)?;
        self.opened = None;
        self.build.armed = armed;
        self.build.extra_slots = extra_slots;
        let mut needs = SongNeeds::of(&song, &program, &self.build);
        let mut before = self
            .needs
            .take()
            .expect("they were worked out above, if not before");
        // From here on all is by the places the tracks have now.
        let moves = self.tracks.follow(&song);
        if let Some(moves) = &moves {
            self.chains.move_tracks(moves);
        }
        let mut left = LeftOver::default();
        if self.tracks.chained() != 0 || moves.is_some() {
            let (chained, users) = (self.tracks.chained(), slot_users(&program));
            left = needs.go_on_from(&mut before, moves.as_ref(), chained, &users);
        }
        for slot in heard {
            before.take_as_heard(slot, &needs);
        }
        for slot in turned {
            before.forget(slot);
        }
        needs.hold(&before);
        let news = needs.news(&before);
        let replaced = news
            .engines
            .iter()
            .filter(|n| {
                let same = |o: &&EngineNeed| (o.track, o.slot) == (n.track, n.slot);
                before.engines.iter().any(|o| same(&o))
            })
            .count();
        // (Nobody waits for the engine of a slot whose last one goes with its track.)
        let goes = |slot: &BankSlot| left.slots.contains(&slot.slot);
        let late: Vec<_> = needs.slots.iter().filter(|s| goes(s)).cloned().collect();
        let cells = news.cells.into_iter();
        let cells = cells.filter(|(slot, track)| track.is_some() || !goes(slot));
        before.let_go(&left);
        needs.keep(&before, &song);
        self.needs = Some(needs);

        // Engines and effects that come before the program are put where the player has their
        // tracks until then, and go with them. The paths are those of the places after it.
        let place = |track: u8| moves.map_or(track, |moves| moves.from(track));
        let mut steps = VecDeque::new();
        let paths = news.paths.map(|paths| SongData::Paths(Box::new(paths)));
        let (first, then) = match moves {
            None => (paths, None),
            Some(_) => (None, paths),
        };
        steps.extend(first.map(SongStep::Give));
        if news.sends {
            steps.push_back(SongStep::Sends);
        }
        steps.extend(cells.map(|(slot, track)| SongStep::Cells(slot, track.map(place))));
        steps.extend(news.engines.into_iter().map(|mut need| {
            need.track = place(need.track);
            SongStep::Engine(need)
        }));
        // The effects of a track that is new are there before its notes: it is not to be heard
        // without them.
        let (first, last): (Vec<_>, Vec<_>) = self
            .chains_for(&song)
            .into_iter()
            .partition(|(place, _)| matches!(place, Place::Track(t) if self.tracks.is_new(*t)));
        let mut fetches = replaced + left.engines.min(MAX_TRACKS);
        for (place, plan) in first {
            let mut chains = self.chains.steps(place, &plan);
            if let Some(moves) = &moves {
                let back = moves.back();
                chains.iter_mut().for_each(|step| step.move_tracks(&back));
            }
            fetches += chains.iter().filter(|step| step.leaves()).count();
            steps.extend(chains.into_iter().map(SongStep::Chain));
        }
        // Every block is given anew, whatever was said before: it leaves nothing to be wrong.
        steps.push_back(SongStep::Give(SongData::Program(Box::new(SongProgram {
            play: SongPlay::of_song(&song),
            program,
            keep: false,
            moves,
        }))));
        steps.extend(then.map(SongStep::Give));
        // (Nothing recorded starts between the two.)
        let audio = song.audio.is_some().then(|| SongTimes::new(&song));
        let audio = audio.and_then(|times| AudioPlay::new(&song, &times, self.rate));
        steps.push_back(SongStep::Give(SongData::Audio(audio.map(Arc::new))));
        // (What still rings of a track that is gone keeps the level it had.)
        let over = moves.map_or(0, |moves| moves.left_over());
        let tracks = (0..MAX_TRACKS).filter(|track| over >> track & 1 == 0);
        steps.extend(tracks.map(|track| {
            SongStep::Set(LiveControl::Strip {
                track: track as u8,
                strip: song.strip(track),
            })
        }));
        steps.push_back(SongStep::Set(LiveControl::Returns(song.returns())));
        steps.push_back(SongStep::Set(LiveControl::Output(song.output())));
        for (place, plan) in last {
            let chains = self.chains.steps(place, &plan);
            fetches += chains.iter().filter(|step| step.leaves()).count();
            steps.extend(chains.into_iter().map(SongStep::Chain));
        }
        steps.extend(late.into_iter().map(|slot| SongStep::Cells(slot, None)));
        steps.extend((0..fetches).map(|_| SongStep::Fetch));
        Ok(steps)
    }

    /// Every place that has effects, in the player or in the song, with what it is to have.
    fn chains_for(&self, song: &NativeSong) -> Vec<(Place, ChainPlan)> {
        let mut plans = chain_plans(song);
        for place in self.chains.places() {
            if plans.iter().all(|(there, _)| *there != place) {
                plans.push((place, ChainPlan::default()));
            }
        }
        plans
    }

    /// Brings the player to an edited chain (`None`: the place has none any more) where
    /// [`SongReach::takes_chain`](super::SongReach::takes_chain) said that a block is enough, and
    /// no update is under way: what to deliver, in this order. [`FETCH_AFTER_SECONDS`] later
    /// [`SongData::Nothing`] fetches what has faded out, once for each. **Builds the new
    /// effects.**
    pub fn chain(&mut self, place: Place, chain: Option<&Chain>) -> Result<Vec<SongData>, String> {
        let steps = self.chain_steps(place, chain);
        Ok(steps
            .iter()
            .map(|step| SongData::Chain(step.build(self.rate)))
            .collect())
    }

    /// The same, not built yet: blocks with one new effect each at most. Where an update is
    /// under way, they come behind its steps.
    pub fn chain_steps(&mut self, place: Place, chain: Option<&Chain>) -> Vec<ChainStep> {
        let plan = chain.map(ChainPlan::from).unwrap_or_default();
        if !plan.is_empty() {
            self.tracks.note_effects(place);
        }
        self.chains.steps(place, &plan)
    }

    /// Takes a step. An engine that cannot be built (its patch says why) is an error, and the
    /// notes it was for are silent; the steps after it are good all the same. **Takes
    /// milliseconds for a step that [builds](SongStep::builds).**
    pub fn take(&self, step: SongStep) -> Result<StepDone, String> {
        Ok(StepDone::Data(match step {
            SongStep::Give(data) => data,
            SongStep::Set(control) => return Ok(StepDone::Control(control)),
            SongStep::Cells(slot, track) => {
                SongData::Cells(CellEngine::build(&slot, track, self.rate, &self.build)?)
            }
            SongStep::Engine(need) => SongData::Engine(need.build(self.rate, self.build.seed)?),
            SongStep::Sends => SongData::Sends(Box::new(SongSends::of_the_bank(self.rate)?)),
            SongStep::Chain(step) => SongData::Chain(step.build(self.rate)),
            SongStep::Fetch => SongData::Nothing,
        }))
    }

    /// The tracks and slots there was no room for, as of the last update; `None` before one.
    pub fn left_out(&self) -> Option<&[(u8, u8)]> {
        self.needs.as_ref().map(|needs| &needs.left_out[..])
    }

    /// The synth engines the player has; 0 before the first update.
    pub fn engines(&self) -> usize {
        self.needs.as_ref().map_or(0, SongNeeds::count)
    }
}

// --------------------------------------------------------- patches sent once

/// The patches of a song that is sent again and again to somebody who keeps those he has seen.
/// They are most of a song: a page that sends its worklet every version of one sends each patch
/// once, and a number for it afterwards.
#[derive(Default)]
pub struct PatchShelf {
    seen: HashMap<u64, Arc<str>>,
}

/// What stands for a patch, but for its number: an object, as a patch is, so that the song's file
/// can be written and read with it.
const MARK: &str = "{\"@patch\":\"";

/// A number for a patch's text, the same on both ends whatever they were built with.
fn number_of(patch: &str) -> u64 {
    const MIX: u64 = 0x9E37_79B9_7F4A_7C15;
    let (words, rest) = patch.as_bytes().as_chunks::<8>();
    let mut last = [0; 8];
    last[..rest.len()].copy_from_slice(rest);
    let mut number = patch.len() as u64;
    for word in words.iter().chain([&last]) {
        number = (number ^ u64::from_le_bytes(*word)).wrapping_mul(MIX);
        number ^= number >> 29;
    }
    number
}

impl PatchShelf {
    /// The sender's side: puts a number in place of each patch that is among the `sent`, and
    /// adds the others to them.
    pub fn take_out(song: &mut NativeSong, sent: &mut HashSet<u64>) {
        for (_, patch) in &mut song.patches {
            let number = number_of(patch);
            if !sent.insert(number) {
                *patch = format!("{MARK}{number:016x}\"}}").into();
            }
        }
    }

    /// The receiver's: reads a song's file and puts its patches back.
    pub fn read(&mut self, cmod: &[u8]) -> Result<NativeSong, String> {
        let mut song = read_cmod(cmod)?;
        self.put_back(&mut song)?;
        Ok(song)
    }

    /// Puts the patches back, and keeps the new ones. An error if one was never sent.
    pub fn put_back(&mut self, song: &mut NativeSong) -> Result<(), String> {
        for (id, patch) in &mut song.patches {
            let Some(rest) = patch.strip_prefix(MARK) else {
                self.seen.insert(number_of(patch), patch.clone());
                continue;
            };
            let number = u64::from_str_radix(rest.trim_end_matches("\"}"), 16).ok();
            let known = number.and_then(|number| self.seen.get(&number));
            *patch = known
                .ok_or_else(|| format!("the patch '{id}' was not sent"))?
                .clone();
        }
        Ok(())
    }
}
