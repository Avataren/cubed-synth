//! A circuit as it stands in a schematic: parts between numbered nodes, turned into a
//! filter that is worked out once a sample.
//!
//! Node 0 is ground, nodes 1 to `U` are held at voltages from outside (the inputs), the others
//! are found by Kirchhoff's current law. Every capacitor is one state, by the trapezoidal rule.
//! A part that is not linear (a transistor, a diode) is a *port*: the net says what voltage
//! stands there with no current through it and by how much each ampere lowers it, whoever has the
//! part solves for its current, and the net goes on with that.
//!
//! (The method is that of M. Holters and U. Zölzer, "A generalized method for the derivation of
//! non-linear state-space models from circuit schematics", 2015, in its simplest form.)

/// A part, with the nodes at its ends.
#[derive(Clone, Copy, Debug)]
pub enum Part {
    /// A resistor, in ohms.
    R(usize, usize, f64),
    /// A capacitor, in farads. They are the states, in the order they are listed.
    C(usize, usize, f64),
    /// An operational amplifier that is fed back: the node it drives, then the two it holds equal.
    Amp(usize, usize, usize),
    /// An amplifier that draws nothing: `.0` is held at `.2` times the voltage of `.1`.
    Gain(usize, usize, f64),
}

/// The most unknowns: free nodes, and the current of each amplifier.
const ROWS: usize = 16;
/// The most columns beside them: states, inputs and ports.
const SIDES: usize = 16;

/// Microfarads.
pub const fn uf(microfarads: f64) -> f64 {
    microfarads * 1e-6
}

/// The step for a net that rings at `hz`: the trapezoidal rule bends frequencies, and with
/// this one it bends that one to where it belongs.
pub fn step_at(hz: f64, rate: f64) -> f64 {
    let half = std::f64::consts::PI * (hz / rate).min(0.45);
    half.tan() / (std::f64::consts::PI * hz)
}

/// What one state, input or current adds to everything that is worked out in a sample: half the
/// change of each state, then the outputs, then the voltages at the ports. Whole vectors of four,
/// which is why it is all in one row.
pub type Row = [f32; 12];

/// `S` capacitors, `U` inputs, `P` ports, `O` outputs.
#[derive(Clone, Debug)]
pub struct Net<const S: usize, const U: usize, const P: usize, const O: usize> {
    /// A state is what its capacitor would hold if no current had flowed: at rest, its voltage.
    w: [f32; S],
    by_w: [Row; S],
    by_u: [Row; U],
    by_i: [Row; P],
}

impl<const S: usize, const U: usize, const P: usize, const O: usize> Default for Net<S, U, P, O> {
    fn default() -> Self {
        Net {
            w: [0.0; S],
            by_w: [[0.0; 12]; S],
            by_u: [[0.0; 12]; U],
            by_i: [[0.0; 12]; P],
        }
    }
}

impl<const S: usize, const U: usize, const P: usize, const O: usize> Net<S, U, P, O> {
    /// As much of a [`Row`] as is used.
    const LANES: usize = (S + O + P).next_multiple_of(4);

    /// Takes the parts, for steps of `step` seconds; what the capacitors hold stays. A current
    /// through a port flows from its first node to its second, an output is the voltage of its
    /// first node over its second. False, and nothing changed, if the parts make no circuit.
    pub fn wire(
        &mut self,
        parts: &[Part],
        step: f64,
        ports: [(usize, usize); P],
        outputs: [(usize, usize); O],
    ) -> bool {
        let nodes = parts.iter().fold(U, |most, part| match *part {
            Part::R(a, b, _) | Part::C(a, b, _) | Part::Gain(a, b, _) => most.max(a).max(b),
            Part::Amp(a, b, c) => most.max(a).max(b).max(c),
        });
        let free = nodes - U;
        let amps = (parts.iter())
            .filter(|p| matches!(p, Part::Amp(..) | Part::Gain(..)))
            .count();
        let n = free + amps;
        if n > ROWS || S + U + P > SIDES {
            return false;
        }
        // Each row: the unknowns' coefficients, then the right side for each column.
        let mut m = [[0.0f64; ROWS + SIDES]; ROWS];
        let (at_u, at_i) = (n + S, n + S + U);
        // The row or the unknown of a node, and the input it is held by.
        let unknown = |node: usize| (node > U).then(|| node - U - 1);
        let input = |node: usize| (1..=U).contains(&node).then(|| at_u + node - 1);
        // `k` times the voltage of `node`, in `row`.
        let volts = |m: &mut [[f64; ROWS + SIDES]; ROWS], row: usize, node: usize, k: f64| {
            if let Some(x) = unknown(node) {
                m[row][x] += k;
            } else if let Some(u) = input(node) {
                m[row][u] -= k;
            }
        };
        let conduct = |m: &mut [[f64; ROWS + SIDES]; ROWS], a: usize, b: usize, g: f64| {
            for (here, there) in [(a, b), (b, a)] {
                if let Some(row) = unknown(here) {
                    volts(m, row, here, g);
                    volts(m, row, there, -g);
                }
            }
        };
        let (mut state, mut amp) = (0, free);
        let mut plates = [(0, 0); S];
        for part in parts {
            match *part {
                Part::R(a, b, ohms) => conduct(&mut m, a, b, 1.0 / ohms.max(1e-3)),
                Part::C(a, b, farads) => {
                    let g = 2.0 * farads / step;
                    conduct(&mut m, a, b, g);
                    if state == S {
                        return false;
                    }
                    for (node, sign) in [(a, g), (b, -g)] {
                        if let Some(row) = unknown(node) {
                            m[row][n + state] += sign;
                        }
                    }
                    plates[state] = (a, b);
                    state += 1;
                }
                Part::Amp(out, plus, minus) => {
                    if let Some(row) = unknown(out) {
                        m[row][amp] = 1.0;
                    }
                    volts(&mut m, amp, plus, 1.0);
                    volts(&mut m, amp, minus, -1.0);
                    amp += 1;
                }
                Part::Gain(out, of, k) => {
                    if let Some(row) = unknown(out) {
                        m[row][amp] = 1.0;
                    }
                    volts(&mut m, amp, out, 1.0);
                    volts(&mut m, amp, of, -k);
                    amp += 1;
                }
            }
        }
        if state != S {
            return false;
        }
        for (i, (a, b)) in ports.into_iter().enumerate() {
            for (node, sign) in [(a, -1.0), (b, 1.0)] {
                if let Some(row) = unknown(node) {
                    m[row][at_i + i] += sign;
                }
            }
        }
        if !solve(&mut m, n, n + S + U + P) {
            return false;
        }
        // The voltage between two nodes, as a column's factor.
        let node = |x: usize, column: usize| match unknown(x) {
            Some(row) => m[row][column],
            None => f64::from(input(x) == Some(column)),
        };
        let over = |(a, b): (usize, usize), column: usize| node(a, column) - node(b, column);
        let ends = plates.into_iter().chain(outputs).chain(ports);
        for (k, ends) in ends.enumerate() {
            for (j, row) in self.by_w.iter_mut().enumerate() {
                // (Of a state what changes, of the others what is there.)
                let own = f64::from(j == k);
                row[k] = (over(ends, n + j) - own) as f32;
            }
            for (j, row) in self.by_u.iter_mut().enumerate() {
                row[k] = over(ends, at_u + j) as f32;
            }
            for (j, row) in self.by_i.iter_mut().enumerate() {
                row[k] = over(ends, at_i + j) as f32;
            }
        }
        true
    }

