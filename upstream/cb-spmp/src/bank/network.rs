//! Four voices of a feedback network.

use super::clock::{advance, integral};
use super::events::value;
use super::tables::{Stages, Tables, tables};
use super::{Piece, Span};
use crate::exact::{COLLOCATION_STAGES, ColWarm, PhasePoly, collocate_warm};
use crate::lanes::{Four, Job, Simd, run};
use crate::verify_targets::v3_next_level;

/// An oscillator network, given by its differential equation: self-FM, cross-FM, FM stacks and rings.
///
/// Mark both methods `#[inline(always)]`: only then do they use the machine's vectors.
pub trait Network<const N: usize> {
    /// What the slopes need that depends on the time only: envelopes, sequencer steps, LFOs.
    type Controls<S: Simd>: Copy;

    /// The controls at `time` (ticks). They are computed once for each instant that the solver looks at.
    fn controls<S: Simd>(&self, time: S) -> Self::Controls<S>;

    /// `dy/dt` in the state `y`, per tick. The solver improves its solution by calling this repeatedly.
    fn slopes<S: Simd>(&self, controls: &Self::Controls<S>, y: &[S; N]) -> [S; N];
}

/// Four voices of a network with `N` variables: [`exact::OdeOsc`](crate::exact::OdeOsc) for a group.
///
/// Each piece of the solution is a Gauss collocation polynomial (order 14, symplectic), and that polynomial
/// is the voice's phase. Its equations `K = f(y(K))` are solved by iterating them, which converges by a
/// factor of about a tenth of the piece's length times the network's stiffness, four voices at a time and
/// without a matrix. A voice for which that is too slow is handed to the Newton solver of [`crate::exact`].
#[derive(Clone, Debug)]
pub struct Coupled<const N: usize> {
    /// The variables, `state[variable][voice]`.
    pub state: [Four; N],
    lost: [Four; N],
    /// Which variables are phases. They are kept in `[0, 1)` between ticks.
    phases: [bool; N],
    /// Split the spans further where the solution's defect asks for it.
    pub adaptive: bool,
    /// A span is split into at most `2^max_level` pieces, for `max_level` up to 12.
    pub max_level: u32,
    level: [u32; 4],
    parts: [usize; 4],
    /// How often each voice's solution failed (a state that is not finite). The voice then starts the tick
    /// again from its last good state, and holds it for the tick if that fails too.
    pub recoveries: [u64; 4],
    /// The last piece, whose continuation starts the next solution; length 0 if there is none.
    last: [[Four; 8]; N],
    last_length: Four,
    newton: Newton<N>,
    /// Memory for a second attempt.
    again: Vec<[Piece; N]>,
}

/// The solver for voices that are too stiff to iterate.
#[derive(Clone, Debug)]
struct Newton<const N: usize> {
    warm: [ColWarm<N>; 4],
    /// Pieces for which each voice stays with it.
    stays: [u32; 4],
}

/// Iterations before a voice is called stiff.
const PATIENCE: usize = 32;
/// Pieces that a stiff voice is left to Newton's method before iterating is tried again.
const STIFF_FOR: u32 = 256;

impl<const N: usize> Coupled<N> {
    /// Four voices that start in `state`; `phases` says which of the variables are phases.
    #[must_use]
    pub fn new(state: [Four; N], phases: [bool; N]) -> Self {
        Self {
            state,
            lost: [[0.0; 4]; N],
            phases,
            adaptive: true,
            max_level: crate::exact::OdeOsc::<N>::DEFAULT_MAX_LEVEL,
            level: [0; 4],
            parts: [1; 4],
            recoveries: [0; 4],
            last: [[[0.0; 4]; 8]; N],
            last_length: [0.0; 4],
            newton: Newton { warm: std::array::from_fn(|_| ColWarm::default()), stays: [0; 4] },
            again: Vec::with_capacity(8),
        }
    }

    /// Each voice's split level: its spans are solved in `2^level` pieces.
    #[must_use]
    pub fn level(&self) -> [u32; 4] {
        self.level
    }

    /// Puts one voice into a new state, for a voice that starts anew. The others go on.
    pub fn restart(&mut self, voice: usize, state: [f64; N]) {
        for (own, new) in self.state.iter_mut().zip(state) {
            own[voice] = new;
        }
        self.forget(voice);
        (self.level[voice], self.parts[voice]) = (0, 1);
    }

    fn forget(&mut self, voice: usize) {
        for lost in &mut self.lost {
            lost[voice] = 0.0;
        }
        self.last_length[voice] = 0.0;
        self.newton.warm[voice].forget();
        self.newton.stays[voice] = 0;
    }

