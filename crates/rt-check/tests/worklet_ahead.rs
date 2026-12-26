//! A song that a worker of the page plays ahead of the sound, by the worklet's exports as
//! `js/ahead-worklet.js` uses them, with chunks of numbered frames for a song: what is heard, what the
//! worker is told, and that the render callback allocates and frees nothing. A binary of its own, since
//! the exports share one mixer.

use cubed_mixer::{wire, BusId, Command, PlaySource, SongControl, SourceEvent, SourceId, VoiceId};
use cubed_rt_check::{allocations_during, trace_allocations, CountingAllocator};
use cubed_worklet::{self as w, ahead};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

const RATE: f32 = 48_000.0;
const VOICE: VoiceId = VoiceId(9);
const CHUNK: usize = 512;
const CHUNKS: usize = 8;
const PLAYING: u32 = 4;
const IDLE: u32 = 2;
const ENDED: u32 = 1;
const SLOW: u32 = 8;

fn send(command: Command) {
    let mut bytes = Vec::new();
    assert!(wire::encode(&command, &mut bytes));
    // SAFETY: the export just made room for the bytes.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), w::cw_inbox(bytes.len() as u32), bytes.len())
    };
    assert_eq!(w::cw_apply(bytes.len() as u32), 1);
}

fn control(control: SongControl) {
    send(Command::SourceEvent {
        voice: VOICE,
        event: SourceEvent::Song(control),
    });
}

/// What the worker is told, as the page's script fetches it, and whether it is to let the song ring out
/// for nothing.
fn told(id: u32) -> (Vec<SourceEvent>, bool) {
    let len = ahead::cw_ahead_out_len(id) as usize;
    // SAFETY: the export says how long it is.
    let bytes = unsafe { std::slice::from_raw_parts(ahead::cw_ahead_out(id), len) };
    let events = wire::decode(bytes)
        .filter_map(|command| match command.unwrap() {
            Command::SourceEvent { voice, event } => {
                assert_eq!(voice, VoiceId(1), "the worker's voice");
                Some(event)
            }
            _ => None,
        })
        .collect();
    (events, ahead::cw_ahead_sent(id) == 1)
}

/// The worker's part: chunks whose frames count on, a thousandth each.
struct Worker {
    id: u32,
    next: usize,
}

impl Worker {
    /// A chunk of `epoch`; whether it was wanted.
    fn chunk(&mut self, epoch: u32, flags: u32) -> bool {
        let room = ahead::cw_ahead_room(self.id, epoch);
        if room.is_null() {
            return false;
        }
        // SAFETY: there is room for a chunk's two sides.
        let room = unsafe { std::slice::from_raw_parts_mut(room, CHUNK * 2) };
        for i in 0..CHUNK {
            room[i] = value(self.next + i);
            room[CHUNK + i] = -value(self.next + i);
        }
        self.next += CHUNK;
        ahead::cw_ahead_push(self.id, flags);
        true
    }

    fn fill(&mut self, epoch: u32) {
        while self.chunk(epoch, PLAYING) {}
    }
}

fn value(frame: usize) -> f32 {
    (frame + 1) as f32 * 0.001
}

/// A block of the mixer, allocating nothing, and what `cw_ahead_step` says after it.
fn block(id: u32) -> (Vec<f32>, u32) {
    let mut step = 0;
    let allocated = allocations_during(|| {
        w::cw_process(128);
        step = ahead::cw_ahead_step(id);
    });
    assert_eq!(allocated, 0);
    // SAFETY: they hold the block that was just rendered.
    let (left, right) = unsafe {
        (
            std::slice::from_raw_parts(w::cw_left(), 128),
            std::slice::from_raw_parts(w::cw_right(), 128),
        )
    };
    assert!(left.iter().zip(right).all(|(l, r)| *l == -*r));
    (left.to_vec(), step)
}

fn numbered(from: usize) -> Vec<f32> {
    (from..from + 128).map(value).collect()
}

fn silent(block: &[f32]) -> bool {
    block.iter().all(|x| *x == 0.0)
}

