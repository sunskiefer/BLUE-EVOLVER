//! The moments of four voices' waveforms.
//!
//! A waveform with corners and jumps is a polynomial over the whole piece, plus what changes at each
//! event, from there to the piece's end. Both have closed forms in the Legendre basis, and the changes
//! simply add up: there is nothing to cut into intervals, and all voices take the same path however
//! many events each of them has.

use std::sync::OnceLock;

use super::events::Crossings;
use super::folder::folder;
use super::tables::{DEGREES, HALVED, PAIRS, POWERS, TWO_STEPS, Tables, tables};
use super::{Control, Moments, Piece, Shape};
use crate::exact::MOMENTS;
use crate::lanes::{Job, Simd};

/// Coefficients below this are dropped: each changes a moment by less, 340 dB under a full waveform.
const TRIFLE: f64 = 1.0 / (1u64 << 57) as f64;

/// Moments on their way, a vector for each.
pub(super) type Sum<S> = [S; MOMENTS];

pub(super) struct Project<'a, I> {
    pub pieces: I,
    pub shape: &'a Shape,
    pub moments: &'a mut Moments,
}

impl<'a, I: Iterator<Item = &'a Piece>> Job for Project<'_, I> {
    type Output = ();

    #[inline(always)]
    fn run<S: Simd>(self) {
        let tables = tables();
        let mut tick = [S::splat(0.0); MOMENTS];
        for piece in self.pieces {
            let (start, length) = (S::new(piece.start), S::new(piece.length));
            let g = piece.lanes::<S>();
            match self.shape {
                Shape::Saw => place(&saw(tables, &g), start, length, &mut tick),
                Shape::Sine => sine(tables, &g, start, length, &mut tick),
                Shape::Pulse { duty, level, balanced } => {
                    let duty = duty.on(start, length);
                    let level = level.on(start, length);
                    place(&pulse(tables, &g, &duty, &level, *balanced), start, length, &mut tick);
                }
                Shape::Triangle { symmetry } if symmetry.still => {
                    let mu = steady_triangle(tables, &g, S::new(symmetry.curve.c[0]));
                    place(&mu, start, length, &mut tick);
                }
                Shape::Triangle { symmetry } => {
                    triangle(tables, &g, &symmetry.on(start, length), start, length, &mut tick);
                }
                Shape::Folder { drive, bias } => folder(tables, &g, drive, bias, start, length, &mut tick),
            }
        }
        for d in 0..MOMENTS {
            self.moments[d] = tick[d].to_array();
        }
    }
}

impl Control {
    /// The control on a piece's own domain.
    #[cfg_attr(optimised, inline(always))]
    fn on<S: Simd>(&self, start: S, length: S) -> [S; 8] {
        // a control's curve spans the whole tick
        if self.still { self.curve.lanes() } else { part(&self.curve.lanes(), start, length) }
    }
}

/// The same function on the part `[from, from + size]` of its domain, stretched to `[0, 1]`.
#[cfg_attr(optimised, inline(always))]
pub(super) fn part<S: Simd>(g: &[S; 8], from: S, size: S) -> [S; 8] {
    let mut g = about(g, from);
    let mut scale = size;
    for c in &mut g[1..] {
        *c = *c * scale;
        scale = scale * size;
    }
    g
}

/// The Taylor coefficients of a polynomial about `at`.
#[cfg_attr(optimised, inline(always))]
fn about<S: Simd>(g: &[S; 8], at: S) -> [S; 8] {
    let mut g = *g;
    for i in 0..7 {
        for k in (i..7).rev() {
            g[k] = g[k + 1].mul_add(at, g[k]);
        }
    }
    g
}

// ------------------------------------------------------------------ waveforms

/// `2 (φ − ⌊φ⌋) − 1`: a polynomial, and a jump by 2 at each wrap.
#[cfg_attr(optimised, inline(always))]
fn saw<S: Simd>(tables: &Tables, g: &[S; 8]) -> Sum<S> {
    let two = S::splat(2.0);
    let mut mu = [S::splat(0.0); MOMENTS];
    let mut line = [S::splat(0.0); 8];
    for k in 1..8 {
        line[k] = two * g[k];
    }
    line[0] = two * (g[0] - g[0].floor()) - S::splat(1.0);
    add_polynomial(tables, &line, &mut mu);
    let mut wraps = Crossings::new(g);
    while let Some(wrap) = wraps.next() {
        add_step(wrap.at, S::splat(-2.0) * wrap.way, &mut mu);
    }
    mu
}