    /// Solves the tick `[start, start + 1]`: for every span one piece of each variable, into `out`, which is
    /// cleared first.
    pub fn tick<W: Network<N>>(
        &mut self,
        start: f64,
        spans: &[Span],
        network: &W,
        out: &mut Vec<[Piece; N]>,
    ) {
        out.clear();
        let (state, lost) = (self.state, self.lost);
        let excess = run(Solve { group: self, start, spans, network, out, voices: 0b1111 });
        let failed = self.failed(0b1111);
        if failed != 0 {
            self.recover(failed, (&state, &lost), start, spans, network, out);
        }
        for v in 0..4 {
            self.newton.warm[v].next_tick();
            if self.adaptive && failed >> v & 1 == 0 {
                // both are false for a NaN
                let (finer, coarser) = (excess[v] > 1.0, excess[v] < 0.001_953_125);
                (self.level[v], self.parts[v]) = v3_next_level(self.level[v], self.max_level, finer, coarser);
            }
            for (y, phase) in self.state.iter_mut().zip(self.phases) {
                if phase {
                    y[v] -= y[v].floor();
                }
            }
        }
    }

    /// The voices among `voices` whose state is not finite.
    fn failed(&self, voices: u32) -> u32 {
        let mut failed = 0;
        for y in &self.state {
            for (v, y) in y.iter().enumerate() {
                failed |= u32::from(!y.is_finite()) << v;
            }
        }
        failed & voices
    }

    /// Solves the tick again for the voices that failed, from their last good state and with nothing carried
    /// over; a voice that fails again holds that state.
    #[cold]
    #[inline(never)]
    fn recover<W: Network<N>>(
        &mut self,
        failed: u32,
        (state, lost): (&[Four; N], &[Four; N]),
        start: f64,
        spans: &[Span],
        network: &W,
        out: &mut [[Piece; N]],
    ) {
        let restore = |group: &mut Self, voices: u32| {
            for v in (0..4).filter(|v| voices >> v & 1 == 1) {
                group.forget(v);
                group.recoveries[v] += 1;
                for i in 0..N {
                    (group.state[i][v], group.lost[i][v]) = (state[i][v], lost[i][v]);
                }
            }
        };
        restore(self, failed);
        for v in 0..4 {
            self.newton.stays[v] = if failed >> v & 1 == 1 { STIFF_FOR } else { self.newton.stays[v] };
        }
        let mut again = std::mem::take(&mut self.again);
        again.clear();
        run(Solve { group: self, start, spans, network, out: &mut again, voices: failed });
        let lost_again = self.failed(failed);
        restore(self, lost_again);
        for (out, again) in out.iter_mut().zip(&again) {
            for i in 0..N {
                for v in (0..4).filter(|v| failed >> v & 1 == 1) {
                    let held = lost_again >> v & 1 == 1;
                    for (k, (own, new)) in out[i].c.iter_mut().zip(&again[i].c).enumerate() {
                        own[v] = if !held {
                            new[v]
                        } else if k == 0 {
                            state[i][v]
                        } else {
                            0.0
                        };
                    }
                }
            }
        }
        self.again = again;
    }
}

/// One tick of the voices in `voices`. Gives each voice's worst defect, in units of its bound.
struct Solve<'a, W, const N: usize> {
    group: &'a mut Coupled<N>,
    start: f64,
    spans: &'a [Span],
    network: &'a W,
    out: &'a mut Vec<[Piece; N]>,
    voices: u32,
}

