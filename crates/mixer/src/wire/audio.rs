//! The recorded sound of a native song that is edited while it plays ([`SongData::Audio`]): kind 3
//! of `SONG_DATA`. Which clips there are and when they play; the sounds themselves are named by
//! their keys ([`Recording::key`]), as whoever reads this was given them another way
//! ([`AudioPlay::with_recordings`] puts them in: until then each is silent).
//!
//! Behind the head of a block (whose pattern and track are 0, and whose count is that of the
//! tracks): the output's rate (`f32`); then
//!
//! * the song's times: its end (`f64`), how many stretches of rows and how many starts of places
//!   there are (`u32` each), the stretches (time, seconds a row, held: `f64`; order, row, rows:
//!   `u16`) and the starts (`u64`);
//! * the recordings: how many (`u32`), and of each its key (`u64`), rate (`f64`), frames (`u64`),
//!   gain (`f32`) and channels (`u8`);
//! * each track: its number and its instrument (`u8`), how many clips it has (`u32`), and of each
//!   its id (`u32`), order (`u16`), tick (`u32`), which of the recordings it plays (`u16`),
//!   seconds, from, fade in, fade out (`f64`) and gain (`f32`).

use std::sync::Arc;

use cubed_tracker::native::audio::{MAX_AUDIO_CLIPS, MAX_RECORDINGS};
use cubed_tracker::native::{Recording, SongTimes, TimeSpan, MAX_TRACKS};

use super::song::{check, MALFORMED};
use super::{Reader, WireError, Writer};
use crate::songs::{AudioPlay, AudioPlayClip, AudioPlayTrack, SongData};

/// Bytes of a stretch of rows, of a start, a recording, a track without its clips, and a clip.
const SPAN: usize = 30;
const START: usize = 8;
const RECORDING: usize = 29;
const TRACK: usize = 6;
const CLIP: usize = 48;
/// The most ticks a song is taken to have, far more than any has.
const MOST_TICKS: u64 = 1 << 48;

/// Writes all but the head.
pub(super) fn encode(w: &mut Writer, play: &AudioPlay) {
    w.f32(play.rate());
    let (spans, starts, end) = play.times().parts();
    w.f64(end);
    w.u32(spans.len() as u32);
    w.u32(starts.len() as u32);
    for span in spans {
        for seconds in [span.time, span.sec_per_row, span.held] {
            w.f64(seconds);
        }
        for number in [span.order, span.row, span.rows] {
            w.u16(number);
        }
    }
    starts.iter().for_each(|start| w.u64(*start));

    let tracks: Vec<AudioPlayTrack> = play.tracks().collect();
    let mut recordings: Vec<&Recording> = Vec::new();
    let mut plays = Vec::new();
    for clip in tracks.iter().flat_map(|t| &t.clips) {
        let known = recordings
            .iter()
            .position(|r| std::ptr::eq(*r, &*clip.recording));
        plays.push(known.unwrap_or_else(|| {
            recordings.push(&clip.recording);
            recordings.len() - 1
        }));
    }
    w.u32(recordings.len() as u32);
    for recording in recordings {
        w.u64(recording.key());
        w.f64(recording.rate);
        w.u64(recording.frames);
        w.f32(recording.gain);
        w.u8(recording.channels);
    }
    let mut plays = plays.into_iter();
    for track in &tracks {
        w.u8(track.track);
        w.u8(track.slot);
        w.u32(track.clips.len() as u32);
        for (clip, plays) in track.clips.iter().zip(&mut plays) {
            w.u32(clip.id);
            w.u16(clip.order);
            w.u32(clip.tick);
            w.u16(plays as u16);
            for seconds in [clip.seconds, clip.from, clip.fade_in, clip.fade_out] {
                w.f64(seconds);
            }
            w.f32(clip.gain);
        }
    }
}

