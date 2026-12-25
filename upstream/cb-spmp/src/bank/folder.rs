//! The wave folder for four voices.

use std::sync::OnceLock;

use super::clock::through;
use super::events::{Crossings, value};
use super::project::{Sum, Values, centred, pair, part, place};
use super::tables::Tables;
use crate::FOLDER_CELLS;
use crate::exact::{COLLOCATION_STAGES, folder_levels};
use crate::lanes::{Four, Simd};

/// Moments of `fold(x)`, `x = drive · sin 2πφ + bias`.
///
/// The folder is smooth between its kinks, so the Gauss rule is as good as exact on the stretches between
/// the times at which `x` passes one. Those times come from a polynomial through `x`. The folder is
/// continuous, so little depends on them: a polynomial that is off by `e` costs in the order of `e^{3/2}`,
/// where `x` just touches a level and the polynomial does not. The piece is halved until `e` is below 3e-11.
#[cfg_attr(optimised, inline(always))]
pub(super) fn folder<S: Simd>(
    tables: &Tables,
    g: &[S; 8],
    drive: &[Four; 2],
    bias: &Four,
    start: S,
    length: S,
    tick: &mut Sum<S>,
) {
    let (zero, one, half) = (S::splat(0.0), S::splat(1.0), S::splat(0.5));
    // the drive is a straight line over the tick
    let climb = S::new(drive[1]) - S::new(drive[0]);
    let drive = [climb.mul_add(start, S::new(drive[0])), climb * length];
    let bias = S::new(*bias);
    let (mut from, mut size) = (zero, one);
    loop {
        let phase = part(g, from, size);
        let drive = [drive[1].mul_add(from, drive[0]), drive[1] * size];
        let mut x = [zero; COLLOCATION_STAGES];
        for (x, node) in x.iter_mut().zip(&tables.nodes) {
            *x = folded(&phase, &drive, bias, S::splat(*node));
        }
        let x = through(tables, &x);
        // between Gauss nodes the error is largest at the ends
        let off = (x[0] - folded(&phase, &drive, bias, zero)).abs();
        let off = off.max((value(&x, one) - folded(&phase, &drive, bias, one)).abs());
        let coarse = S::both(S::splat(3e-11).below(off), S::splat(1.0 / 512.0).below(size));
        if S::bits(coarse) != 0 {
            size = S::pick(coarse, size * half, size);
            continue;
        }
        stretches(tables, &phase, &drive, bias, &x, from.mul_add(length, start), size * length, tick);
        // on to the rest, in steps of the same size; a voice that is through gets empty parts
        from = from + size;
        if S::bits(from.below(one)) == 0 {
            break;
        }
        size = size.min(one - from);
    }
}

/// What goes into the folder, at `s`.
#[cfg_attr(optimised, inline(always))]
fn folded<S: Simd>(phase: &[S; 8], drive: &[S; 2], bias: S, s: S) -> S {
    drive[1].mul_add(s, drive[0]).mul_add(value(phase, s).sin_cycles(), bias)
}

/// Cuts that one voice can have on a part: every level, passed there and back.
const CUTS: usize = 64;