impl<W: Network<N>, const N: usize> Job for Solve<'_, W, N> {
    type Output = Four;

    #[inline(always)]
    fn run<S: Simd>(self) -> Four {
        let Self { group, start, spans, network, out, voices } = self;
        let tables = tables();
        let (zero, one) = (S::splat(0.0), S::splat(1.0));
        let start = S::splat(start);
        let mut y = [zero; N];
        let mut lost = [zero; N];
        for i in 0..N {
            (y[i], lost[i]) = (S::new(group.state[i]), S::new(group.lost[i]));
        }
        let parts = S::new(group.parts.map(|m| m as f64));
        let most = group.parts.iter().copied().max().unwrap_or(1);
        let mut excess = zero;
        // a voice that is not to be solved has only empty spans
        let mut taking_part = [0.0; 4];
        for (v, part) in taking_part.iter_mut().enumerate() {
            *part = f64::from(voices >> v & 1);
        }
        for span in spans {
            let (from, length) = (S::new(span.start), S::new(span.length) * S::new(taking_part));
            let size = length / parts;
            let first = y;
            // slopes of the fine solution at the span's own nodes
            let mut slopes = [[zero; COLLOCATION_STAGES]; N];
            let mut whole = [[zero; 8]; N];
            for i in 0..most {
                let i = S::splat(i as f64);
                // a voice with fewer parts has empty ones at the end
                let size = S::pick(i.below(parts), size, zero);
                let at = i.mul_add(length / parts, from);
                let c = piece(tables, group, network, start, at, size, &y);
                for v in 0..N {
                    let mut own = c[v];
                    own[0] = y[v];
                    (y[v], lost[v]) = advance(&own, size, y[v], lost[v]);
                }
                if group.adaptive {
                    excess = excess.max(defect(network, &c, start + at, size, &group.phases));
                }
                if most == 1 {
                    whole = c;
                    break;
                }
                for (j, node) in tables.nodes.iter().enumerate() {
                    let place = S::splat(*node) * parts;
                    let here = S::both(i.at_most(place), place.below(i + one));
                    let here = S::both(here, zero.below(size));
                    if S::bits(here) != 0 {
                        for v in 0..N {
                            slopes[v][j] = S::pick(here, slope(&c[v], place - i) / size, slopes[v][j]);
                        }
                    }
                }
                if S::bits(i.below(one)) != 0 {
                    whole = c;
                }
            }
            if most > 1 {
                // the output keeps one piece for a span: the polynomial whose slope passes through the fine
                // solution's at the span's nodes
                let undivided = parts.at_most(one);
                for v in 0..N {
                    let mut merged = integral(tables, length, &slopes[v]);
                    merged[0] = first[v];
                    for k in 0..8 {
                        whole[v][k] = S::pick(undivided, whole[v][k], merged[k]);
                    }
                }
            }
            let mut pieces = [Piece::from_lanes(&whole[0], from, S::new(span.length)); N];
            for v in 1..N {
                pieces[v] = Piece::from_lanes(&whole[v], from, S::new(span.length));
            }
            out.push(pieces);
        }
        for i in 0..N {
            (group.state[i], group.lost[i]) = (y[i].to_array(), lost[i].to_array());
        }
        excess.to_array()
    }
}

/// `x′(s)` for `x(s) = Σ c_k s^k`.
#[cfg_attr(optimised, inline(always))]
fn slope<S: Simd>(c: &[S; 8], s: S) -> S {
    let mut x = c[7] * S::splat(7.0);
    for k in (1..7).rev() {
        x = x.mul_add(s, c[k] * S::splat(k as f64));
    }
    x
}

/// The collocation polynomials on `[at, at + size]` that start in `y`; for a voice with an empty piece the
/// constant `y`.
#[cfg_attr(optimised, inline(always))]
fn piece<S: Simd, W: Network<N>, const N: usize>(
    tables: &Tables,
    group: &mut Coupled<N>,
    network: &W,
    start: S,
    at: S,
    size: S,
    y: &[S; N],
) -> [[S; 8]; N] {
    let (zero, one) = (S::splat(0.0), S::splat(1.0));
    let some = zero.below(size);
    // everything that depends on the time only
    let first = network.controls(start + size.mul_add(S::splat(tables.nodes[0]), at));
    let mut controls = [first; COLLOCATION_STAGES];
    for (controls, node) in controls.iter_mut().zip(&tables.nodes).skip(1) {
        *controls = network.controls(start + size.mul_add(S::splat(*node), at));
    }
    let mut slopes = predict(tables, group, network, start + at, size, y, &controls);
    let stiff = S::new(group.newton.stays.map(f64::from));
    let mut on = S::both(some, stiff.at_most(zero));
    // the slopes' own rounding, and that of the network's evaluation
    let mut largest = zero;
    let mut most = zero;
    for v in 0..N {
        largest = largest.max(y[v].abs());
        for slope in &slopes[v] {
            most = most.max(slope.abs());
        }
    }
    let fine = (most + S::splat(1.0 / 64.0)) * S::splat(4.0 * f64::EPSILON);
    let noise = (one + most + largest) * S::splat(1e-13);
    let (mut last_step, mut last_rate) = (S::splat(f64::INFINITY), S::splat(f64::INFINITY));
    for round in 0..PATIENCE {
        if S::bits(on) == 0 {
            break;
        }
        let stages = stages(tables, size, &slopes, y);
        let mut step = zero;
        let everyone = S::bits(on) == 0b1111;
        for (j, controls) in controls.iter().enumerate() {
            let new = network.slopes(controls, &stages[j]);
            for v in 0..N {
                step = step.max((new[v] - slopes[v][j]).abs());
                // a voice that is done keeps its slopes, however long the others take
                slopes[v][j] = if everyone { new[v] } else { S::pick(on, new[v], slopes[v][j]) };
            }
        }
        let ratio = step / last_step;
        // strictly below, so that a voice that ran off to infinity does not pass
        let mut done = step.below(fine);
        if round >= 2 {
            // what is left is below rate / (1 − rate) · step; the worse of two rates, so that one lucky step
            // does not pass for convergence
            let rate = ratio.max(last_rate);
            let left = rate * step;
            let close = S::both(rate.below(S::splat(0.5)), left.at_most((one - rate) * fine));
            let stalled = S::both((last_step * S::splat(0.5)).at_most(step), step.below(noise));
            done = S::either(done, S::either(close, stalled));
        }
        on = S::both(on, S::pick(done, one, zero).below(one));
        (last_step, last_rate) = (step, ratio);
    }
    let mut c = [[zero; 8]; N];
    for v in 0..N {
        c[v] = integral(tables, size, &slopes[v]);
        c[v][0] = y[v];
    }
    let left = S::bits(on) | S::bits(S::both(some, zero.below(stiff)));
    if left != 0 {
        by_newton(group, network, left, [start, at, size], y, &mut c);
    }
    for (last, c) in group.last.iter_mut().zip(&c) {
        for (last, c) in last.iter_mut().zip(c) {
            *last = S::pick(some, *c, S::new(*last)).to_array();
        }
    }
    group.last_length = S::pick(some, size, S::new(group.last_length)).to_array();
    c
}

