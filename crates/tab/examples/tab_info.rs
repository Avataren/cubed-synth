//! What is in files of tabs: `tab_info FILE..` prints a line for each and what was lost of it, `-v`
//! before them the tracks too, and `-t` the notes of the tracks as exact text, `-n` as numbers. After
//! `-x` it prints the XML of a file that has one.

fn main() {
    let (mut loud, mut text, mut numbers, mut xml) = (false, false, false, false);
    for path in std::env::args().skip(1) {
        if path == "-v" {
            loud = true;
            continue;
        }
        if path == "-n" {
            (loud, numbers) = (true, true);
            continue;
        }
        if path == "-x" {
            xml = true;
            continue;
        }
        if path == "-t" {
            (loud, text) = (true, true);
            continue;
        }
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) => {
                println!("{path}: {e}");
                continue;
            }
        };
        if xml {
            println!("{}", cubed_tab::gp::gpif(&bytes).unwrap_or_else(|e| e));
            continue;
        }
        let score = match cubed_tab::gp::read(&bytes) {
            Ok(score) => score,
            Err(e) => {
                println!("{path}: {e}");
                continue;
            }
        };
        println!(
            "{path}: {}, '{}' by '{}', {} bars, {} tracks, tempo {}",
            score.format.name(),
            score.title,
            score.artist,
            score.bars.len(),
            score.tracks.len(),
            score.tempo,
        );
        for line in &score.warnings {
            println!("  ! {line}");
        }
        for (what, count, bar) in &score.lost.0 {
            println!("  - {what}: {count}, first in bar {}", bar + 1);
        }
        if !loud {
            continue;
        }
        let order = score.order();
        if !order.iter().copied().eq(0..score.bars.len()) {
            println!("  played: {order:?}");
        }
        for (i, b) in score.bars.iter().enumerate() {
            let mut says = Vec::new();
            if b.repeat_open {
                says.push("|:".to_owned());
            }
            if b.repeat_times > 0 {
                says.push(format!(":| x{}", b.repeat_times));
            }
            if b.endings != 0 {
                says.push(format!("endings {:b}", b.endings));
            }
            if !b.section.is_empty() {
                says.push(format!("[{}]", b.section));
            }
            if !b.signs.is_empty() {
                says.push(format!("{:?}", b.signs));
            }
            if !b.tempos.is_empty() {
                says.push(format!("{:?}", b.tempos));
            }
            if !says.is_empty() {
                println!("  bar {} {}/{}: {}", i + 1, b.beats, b.unit, says.join(" "));
            }
        }
        for (i, t) in score.tracks.iter().enumerate() {
            let beats = t.bars.iter().flatten().flatten();
            let notes: usize = beats.map(|b| b.notes.len()).sum();
            println!(
                "  {} {:?} {:?} capo {} frets {} program {} channel {} volume {:.2} pan {:.2}: {notes} notes",
                t.name, t.kind, t.tuning, t.capo, t.frets, t.program, t.channel, t.volume, t.pan
            );
            if numbers {
                for n in &score.sound(i, 960).notes {
                    println!("  {} {} {} {} {:?}", n.tick, n.len, n.pitch, n.vel, n.play);
                }
            }
            if text {
                let sound = score.sound(i, 960);
                let bars = score.bar_list(960);
                let frame = score.frame(i, 960);
                let frame = frame.unwrap_or(cubed_tab::Frame::new(Default::default(), 960, bars));
                println!("{}", cubed_tab::exact_text(&sound.notes, &frame));
                for (tick, change) in &sound.changes {
                    println!("  {tick}: {change:?}");
                }
                if !sound.whammy.is_empty() {
                    println!("  whammy {:?}", sound.whammy);
                }
                for (bar, notes) in &sound.overfull {
                    println!(
                        "  - bar {} is longer than its metre: {notes} notes",
                        bar + 1
                    );
                }
                for (what, count, bar) in &sound.lost.0 {
                    println!("  - {what}: {count}, first in bar {}", bar + 1);
                }
            }
        }
    }
}
