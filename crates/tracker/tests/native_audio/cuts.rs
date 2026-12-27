//! Splits, trims, joins, and what lies under another clip: what is heard before and after.
//!
//! Sound that is heard in a song is a stretch of time in which a recording runs along: its own
//! time less the song's stays the same. That is compared, so that no edit loses, doubles or
//! moves a sample.

use super::*;

/// From, to, the recording, and how far its time is from the song's.
type Heard = (f64, f64, String, f64);

/// What clips of a track play, in time, take `take` of each (`None`: the one that is heard).
/// Stretches that go on without a gap are one.
fn heard(d: &NativeDoc, track: u8, take: Option<usize>, which: impl Fn(u32) -> bool) -> Vec<Heard> {
    let times = d.times();
    let audio = d.audio().unwrap();
    let clips = audio
        .clips
        .iter()
        .filter(|c| c.track == track && which(c.id));
    let mut out: Vec<Heard> = clips
        .map(|c| {
            assert!(times.is_played(c.order, c.tick));
            let start = times.seconds(c.order, c.tick);
            let t = &c.takes[take.unwrap_or(c.take)];
            (
                start,
                start + c.seconds,
                t.recording.clone(),
                t.from - start,
            )
        })
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.3.total_cmp(&b.3)));
    let mut joined: Vec<Heard> = Vec::new();
    for h in out {
        match joined.last_mut() {
            Some(l) if close(l.1, h.0) && l.2 == h.2 && close(l.3, h.3) => l.1 = h.1,
            _ => joined.push(h),
        }
    }
    joined
}

fn same(a: &[Heard], b: &[Heard]) -> bool {
    let eq = |(a, b): (&Heard, &Heard)| {
        close(a.0, b.0) && close(a.1, b.1) && a.2 == b.2 && close(a.3, b.3)
    };
    a.len() == b.len() && a.iter().zip(b).all(eq)
}

/// Clips of two takes that do not touch each other, all over the two tracks.
fn scattered(rng: &mut Rng) -> (NativeDoc, Vec<u32>) {
    let mut d = recorded();
    let mut ids = Vec::new();
    for channel in [1, 2] {
        let mut at = rng.below(900) as u64;
        while at < d.times().ticks() - 200 {
            let (order, tick) = d.times().at_song_tick(at);
            let seconds = 0.05 + rng.below(1500) as f64 / 777.0;
            let clip = json!({"channel": channel, "order": order, "tick": tick, "seconds": seconds,
                "takes": [["r1", rng.below(900) as f64 / 1000.0], ["r2", rng.below(2500) as f64 / 999.0]],
                "take": rng.below(2), "fade_in": rng.of(&[0.0, 0.01, 1.0]), "fade_out": rng.of(&[0.0, 0.02, 1.0])});
            let id = add(&mut d, clip);
            ids.push(id);
            let c = &d.audio_view()["clips"];
            let c = c
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["id"] == id)
                .unwrap()
                .clone();
            at += c["ticks"].as_f64().unwrap().ceil() as u64 + 1 + rng.below(700) as u64;
        }
    }
    (d, ids)
}

fn fades_fit(d: &NativeDoc, what: &str) {
    let ids: std::collections::HashSet<u32> = all(d).iter().map(|c| c.0).collect();
    assert_eq!(ids.len(), all(d).len(), "{what}: ids twice");
    for c in &d.audio().unwrap().clips {
        assert!(c.fade_in + c.fade_out <= c.seconds + 1e-12, "{what}: {c:?}");
        assert!(
            c.seconds >= 0.005 && c.takes.iter().all(|t| t.from >= 0.0),
            "{what}: {c:?}"
        );
    }
}

