//! Logs what the native sequencer does with a `.cmod`, one JSON object per line,
//! in the schema of the DAW-side reference harness's event streams
//! (`tests/fixtures/native/<name>.events.json`), so the two can be read side by
//! side when a song does not play as the DAW plays it.
//!
//! cargo run -p cubed-tracker --example native_log -- song.cmod [options]
//!
//!   --seconds N        stop after N seconds of song time (default 60)
//!   --loop             wrap at the end instead of ending (the DAW's loop switch)
//!   --daw-pitch        play the pitch of the pre-fix DAW (Amiga period table)
//!   --start ORDER ROW  start there instead of at the top
//!   --canonical        print the events in the comparison's canonical order
//!                      (time, group, emission) instead of the order told
//!
//! Lines: `{"row":...}` for every row started (the DAW's `rows` entries), then
//! the events (`noteOn`, `noteOff`, `pitch`, `volume`, `pan`, `macro`, `retrigger`,
//! `envPos`, `global`, `filter`, `allOff`) as the DAW writes them, a glide's end
//! as an event of its own at the end time. Times are song seconds, verbatim.
//! The last line is `{"end":...}`: when the song ended and whether it stopped.

use std::io::Write;

use cubed_tracker::native::{
    read_cmod, InterpKind, NativeCommand, NativeCtx, NativeObserver, NativeOptions, NativePlayer,
    NativeProgram, PitchEnd, RowInfo, VolumeEnd,
};
use cubed_tracker::PitchSource;

struct Log {
    lines: Vec<(f64, u8, String)>,
}

fn inst(i: u8) -> String {
    if i == 0 {
        "?".to_owned()
    } else {
        format!("{i:02}")
    }
}

fn opt<T: std::fmt::Display>(v: Option<T>) -> String {
    v.map_or("null".to_owned(), |v| v.to_string())
}

impl Log {
    /// `class`: the canonical group class (0 the fixed group, 1 a track's, 2 a macro).
    fn push(&mut self, t: f64, class: u8, line: String) {
        self.lines.push((t, class, line));
    }
}

