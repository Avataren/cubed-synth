//! What the hands do to one note beside how hard they strike it: a finger that comes down on the
//! ringing string, a palm on it, a thumb that slaps it.
//!
//! A host that knows it says so voice by voice
//! ([`AutomationFrame::touch`](crate::AutomationFrame::touch)), and the nodes that are strings
//! make of it what their string would. To all others it is nothing. The default says nothing at
//! all: the note is played as the patch has it.

/// See the module docs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    pub reached: Reached,
    pub damped: Damped,
    pub blow: Blow,
    /// The overtone of its string that the note's pitch is, 2 to 16; 0: none is said.
    pub partial: u8,
    /// How firmly a finger lies on the string's node for it, and when.
    pub node: Node,
    /// The note is fingered on a neck, as a tab has it: where its pitch goes further than a
    /// finger can bend it, it slides over the frets.
    pub fingered: bool,
    /// How hard the finger comes down on the string or leaves it, 1 to 127, for a note that goes on
    /// from another: the velocity is that of the stroke before. 0: as hard as that.
    pub force: u8,
    /// How much louder the voice itself would have made that than the stroke before, in
    /// doublings: it has the level of that stroke still.
    pub louder: f32,
    /// Another number for every note, also for one that goes on from the note before: what was
    /// said last is not said again. [`AutomationFrame::touch`](crate::AutomationFrame::touch)
    /// counts.
    pub turn: u32,
}

impl Default for Touch {
    fn default() -> Touch {
        Touch::NONE
    }
}

impl Touch {
    /// Nothing is said.
    pub const NONE: Touch = Touch {
        reached: Reached::Struck,
        damped: Damped::Open,
        blow: Blow::Own,
        partial: 0,
        node: Node::Light,
        fingered: false,
        force: 0,
        louder: 0.0,
        turn: 0,
    };

    /// Whether there is anything in it for a string.
    pub fn is_none(&self) -> bool {
        Touch { turn: 0, ..*self } == Touch::NONE
    }
}

/// What a finger adds to a string that was struck, or that a finger came down on, `since` seconds
/// ago: nearly all of its force after two tenths of a second, a third in a fast trill. So a string
/// that is trilled does not get louder and louder.
pub(crate) fn adds(since: f32) -> f32 {
    const SETTLES: f32 = 0.09;
    1.0 - (-since / SETTLES).exp()
}

/// How a note is reached from the one before it on its string.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reached {
    /// It is struck.
    #[default]
    Struck,
    /// A finger comes down on the string or leaves it: the pitch jumps under the held gate.
    Hammered,
    /// The finger slides there under the held gate.
    Slid,
}

/// What lies on the string.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Damped {
    #[default]
    Open,
    /// The palm of the hand that plucks, by the bridge.
    Palm,
    /// The fingers of the other, over the neck: hardly a pitch is left.
    Dead,
}

/// What sets the string going.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Blow {
    /// What the patch has.
    #[default]
    Own,
    /// A finger that comes down on the neck.
    Tap,
    /// The thumb.
    Slap,
    /// A finger that pulls the string off the neck and lets it snap back on the frets.
    Pop,
}

/// The finger on the node of an overtone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Node {
    /// It touches the open string, or the hand that plucks touches a stopped one, and leaves.
    #[default]
    Light,
    /// The thumb brushes it as the plectrum leaves: some of the string's own note stays.
    Pinched,
    /// A finger taps the string there and leaves at once.
    Tapped,
}