#[test]
fn splits_lose_no_sample_and_joins_put_them_back() {
    let mut rng = Rng(0x51);
    let mut pieces = 0;
    for round in 0..60 {
        let (mut d, ids) = scattered(&mut rng);
        let before = d.audio().unwrap().clone();
        let of = |d: &NativeDoc| -> Vec<Vec<Heard>> {
            let takes = [None, Some(0), Some(1)];
            let each = takes.iter().flat_map(|t| [1, 2].map(|track| (track, *t)));
            each.map(|(track, t)| heard(d, track, t, |_| true))
                .collect()
        };
        let was = of(&d);
        let mut families: Vec<Vec<u32>> = ids.iter().map(|id| vec![*id]).collect();
        for i in 0..12 {
            let (order, tick) = d
                .times()
                .at_song_tick(rng.below(d.times().ticks() as usize) as u64);
            // (The end of a pattern is a place too.)
            let tick = if rng.below(6) == 0 {
                d.times().ticks_at(order)
            } else {
                tick
            };
            let all: Vec<u32> = families.iter().flatten().copied().collect();
            let done = ok(
                &mut d,
                json!({"op": "split_audio", "ids": all, "order": order, "tick": tick}),
            );
            let what = format!("round {round}, split {i} at {order}, {tick}");
            let of_side =
                |side: &str| -> Vec<u32> { serde_json::from_value(done[side].clone()).unwrap() };
            for (left, right) in of_side("left").into_iter().zip(of_side("right")) {
                pieces += 1;
                let (l, r) = (clip(&d, left), clip(&d, right));
                assert_eq!((l.fade_out, r.fade_in), (0.0, 0.0), "{what}");
                assert_eq!((l.takes.len(), r.takes.len()), (2, 2), "{what}");
                assert_eq!(
                    (r.order, r.tick),
                    if tick < d.times().ticks_at(order) {
                        (order, tick)
                    } else {
                        (order + 1, 0)
                    },
                    "{what}"
                );
                let family = families.iter_mut().find(|f| f.contains(&left)).unwrap();
                family.push(right);
            }
            fades_fit(&d, &what);
            for (was, now) in was.iter().zip(of(&d)) {
                assert!(same(was, &now), "{what}: {was:?}\n{now:?}");
            }
        }
        // All pieces of a clip in any order: the clip.
        for (id, mut family) in ids.iter().zip(families) {
            if family.len() > 1 {
                family.sort_by_key(|id| id.wrapping_mul(0x9E37_79B9));
                let joined = ok(&mut d, json!({"op": "join_audio", "ids": family}));
                assert_eq!(joined["id"], *id);
            }
            let (now, was) = (
                clip(&d, *id),
                before.clips.iter().find(|c| c.id == *id).unwrap(),
            );
            assert!(close(now.seconds, was.seconds), "{now:?} {was:?}");
            assert_eq!(
                (now.takes, now.take, now.order, now.tick),
                (was.takes.clone(), was.take, was.order, was.tick)
            );
        }
    }
    assert!(pieces > 300, "{pieces}");
}

#[test]
fn an_edge_moves_and_the_sound_stays() {
    let mut rng = Rng(0x7123);
    for round in 0..400 {
        let (mut d, ids) = scattered(&mut rng);
        let times = d.times();
        for i in 0..6 {
            let id = rng.of(&ids);
            let was = clip(&d, id);
            let at = |c: &AudioClip| times.seconds(c.order, c.tick);
            let (from, to) = (at(&was), at(&was) + was.seconds);
            // Near its edges, mostly.
            let near = rng.of(&[from, to]) + rng.below(3000) as f64 / 1000.0 - 1.5;
            let (order, tick) = times.nearest(near.max(0.0));
            let wanted = times.seconds(order, tick);
            let start = rng.below(2) == 0;
            let edge = if start { "start" } else { "end" };
            let done = ok(
                &mut d,
                json!({"op": "trim_audio", "id": id, "edge": edge, "order": order, "tick": tick}),
            );
            let what = format!("round {round}, {i}: {edge} to {wanted} of {was:?}");
            let now = clip(&d, id);
            assert_eq!(done["seconds"], now.seconds, "{what}");
            for (a, b) in was.takes.iter().zip(&now.takes) {
                assert!(
                    close(a.from - at(&was), b.from - at(&now)),
                    "{what}: {now:?}"
                );
            }
            let end = at(&now) + now.seconds;
            let tick = times.seconds(0, 1);
            if start {
                assert!(close(end, to), "{what}: {now:?}");
                let least = from - was.takes.iter().fold(9.0f64, |m, t| m.min(t.from));
                let goal = wanted.clamp(least, to - 0.005);
                // On a tick, which never lets a take begin before it has sound.
                assert!(
                    (at(&now) - goal).abs() <= tick + 1e-9,
                    "{what}: {now:?} {goal}"
                );
                if (least + 1e-9..to - 0.005).contains(&wanted) && wanted < times.end() {
                    assert!(close(at(&now), wanted), "{what}: {now:?}");
                }
            } else {
                assert_eq!((now.order, now.tick), (was.order, was.tick), "{what}");
                let room = [3.0, 5.0][was.take] - was.playing().from;
                let goal = (wanted - from).max(0.005).min(room.max(was.seconds));
                assert!(close(now.seconds, goal), "{what}: {now:?} {goal}");
            }
            fades_fit(&d, &what);
        }
    }
}

