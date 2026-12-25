//! Four phases that follow frequency laws.

use super::events::value;
use super::project::part;
use super::tables::{Tables, tables};
use super::{Law, Piece, Reset, Span};
use crate::exact::COLLOCATION_STAGES;
use crate::lanes::{Four, Job, Simd, run};

/// Four phases, each driven by its voice's frequency: [`exact::PhaseClock`](crate::exact::PhaseClock)
/// for four voices.
///
/// On every span the phase is the polynomial whose slope passes through the frequency at the seven
/// Gauss nodes, so its increment is a quadrature of order 14.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clock {
    /// The phases in cycles.
    pub phase: Four,
    /// What rounding has taken from them so far (Kahan's sum).
    lost: Four,
}

impl Clock {
    /// Clocks that start at `phase` (cycles).
    #[must_use]
    pub fn new(phase: Four) -> Self {
        Self { phase, lost: [0.0; 4] }
    }

    /// The phases over the tick `[start, start + 1]`, a piece for each span, into `pieces`, which is
    /// cleared first.
    pub fn tick<L: Law>(&mut self, start: f64, spans: &[Span], law: &L, pieces: &mut Vec<Piece>) {
        pieces.clear();
        run(Tick { clock: self, start, spans, law, pieces });
    }

    /// Applies `resets` to the tick that [`tick`](Self::tick) has just made: a voice jumps to its new phase
    /// and goes on at the same speed.
    ///
    /// The pieces, cut at the resets, go into `out`, which is cleared first.
    pub fn reset(&mut self, pieces: &[Piece], resets: &[Reset], out: &mut Vec<Piece>) {
        out.clear();
        run(Cut { clock: self, pieces, resets, out });
    }
}

struct Cut<'a> {
    clock: &'a mut Clock,
    pieces: &'a [Piece],
    resets: &'a [Reset],
    out: &'a mut Vec<Piece>,
}

impl Job for Cut<'_> {
    type Output = ();

    #[inline(always)]
    fn run<S: Simd>(self) {
        let zero = S::splat(0.0);
        // what the resets so far have added to each voice's phase, and where that leaves it in the end
        let (mut offset, mut end) = (zero, zero);
        let mut taken = [0; 4];
        for piece in self.pieces {
            let (start, length) = (S::new(piece.start), S::new(piece.length));
            let g = piece.lanes::<S>();
            let mut from = zero;
            loop {
                // each voice's next reset on this piece
                let (mut to, mut phase, mut any) = ([1.0; 4], [f64::NAN; 4], false);
                for v in 0..4 {
                    let Some(reset) = self.resets.get(taken[v]) else { continue };
                    if piece.length[v] > 0.0 && reset.at[v] <= piece.start[v] + piece.length[v] {
                        to[v] = ((reset.at[v] - piece.start[v]) / piece.length[v]).clamp(0.0, 1.0);
                        phase[v] = reset.phase[v];
                        taken[v] += 1;
                        any = true;
                    }
                }
                let to = S::new(to).max(from);
                let size = to - from;
                let mut c = part(&g, from, size);
                c[0] = c[0] + offset;
                self.out.push(Piece::from_lanes(&c, from.mul_add(length, start), size * length));
                let there = value(&g, to);
                let phase = S::new(phase);
                offset = S::pick(phase.at_most(phase), phase - there, offset);
                end = S::pick(zero.below(length), there + offset, end);
                if !any {
                    break;
                }
                from = to;
            }
        }
        let end = (end - end.floor()).to_array();
        for v in 0..4 {
            // the others have not moved
            if taken[v] > 0 {
                (self.clock.phase[v], self.clock.lost[v]) = (end[v], 0.0);
            }
        }
    }
}

struct Tick<'a, L> {
    clock: &'a mut Clock,
    start: f64,
    spans: &'a [Span],
    law: &'a L,
    pieces: &'a mut Vec<Piece>,
}

impl<L: Law> Job for Tick<'_, L> {
    type Output = ();

    #[inline(always)]
    fn run<S: Simd>(self) {
        let tables = tables();
        let (mut phase, mut lost) = (S::new(self.clock.phase), S::new(self.clock.lost));
        for span in self.spans {
            let (start, length) = (S::new(span.start), S::new(span.length));
            let mut slopes = [S::splat(0.0); COLLOCATION_STAGES];
            for (slope, node) in slopes.iter_mut().zip(&tables.nodes) {
                let time = S::splat(self.start) + start;
                *slope = self.law.frequency(length.mul_add(S::splat(*node), time));
            }
            let mut c = integral(tables, length, &slopes);
            c[0] = phase;
            (phase, lost) = advance(&c, length, phase, lost);
            self.pieces.push(Piece::from_lanes(&c, start, length));
        }
        self.clock.phase = (phase - phase.floor()).to_array();
        self.clock.lost = lost.to_array();
    }
}

/// The value at the end of a piece that starts at `from`, by a compensated sum. An empty piece changes
/// nothing, not even the rounding.
#[cfg_attr(optimised, inline(always))]
pub(super) fn advance<S: Simd>(c: &[S; 8], length: S, from: S, lost: S) -> (S, S) {
    let mut step = c[7];
    for k in (1..7).rev() {
        step = step + c[k];
    }
    let step = step - lost;
    let to = from + step;
    let some = S::splat(0.0).below(length);
    (S::pick(some, to, from), S::pick(some, (to - from) - step, lost))
}

/// Coefficients of `length · Σ_j slope_j ∫₀^s ℓ_j`, the first one 0.
///
/// The mean slope goes in exactly, because the integrals add up to `s`; the weights, which are badly
/// conditioned, see only what differs from it.
#[cfg_attr(optimised, inline(always))]
pub(super) fn integral<S: Simd>(tables: &Tables, length: S, slopes: &[S; COLLOCATION_STAGES]) -> [S; 8] {
    let mean = mean(slopes);
    let mut c = [S::splat(0.0); 8];
    c[1] = length * mean;
    for (slope, row) in slopes.iter().zip(&tables.integrals) {
        let rest = length * (*slope - mean);
        for k in 1..8 {
            c[k] = rest.mul_add(S::splat(row[k]), c[k]);
        }
    }
    c
}

#[cfg_attr(optimised, inline(always))]
fn mean<S: Simd>(x: &[S; COLLOCATION_STAGES]) -> S {
    let mut sum = x[0];
    for x in &x[1..] {
        sum = sum + *x;
    }
    // divided, not multiplied by 1/7: that would be a systematic error of the pitch
    sum / S::splat(COLLOCATION_STAGES as f64)
}

/// The polynomial of degree 6 that takes the values `y` at the Gauss nodes.
#[cfg_attr(optimised, inline(always))]
pub(super) fn through<S: Simd>(tables: &Tables, y: &[S; COLLOCATION_STAGES]) -> [S; 8] {
    let mean = mean(y);
    let mut c = [S::splat(0.0); 8];
    c[0] = mean;
    for (y, row) in y.iter().zip(&tables.integrals) {
        let rest = *y - mean;
        for k in 0..7 {
            // the slope of the integral
            c[k] = rest.mul_add(S::splat(row[k + 1] * (k + 1) as f64), c[k]);
        }
    }
    c
}