/// `level · (±1)`, or `level · (2 high − 2 duty)` if balanced, `high` while `φ − ⌊φ⌋ < duty`.
///
/// `high = ⌊φ⌋ − ⌊φ − duty⌋`, so the edges are the integers that two phases pass.
#[cfg_attr(optimised, inline(always))]
fn pulse<S: Simd>(tables: &Tables, g: &[S; 8], duty: &[S; 8], level: &[S; 8], balanced: bool) -> Sum<S> {
    let (zero, two) = (S::splat(0.0), S::splat(2.0));
    let mut edge = [zero; 8];
    for k in 0..8 {
        edge[k] = g[k] - duty[k];
    }
    let high = g[0].floor() - edge[0].floor();
    // the waveform for a level of 1, and with the level
    let mut unit = [zero; 8];
    if balanced {
        for k in 1..8 {
            unit[k] = zero - two * duty[k];
        }
        unit[0] = two * (high - duty[0]);
    } else {
        unit[0] = two * high - S::splat(1.0);
    }
    let mut level = *level;
    let degree = trim(&mut level);
    let mut mu = [zero; MOMENTS];
    add_product(tables, &unit, &level, degree, &mut mu);
    for (phase, height) in [(g, two), (&edge, S::splat(-2.0))] {
        let mut crossings = Crossings::new(phase);
        while let Some(crossing) = crossings.next() {
            let height = height * crossing.way;
            if degree == 0 {
                add_step(crossing.at, height * level[0], &mut mu);
            } else {
                let mut change = [zero; POWERS];
                let taylor = about(&level, crossing.at);
                for k in 0..=degree {
                    change[k] = height * taylor[k];
                }
                add_change(crossing.at, &change, degree, &mut mu);
            }
        }
    }
    mu
}

/// `−1 + 2x/σ` while `x = φ − ⌊φ⌋ < σ`, then `1 − 2 (x − σ)/(1 − σ)`, for a constant `σ`: a polynomial that
/// bends by `±2 (φ − n) / (σ (1 − σ))` at each corner.
#[cfg_attr(optimised, inline(always))]
fn steady_triangle<S: Simd>(tables: &Tables, g: &[S; 8], symmetry: S) -> Sum<S> {
    let (zero, one, two) = (S::splat(0.0), S::splat(1.0), S::splat(2.0));
    let mut corner = *g;
    corner[0] = g[0] - symmetry;
    let turn = g[0].floor();
    let up = corner[0].floor().below(turn);
    let slope = two / S::pick(up, symmetry, symmetry - one);
    let mut line = [zero; 8];
    for k in 1..8 {
        line[k] = slope * g[k];
    }
    line[0] = slope.mul_add(S::pick(up, g[0], corner[0]) - turn, S::pick(up, S::splat(-1.0), one));
    let mut mu = [zero; MOMENTS];
    add_polynomial(tables, &line, &mut mu);
    let bend = two / (symmetry * (one - symmetry));
    for (phase, bend) in [(g, bend), (&corner, zero - bend)] {
        let mut crossings = Crossings::new(phase);
        while let Some(crossing) = crossings.next() {
            let bend = bend * crossing.way;
            let mut change = [zero; POWERS];
            let since = about(phase, crossing.at);
            change[0] = bend * (since[0] - crossing.level);
            for k in 1..8 {
                change[k] = bend * since[k];
            }
            add_change(crossing.at, &change, 7, &mut mu);
        }
    }
    mu
}