/// First guess of the slopes at the nodes: the last piece's polynomials, continued; for a voice without a
/// usable last piece the slopes along its tangent.
#[cfg_attr(optimised, inline(always))]
fn predict<S: Simd, W: Network<N>, const N: usize>(
    tables: &Tables,
    group: &Coupled<N>,
    network: &W,
    time: S,
    size: S,
    y: &[S; N],
    controls: &[W::Controls<S>; COLLOCATION_STAGES],
) -> [[S; COLLOCATION_STAGES]; N] {
    let (zero, one) = (S::splat(0.0), S::splat(1.0));
    let last_length = S::new(group.last_length);
    // a much shorter piece says nothing about this one
    let usable = S::both(zero.below(last_length), size.at_most(last_length * S::splat(4.0)));
    let ratio = size / last_length;
    let mut slopes = [[zero; COLLOCATION_STAGES]; N];
    for v in 0..N {
        let mut last = [zero; 8];
        for k in 0..8 {
            last[k] = S::new(group.last[v][k]);
        }
        for (j, node) in tables.nodes.iter().enumerate() {
            slopes[v][j] = slope(&last, ratio.mul_add(S::splat(*node), one)) / last_length;
        }
    }
    if S::bits(usable) != 0b1111 {
        let tangent = network.slopes(&network.controls(time), y);
        for (j, node) in tables.nodes.iter().enumerate() {
            let mut along = *y;
            for v in 0..N {
                along[v] = (size * S::splat(*node)).mul_add(tangent[v], y[v]);
            }
            let own = network.slopes(&controls[j], &along);
            for v in 0..N {
                slopes[v][j] = S::pick(usable, slopes[v][j], own[v]);
            }
        }
    }
    slopes
}

/// The states at the nodes, `stages[node][variable]`, for given slopes.
#[cfg_attr(optimised, inline(always))]
fn stages<S: Simd, const N: usize>(
    tables: &Tables,
    size: S,
    slopes: &[[S; COLLOCATION_STAGES]; N],
    y: &[S; N],
) -> [[S; N]; COLLOCATION_STAGES] {
    let Stages { half, even, odd } = &tables.stages;
    let mut stages = [*y; COLLOCATION_STAGES];
    for v in 0..N {
        let k = &slopes[v];
        let (sums, differences) =
            ([k[6] + k[0], k[5] + k[1], k[4] + k[2]], [k[6] - k[0], k[5] - k[1], k[4] - k[2]]);
        let mut middle = k[3] * S::splat(half[3]);
        for j in 0..3 {
            middle = sums[j].mul_add(S::splat(half[j]), middle);
            middle = differences[j].mul_add(S::splat(half[4 + j]), middle);
        }
        stages[3][v] = size.mul_add(middle, y[v]);
        for i in 0..3 {
            let mut up = k[3] * S::splat(even[i][3]);
            let mut both = middle;
            for j in 0..3 {
                up = sums[j].mul_add(S::splat(even[i][j]), up);
                both = differences[j].mul_add(S::splat(odd[i][j]), both);
            }
            stages[6 - i][v] = size.mul_add(both + up, y[v]);
            stages[i][v] = size.mul_add(both - up, y[v]);
        }
    }
    stages
}