/// Reads what [`encode`] wrote, for `tracks` tracks.
pub(super) fn decode(r: &mut Reader, tracks: usize) -> Result<SongData, WireError> {
    if tracks > MAX_TRACKS {
        return Err(MALFORMED);
    }
    let rate = r.f32()?;
    if !(1_000.0..=768_000.0).contains(&rate) {
        return Err(MALFORMED);
    }
    let times = decode_times(r)?;

    let count = r.u32()? as usize;
    check(r, count, MAX_RECORDINGS, RECORDING)?;
    let mut recordings = Vec::with_capacity(count);
    for _ in 0..count {
        let (key, rate, frames) = (r.u64()?, r.f64()?, r.u64()?);
        let (gain, channels) = (r.f32()?, r.u8()?);
        let good = rate.is_finite() && rate > 0.0 && gain.is_finite();
        if !good || !(1..=2).contains(&channels) {
            return Err(MALFORMED);
        }
        let missing = Recording::missing(key, rate, channels, gain, frames);
        recordings.push(Arc::new(missing));
    }

    let mut all: Vec<AudioPlayTrack> = Vec::with_capacity(tracks);
    let mut clips_in_all = 0;
    for _ in 0..tracks {
        check(r, 1, 1, TRACK)?;
        let (track, slot, count) = (r.u8()?, r.u8()?, r.u32()? as usize);
        check(r, count, MAX_AUDIO_CLIPS - clips_in_all, CLIP)?;
        clips_in_all += count;
        let mut clips = Vec::with_capacity(count);
        for _ in 0..count {
            let (id, order, tick) = (r.u32()?, r.u16()?, r.u32()?);
            let recording = recordings.get(r.u16()? as usize).ok_or(MALFORMED)?;
            // (What is no number or too much is held to what can be when the clip is taken in.)
            clips.push(AudioPlayClip {
                id,
                order,
                tick,
                seconds: r.f64()?,
                from: r.f64()?,
                fade_in: r.f64()?,
                fade_out: r.f64()?,
                gain: r.f32()?,
                recording: recording.clone(),
            });
        }
        all.push(AudioPlayTrack { track, slot, clips });
    }
    let play = AudioPlay::of_tracks(all, times, rate);
    Ok(SongData::Audio(Some(Arc::new(play))))
}

fn decode_times(r: &mut Reader) -> Result<SongTimes, WireError> {
    let end = r.f64()?;
    let (spans, starts) = (r.u32()? as usize, r.u32()? as usize);
    check(r, spans, usize::MAX / SPAN, SPAN)?;
    let mut all: Vec<TimeSpan> = Vec::with_capacity(spans);
    let mut now = 0.0;
    for _ in 0..spans {
        let span = TimeSpan {
            time: r.f64()?,
            sec_per_row: r.f64()?,
            held: r.f64()?,
            order: r.u16()?,
            row: r.u16()?,
            rows: r.u16()?,
        };
        // Places are looked for in them by time, and rows are divided by.
        let good = span.time >= now
            && span.time.is_finite()
            && span.sec_per_row > 0.0
            && span.sec_per_row.is_finite()
            && span.held >= 0.0
            && span.held.is_finite()
            && span.row.checked_add(span.rows).is_some();
        if !good {
            return Err(MALFORMED);
        }
        now = span.time;
        all.push(span);
    }
    check(r, starts, u16::MAX as usize + 1, START)?;
    let starts: Vec<u64> = (0..starts).map(|_| r.u64()).collect::<Result<_, _>>()?;
    if !(end.is_finite() && end >= 0.0) || starts.iter().any(|start| *start > MOST_TICKS) {
        return Err(MALFORMED);
    }
    Ok(SongTimes::from_parts(all, starts, end))
}

#[cfg(test)]
mod tests {
    use super::super::{decode, encode};
    use super::*;
    use crate::command::{Command, VoiceId};

    fn times() -> SongTimes {
        let span = |time: f64, order: u16, row: u16, rows: u16| TimeSpan {
            time,
            sec_per_row: 0.125,
            held: 0.25 * order as f64,
            order,
            row,
            rows,
        };
        let spans = vec![
            span(0.0, 0, 0, 64),
            span(8.0, 1, 0, 16),
            span(10.0, 1, 32, 32),
        ];
        SongTimes::from_parts(spans, vec![0, 15_360, 30_720], 14.5)
    }

    fn play() -> AudioPlay {
        let sounds = [
            Recording::missing(0xfedc_ba98_7654_3210, 47_998.6, 1, 0.31, 480_000),
            Recording::missing(7, 44_100.0, 2, 1.0, 2).with_samples(Arc::new(vec![1, -2, 3, -4])),
        ]
        .map(Arc::new);
        let clip = |id: u32, order: u16, tick: u32, sound: usize| AudioPlayClip {
            id,
            order,
            tick,
            seconds: 4.25,
            from: 0.52,
            gain: 1.2,
            fade_in: 0.01,
            fade_out: 0.2,
            recording: sounds[sound].clone(),
        };
        let track =
            |track: u8, slot: u8, clips: Vec<AudioPlayClip>| AudioPlayTrack { track, slot, clips };
        let three = vec![clip(1, 0, 480, 0), clip(2, 1, 0, 1), clip(9, 1, 7, 0)];
        let tracks = [
            track(3, 5, three),
            track(4, 130, vec![]),
            track(31, 1, vec![clip(4_000_000_000, 0, 0, 1)]),
        ];
        AudioPlay::of_tracks(tracks, times(), 48_000.0)
    }

