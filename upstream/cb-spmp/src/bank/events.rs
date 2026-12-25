//! Where a phase crosses the integers.

use crate::exact::{PhasePoly, solve_on_arc, turning_points};
use crate::lanes::Simd;

/// `x` at `s` for a polynomial `x(s) = Σ c_k s^k`.
#[cfg_attr(optimised, inline(always))]
pub(super) fn value<S: Simd, const N: usize>(c: &[S; N], s: S) -> S {
    let mut x = c[N - 1];
    for k in (0..N - 1).rev() {
        x = x.mul_add(s, c[k]);
    }
    x
}

/// Whether each voice's phase provably keeps its direction on the piece, and a lower bound of its
/// speed if it does: the Bernstein coefficients of the slope all have one sign.
#[cfg_attr(optimised, inline(always))]
fn direction<S: Simd>(g: &[S; 8]) -> (S::Mask, S) {
    /// `C(i, k) / C(6, k) · (k + 1)`: from the coefficients of the phase to those of its slope.
    const BERNSTEIN: [[f64; 7]; 7] = {
        let sixth = [1.0, 6.0, 15.0, 20.0, 15.0, 6.0, 1.0];
        let mut t = [[0.0; 7]; 7];
        let mut i = 0;
        while i < 7 {
            let (mut k, mut choose) = (0, 1.0);
            while k <= i {
                t[i][k] = choose / sixth[k] * (k + 1) as f64;
                choose = choose * (i - k) as f64 / (k + 1) as f64;
                k += 1;
            }
            i += 1;
        }
        t
    };
    let (mut low, mut high) = (g[1], g[1]);
    for i in 1..7 {
        let mut b = g[1];
        for k in 1..=i {
            b = g[k + 1].mul_add(S::splat(BERNSTEIN[i][k]), b);
        }
        low = low.min(b);
        high = high.max(b);
    }
    let zero = S::splat(0.0);
    let slowest = low.max(zero - high);
    (zero.below(slowest), slowest)
}

/// The step that a phase is on: `⌊x⌋`. For the crossings of 0 only it matters just whether `x` is below 0.
#[cfg_attr(optimised, inline(always))]
fn step<S: Simd>(x: S, only_zero: bool) -> S {
    if only_zero { x.max(S::splat(-1.0)).min(S::splat(0.0)).floor() } else { x.floor() }
}

/// One crossing of each voice.
#[derive(Clone, Copy)]
pub(super) struct Crossing<S> {
    /// Where on the piece; 1 for a voice that has no crossing left.
    pub at: S,
    /// 1 on the way up, −1 on the way down, 0 for a voice that has no crossing left.
    pub way: S,
    /// The integer.
    pub level: S,
}

/// All times at which a phase `g(s)`, `0 ≤ s ≤ 1`, passes an integer, a crossing of each voice at a
/// time and in time order.
///
/// A crossing is a change of `⌊g⌋`. That counts each one exactly once, also where a piece ends on an
/// integer.
pub(super) struct Crossings<S: Simd> {
    g: [S; 8],
    level: S,
    way: S,
    left: S,
    /// Speed per unit of the phase, to start the search.
    chord: S,
    /// Newton's error is at most this times the square of the phase that was left.
    sharpness: S,
    /// Voices, a bit for each, whose phase may turn on this piece, and how many crossings of each have been
    /// found. Few pieces hold a turning point, and fewer still an integer beside it.
    turning: u32,
    seen: [u32; 4],
    /// Whether only the crossings of 0 count.
    only_zero: bool,
}

impl<S: Simd> Crossings<S> {
    #[cfg_attr(optimised, inline(always))]
    pub fn new(g: &[S; 8]) -> Self {
        Self::find(g, false)
    }

    /// The times at which a polynomial passes 0.
    #[cfg_attr(optimised, inline(always))]
    pub fn of_zero(g: &[S; 8]) -> Self {
        Self::find(g, true)
    }

    #[cfg_attr(optimised, inline(always))]
    fn find(g: &[S; 8], only_zero: bool) -> Self {
        let (zero, one) = (S::splat(0.0), S::splat(1.0));
        let mut found = Self {
            g: *g,
            level: zero,
            way: zero,
            left: zero,
            chord: zero,
            sharpness: zero,
            turning: 0,
            seen: [0; 4],
            only_zero,
        };
        // the phase stays within `reach` of where it starts
        let mut reach = g[7].abs();
        for c in g[1..7].iter().rev() {
            reach = reach + c.abs();
        }
        let reach = reach.mul_add(S::splat(1.0 + 1e-14), g[0].abs() * S::splat(1e-15));
        let stays = step(g[0] + reach, only_zero).at_most(step(g[0] - reach, only_zero));
        if S::bits(stays) == 0b1111 {
            return found;
        }
        let (steady, slowest) = direction(g);
        let mut end = g[7];
        for c in g[..7].iter().rev() {
            end = end + *c;
        }
        let (from, to) = (step(g[0], only_zero), step(end, only_zero));
        let up = from.below(to);
        let count = S::pick(steady, (to - from).abs(), zero);
        found.left = S::pick(stays, zero, count);
        found.way = S::pick(up, one, S::splat(-1.0));
        found.level = S::pick(up, from + one, from);
        found.chord = one / (end - g[0]);
        // |g″| ≤ Σ k (k − 1) |c_k|, and Newton from s lands within |g″| / (2 |g′|) · (s − root)²
        let mut bend = g[2].abs() * S::splat(2.0);
        for k in 3..8 {
            bend = g[k].abs().mul_add(S::splat((k * (k - 1)) as f64), bend);
        }
        found.sharpness = bend / (slowest * slowest * slowest * S::splat(2.0));
        found.turning = !(S::bits(steady) | S::bits(stays)) & 0b1111;
        found
    }