    /// The first half of a sample: all that the states and the inputs' voltages make of it, for
    /// [`Net::close`], and the voltages at the ports if nothing flowed through them.
    #[inline(always)]
    pub fn open(&self, u: &[f32; U]) -> (Row, [f32; P]) {
        let mut sum = [0.0; 12];
        for (row, w) in self.by_w.iter().zip(&self.w) {
            Self::add(&mut sum, row, *w);
        }
        for (row, u) in self.by_u.iter().zip(u) {
            Self::add(&mut sum, row, *u);
        }
        let mut ports = [0.0; P];
        ports.copy_from_slice(&sum[S + O..S + O + P]);
        (sum, ports)
    }

    /// The second half: the ports' currents in, the outputs' voltages out.
    #[inline(always)]
    pub fn close(&mut self, mut sum: Row, i: &[f32; P]) -> [f32; O] {
        for (row, i) in self.by_i.iter().zip(i) {
            Self::add(&mut sum, row, *i);
        }
        for (w, change) in self.w.iter_mut().zip(&sum) {
            *w += 2.0 * change;
        }
        let mut out = [0.0; O];
        out.copy_from_slice(&sum[S..S + O]);
        out
    }

    /// Both, for a net whose ports' currents are known.
    #[inline(always)]
    pub fn step(&mut self, u: &[f32; U], i: &[f32; P]) -> [f32; O] {
        let (sum, _) = self.open(u);
        self.close(sum, i)
    }

    #[inline(always)]
    fn add(sum: &mut Row, row: &Row, by: f32) {
        for (sum, x) in sum[..Self::LANES].iter_mut().zip(&row[..Self::LANES]) {
            *sum += x * by;
        }
    }

    /// What a current through port `by` does to the voltage of port `at`: ohms, below zero.
    pub fn ohms(&self, at: usize, by: usize) -> f32 {
        self.by_i[by][S + O + at]
    }

    /// What capacitor `k` holds.
    #[inline(always)]
    pub fn held(&self, k: usize) -> f32 {
        self.w[k]
    }

    /// Charges capacitor `k` to `volts` at once.
    #[inline(always)]
    pub fn charge(&mut self, k: usize, volts: f32) {
        self.w[k] = volts;
    }

    /// Makes what it holds `by` times as much.
    pub fn scale(&mut self, by: f32) {
        self.w.iter_mut().for_each(|w| *w *= by);
    }

    /// Whether anything is left in it that could be heard.
    pub fn rests(&self, below: f32) -> bool {
        self.w.iter().all(|w| w.abs() < below)
    }

    /// Takes out what is no number, and what is too small to be one that costs nothing.
    pub fn flush(&mut self) {
        super::super::kit::flush(&mut self.w);
    }
}

/// Gauss and Jordan, with pivoting: leaves the solution of each column to the right of the
/// first `n` in place of it.
fn solve(m: &mut [[f64; ROWS + SIDES]; ROWS], n: usize, width: usize) -> bool {
    for k in 0..n {
        let best = (k..n).max_by(|a, b| m[*a][k].abs().total_cmp(&m[*b][k].abs()));
        let best = best.unwrap_or(k);
        m.swap(k, best);
        let pivot = m[k][k];
        if !(pivot.abs() > 1e-30 && pivot.is_finite()) {
            return false;
        }
        for x in &mut m[k][k..width] {
            *x /= pivot;
        }
        let row = m[k];
        for (i, other) in m.iter_mut().enumerate().take(n) {
            let by = other[k];
            if i != k && by != 0.0 {
                for (x, r) in other[k..width].iter_mut().zip(&row[k..width]) {
                    *x -= by * r;
                }
            }
        }
    }
    true
}