/// `−1 + 2x/σ` while `x = φ − ⌊φ⌋ < σ`, then `1 − 2 (x − σ)/(1 − σ)`, for a `σ` that moves.
///
/// Between its corners the waveform is a quotient of two polynomials, smooth enough for the Gauss rule;
/// at a corner it bends by `±2 (φ − n) / (σ (1 − σ))`, which is just as smooth from there on. What the rule
/// leaves out is bounded as for the sine, now with `ρ = 8`, as long as `σ` and `1 − σ` move by less than
/// themselves on the scale of that bound; else the piece is halved (`BankProofs`, `quotient_moments_close`).
#[cfg_attr(optimised, inline(always))]
fn triangle<S: Simd>(tables: &Tables, g: &[S; 8], symmetry: &[S; 8], start: S, length: S, tick: &mut Sum<S>) {
    let (zero, one, half) = (S::splat(0.0), S::splat(1.0), S::splat(0.5));
    let (mut from, mut size) = (zero, one);
    loop {
        let symmetry = part(symmetry, from, size);
        let middle = centred(&symmetry);
        const REACH: f64 = (8.0 + 1.0 / 8.0) / 2.0;
        let mut moves = middle[7].abs();
        for k in (1..7).rev() {
            moves = moves.mul_add(S::splat(REACH), middle[k].abs());
        }
        let moves = moves * S::splat(REACH);
        let least = middle[0].min(one - middle[0]) * S::splat(0.9);
        let coarse = S::both(least.below(moves), S::splat(1.0 / 64.0).below(size));
        if S::bits(coarse) != 0 {
            size = S::pick(coarse, size * half, size);
            continue;
        }
        triangle_part(
            tables,
            &part(g, from, size),
            &symmetry,
            from.mul_add(length, start),
            size * length,
            tick,
        );
        // on to the rest, in steps of the same size; a voice that is through gets empty parts
        from = from + size;
        if S::bits(from.below(one)) == 0 {
            break;
        }
        size = size.min(one - from);
    }
}

#[cfg_attr(optimised, inline(always))]
fn triangle_part<S: Simd>(
    tables: &Tables,
    g: &[S; 8],
    symmetry: &[S; 8],
    start: S,
    length: S,
    tick: &mut Sum<S>,
) {
    let (zero, one, two) = (S::splat(0.0), S::splat(1.0), S::splat(2.0));
    let mut corner = [zero; 8];
    for k in 0..8 {
        corner[k] = g[k] - symmetry[k];
    }
    // the waveform as it starts, on to the end of the piece
    let turn = g[0].floor();
    let up = corner[0].floor().below(turn);
    let side = S::pick(up, two, S::splat(-2.0));
    let mut phase = centred(g);
    phase[0] = phase[0] - turn;
    let width = centred(symmetry);
    let mut values = Values::new();
    for (i, x) in tables.pairs.iter().enumerate() {
        let (p, s) = (pair(&phase, *x), pair(&width, *x));
        for side_of in 0..2 {
            let (p, s) = (p[side_of], s[side_of]);
            values.0[side_of][i] = side * S::pick(up, p, p - s) / S::pick(up, s, one - s);
        }
    }
    let mut whole = values.moments(tables);
    whole[0] = whole[0] + S::pick(up, S::splat(-1.0), one);
    place(&whole, start, length, tick);
    // and how it bends at each corner
    for (phase, side) in [(g, two), (&corner, S::splat(-2.0))] {
        let mut crossings = Crossings::new(phase);
        while let Some(crossing) = crossings.next() {
            let rest = one - crossing.at;
            let side = side * crossing.way;
            let mut since = centred(&part(phase, crossing.at, rest));
            since[0] = since[0] - crossing.level;
            let width = centred(&part(symmetry, crossing.at, rest));
            let mut values = Values::new();
            for (i, x) in tables.pairs.iter().enumerate() {
                let (p, s) = (pair(&since, *x), pair(&width, *x));
                for side_of in 0..2 {
                    let (p, s) = (p[side_of], s[side_of]);
                    values.0[side_of][i] = side * p / (s * (one - s));
                }
            }
            place(&values.moments(tables), crossing.at.mul_add(length, start), rest * length, tick);
        }
    }
}

/// `sin 2πφ` by the 18-point Gauss rule.
///
/// What the rule leaves out of any of the 16 moments is at most
/// `4 e^{2πB} ρ^{−21}`, where `B = Σ |c_k| ((ρ + 1/ρ)/2)^k` over the coefficients of the
/// phase about the middle of the piece (`BankProofs`, `sine_moments_close`). With `ρ = 16` that is less
/// than 2^−54 for `B ≤ 3`; a piece that turns faster is cut into parts that do not (`parts_share`).
#[cfg_attr(optimised, inline(always))]
fn sine<S: Simd>(tables: &Tables, g: &[S; 8], start: S, length: S, tick: &mut Sum<S>) {
    let (one, half) = (S::splat(1.0), S::splat(0.5));
    let middle = centred(g);
    let parts = parts(&middle);
    if S::bits(one.below(parts)) == 0 {
        let mu = sine_part(tables, &middle);
        place(&mu, start, length, tick);
        return;
    }
    let size = one / parts;
    let mut i = S::splat(0.0);
    while S::bits(i.below(parts)) != 0 {
        // a voice that is through gets empty parts
        let on = i.below(parts);
        let from = S::pick(on, i * size, one);
        let size = S::pick(on, size, S::splat(0.0));
        let g = about(g, size.mul_add(half, from));
        let mut scale = size * half;
        let mut middle = g;
        for c in &mut middle[1..] {
            *c = *c * scale;
            scale = scale * (size * half);
        }
        let mu = sine_part(tables, &middle);
        place(&mu, from.mul_add(length, start), size * length, tick);
        i = i + one;
    }
}

