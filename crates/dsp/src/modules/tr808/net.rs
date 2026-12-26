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

/// `S` capacitors, `U` inputs, `P` ports, `O` outputs.
#[derive(Clone, Debug)]
pub struct Net<const S: usize, const U: usize, const P: usize, const O: usize> {
    /// A state is what its capacitor would hold if no current had flowed: at rest, its voltage.
    w: [f32; S],
    /// Half the change of the states: by the states, the inputs, the currents.
    ww: [[f32; S]; S],
    wu: [[f32; S]; U],
    wi: [[f32; S]; P],
    /// The outputs.
    ow: [[f32; O]; S],
    ou: [[f32; O]; U],
    oi: [[f32; O]; P],
    /// The ports' voltages with no current through them, and what a current makes of them.
    pw: [[f32; P]; S],
    pu: [[f32; P]; U],
    pi: [[f32; P]; P],
}

impl<const S: usize, const U: usize, const P: usize, const O: usize> Default for Net<S, U, P, O> {
    fn default() -> Self {
        Net {
            w: [0.0; S],
            ww: [[0.0; S]; S],
            wu: [[0.0; S]; U],
            wi: [[0.0; S]; P],
            ow: [[0.0; O]; S],
            ou: [[0.0; O]; U],
            oi: [[0.0; O]; P],
            pw: [[0.0; P]; S],
            pu: [[0.0; P]; U],
            pi: [[0.0; P]; P],
        }
    }
}

impl<const S: usize, const U: usize, const P: usize, const O: usize> Net<S, U, P, O> {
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
        for (k, plates) in plates.into_iter().enumerate() {
            for j in 0..S {
                self.ww[j][k] = (over(plates, n + j) - f64::from(j == k)) as f32;
            }
            for j in 0..U {
                self.wu[j][k] = over(plates, at_u + j) as f32;
            }
            for j in 0..P {
                self.wi[j][k] = over(plates, at_i + j) as f32;
            }
        }
        for (k, ends) in outputs.into_iter().enumerate() {
            for j in 0..S {
                self.ow[j][k] = over(ends, n + j) as f32;
            }
            for j in 0..U {
                self.ou[j][k] = over(ends, at_u + j) as f32;
            }
            for j in 0..P {
                self.oi[j][k] = over(ends, at_i + j) as f32;
            }
        }
        for (k, ends) in ports.into_iter().enumerate() {
            for j in 0..S {
                self.pw[j][k] = over(ends, n + j) as f32;
            }
            for j in 0..U {
                self.pu[j][k] = over(ends, at_u + j) as f32;
            }
            for j in 0..P {
                self.pi[j][k] = over(ends, at_i + j) as f32;
            }
        }
        true
    }

    /// The voltages at the ports if nothing flowed through them.
    #[inline(always)]
    pub fn open(&self, u: &[f32; U]) -> [f32; P] {
        let mut v = [0.0; P];
        for (column, w) in self.pw.iter().zip(&self.w) {
            for (v, c) in v.iter_mut().zip(column) {
                *v += c * w;
            }
        }
        for (column, u) in self.pu.iter().zip(u) {
            for (v, c) in v.iter_mut().zip(column) {
                *v += c * u;
            }
        }
        v
    }

    /// What a current through port `by` does to the voltage of port `at`: ohms, below zero.
    #[inline(always)]
    pub fn ohms(&self, at: usize, by: usize) -> f32 {
        self.pi[by][at]
    }

    /// One sample: the inputs' voltages and the ports' currents in, the outputs' voltages out.
    #[inline(always)]
    pub fn step(&mut self, u: &[f32; U], i: &[f32; P]) -> [f32; O] {
        let mut out = [0.0; O];
        let mut change = [0.0; S];
        for ((dw, dout), w) in self.ww.iter().zip(&self.ow).zip(&self.w) {
            add(&mut change, dw, *w);
            add(&mut out, dout, *w);
        }
        for ((dw, dout), u) in self.wu.iter().zip(&self.ou).zip(u) {
            add(&mut change, dw, *u);
            add(&mut out, dout, *u);
        }
        for ((dw, dout), i) in self.wi.iter().zip(&self.oi).zip(i) {
            add(&mut change, dw, *i);
            add(&mut out, dout, *i);
        }
        for (w, change) in self.w.iter_mut().zip(&change) {
            *w += 2.0 * change;
        }
        out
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

#[inline(always)]
fn add<const N: usize>(to: &mut [f32; N], column: &[f32; N], by: f32) {
    for (to, c) in to.iter_mut().zip(column) {
        *to += c * by;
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