    fn bytes_of(audio: Option<AudioPlay>) -> Vec<u8> {
        let mut bytes = Vec::new();
        let data = Box::new(SongData::Audio(audio.map(Arc::new)));
        let voice = VoiceId(9);
        assert!(encode(&Command::SongData { voice, data }, &mut bytes));
        bytes
    }

    fn read(bytes: &[u8]) -> Result<Option<Arc<AudioPlay>>, WireError> {
        let mut all: Vec<_> = decode(bytes).collect();
        assert_eq!(all.len(), 1);
        match all.remove(0)? {
            Command::SongData { voice, data } => match *data {
                SongData::Audio(audio) => {
                    assert_eq!(voice, VoiceId(9));
                    Ok(audio)
                }
                other => panic!("{}", other.name()),
            },
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn clips_come_out_as_they_went_in_with_their_sounds_by_name() {
        let sent = play();
        let got = read(&bytes_of(Some(play()))).unwrap().expect("clips");
        assert_eq!(got.rate(), 48_000.0);
        assert_eq!(got.times(), sent.times());
        let (got, sent): (Vec<_>, Vec<_>) = (got.tracks().collect(), sent.tracks().collect());
        assert_eq!(got.len(), 3);
        for (got, sent) in got.iter().zip(&sent) {
            assert_eq!((got.track, got.slot), (sent.track, sent.slot));
            assert_eq!(got.clips.len(), sent.clips.len());
            for (got, sent) in got.clips.iter().zip(&sent.clips) {
                let (g, s) = (&got.recording, &sent.recording);
                assert!(g.is_missing());
                assert_eq!(
                    (g.key(), g.rate, g.channels, g.gain, g.frames),
                    (s.key(), s.rate, s.channels, s.gain, s.frames)
                );
                let mut got = got.clone();
                got.recording = s.clone();
                assert_eq!(got, *sent);
            }
        }
        let clips = &got[0].clips;
        assert_eq!(clips[0].recording.key(), 0xfedc_ba98_7654_3210);
        assert!(Arc::ptr_eq(&clips[0].recording, &clips[2].recording));
        assert!(read(&bytes_of(None)).unwrap().is_none());
    }

    #[test]
    fn cut_short_or_lying_ones_are_errors_and_ask_for_no_memory() {
        let good = bytes_of(Some(play()));
        for end in 1..good.len() {
            assert!(read(&good[..end]).is_err(), "{end} bytes of {}", good.len());
        }
        let with = |at: usize, bytes: &[u8]| {
            let mut changed = good.clone();
            changed[at..at + bytes.len()].copy_from_slice(bytes);
            read(&changed).map(|_| ())
        };
        // The head has 18 bytes, the rate 4 and the end 8; then come the two counts.
        let (rate, end, spans, starts, first) = (18, 22, 30, 34, 38);
        let many = [255; 4];
        for at in [14, spans, starts] {
            assert!(with(at, &many).is_err(), "a count at {at}");
        }
        let nan = f64::NAN.to_le_bytes();
        assert_eq!(with(rate, &f32::NAN.to_le_bytes()), Err(MALFORMED));
        assert_eq!(with(end, &nan), Err(MALFORMED));
        let late = 9.0f64.to_le_bytes();
        assert_eq!(with(first, &late), Err(MALFORMED), "back in time");
        assert_eq!(with(first + 8, &0.0f64.to_le_bytes()), Err(MALFORMED));
        assert_eq!(with(first + 26, &many), Err(MALFORMED));
        let recordings = first + 3 * SPAN + 3 * START;
        assert_eq!(with(recordings, &many), Err(MALFORMED));
        let tracks = recordings + 4 + 2 * RECORDING;
        assert_eq!(with(tracks + 2, &many), Err(MALFORMED));
        let clip = tracks + TRACK;
        assert_eq!(with(clip + 10, &[2, 0]), Err(MALFORMED), "no such one");
        // Numbers that are none are held to what can be.
        assert_eq!(with(clip + 12, &nan), Ok(()));
    }
}