/// What is left of stretches with others taken out.
fn without(heard: Vec<Heard>, holes: &[Heard]) -> Vec<Heard> {
    let mut left = heard;
    for hole in holes {
        let cut = |h: Heard| {
            let before = (h.0, h.1.min(hole.0), h.2.clone(), h.3);
            let after = (h.0.max(hole.1), h.1, h.2, h.3);
            [before, after].into_iter().filter(|h| h.1 > h.0 + 1e-9)
        };
        left = left.into_iter().flat_map(cut).collect();
    }
    left
}

#[test]
fn what_lies_under_another_clip_is_cut_and_nothing_else() {
    let mut rng = Rng(0xC07);
    let mut cuts = 0;
    for round in 0..300 {
        let (mut d, ids) = scattered(&mut rng);
        let times = d.times();
        // One tick at the slowest: a piece starts on the next one.
        let tick = times.seconds(0, 1);
        let count = all(&d).len();
        let (op, over): (Value, Vec<u32>) = match rng.below(3) {
            0 => {
                let (order, tick) = times.at_song_tick(rng.below(times.ticks() as usize) as u64);
                let clips: Vec<Value> = (0..1 + rng.below(3))
                    .map(|i| json!({"channel": 1 + i % 2, "order": order, "tick": tick / (1 + i as u32), "recording": "r2",
                        "seconds": rng.of(&[0.006, 0.1, 1.0, 5.0])}))
                    .collect();
                (
                    json!({"op": "edit_audio", "add": clips, "cut": true}),
                    vec![],
                )
            }
            1 => {
                let id = rng.of(&ids);
                let to = 3 - clip(&d, id).track;
                (
                    json!({"op": "edit_audio", "set": [{"id": id, "channel": to}], "cut": true}),
                    vec![id],
                )
            }
            _ => {
                let id = rng.of(&ids);
                let ticks = rng.below(6000) as i64 - 3000;
                (
                    json!({"op": "move_audio", "ids": [id], "ticks": ticks, "copy": rng.below(2) == 0, "cut": true}),
                    vec![id],
                )
            }
        };
        let was: Vec<Vec<Heard>> = [1, 2]
            .map(|t| heard(&d, t, None, |id| op["copy"] == true || !over.contains(&id)))
            .to_vec();
        let done = ok(&mut d, op.clone());
        let new: Vec<u32> = match done.get("ids") {
            Some(ids) if over.is_empty() || op["copy"] == true => {
                serde_json::from_value(ids.clone()).unwrap()
            }
            _ => over.clone(),
        };
        let what = format!("round {round}: {op}");
        for track in [1u8, 2] {
            let holes = heard(&d, track, None, |id| new.contains(&id));
            let wanted = without(was[track as usize - 1].clone(), &holes);
            let now = heard(&d, track, None, |id| !new.contains(&id));
            // Every stretch that is left is one of those wanted, less than a tick shorter at its
            // start; what is not there was too short.
            let mut left = now.iter().peekable();
            for w in &wanted {
                let found = left.peek().is_some_and(|n| {
                    n.0 >= w.0 - 1e-9
                        && n.0 <= w.0 + tick + 1e-9
                        && close(n.1, w.1)
                        && n.2 == w.2
                        && close(n.3, w.3)
                });
                if found {
                    left.next();
                } else {
                    // (Or behind the end of the song, where nothing can start.)
                    let end = times.end() - tick;
                    assert!(
                        w.1 - w.0 < 0.005 + tick || w.0 > end,
                        "{what}: {w:?} is gone: {now:?}"
                    );
                }
            }
            assert!(left.peek().is_none(), "{what}: {now:?}, not {wanted:?}");
        }
        fades_fit(&d, &what);
        cuts += usize::from(all(&d).len() != count);
        // One step, also the parts of what was cut.
        d.undo();
        assert_eq!(all(&d).len(), count, "{what}");
    }
    assert!(cuts > 80, "{cuts}");
}