impl NativeObserver for Log {
    fn row(&mut self, info: &RowInfo) {
        let repeat = if info.repeat { r#","repeat":true"# } else { "" };
        self.push(
            info.time,
            0,
            format!(
                r#"{{"k":"row","t":{},"order":{},"row":{}{repeat},"speed":{},"bpm":{},"rowSec":{},"tickSec":{}}}"#,
                info.time, info.order, info.row, info.speed, info.bpm, info.sec_per_row,
                info.sec_per_tick
            ),
        );
    }

    fn command(&mut self, ctx: &NativeCtx, command: &NativeCommand) {
        let (t, i, track) = (ctx.time, inst(ctx.instrument), ctx.track);
        let at = format!(r#""order":{},"row":{}"#, ctx.order, ctx.row);
        let line = match *command {
            NativeCommand::NoteOn {
                midi,
                velocity,
                frequency,
                pan,
                offset,
            } => format!(
                r#"{{"k":"noteOn","t":{t},"track":{track},"inst":"{i}","midi":{midi},"vel":{velocity},"freq":{frequency},"pan":{},"offset":{},"tick":{},{at}}}"#,
                opt(pan),
                opt(offset),
                ctx.tick_seconds
            ),
            NativeCommand::NoteOff { midi } => format!(
                r#"{{"k":"noteOff","t":{t},"track":{track},"inst":"{i}","midi":{},{at}}}"#,
                opt(midi)
            ),
            NativeCommand::Retrigger {
                midi,
                velocity,
                frequency,
            } => format!(
                r#"{{"k":"retrigger","t":{t},"track":{track},"inst":"{i}","midi":{midi},"vel":{velocity},"freq":{frequency},{at}}}"#
            ),
            NativeCommand::Pitch {
                frequency,
                source,
                end,
            } => {
                let (t, ramp) = match end {
                    PitchEnd::Step => (t, "null"),
                    PitchEnd::Exponential { until } => (until, r#""exponential""#),
                };
                let src = match source {
                    Some(PitchSource::Table) => r#""table""#,
                    Some(PitchSource::Target) => r#""target""#,
                    None => "null",
                };
                format!(
                    r#"{{"k":"pitch","t":{t},"track":{track},"inst":"{i}","voice":-1,"freq":{frequency},"ramp":{ramp},"src":{src},{at}}}"#
                )
            }
            NativeCommand::Volume { volume, end } => {
                let (t, ramp) = match end {
                    VolumeEnd::FromPrevious => (t, "null"),
                    VolumeEnd::Step => (t, r#""step""#),
                    VolumeEnd::Linear { until } => (until, r#""linear""#),
                };
                format!(
                    r#"{{"k":"volume","t":{t},"track":{track},"inst":"{i}","voice":-1,"vol":{volume},"ramp":{ramp},{at}}}"#
                )
            }
            NativeCommand::Pan { pan } => format!(
                r#"{{"k":"pan","t":{t},"track":{track},"inst":"{i}","voice":-1,"pan":{},{at}}}"#,
                ((pan + 1.0) / 2.0).clamp(0.0, 1.0)
            ),
            NativeCommand::EnvelopePosition { tick } => format!(
                r#"{{"k":"envPos","t":{t},"track":{track},"inst":"{i}","voice":-1,"tick":{tick},{at}}}"#
            ),
            NativeCommand::Macro { index, value, ramp } => {
                let ramp = ramp.map_or("null".to_owned(), |r| {
                    let kind = match r.kind {
                        InterpKind::Linear => "linear",
                        InterpKind::Exponential => "exponential",
                    };
                    format!(
                        r#"{{"to":{},"at":{},"interp":"{kind}"}}"#,
                        r.target, r.until
                    )
                });
                format!(
                    r#"{{"k":"macro","t":{t},"inst":"{i}","idx":{index},"val":{value},"ramp":{ramp},{at}}}"#
                )
            }
        };
        // A glide is an event at its end.
        let at_time = match *command {
            NativeCommand::Pitch {
                end: PitchEnd::Exponential { until },
                ..
            } => until,
            NativeCommand::Volume {
                end: VolumeEnd::Linear { until },
                ..
            } => until,
            _ => t,
        };
        let class = if matches!(command, NativeCommand::Macro { .. }) {
            2
        } else {
            1
        };
        self.push(at_time, class, line);
    }

    fn global_volume(&mut self, time: f64, volume: f64) {
        self.push(
            time,
            0,
            format!(r#"{{"k":"global","t":{time},"gain":{volume}}}"#),
        );
    }

    fn filter(&mut self, time: f64, on: bool) {
        self.push(
            time,
            0,
            format!(r#"{{"k":"filter","t":{time},"active":{on}}}"#),
        );
    }

    fn all_notes_off(&mut self, time: f64) {
        self.push(time, 0, format!(r#"{{"k":"allOff","t":{time}}}"#));
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args
        .next()
        .expect("usage: native_log <song.cmod> [options]");
    let (mut seconds, mut looped, mut daw_pitch, mut canonical) = (60.0, false, false, false);
    let mut start = (0usize, 0usize);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--seconds" => {
                seconds = args
                    .next()
                    .and_then(|s| s.parse().ok())
                    .expect("--seconds N")
            }
            "--loop" => looped = true,
            "--daw-pitch" => daw_pitch = true,
            "--canonical" => canonical = true,
            "--start" => {
                let mut n = || {
                    args.next()
                        .and_then(|s| s.parse().ok())
                        .expect("--start ORDER ROW")
                };
                start = (n(), n());
            }
            other => panic!("unknown option {other}"),
        }
    }
    let bytes = std::fs::read(&path).expect("read song");
    let song = read_cmod(&bytes).expect("read .cmod");
    let program = NativeProgram::build(&song).expect("build program");
    let rate = 48_000.0f32;
    let mut player = NativePlayer::new(program, rate, NativeOptions { looped, daw_pitch });
    let mut log = Log { lines: Vec::new() };
    player.seek(start.0, start.1, 0);
    player.play(0);
    player.advance_to((seconds * rate as f64).ceil() as u64, &mut log);

    let t_ns = |t: f64| (t * 1e9).round() as i64;
    log.lines.retain(|l| l.0 < seconds);
    if canonical {
        // Rows stay first at their time: they are not events.
        log.lines.sort_by_key(|l| (t_ns(l.0), l.1));
    }
    let mut out = std::io::stdout().lock();
    for (_, _, line) in &log.lines {
        writeln!(out, "{line}").unwrap();
    }
    writeln!(
        out,
        r#"{{"end":true,"finished":{},"endTime":{},"finishTime":{},"wrappedAt":{}}}"#,
        player.finished(),
        opt(player.end_time()),
        opt(player.finish_time()),
        opt(player.wrapped_at())
    )
    .unwrap();
}