/// One part of [`folder`], with `x` as a polynomial.
#[cfg_attr(optimised, inline(always))]
#[allow(clippy::too_many_arguments)]
fn stretches<S: Simd>(
    tables: &Tables,
    g: &[S; 8],
    drive: &[S; 2],
    bias: S,
    x: &[S; 8],
    start: S,
    length: S,
    tick: &mut Sum<S>,
) {
    let (zero, one) = (S::splat(0.0), S::splat(1.0));
    let mut reach = x[1].abs();
    for c in &x[2..] {
        reach = reach + c.abs();
    }
    let some = zero.below(length);
    let lowest = S::pick(some, x[0] - reach, S::splat(f64::INFINITY)).to_array();
    let highest = S::pick(some, x[0] + reach, S::splat(f64::NEG_INFINITY)).to_array();
    let low = lowest.into_iter().fold(f64::INFINITY, f64::min);
    let high = highest.into_iter().fold(f64::NEG_INFINITY, f64::max);
    let extent = length.to_array();
    // when each voice passes a level that some voice may reach
    let (mut cuts, mut count) = ([[1.0; CUTS]; 4], [0; 4]);
    for level in levels().iter().filter(|level| (low..=high).contains(*level)) {
        let mut above = *x;
        above[0] = x[0] - S::splat(*level);
        let mut crossings = Crossings::of_zero(&above);
        while let Some(crossing) = crossings.next() {
            let (at, way) = (crossing.at.to_array(), crossing.way.to_array());
            for v in 0..4 {
                if way[v] != 0.0 && extent[v] > 0.0 && count[v] < CUTS {
                    cuts[v][count[v]] = at[v];
                    count[v] += 1;
                }
            }
        }
    }
    for v in 0..4 {
        cuts[v][..count[v]].sort_unstable_by(f64::total_cmp);
    }
    let most = count.into_iter().max().unwrap_or(0);
    let mut from = zero;
    for i in 0..=most {
        // a voice with fewer cuts ends with empty stretches
        let to = if i == CUTS { one } else { S::new([cuts[0][i], cuts[1][i], cuts[2][i], cuts[3][i]]) };
        let size = to - from;
        let phase = centred(&part(g, from, size));
        let half = S::splat(0.5) * size;
        let middle = drive[1].mul_add(from + half, drive[0]);
        let mut values = Values::new();
        for (i, node) in tables.pairs.iter().enumerate() {
            let turn = drive[1] * half * S::splat(*node);
            let [above, below] = pair(&phase, *node);
            values.0[0][i] = fold((middle + turn).mul_add(above.sin_cycles(), bias));
            values.0[1][i] = fold((middle - turn).mul_add(below.sin_cycles(), bias));
        }
        place(&values.moments(tables), from.mul_add(length, start), size * length, tick);
        from = to;
    }
}

/// [`buchla259_fold_scalar`](crate::buchla259_fold_scalar), which is odd.
#[cfg_attr(optimised, inline(always))]
fn fold<S: Simd>(x: S) -> S {
    let zero = S::splat(0.0);
    let size = x.abs();
    let mut sum = size * S::splat(0.45);
    for [threshold, slope, weight] in FOLDER_CELLS {
        let over = size - S::splat(threshold);
        // the thresholds rise
        if S::bits(zero.below(over)) == 0 {
            break;
        }
        sum = clip(over.max(zero) * S::splat(slope)).mul_add(S::splat(weight), sum);
    }
    let y = clip(sum * S::splat(0.55));
    S::pick(x.below(zero), zero - y, y)
}

/// `u (27 + u²) / (27 + 9u²)`, held at ±1 from ±3 on.
#[cfg_attr(optimised, inline(always))]
fn clip<S: Simd>(u: S) -> S {
    let u = u.min(S::splat(3.0)).max(S::splat(-3.0));
    let (u2, c) = (u * u, S::splat(27.0));
    u * (c + u2) / u2.mul_add(S::splat(9.0), c)
}

/// Levels at which to cut, in order: the folder's kinks, and one inside each cell, away from which the
/// cell's poles are far enough for the Gauss rule on either side.
fn levels() -> &'static [f64] {
    static LEVELS: OnceLock<Vec<f64>> = OnceLock::new();
    LEVELS.get_or_init(|| {
        let mut levels = folder_levels().to_vec();
        for [threshold, slope, _] in FOLDER_CELLS {
            let inside = threshold + 1.1 / slope;
            levels.extend([inside, -inside]);
        }
        levels.sort_by(f64::total_cmp);
        levels
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lanes::{Job, run};

    #[test]
    fn four_folds_are_four_times_one() {
        struct Fold(Four);
        impl Job for Fold {
            type Output = Four;
            #[inline(always)]
            fn run<S: Simd>(self) -> Four {
                fold(S::new(self.0)).to_array()
            }
        }
        for i in -2000..2000 {
            let x = f64::from(i) * 0.01;
            let x = [x, x + 0.3, -x, 0.1 * x];
            for (x, y) in x.into_iter().zip(run(Fold(x))) {
                let own = crate::buchla259_fold_scalar(x);
                assert!((y - own).abs() < 2e-15, "{x}: {y} and {own}");
            }
        }
    }
}