/// How far the polynomials are from solving the equation at the end of their piece, for the worst phase, in
/// units of the bound of [`exact::OdeOsc`](crate::exact::OdeOsc::DEFECT_BOUND).
///
/// It looks just inside the piece, where a control that jumps at its end has not jumped yet.
#[cfg_attr(optimised, inline(always))]
fn defect<S: Simd, W: Network<N>, const N: usize>(
    network: &W,
    c: &[[S; 8]; N],
    time: S,
    size: S,
    phases: &[bool; N],
) -> S {
    const BOUND: f64 = crate::exact::OdeOsc::<1>::DEFECT_BOUND * f64::EPSILON;
    let zero = S::splat(0.0);
    let end = S::splat(1.0 - 1.0 / (1 << 20) as f64);
    let mut y = [zero; N];
    for v in 0..N {
        y[v] = value(&c[v], end);
    }
    let own = network.slopes(&network.controls(size.mul_add(end, time)), &y);
    let mut worst = zero;
    for v in 0..N {
        if phases[v] {
            let slope = slope(&c[v], end) / size;
            let bound = (slope.abs() + S::splat(1.0 / 64.0)) * S::splat(BOUND);
            worst = worst.max((slope - own[v]).abs() / bound);
        }
    }
    S::pick(zero.below(size), worst, zero)
}

/// Solves the piece for the voices in `voices` with the engine for one voice.
#[cfg_attr(optimised, inline(always))]
fn by_newton<S: Simd, W: Network<N>, const N: usize>(
    group: &mut Coupled<N>,
    network: &W,
    voices: u32,
    [start, at, size]: [S; 3],
    y: &[S; N],
    c: &mut [[S; 8]; N],
) {
    let mut lanes = [[[0.0; 4]; 8]; N];
    let mut from = [[0.0; 4]; N];
    for v in 0..N {
        lanes[v] = S::to_arrays(&c[v]);
        from[v] = y[v].to_array();
    }
    let (start, at, size) = (start.to_array(), at.to_array(), size.to_array());
    newton(&mut group.newton, network, voices, start[0], &at, &size, &from, &mut lanes);
    for v in 0..N {
        for k in 0..8 {
            c[v][k] = S::new(lanes[v][k]);
        }
    }
}

#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn newton<W: Network<N>, const N: usize>(
    solver: &mut Newton<N>,
    network: &W,
    voices: u32,
    start: f64,
    at: &Four,
    size: &Four,
    y: &[Four; N],
    c: &mut [[Four; 8]; N],
) {
    /// The slopes of one voice.
    struct One<'a, W, const N: usize>(&'a W, usize, f64, &'a [f64; N]);
    impl<W: Network<N>, const N: usize> Job for One<'_, W, N> {
        type Output = [f64; N];
        #[inline(always)]
        fn run<S: Simd>(self) -> [f64; N] {
            let Self(network, voice, time, y) = self;
            let mut all = [S::splat(0.0); N];
            for i in 0..N {
                all[i] = S::splat(y[i]);
            }
            let slopes = network.slopes(&network.controls(S::splat(time)), &all);
            let mut own = [0.0; N];
            for i in 0..N {
                own[i] = slopes[i].to_array()[voice];
            }
            own
        }
    }
    for v in (0..4).filter(|v| voices >> v & 1 == 1) {
        let stays = &mut solver.stays[v];
        if *stays == 0 {
            // new to this solver: nothing that it carries over is of use
            solver.warm[v].forget();
            *stays = STIFF_FOR;
        } else {
            *stays -= 1;
        }
        let field = |u: f64, y: &[f64; N]| run(One(network, v, start + u, y));
        let from = std::array::from_fn(|i| y[i][v]);
        // its pieces are on one time axis, so that it can continue from one to the next
        let solved: [PhasePoly; N] =
            collocate_warm(&field, from, at[v], at[v] + size[v], &mut solver.warm[v]);
        for (c, solved) in c.iter_mut().zip(&solved) {
            for (c, solved) in c.iter_mut().zip(&solved.c) {
                c[v] = *solved;
            }
        }
    }
}
