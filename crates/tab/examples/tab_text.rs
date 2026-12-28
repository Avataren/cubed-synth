//! Reads a tab in text and writes what was read in the exact form.
//!
//! `cargo run -p cubed-tab --example tab_text -- file.txt`

use cubed_tab::{drawn_text, exact_text, read_text, Drawing, Frame};

fn main() {
    for path in std::env::args().skip(1) {
        let bytes = std::fs::read(&path).expect("a file");
        let text = String::from_utf8_lossy(&bytes);
        println!("## {path}");
        match read_text(&text, &Frame::default()) {
            Err(e) => println!("{e}"),
            Ok(r) => {
                print!("{}", exact_text(&r.notes, &r.frame));
                println!("{}", drawn_text(&r.notes, &r.frame, &Drawing::default()));
                println!("sure {:.2}, tempo {:?}", r.sure, r.tempo);
                for line in r.guessed {
                    println!("guessed: {line}");
                }
                for line in r.warnings {
                    println!("warning: {line}");
                }
            }
        }
    }
}
