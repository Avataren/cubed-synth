//! From where jaw, tongue and lips are to how wide the tube is from the folds to the lips.

use std::f32::consts::{FRAC_1_PI, LOG2_E};

use super::super::kit::exp2;
use super::tube::{Shape, PIECES};

/// Centimetres a second.
pub const SOUND: f32 = 34_300.0;

/// Where the mouth is, each 0 to 1.
#[derive(Clone, Copy, Debug)]
pub struct Mouth {
    /// Shut to wide.
    pub jaw: f32,
    /// Its hump far back to far front.
    pub tongue: f32,
    /// Flat to nearly at the palate.
    pub arch: f32,
    /// Pursed to spread.
    pub lips: f32,
    pub nose: f32,
    /// How narrow it is right above the folds.
    pub ring: f32,
    /// Soft and wet to hard.
    pub walls: f32,
    /// Something shuts it by so much, so far from the folds.
    pub shut: f32,
    pub place: f32,
}

/// The narrowest it gets where it is not shut, cm.
const NARROW: f32 = 0.24;

impl Mouth {
    /// The areas of `n` pieces of a throat, in square centimetres at a man's size.
    pub fn areas(&self, n: usize) -> [f32; PIECES] {
        let mut areas = [1.0; PIECES];
        let hump = 0.34 + 0.42 * self.tongue;
        let gape = 1.5 * (self.jaw - 0.35);
        let lips = 0.22 + 1.6 * self.lips * (0.35 + 0.9 * self.jaw);
        let slope = 1.0 / (0.7 / n as f32).max(0.09);
        for (i, area) in areas[..n].iter_mut().enumerate() {
            let x = (i as f32 + 0.5) / n as f32;
            let above = ((x - 0.12) * 12.0 + 0.5).max(0.0).min(1.0);
            let far = (x - hump) * (1.0 / 0.25);
            let hill = exp2(-LOG2_E * far * far);
            // What the tongue takes in one place it leaves in the other.
            let mut wide =
                1.75 * (1.0 - 0.87 * self.arch * hill) * (1.0 + 0.42 * self.arch * (1.0 - hill));
            let front = ((x - 0.45) * (1.0 / 0.55)).max(0.0);
            wide = (wide * (1.0 + gape * front)).max(NARROW);
            let lip = ((x - 0.86) * 10.0).max(0.0).min(1.0);
            wide += (wide.min(lips) - wide) * lip;
            let slit = 1.35 - 0.9 * self.ring;
            wide = slit + (wide - slit) * above;
            // Shut: a dent two pieces wide.
            let near = (1.0 - (x - self.place).abs() * slope).max(0.0);
            let dent = (2.0 * near).min(1.0) * self.shut;
            wide *= 1.0 - dent;
            *area = (0.785 * wide * wide).max(0.0015);
        }
        areas
    }

    /// What that does to a wave. `steps` of the tube's clock make up a throat of `size` cm,
    /// `n` pieces of it; `wind` is the air that goes through, for the hiss at a narrow place.
    pub fn shape(&self, n: usize, steps: usize, wind: f32) -> Shape {
        let areas = self.areas(n);
        // The lips let out what is short against their width: in a throat of 17 cm.
        let wide = (areas[n - 1] * FRAC_1_PI).sqrt();
        let corner = SOUND / (0.75 * wide);
        let clock = SOUND / 17.0 * steps as f32;
        let turn = corner / clock;
        let lips = turn / (2.0 + turn);
        // The walls of a piece take a part of every wave, whatever the size: a mouse and a whale
        // have the same colour.
        let loss = 0.08 * exp2(-5.0 * self.walls);
        let keep = 1.0 - loss * 16.0 / n as f32;
        let nose = 2.2 * self.nose * self.nose;
        let mut shape = Shape::of(&areas[..n], nose, lips, keep);
        let gap = areas[n / 2..n - 1]
            .iter()
            .enumerate()
            .fold((0, 9.0f32), |m, (i, a)| if *a < m.1 { (i, *a) } else { m });
        let blows = ((0.2 - gap.1) * 8.0).max(0.0).min(1.0) * (gap.1 * 40.0).min(1.0);
        // Noise is made behind the narrowest place, or where it has just sprung open.
        let at = (n / 2 + gap.0 + 1) as f32 / n as f32;
        let at = if self.place > 0.0 { self.place } else { at };
        shape.hiss(n, at, blows * wind);
        shape
    }
}