#[test]
fn a_queue_of_chunks_is_a_voice() {
    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    w::cw_init(RATE, 0, 0, 0, 1, 0);
    assert_eq!(ahead::cw_prepare_ahead(99, 512, 8, 3), 0, "no such slot");
    let id = ahead::cw_prepare_ahead(2, CHUNK as u32, CHUNKS as u32, 3);
    assert_ne!(id, 0);
    let mut worker = Worker { id, next: 0 };
    assert_eq!(told(id).0, [], "only its voice");
    send(Command::PlaySource(PlaySource::new(
        VOICE,
        SourceId(2),
        BusId(0),
    )));
    control(SongControl::Play);
    assert_eq!(told(id).0, [SourceEvent::Song(SongControl::Play)]);

    // It waits for three chunks, which is no miss.
    assert!(silent(&block(id).0));
    assert!(worker.chunk(0, PLAYING) && worker.chunk(0, PLAYING));
    assert!(silent(&block(id).0));
    worker.fill(0);
    assert_eq!(ahead::cw_ahead_queued(id) as usize, CHUNK * CHUNKS);
    let mut played = 0;
    for i in 0..10 {
        let (left, step) = block(id);
        assert_eq!(left, numbered(i * 128));
        played += step;
    }
    assert_eq!(played, 2);
    assert_eq!(ahead::cw_ahead_heard(id), 1280.0);
    assert_eq!(ahead::cw_ahead_misses(id), 0);

    // Stopped: a fade of 40 ms, nothing taken, nothing said to the worker, and a note struck by hand is
    // not kept for later. Then on from the same frame, fading in.
    control(SongControl::Stop);
    assert_eq!(ahead::cw_ahead_held(id), 1);
    let (left, _) = block(id);
    assert!((left[0] - value(1280)).abs() < 1e-3 && left[127] > 0.5);
    for _ in 0..14 {
        block(id);
    }
    assert!(silent(&block(id).0));
    control(SongControl::PreviewOn {
        instrument: 1,
        note: 60,
        velocity: 1.0,
        duration: 0,
    });
    assert_eq!(ahead::cw_ahead_heard(id), 1280.0);
    assert_eq!(told(id), (vec![], false));
    control(SongControl::Play);
    assert_eq!(told(id), (vec![], false));
    let (left, _) = block(id);
    assert!(left[0] < 0.1 && left.windows(2).all(|x| x[0] < x[1]));
    block(id);
    assert_eq!(block(id).0, numbered(1280 + 256));

    // Moved: a fade of 20 ms, the old chunks are not wanted any more, and the new ones start as they are
    // (the worker fades in what rings in them). The worker is told to play too: it may have come to the
    // song's end already.
    let to = SongControl::Seek { order: 3, row: 0 };
    let play = SourceEvent::Song(SongControl::Play);
    control(to);
    assert_eq!(told(id), (vec![SourceEvent::Song(to), play], false));
    assert_eq!(ahead::cw_ahead_epoch(id), 1);
    assert_eq!(ahead::cw_ahead_queued(id), 0);
    assert!(!worker.chunk(0, PLAYING), "late");
    for _ in 0..8 {
        block(id);
    }
    assert!(silent(&block(id).0));
    worker.next = 40_000;
    worker.fill(1);
    assert_eq!(block(id).0, numbered(40_000));
    assert_eq!(ahead::cw_ahead_heard(id), 128.0);

    // Moved again, to where the worker is slow: it waits for half of the queue.
    control(to);
    assert_eq!(told(id).0, [SourceEvent::Song(to), play]);
    for _ in 0..8 {
        block(id);
    }
    worker.next = 80_000;
    for _ in 0..CHUNKS / 2 {
        assert!(silent(&block(id).0));
        assert!(worker.chunk(2, PLAYING | SLOW));
    }
    assert_eq!(block(id).0, numbered(80_000));
    assert_eq!(ahead::cw_ahead_misses(id), 0);

    // Stopped and then moved, which the worker is told then.
    control(SongControl::Stop);
    control(to);
    let stop = SourceEvent::Song(SongControl::Stop);
    assert_eq!(told(id), (vec![stop, SourceEvent::Song(to)], true));
    assert_eq!(ahead::cw_ahead_held(id), 0);
    control(SongControl::Play);
    assert_eq!(told(id).0, [SourceEvent::Song(SongControl::Play)]);
    worker.next = 0;
    worker.fill(3);
    while ahead::cw_ahead_queued(id) > 0 {
        block(id);
    }

    // Dry: 2 ms go on, backwards and fading; one miss, however long it lasts.
    assert_eq!(ahead::cw_ahead_misses(id), 0);
    let end = worker.next;
    let (left, _) = block(id);
    assert!((left[0] - value(end - 1)).abs() < 0.01);
    assert!(silent(&left[96..]) && left[..96].windows(2).all(|x| x[0] > x[1]));
    for _ in 0..20 {
        assert!(silent(&block(id).0));
    }
    assert_eq!(ahead::cw_ahead_misses(id), 1);
    assert_eq!(ahead::cw_ahead_least(id), 0);
    worker.chunk(3, PLAYING);
    worker.chunk(3, PLAYING);
    assert!(silent(&block(id).0));
    worker.chunk(3, PLAYING);
    block(id);
    block(id);
    assert_eq!(block(id).0, numbered(end + 256));

    // A song that has stopped by itself: silence, and no miss. Play starts it again.
    worker.chunk(3, IDLE);
    while ahead::cw_ahead_queued(id) > 0 {
        block(id);
    }
    assert!(silent(&block(id).0));
    assert_eq!(ahead::cw_ahead_misses(id), 1);
    control(SongControl::Stop);
    control(SongControl::Play);
    assert_eq!(told(id).0, [SourceEvent::Song(SongControl::Play)]);

    // The end of a song is the end of its voice.
    worker.chunk(3, ENDED);
    let mut steps: Vec<u32> = (0..4).map(|_| block(id).1).collect();
    assert_eq!(steps.iter().sum::<u32>(), 1);
    steps.push(block(id).1);
    assert_eq!(steps[4], ahead::GONE);
    assert_eq!(w::cw_voices(), 0);
    ahead::cw_ahead_close(id);
    assert_eq!(ahead::cw_ahead_step(id), ahead::GONE);

    // One that nobody played, whose slot is taken by another.
    let one = ahead::cw_prepare_ahead(2, CHUNK as u32, CHUNKS as u32, 3);
    assert_eq!(ahead::cw_ahead_step(one), 0);
    let two = ahead::cw_prepare_ahead(2, CHUNK as u32, CHUNKS as u32, 3);
    block(two);
    ahead::cw_ahead_close(0); // (Any message frees what the mixer let go of.)
    assert_eq!(ahead::cw_ahead_step(one), ahead::GONE);
    // One that could not be built ends at once.
    send(Command::PlaySource(PlaySource::new(
        VOICE,
        SourceId(2),
        BusId(0),
    )));
    block(two);
    assert_eq!(w::cw_voices(), 1);
    ahead::cw_ahead_finish(two);
    block(two);
    assert_eq!(w::cw_voices(), 0);

    // The worker goes while a song plays: a fade of 40 ms, and its voice ends, whatever still comes.
    let mut worker = open_and_play();
    let id = worker.id;
    assert_eq!(block(id).0, numbered(0));
    ahead::cw_ahead_finish(id);
    assert!(!worker.chunk(0, PLAYING), "late");
    let left = block(id).0;
    assert!((left[0] - value(128)).abs() < 1e-3 && left[127] > 0.1);
    control(to); // Nothing can be moved any more.
    for _ in 0..14 {
        assert_eq!(w::cw_voices(), 1);
        block(id);
    }
    assert_eq!(w::cw_voices(), 0);
    assert_eq!(ahead::cw_ahead_misses(id), 0);

    // While it is stopped: it ends without a sound.
    let worker = open_and_play();
    let id = worker.id;
    block(id);
    control(SongControl::Stop);
    for _ in 0..16 {
        block(id);
    }
    ahead::cw_ahead_finish(id);
    assert!(silent(&block(id).0));
    assert_eq!(w::cw_voices(), 0);

    // When its end is here already it is played to there; moved, it fades out.
    let mut worker = open_and_play();
    let id = worker.id;
    for _ in 0..4 {
        block(id);
    }
    assert!(worker.chunk(0, ENDED));
    ahead::cw_ahead_finish(id);
    assert_eq!(block(id).0, numbered(512));
    control(to);
    for _ in 0..8 {
        assert!(!silent(&block(id).0));
    }
    for _ in 0..8 {
        block(id);
    }
    assert_eq!(w::cw_voices(), 0);

    // Stopped again while it still comes back from a stop: the fade starts from where that one was.
    let worker = open_and_play();
    let id = worker.id;
    for _ in 0..8 {
        block(id);
    }
    control(SongControl::Stop);
    for _ in 0..16 {
        block(id);
    }
    control(SongControl::Play);
    let before = block(id).0[127];
    control(SongControl::Stop);
    let after = block(id).0[0];
    assert!((before - after).abs() < 0.02 * before, "{before} {after}");
    ahead::cw_ahead_finish(id);
}

/// A song whose queue is full, and a voice that plays it.
fn open_and_play() -> Worker {
    let id = ahead::cw_prepare_ahead(2, CHUNK as u32, CHUNKS as u32, 3);
    assert_eq!(ahead::cw_ahead_started(id), 0);
    let mut worker = Worker { id, next: 0 };
    send(Command::PlaySource(PlaySource::new(
        VOICE,
        SourceId(2),
        BusId(0),
    )));
    control(SongControl::Play);
    told(id);
    worker.fill(0);
    worker
}