/// Coefficients about the middle of the piece, for a variable that runs from −1 to 1.
#[cfg_attr(optimised, inline(always))]
pub(super) fn centred<S: Simd>(g: &[S; 8]) -> [S; 8] {
    let mut g = about(g, S::splat(0.5));
    let mut scale = 0.5;
    for c in &mut g[1..] {
        *c = *c * S::splat(scale);
        scale *= 0.5;
    }
    g
}

/// Into how many equal parts each voice's piece has to be cut for the Gauss rule.
#[cfg_attr(optimised, inline(always))]
fn parts<S: Simd>(middle: &[S; 8]) -> S {
    const REACH: f64 = (16.0 + 1.0 / 16.0) / 2.0;
    const MOST: f64 = 3.0;
    let mut bound = middle[7].abs();
    for k in (1..7).rev() {
        bound = bound.mul_add(S::splat(REACH), middle[k].abs());
    }
    let parts = bound * S::splat(REACH / MOST);
    let whole = parts.floor();
    let parts = S::pick(whole.below(parts), whole + S::splat(1.0), whole);
    parts.max(S::splat(1.0)).min(S::splat(512.0))
}

#[cfg_attr(optimised, inline(always))]
fn sine_part<S: Simd>(tables: &Tables, middle: &[S; 8]) -> Sum<S> {
    let mut values = Values::new();
    for (i, x) in tables.pairs.iter().enumerate() {
        let [above, below] = pair(middle, *x);
        values.0[0][i] = above.sin_cycles();
        values.0[1][i] = below.sin_cycles();
    }
    values.moments(tables)
}

/// A polynomial about the middle of the piece, at `x` and at `−x`.
#[cfg_attr(optimised, inline(always))]
pub(super) fn pair<S: Simd>(middle: &[S; 8], x: f64) -> [S; 2] {
    let (x, x2) = (S::splat(x), S::splat(x * x));
    let (mut even, mut odd) = (middle[6], middle[7]);
    for k in [4, 2, 0] {
        even = even.mul_add(x2, middle[k]);
        odd = odd.mul_add(x2, middle[k + 1]);
    }
    [odd.mul_add(x, even), odd.neg_mul_add(x, even)]
}

/// A smooth function at the nodes of the 18-point Gauss rule: above the middle of the piece, and below.
pub(super) struct Values<S>(pub [[S; PAIRS]; 2]);

impl<S: Simd> Values<S> {
    #[cfg_attr(optimised, inline(always))]
    pub fn new() -> Self {
        Self([[S::splat(0.0); PAIRS]; 2])
    }

    /// The function's moments. The even ones need the sum of the values at two mirrored nodes, the odd ones
    /// the difference.
    #[cfg_attr(optimised, inline(always))]
    pub fn moments(self, tables: &Tables) -> Sum<S> {
        let [above, below] = self.0;
        let (mut sums, mut differences) = (above, above);
        for i in 0..PAIRS {
            sums[i] = above[i] + below[i];
            differences[i] = above[i] - below[i];
        }
        let mut mu = [S::splat(0.0); MOMENTS];
        for (parity, values) in [&sums, &differences].into_iter().enumerate() {
            let mut sum = [S::splat(0.0); MOMENTS / 2];
            for (value, weights) in values.iter().zip(&tables.weights) {
                for (sum, weights) in sum.iter_mut().zip(weights.as_chunks::<2>().0) {
                    *sum = value.mul_add(S::splat(weights[parity]), *sum);
                }
            }
            for (d, sum) in sum.into_iter().enumerate() {
                mu[2 * d + parity] = sum;
            }
        }
        mu
    }
}

// ------------------------------------------------------------------ sums in the Legendre basis