#[test]
fn a_take_shorter_than_a_piece_is_kept() {
    let mut d = recorded();
    let id = add(
        &mut d,
        json!({"channel": 1, "order": 0, "tick": 0, "takes": [["r2", 0], ["r3", 0]]}),
    );
    assert_eq!(clip(&d, id).seconds, 5.0);
    let done = ok(
        &mut d,
        json!({"op": "split_audio", "ids": [id], "order": 1, "tick": 0}),
    );
    let right = done["right"][0].as_u64().unwrap() as u32;
    let c = clip(&d, right);
    assert!(c.takes[1].from > 0.5, "{c:?}");
    // It can still be changed.
    ok(
        &mut d,
        json!({"op": "edit_audio", "set": [{"id": right, "seconds": 1}]}),
    );
    assert_eq!(clip(&d, right).seconds, 1.0);
    // And written and read.
    let song = read_cmod(&d.to_bytes().unwrap()).unwrap();
    assert_eq!(
        song.audio,
        d.song().audio.map(|a| Arc::new(SongAudio {
            recordings: a.used().cloned().collect(),
            ..(*a).clone()
        }))
    );
    let joined = ok(&mut d, json!({"op": "undo"}));
    assert!(joined.is_object());
    ok(&mut d, json!({"op": "join_audio", "ids": [right, id]}));
    assert_eq!((clip(&d, id).seconds, clip(&d, id).takes.len()), (5.0, 2));
}

#[test]
fn clips_that_are_no_pieces_of_one_are_not_joined() {
    let mut d = recorded();
    let a = add(
        &mut d,
        json!({"channel": 1, "order": 0, "tick": 0, "seconds": 1, "recording": "r1"}),
    );
    let eight = 8 * 240; // One second.
    let at = |d: &mut NativeDoc, change: Value| {
        let mut clip = json!({"channel": 1, "order": 0, "tick": eight, "seconds": 1, "recording": "r1", "from": 1.0});
        for (k, v) in change.as_object().unwrap() {
            clip[k] = v.clone();
        }
        add(d, clip)
    };
    for (change, words) in [
        (json!({"channel": 2}), "different tracks"),
        (json!({"tick": eight + 5}), "gap"),
        (json!({"from": 1.01}), "same recording"),
        (json!({"recording": "r2"}), "same recording"),
        (json!({"gain": 0.5}), "equally loud"),
        (json!({"mute": true}), "equally loud"),
    ] {
        let b = at(&mut d, change);
        refused(&mut d, json!({"op": "join_audio", "ids": [a, b]}), words);
        d.undo();
    }
    // A seam of less than two milliseconds is none.
    let b = at(&mut d, json!({"from": 1.0015, "fade_out": 0.2}));
    ok(&mut d, json!({"op": "join_audio", "ids": [b, a]}));
    let c = clip(&d, a);
    assert!(close(c.seconds, 2.0) && c.fade_out == 0.2, "{c:?}");
    assert_eq!(all(&d).len(), 1);
}

#[test]
fn a_clip_that_only_touches_another_is_left_alone() {
    let mut d = recorded();
    // One second each, without a gap: the one between is put there again.
    let second = 8 * 240;
    let place = |i: u32| {
        json!({"channel": 1, "order": 0, "tick": i * second, "seconds": 1.0 - 0.5 * (i / 2) as f64,
            "recording": "r1", "fade_in": 0.1, "fade_out": 0.2})
    };
    let first = add(&mut d, place(0));
    let last = add(
        &mut d,
        json!({"channel": 1, "order": 1, "tick": 0, "recording": "r2", "fade_in": 0.1, "fade_out": 0.2}),
    );
    let was = (clip(&d, first), clip(&d, last));
    ok(
        &mut d,
        json!({"op": "edit_audio", "add": [place(1)], "cut": true}),
    );
    assert_eq!((clip(&d, first), clip(&d, last)), was);
    // A long one with one in its middle becomes two, and the first of them is the one it was.
    let mut long = place(0);
    long["seconds"] = json!(2);
    ok(
        &mut d,
        json!({"op": "edit_audio", "add": [long], "cut": true}),
    );
    let id = all(&d)[0].0;
    ok(
        &mut d,
        json!({"op": "edit_audio", "cut": true, "add": [
        {"channel": 1, "order": 0, "tick": second, "seconds": 0.25, "recording": "r3"}]}),
    );
    let audio = d.audio().unwrap();
    let pieces: Vec<(f64, f64, f64, f64)> = audio
        .clips
        .iter()
        .map(|c| (c.playing().from, c.seconds, c.fade_in, c.fade_out))
        .collect();
    assert_eq!(
        pieces[..3],
        [
            (0.0, 1.0, 0.1, 0.0),
            (0.0, 0.25, 0.0, 0.0),
            (1.25, 0.75, 0.0, 0.2)
        ]
    );
    assert_eq!(audio.clips[0].id, id);
}