    #[cfg_attr(optimised, inline(always))]
    pub fn next(&mut self) -> Option<Crossing<S>> {
        let (zero, one) = (S::splat(0.0), S::splat(1.0));
        let active = zero.below(self.left);
        let steady = S::bits(active);
        if steady == 0 && self.turning == 0 {
            return None;
        }
        let mut next = Crossing { at: one, way: zero, level: self.level };
        if steady != 0 {
            next.at = S::pick(active, self.solve(active), one);
            next.way = S::pick(active, self.way, zero);
            self.level = self.level + self.way;
            self.left = self.left - one;
        }
        if self.turning != 0 {
            let g = S::to_arrays(&self.g);
            let (mut at, mut way, mut level) =
                (next.at.to_array(), next.way.to_array(), next.level.to_array());
            for v in 0..4 {
                if self.turning >> v & 1 == 1 {
                    if let Some(found) = crossing_of_turning(&g.map(|c| c[v]), self.seen[v], self.only_zero) {
                        (at[v], way[v], level[v]) = found;
                        self.seen[v] += 1;
                    } else {
                        self.turning &= !(1 << v);
                    }
                }
            }
            if steady == 0 && self.turning == 0 {
                return None;
            }
            next = Crossing { at: S::new(at), way: S::new(way), level: S::new(level) };
        }
        Some(next)
    }

    /// Where the active voices reach their level: Newton's method from the chord, kept inside a
    /// bracket. A voice is done when the bound says that its next step lands on the root to 2^−54.
    #[cfg_attr(optimised, inline(always))]
    fn solve(&self, active: S::Mask) -> S {
        let (zero, one) = (S::splat(0.0), S::splat(1.0));
        let mut g = self.g;
        g[0] = g[0] - self.level;
        let mut s = (zero - g[0]) * self.chord;
        let (mut low, mut high) = (zero, one);
        // voices still on their way
        let mut on = active;
        for _ in 0..64 {
            // the phase left and the slope, both by Horner's scheme
            let (mut left, mut slope) = (g[7], g[7]);
            left = left.mul_add(s, g[6]);
            for k in (1..7).rev() {
                slope = slope.mul_add(s, left);
                left = left.mul_add(s, g[k - 1]);
            }
            let before = (left * self.way).below(zero);
            low = S::pick(before, s, low);
            high = S::pick(before, high, s);
            let newton = s - left / slope;
            let inside = S::both(low.at_most(newton), newton.at_most(high));
            let next = S::pick(inside, newton, (low + high) * S::splat(0.5));
            // a bound of the next step's distance from the root
            let miss = S::pick(inside, self.sharpness * (left * left), one);
            let moved = S::splat(1.2e-16).below((next - s).abs());
            s = S::pick(on, next, s);
            on = S::both(on, S::both(S::splat(5e-17).below(miss), moved));
            if S::bits(on) == 0 {
                break;
            }
        }
        s
    }
}

/// Time, direction and level of a crossing of one voice whose phase may turn: the one after `seen` others.
///
/// Between its turning points the phase keeps its direction, and the crossings are the integers between
/// the values at both ends.
#[cold]
#[inline(never)]
fn crossing_of_turning(g: &[f64; 8], seen: u32, only_zero: bool) -> Option<(f64, f64, f64)> {
    let g = PhasePoly::unit(*g);
    let mut cuts = [0.0; 9];
    let mut arcs = 1;
    turning_points(&g, 0.0, 1.0, &mut cuts, &mut arcs);
    cuts[arcs] = 1.0;
    let mut before = f64::from(seen);
    for ends in cuts[..=arcs].windows(2) {
        let step = |s: f64| {
            let x = g.eval(s);
            if only_zero { x.clamp(-1.0, 0.0).floor() } else { x.floor() }
        };
        let (from, to) = (step(ends[0]), step(ends[1]));
        let count = (to - from).abs();
        if before < count {
            let way = if from < to { 1.0 } else { -1.0 };
            let level = if from < to { from + 1.0 + before } else { from - before };
            // the level is taken off first, so that the search has all digits near a turning point
            let mut left = g;
            left.c[0] -= level;
            return Some((solve_on_arc(&left, 0.0, ends[0], ends[1]), way, level));
        }
        before -= count;
    }
    None
}