/// Drops the coefficients that do not matter and returns the highest power that is left in any voice.
#[cfg_attr(optimised, inline(always))]
fn trim<S: Simd, const N: usize>(c: &mut [S; N]) -> usize {
    let mut degree = 0;
    for (k, c) in c.iter_mut().enumerate().skip(1) {
        let counts = S::splat(TRIFLE).below(c.abs());
        *c = S::pick(counts, *c, S::splat(0.0));
        if S::bits(counts) != 0 {
            degree = k;
        }
    }
    degree
}

/// Adds the moments of `Σ c_k s^k` on the whole piece.
#[cfg_attr(optimised, inline(always))]
fn add_polynomial<S: Simd, const N: usize>(tables: &Tables, c: &[S; N], mu: &mut Sum<S>) {
    for d in 0..N.min(MOMENTS) {
        let mut sum = c[d] * S::splat(tables.powers[d][d]);
        for k in d + 1..N {
            sum = c[k].mul_add(S::splat(tables.powers[k][d]), sum);
        }
        mu[d] = mu[d] + sum;
    }
}

/// Adds the moments of the product of `a` with `b`, which has the given degree.
#[cfg_attr(optimised, inline(always))]
fn add_product<S: Simd>(tables: &Tables, a: &[S; 8], b: &[S; 8], degree: usize, mu: &mut Sum<S>) {
    if degree == 0 {
        let mut c = *a;
        for c in &mut c {
            *c = *c * b[0];
        }
        add_polynomial(tables, &c, mu);
        return;
    }
    let mut c = [S::splat(0.0); POWERS];
    for (i, b) in b[..=degree].iter().enumerate() {
        for k in 0..8 {
            c[i + k] = b.mul_add(a[k], c[i + k]);
        }
    }
    add_polynomial(tables, &c, mu);
}

/// `P_{−1} = 1, P_0, P_1, …, P_{N−2}` at `2s − 1`.
#[cfg_attr(optimised, inline(always))]
fn legendre<S: Simd, const N: usize>(s: S) -> [S; N] {
    let one = S::splat(1.0);
    let x = s.mul_add(S::splat(2.0), S::splat(-1.0));
    let x2 = x * x;
    let mut p = [one; N];
    p[2] = x;
    for n in 0..N - 3 {
        let [rise, fall, back] = TWO_STEPS[n];
        let slope = x2.mul_add(S::splat(rise), S::splat(-fall));
        // P_{n−2} is p[n − 1]; it does not count for n < 2
        let before = if n < 2 { S::splat(0.0) } else { p[n - 1] };
        p[n + 3] = slope.mul_add(p[n + 1], S::splat(-back) * before);
    }
    p
}

/// Adds the moments of a step of `height` at `at`, held to the end of the piece:
/// `∫_s^1 P_d(2t − 1) dt = (P_{d−1} − P_{d+1}) / (2 (2d + 1))` at `2s − 1`.
#[cfg_attr(optimised, inline(always))]
fn add_step<S: Simd>(at: S, height: S, mu: &mut Sum<S>) {
    let p = legendre::<S, { MOMENTS + 2 }>(at);
    for d in 0..MOMENTS {
        let step = (p[d] - p[d + 2]) * S::splat(HALVED[d]);
        mu[d] = height.mul_add(step, mu[d]);
    }
}

/// Adds the moments of `Σ change_k (t − at)^k` from `at` to the end of the piece.
///
/// With `M^k_d = ∫_s^1 P_d(2t − 1) (t − s)^k dt`, integrating by parts gives
/// `M^{k+1}_d = (k + 1) (M^k_{d−1} − M^k_{d+1}) / (2 (2d + 1))`, with `M^k_{−1} = M^k_0`.
#[cfg_attr(optimised, inline(always))]
fn add_change<S: Simd>(at: S, change: &[S; POWERS], degree: usize, mu: &mut Sum<S>) {
    let p = legendre::<S, DEGREES>(at);
    let mut m = [S::splat(0.0); DEGREES - 2];
    let mut top = MOMENTS + degree;
    for d in 0..top {
        m[d] = (p[d] - p[d + 2]) * S::splat(HALVED[d]);
    }
    for (k, change) in change[..=degree].iter().enumerate() {
        for d in 0..MOMENTS {
            mu[d] = change.mul_add(m[d], mu[d]);
        }
        if k == degree {
            break;
        }
        top -= 1;
        let mut below = m[0];
        for d in 0..top {
            let next = (below - m[d + 1]) * S::splat((k + 1) as f64 * HALVED[d]);
            below = m[d];
            m[d] = next;
        }
    }
}

// ------------------------------------------------------------------ from a piece to its tick

/// Adds a piece's moments to its tick's.
///
/// `P_d` on the tick is a polynomial of degree `d` on the piece, so the tick's moment is a sum of the
/// piece's first `d + 1`.
#[cfg_attr(optimised, inline(always))]
pub(super) fn place<S: Simd>(mu: &Sum<S>, start: S, length: S, tick: &mut Sum<S>) {
    let (zero, one) = (S::splat(0.0), S::splat(1.0));
    let whole = S::both(start.at_most(zero), one.at_most(length));
    if S::bits(whole) == 0b1111 {
        for d in 0..MOMENTS {
            tick[d] = tick[d] + mu[d];
        }
        return;
    }
    let (first, extent) = (start.to_array(), length.to_array());
    let same = first[1..].iter().all(|x| *x == first[0]) && extent[1..].iter().all(|x| *x == extent[0]);
    if let Some(stretch) = same.then(|| known::<S>(first[0], extent[0])).flatten() {
        for d in 0..MOMENTS {
            let mut sum = mu[0] * S::splat(stretch[d][0]);
            for j in 1..=d {
                sum = mu[j].mul_add(S::splat(stretch[d][j]), sum);
            }
            tick[d] = tick[d] + sum;
        }
        return;
    }
    let stretch = stretch(start, length);
    for d in 0..MOMENTS {
        let mut sum = mu[0] * stretch[d][0];
        for j in 1..=d {
            sum = mu[j].mul_add(stretch[d][j], sum);
        }
        // a voice whose piece is the whole tick keeps its moments as they are
        tick[d] = tick[d] + S::pick(whole, mu[d], sum);
    }
}

/// `length · t_{dj}` with `P_d(x₀ + length · x) = Σ_{j ≤ d} t_{dj} P_j(x)`, `x₀ = 2 start + length − 1`:
/// the three-term recurrence, carried out on the coefficients.
#[cfg_attr(optimised, inline(always))]
fn stretch<S: Simd>(start: S, length: S) -> [[S; MOMENTS]; MOMENTS] {
    let zero = S::splat(0.0);
    let shift = start.mul_add(S::splat(2.0), length - S::splat(1.0));
    let mut t = [[zero; MOMENTS]; MOMENTS];
    t[0][0] = length;
    t[1][0] = shift * length;
    t[1][1] = length * length;
    for d in 1..MOMENTS - 1 {
        let n = d as f64;
        let (forward, back) = ((2.0 * n + 1.0) / (n + 1.0), n / (n + 1.0));
        for j in 0..=d + 1 {
            // coefficient of P_j in x · Σ t_i P_i
            let mut turned = zero;
            if j > 0 {
                turned = t[d][j - 1] * S::splat(j as f64 / (2 * j - 1) as f64);
            }
            if j < d {
                turned = t[d][j + 1].mul_add(S::splat((j + 1) as f64 / (2 * j + 3) as f64), turned);
            }
            let moved = shift.mul_add(t[d][j], length * turned);
            t[d + 1][j] = moved.mul_add(S::splat(forward), S::splat(-back) * t[d - 1][j]);
        }
    }
    t
}

/// [`stretch`] of one of the equal parts into which a tick is usually cut, made once.
#[cfg_attr(optimised, inline(always))]
fn known<S: Simd>(start: f64, length: f64) -> Option<&'static [[f64; MOMENTS]; MOMENTS]> {
    const CUTS: [f64; 3] = [2.0, 3.0, 4.0];
    type Known = Vec<(f64, f64, [[f64; MOMENTS]; MOMENTS])>;
    static KNOWN: OnceLock<Known> = OnceLock::new();
    KNOWN
        .get_or_init(|| {
            let mut all = Vec::new();
            for n in CUTS {
                for i in 0..n as usize {
                    let (a, b) = (i as f64 / n, (i + 1) as f64 / n);
                    let t = stretch(S::splat(a), S::splat(b - a));
                    all.push((a, b - a, t.map(|row| row.map(|t| t.to_array()[0]))));
                }
            }
            all
        })
        .iter()
        .find(|(a, l, _)| *a == start && *l == length)
        .map(|(_, _, t)| t)
}
